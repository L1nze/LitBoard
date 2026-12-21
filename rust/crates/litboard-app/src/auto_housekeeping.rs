//! 后台自动维护：变更后自动 `.bib` 同步、24 小时静默备份与定位文件同步。

use crate::actions_library::now_millis;
use crate::app_settings::{AppSettings, save_settings_atomic};
use crate::cred_vault::{ProtectedFileCredentialStore, atomic_write_bytes};
use crate::settings_ops::{generate_mcp_config_json, move_data_dirs_with};
use crate::settings_projection::sync_view_to_settings;
use crate::data_bootstrap::write_locator_file;
use crate::settings_ops::create_backup_op;
use crate::state::{AppState, DispatchEffects};
use litboard_assets::list_snapshots;
use litboard_citation::export_bibtex;
use litboard_ui::SettingsAction;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// 定时静默备份轮询周期（1 小时）。
const BACKUP_CHECK_INTERVAL: Duration = Duration::from_secs(3600);
/// 自动完整备份最小间隔（24 小时，毫秒）。
const BACKUP_MAX_AGE_MS: i64 = 24 * 60 * 60 * 1000;

/// 应用运行期自动维护与退出守卫状态。
pub(crate) struct HousekeepingState {
    /// 启动引导目录（仅正式桌面路径设置，用于同步 `data-paths.json`）。
    pub bootstrap_dir: Option<PathBuf>,
    /// 最近自动导出 `.bib` 对应的库提交版本号。
    pub last_bib_revision: Option<u64>,
    /// 最近自动导出 `.bib` 的目标路径。
    pub last_bib_path: String,
    /// 最近检查 24h 自动备份的时刻。
    pub last_backup_check: Instant,
    /// 静默备份检查周期（测试可缩短）。
    pub backup_check_interval: Duration,
    /// 触发自动备份的最大快照间隔毫秒数。
    pub backup_max_age_ms: i64,
    /// 用户已在退出确认弹窗确认退出。
    pub force_quit_confirmed: bool,
}

impl Default for HousekeepingState {
    fn default() -> Self {
        Self {
            bootstrap_dir: None,
            last_bib_revision: None,
            last_bib_path: String::new(),
            last_backup_check: Instant::now(),
            backup_check_interval: BACKUP_CHECK_INTERVAL,
            backup_max_age_ms: BACKUP_MAX_AGE_MS,
            force_quit_confirmed: false,
        }
    }
}

impl AppState {
    /// 启动时初始化 `.bib` 版本基线并执行一次 24 小时静默备份检查。
    pub(crate) fn run_startup_housekeeping(&mut self) {
        if let Some(svc) = &self.library {
            self.housekeeping.last_bib_revision = svc.commit_revision().ok();
            self.housekeeping.last_bib_path = self.settings.bib_export_path.trim().to_owned();
        }
        self.maybe_run_auto_backup(true);
    }

    /// 真实库在发布定位文件后才切换运行时路径。
    pub(crate) fn dispatch_settings_with_hooks(&mut self, action: SettingsAction, fx: &mut DispatchEffects) {
        if !matches!(action, SettingsAction::ApplyDataDirs) || self.library.is_none() {
            self.dispatch_settings_action(action, fx);
            return;
        }
        self.release_reader_storage();
        let status = self.apply_storage_paths().unwrap_or_else(|e| format!("目录搬移失败：{e}"));
        self.view.settings.data_path_status = status.clone();
        fx.toast = Some(status);
    }

    /// 统一校验目录、凭据与设置，并发布定位文件。
    fn apply_storage_paths(&mut self) -> Result<String, String> {
        let cfg = PathBuf::from(self.view.settings.config_dir.trim());
        let lib = PathBuf::from(self.view.settings.library_dir.trim());
        let old = self.settings_rt.config_dir.clone();
        let mut settings = self.settings.clone();
        let mut view = self.view.settings.clone();
        let mut vault = None;
        let bootstrap = self.housekeeping.bootstrap_dir.as_deref();
        let message = move_data_dirs_with(&old, &self.settings_rt.library_dir, &cfg, &lib, self.library.as_mut(), || {
            if old != cfg { vault = Some(ProtectedFileCredentialStore::open(&old).relocated(&cfg)?); }
            let store = vault.as_ref().map_or(self.credentials.as_ref(), |v| v);
            let publish = sync_view_to_settings(&mut settings, &mut view, store)
                .and_then(|()| publish_settings(bootstrap, &cfg, &lib, &settings));
            if publish.is_err() && vault.is_some() {
                let copy = cfg.join(".litboard-credentials.vault");
                if copy.is_file() { std::fs::remove_file(copy).map_err(|e| format!("清理凭据副本失败：{e}"))?; }
            }
            publish
        })?;
        if let Some(vault) = vault { self.credentials = Box::new(vault); }
        self.settings = settings;
        self.view.settings = view;
        self.rebind_directories(cfg, lib);
        Ok(message)
    }

    /// 刷新读取路径、索引句柄和调研库。
    fn rebind_directories(&mut self, cfg: PathBuf, lib: PathBuf) {
        self.config_dir = Some(cfg.clone());
        self.library_dir = Some(lib.clone());
        self.fulltext = None;
        self.research_db = crate::research_bridge::init_research_db(Some(&cfg), Some(&lib), self.workspace_ref());
        self.agent_store = litboard_agent::SessionStore::at_workspace_root(&cfg);
        self.view.settings.mcp_config_json = generate_mcp_config_json(&lib);
        self.settings_rt.config_dir = cfg;
        self.settings_rt.library_dir = lib;
        self.sync_undo_flags(false, false);
        self.sync_settings_ai_to_agent_bridge();
        self.sync_settings_integrations_to_runtime();
        self.rebuild_projection();
    }

    /// 每帧轻量巡检：同步自动 `.bib` 并按小时检查 24 小时备份。
    pub(crate) fn run_periodic_housekeeping(&mut self) {
        let _ = self.sync_auto_bib_if_needed();
        let _ = self.maybe_run_auto_backup(false);
    }

    /// 若真实库发生持久化变更或导出路径变化，则原子写出 `.bib`。
    pub(crate) fn sync_auto_bib_if_needed(&mut self) -> bool {
        let Some(svc) = &self.library else { return false };
        let path_str = self.settings.bib_export_path.trim();
        if path_str.is_empty() {
            self.housekeeping.last_bib_path.clear();
            return false;
        }
        let rev = svc.commit_revision().unwrap_or(0);
        if self.housekeeping.last_bib_revision == Some(rev) && self.housekeeping.last_bib_path == path_str {
            return false;
        }
        let bib = export_bibtex(&svc.workspace().papers);
        if atomic_write_bytes(Path::new(path_str), bib.as_bytes()).is_ok() {
            self.housekeeping.last_bib_revision = Some(rev);
            self.housekeeping.last_bib_path = path_str.to_owned();
            return true;
        }
        false
    }

    /// 清单读取失败时停止自动备份和对象回收。
    pub(crate) fn maybe_run_auto_backup(&mut self, force_check: bool) -> bool {
        if !force_check && self.housekeeping.last_backup_check.elapsed() < self.housekeeping.backup_check_interval {
            return false;
        }
        self.housekeeping.last_backup_check = Instant::now();
        let Some(svc) = &self.library else { return false };
        let bak_str = self.settings.backup_dir.trim();
        if bak_str.is_empty() || svc.workspace().papers.iter().all(|p| p.deleted_at.is_some()) {
            return false;
        }
        let bak_dir = Path::new(bak_str);
        let latest = match list_snapshots(bak_dir) {
            Ok(list) => list.first().map_or(0, |m| m.created_at),
            Err(e) => { self.view.settings.backup_status = format!("自动备份暂停：{e}"); return false; }
        };
        if latest > 0 && now_millis().saturating_sub(latest) < self.housekeeping.backup_max_age_ms {
            return false;
        }
        match create_backup_op(svc, bak_dir, &self.settings_rt.config_dir, &self.settings_rt.library_dir,
            self.settings.backup_keep_limit) {
            Ok((msg, list)) => {
                self.view.settings.backups = list;
                self.view.settings.backup_status = format!("自动{msg}");
                true
            }
            Err(e) => { self.view.settings.backup_status = format!("自动备份失败：{e}"); false }
        }
    }

    /// 供集成测试模拟在途后台同步任务数量以校验退出守卫。
    #[doc(hidden)]
    pub fn set_bg_in_flight_for_test(&mut self, count: usize) {
        self.settings_rt.bg.in_flight = count;
    }
}

/// 定位文件写入失败时恢复原设置。
fn publish_settings(bootstrap: Option<&Path>, cfg: &Path, lib: &Path, settings: &AppSettings) -> Result<(), String> {
    let path = cfg.join("settings.json");
    let previous = match std::fs::read(&path) {
        Ok(bytes) => Some(bytes),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(e.to_string()),
    };
    save_settings_atomic(cfg, settings)?;
    let Some(root) = bootstrap else { return Ok(()) };
    let backup = Path::new(settings.backup_dir.trim());
    if let Err(e) = write_locator_file(root, cfg, lib, Some(backup), settings.backup_keep_limit) {
        if let Some(bytes) = previous { atomic_write_bytes(&path, &bytes)?; }
        else { std::fs::remove_file(path).map_err(|err| err.to_string())?; }
        return Err(e);
    }
    Ok(())
}

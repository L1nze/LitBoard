//! 后台自动维护：变更后自动 `.bib` 同步、24 小时静默备份与定位文件同步。

use crate::actions_library::now_millis;
use crate::cred_vault::atomic_write_bytes;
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

    /// 包装设置动作分发并在目录搬移成功后同步 `data-paths.json`。
    pub(crate) fn dispatch_settings_with_hooks(&mut self, action: SettingsAction, fx: &mut DispatchEffects) {
        let is_apply_dirs = matches!(action, SettingsAction::ApplyDataDirs);
        let prev_cfg = self.settings_rt.config_dir.clone();
        let prev_lib = self.settings_rt.library_dir.clone();
        self.dispatch_settings_action(action, fx);
        if !is_apply_dirs {
            return;
        }
        if self.settings_rt.config_dir != prev_cfg || self.settings_rt.library_dir != prev_lib {
            self.config_dir = Some(self.settings_rt.config_dir.clone());
            self.library_dir = Some(self.settings_rt.library_dir.clone());
            self.sync_locator_file_if_bound();
        }
    }

    /// 当已绑定引导目录时同步写回 `data-paths.json`。
    fn sync_locator_file_if_bound(&self) {
        let Some(bootstrap) = self.housekeeping.bootstrap_dir.as_deref() else {
            return;
        };
        let bak_str = self.settings.backup_dir.trim();
        let bak_dir = (!bak_str.is_empty()).then_some(Path::new(bak_str));
        let _ = write_locator_file(
            bootstrap,
            &self.settings_rt.config_dir,
            &self.settings_rt.library_dir,
            bak_dir,
            self.settings.backup_keep_limit,
        );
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

    /// 检查距最新完整快照是否已满 24 小时并静默执行自动备份。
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
        let latest = list_snapshots(bak_dir).ok().and_then(|v| v.first().map(|m| m.created_at)).unwrap_or(0);
        if latest > 0 && now_millis().saturating_sub(latest) < self.housekeeping.backup_max_age_ms {
            return false;
        }
        if let Ok((msg, list)) = create_backup_op(
            svc, bak_dir, &self.settings_rt.config_dir, &self.settings_rt.library_dir,
            self.settings.backup_keep_limit,
        ) {
            self.view.settings.backups = list;
            self.view.settings.backup_status = format!("自动{msg}");
            return true;
        }
        false
    }

    /// 供集成测试模拟在途后台同步任务数量以校验退出守卫。
    #[doc(hidden)]
    pub fn set_bg_in_flight_for_test(&mut self, count: usize) {
        self.settings_rt.bg.in_flight = count;
    }
}

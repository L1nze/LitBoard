//! 后台自动维护：变更后自动 `.bib` 同步与定位文件同步。

#[path = "auto_bib.rs"]
mod auto_bib;
#[path = "auto_catalog.rs"]
mod auto_catalog;
#[path = "storage_companions.rs"]
mod companions;

use crate::app_settings::{AppSettings, save_settings_atomic};
use crate::cred_vault::{ProtectedFileCredentialStore, atomic_write_bytes};
use crate::settings_ops::move_data_dirs_with;
use crate::settings_projection::sync_view_to_settings;
use crate::data_bootstrap::write_locator_file;
use crate::state::{AppState, DispatchEffects};
use litboard_ui::SettingsAction;
use std::path::{Path, PathBuf};

/// 应用运行期自动维护与退出守卫状态。
#[derive(Default)]
pub(crate) struct HousekeepingState {
    /// 随当前库持有的桌面实例及消息队列。
    pub(crate) instance: Option<crate::runner::DesktopInstance>,
    /// 文献库变更维护与取消状态。
    maintenance: auto_catalog::Maintenance,
    /// 启动引导目录（仅正式桌面路径设置，用于同步 `data-paths.json`）。
    pub bootstrap_dir: Option<PathBuf>,
    /// 自动 BibTeX 同步及在途快照。
    bib: auto_bib::AutoBib,
    /// 用户已在退出确认弹窗确认退出。
    pub force_quit_confirmed: bool,
    /// 安装更新前正等待在途云同步停止。
    pub(crate) pending_install_after_sync: bool,
    /// 更新安装器校验与启动进行中。
    pub(crate) installing_update: bool,
    /// 测试可覆盖的编辑防抖时长（默认 5 秒）。
    pub(crate) edit_debounce: Option<std::time::Duration>,
}

impl AppState {
    /// 载入墓碑并检查自动导出目标。
    pub(crate) fn run_startup_housekeeping(&mut self) {
        self.prune_trash_marks();
        if let Err(error) = self.migrate_legacy_browser_trash() {
            let hint = format!("旧版回收站标记未迁移。{error}。可关闭旧版后重开，或用 --import-legacy-trash 选择本库导出文件。");
            self.view.status_banner = Some(self.view.status_banner.take().map_or_else(|| hint.clone(), |prior| format!("{prior}\n{hint}")));
        }
        self.check_auto_bib(true);
    }

    /// 真实库在发布定位文件后才切换运行时路径。
    pub(crate) fn dispatch_settings_with_hooks(&mut self, action: SettingsAction, fx: &mut DispatchEffects) {
        if !matches!(action, SettingsAction::ApplyDataDirs) || self.library.is_none() {
            self.dispatch_settings_action(action, fx);
            return;
        }
        if self.settings_rt.bg.sync_revision.is_some() || self.settings_rt.bg.webdav_read_busy || self.zotero_cloud.in_flight {
            let status = "请先等待云同步或 Zotero 云端迁移结束，再搬移数据目录".to_owned();
            self.view.settings.data_path_status = status.clone();
            fx.toast = Some(status);
            return;
        }
        if self.agent_bridge.is_running() || self.settings_rt.bg.in_flight > 0 || self.ocr_cancel_token.is_some()
            || self.integrations.folder_import.is_some() || self.pending_json_restore.is_some() {
            self.view.settings.data_path_status = "请先完成当前导入、恢复或后台任务，再搬移数据".into();
            return;
        }
        if !self.ready_for_storage_move() { return; }
        self.integrations.enrich.finish_batch();
        self.suspend_library_maintenance();
        self.release_reader_storage();
        let status = self.apply_storage_paths().unwrap_or_else(|e| format!("目录搬移失败：{e}"));
        self.view.settings.data_path_status = status.clone();
        fx.toast = Some(status);
    }

    /// 搬移前确认调研库和补全台账均可安全复制。
    fn ready_for_storage_move(&mut self) -> bool {
        if self.research_db.is_none() {
            self.view.settings.data_path_status = "请先解决调研库读取问题，以免遗漏数据".into();
            return false;
        }
        if self.view.integrations.enrich.running {
            self.view.settings.data_path_status = "请先完成文献补全，再搬移数据".into();
            return false;
        }
        true
    }

    /// 新界面始终选择一个目的地，兼容旧动作。
    fn storage_destinations(&self) -> (PathBuf, PathBuf) {
        let view = &self.view.settings;
        let target = view.data_dir_draft.trim();
        if target.is_empty() {
            (PathBuf::from(view.config_dir.trim()), PathBuf::from(view.library_dir.trim()))
        } else {
            (PathBuf::from(target), PathBuf::from(target))
        }
    }

    /// 成功切库后交接实例，失败自动释放预占。
    fn apply_storage_paths(&mut self) -> Result<String, String> {
        let (cfg, lib) = self.storage_destinations();
        crate::settings_ops::validate_move(&self.settings_rt.config_dir, &self.settings_rt.library_dir, &cfg, &lib)?;
        let next = match &self.housekeeping.instance {
            Some(current) => current.reserve(&lib)?,
            None => None,
        };
        let result = self.commit_storage_paths(cfg, lib)?;
        if let Some(instance) = next { self.housekeeping.instance = Some(instance); }
        Ok(result)
    }

    /// 统一校验目录、凭据与设置，并发布定位文件。
    fn commit_storage_paths(&mut self, cfg: PathBuf, lib: PathBuf) -> Result<String, String> {
        let old = self.settings_rt.config_dir.clone();
        crate::research_storage::prepare(&old, &self.settings_rt.library_dir)?;
        let mut settings = self.settings.clone();
        let mut view = self.view.settings.clone();
        view.config_dir = cfg.to_string_lossy().into_owned();
        view.library_dir = lib.to_string_lossy().into_owned();
        view.data_dir_draft.clear();
        let mut vault = None;
        let bootstrap = self.housekeeping.bootstrap_dir.as_deref();
        let message = move_data_dirs_with(&old, &self.settings_rt.library_dir, &cfg, &lib, self.library.as_mut(), || {
            crate::research_storage::prepare(&cfg, &lib)?;
            let mut copies = companions::stage(&old, &self.settings_rt.library_dir, &cfg, &lib)?;
            if old != cfg { vault = Some(ProtectedFileCredentialStore::open(&old).relocated(&cfg)?); }
            let store = vault.as_ref().map_or(self.credentials.as_ref(), |v| v);
            let staged = crate::settings_webdav::CredentialChanges::new(store);
            let publish = sync_view_to_settings(&mut settings, &mut view, &staged)
                .and_then(|()| staged.commit(|| publish_settings(bootstrap, &cfg, &lib, &settings)));
            if publish.is_err() && vault.is_some() { companions::discard_vault(&cfg)?; }
            if publish.is_ok() { copies.commit(); }
            publish
        })?;
        if let Some(vault) = vault { self.credentials = Box::new(vault); }
        self.settings = settings;
        self.view.settings = view;
        self.rebind_directories(cfg, lib);
        Ok(message)
    }

    /// 为当前启动域生成 MCP 模板。
    pub(crate) fn current_mcp_config(&self) -> String {
        crate::settings_ops_extra::mcp_config_for_launch(
            self.housekeeping.bootstrap_dir.as_deref(), &self.settings_rt.library_dir,
        )
    }

    /// 刷新读取路径、索引句柄和调研库。
    fn rebind_directories(&mut self, cfg: PathBuf, lib: PathBuf) {
        self.config_dir = Some(cfg.clone());
        self.reset_pdf_lookups();
        self.library_dir = Some(lib.clone());
        self.integrations.library_dir = Some(lib.clone());
        self.integrations.enrich.reset_checkpoint();
        self.integrations.word.set_config_dir(cfg.clone());
        if let Err(err) = self.integrations.bridge.rebind(&cfg, &lib) {
            self.view.status_banner = Some(err);
        }
        self.fulltext = None;
        self.research_db = crate::research_bridge::open_catalog(&cfg, &lib)
            .map_err(|e| self.view.status_banner = Some(format!("调研库不可用：{e}"))).ok();
        self.ocr_engine = crate::ocr_ort_bridge::create_default_ocr_engine(&cfg);
        self.view.settings.mcp_config_json = self.current_mcp_config();
        if !Path::new(self.settings.agent_session_root.trim()).is_absolute() {
            self.agent_store = litboard_agent::SessionStore::at_workspace_root(&cfg);
        }
        self.settings_rt.config_dir = cfg;
        self.settings_rt.library_dir = lib;
        self.sync_session_root();
        self.sync_undo_flags(false, false);
        self.sync_settings_ai_to_agent_bridge();
        self.sync_settings_integrations_to_runtime_quiet();
        self.rebuild_projection();
    }

    /// 每帧轻量巡检：同步自动 `.bib`。
    pub(crate) fn run_periodic_housekeeping(&mut self) {
        let _ = self.sync_auto_bib_if_needed();
    }

    /// 检查提交版本、库目录与导出目标变化。
    pub(crate) fn sync_auto_bib_if_needed(&mut self) -> bool {
        self.check_auto_bib(false)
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
    if let Err(e) = write_locator_file(root, cfg, lib) {
        if let Some(bytes) = previous { atomic_write_bytes(&path, &bytes)?; }
        else { std::fs::remove_file(path).map_err(|err| err.to_string())?; }
        return Err(e);
    }
    Ok(())
}

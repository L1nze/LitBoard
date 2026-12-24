//! 桌面启动确认与次实例受限导入提示。

use super::*;
use crate::data_bootstrap::{StartupDataPaths, finish_locator_tasks, needs_rebase, open_confirmed_library};

impl LitBoardApp {
    /// 桌面启动只接管经过恢复确认的健康库。
    pub fn open_confirmed_library(paths: &StartupDataPaths) -> Result<Self, String> {
        let cfg = &paths.config_dir;
        let lib = &paths.library_dir;
        let bootstrap = (!paths.bootstrap_dir.as_os_str().is_empty()).then_some(paths.bootstrap_dir.as_path());
        let mut svc = open_confirmed_library(cfg, lib, bootstrap)?;
        let notice = if needs_rebase(paths)? {
            drop(svc);
            let notice = finish_locator_tasks(paths).unwrap_or_else(Some);
            svc = litboard_library::WorkspaceService::open(cfg, lib).map_err(|e| e.to_string())?;
            notice
        } else { finish_locator_tasks(paths).unwrap_or_else(Some) };
        let mut state = AppState::from_open_library(cfg, lib, bootstrap, svc)?;
        if let Some(notice) = notice {
            let prior = state.view.status_banner.take().unwrap_or_default();
            state.view.status_banner = Some(format!("{notice}\n{prior}"));
        }
        let mut app = Self::new(state);
        app.enable_workspace_session();
        Ok(app)
    }

    /// 次实例只处理深链，显式导入需完全退出后重试。
    pub(super) fn apply_second_instance_links(&mut self) -> bool {
        let Some(instance) = &self.state.housekeeping.instance else { return false };
        let pending: Vec<_> = instance.messages.try_iter().collect();
        let mut received = false;
        for msg in pending {
            received = true;
            for target in msg.deep_links { self.state.apply_deep_link(&target); }
            if msg.args.iter().any(|arg| arg == "--import-legacy-trash" || arg.starts_with("--import-legacy-trash=")) {
                self.state.view.status_banner = Some("旧版回收站标记未导入。请完全退出 LitBoard 后，重新运行带 --import-legacy-trash 的命令。".into());
            }
        }
        received
    }
}

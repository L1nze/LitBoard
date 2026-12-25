//! 文档拖放、文献导出及发布包下载。
#![forbid(unsafe_code)]
use crate::live_docx::write_styled_docx;
use crate::live_graph::export_citation_graph_html;
use crate::live_update::fetch_update;
use crate::settings_bg::BgJobResult;
use crate::state::{AppState, DispatchEffects};
use litboard_platform::open_external_url;
use std::path::Path;

impl AppState {
    /// 行内文件及目录挂附件，空白处按当前目录建条。
    pub(crate) fn handle_library_files(&mut self, target: Option<litboard_types::PaperId>, paths: Vec<std::path::PathBuf>, fx: &mut DispatchEffects) {
        self.handle_library_drop(target, self.view.selected_folder.clone(), paths, fx);
    }

    /// 侧栏文件夹的明确落点优先于当前选中目录。
    pub(super) fn handle_folder_drop(&mut self, folder_id: String, paths: Vec<std::path::PathBuf>, fx: &mut DispatchEffects) {
        if !folder_id.is_empty() && !self.workspace_ref().folders.iter().any(|f| f.id == folder_id && f.deleted_at.is_none()) {
            fx.toast = Some("目标文件夹已不存在".into());
            return;
        }
        self.handle_library_drop(None, (!folder_id.is_empty()).then_some(folder_id), paths, fx);
    }

    /// 助手仍接收普通文件；目录按当前目录导入到本地文献库。
    pub(super) fn handle_agent_drop(&mut self, paths: Vec<std::path::PathBuf>, fx: &mut DispatchEffects) {
        let (dirs, files): (Vec<_>, Vec<_>) = paths.into_iter().partition(|p| p.is_dir());
        if !files.is_empty() {
            let paths: Vec<_> = files.iter().map(|p| p.to_string_lossy().into_owned()).collect();
            self.attach_agent_paths(&paths, fx);
        }
        if let Err(err) = self.start_folder_import(dirs, self.view.selected_folder.clone()) {
            self.view.status_banner = Some(err.clone());
            fx.toast = Some(err);
        }
    }

    /// 行内接收普通附件，空白处仅接收支持的文档。
    fn handle_library_drop(
        &mut self, target: Option<litboard_types::PaperId>, folder_id: Option<String>,
        paths: Vec<std::path::PathBuf>, fx: &mut DispatchEffects,
    ) {
        if let Some(pid) = target {
            let files: Vec<_> = paths.iter().map(|p| p.to_string_lossy().into_owned()).collect();
            self.handle_attach_files(&pid, &files, fx);
            return;
        }
        let (dirs, mut documents): (Vec<_>, Vec<_>) = paths.into_iter().partition(|p| p.is_dir());
        documents.retain(|p| litboard_import::folder::supported_document(p) && p.is_file());
        if documents.is_empty() && dirs.is_empty() {
            fx.toast = Some("没有可导入的文档".into());
            return;
        }
        if !documents.is_empty() {
            let summary = self.import_local_files_into(&documents, folder_id.as_deref());
            self.view.status_banner = Some(summary.clone());
            fx.toast = Some(summary);
        }
        if let Err(err) = self.start_folder_import(dirs, folder_id) {
            self.view.status_banner = Some(err.clone());
            fx.toast = Some(err);
        }
    }

    /// 导出带可刷新引文域的 Word 文档。
    pub(super) fn handle_export_word_docx(&mut self, path: &str, fx: &mut DispatchEffects) {
        let result = self.export_csl_style()
            .and_then(|style| write_styled_docx(Path::new(path), self.workspace_ref(), &style));
        match result {
            Ok(n) => fx.toast = Some(format!("已导出 Word（含 {n} 篇可刷新引文域）：{path}")),
            Err(e) => fx.toast = Some(format!("导出 Word 失败：{e}")),
        }
    }

    /// 导出引文网络离线文件。
    pub(super) fn handle_export_graph_html(&mut self, path: &str, fx: &mut DispatchEffects) {
        match std::fs::write(path, export_citation_graph_html(&self.view.integrations.graph)) {
            Ok(()) => { let m = format!("已导出离线引文网络 HTML：{path}"); self.view.integrations.graph.status_text = m.clone(); fx.toast = Some(m); }
            Err(e) => fx.toast = Some(format!("导出 HTML 失败：{e}")),
        }
    }

    /// 打开或复制手动下载链接（无特定版本链接时直达官方最新发布页）。
    pub(super) fn handle_open_release_url(&mut self, fx: &mut DispatchEffects) {
        let url = self.view.integrations.update_release_url.clone()
            .unwrap_or_else(|| "https://github.com/L1nze/LitBoard/releases/latest".into());
        if open_external_url(&url).is_ok() { fx.toast = Some(format!("已在浏览器打开下载页：{url}")); }
        else { self.copy_text_effect("update:copy-url", url, fx); }
    }

    /// 桌面正式启动后延迟静默检查更新（失败不弹错，跳过已忽略版本）。
    pub fn schedule_startup_update_check(&mut self, delay_secs: u64) {
        if self.view.integrations.download_busy || matches!(self.update_status, litboard_platform::UpdateStatus::Checking) { return; }
        self.integrations.updater.silent_check = true;
        self.integrations.updater.config = self.config_dir.clone();
        self.view.integrations.portable_update = self.integrations.updater.portable;
        self.update_status = litboard_platform::UpdateStatus::Checking;
        self.integrations.updater.start_delayed_check(crate::live_update::APP_CURRENT_VERSION, delay_secs);
    }

    /// 在空闲时发起六小时复查。
    pub(crate) fn next_update_delay(&mut self, now: std::time::Instant) -> Option<std::time::Duration> {
        if self.view.integrations.download_busy || matches!(self.update_status, litboard_platform::UpdateStatus::Checking) { return None; }
        let delay = self.integrations.updater.next_check?.saturating_duration_since(now);
        if delay.is_zero() {
            self.schedule_startup_update_check(0);
            return None;
        }
        Some(delay)
    }

    /// 跳过指定新版本的自动提醒并写入配置。
    pub(super) fn skip_update_version(&mut self, version: String, fx: &mut DispatchEffects) {
        self.settings.ignored_update_version = version.clone();
        self.view.integrations.update_banner_dismissed = true;
        self.view.integrations.update_open = false;
        let _ = crate::app_settings::save_settings_atomic(&self.settings_rt.config_dir, &self.settings);
        fx.toast = Some(format!("已跳过 {version} 自动提醒，下次发布更高版本时再通知"));
    }

    /// 检查版本并显示手动和校验下载选项。
    pub(crate) fn start_live_update_check(&mut self, fx: &mut DispatchEffects) {
        self.view.integrations.update_open = true;
        if self.view.integrations.download_busy { return; }
        if matches!(self.update_status, litboard_platform::UpdateStatus::Checking) {
            self.integrations.updater.silent_check = false;
            self.view.integrations.update_checking = true;
            self.view.update_status_text = "正在检查更新…".into();
            return;
        }
        self.integrations.updater.silent_check = false;
        self.integrations.updater.config = self.config_dir.clone();
        self.view.integrations.portable_update = self.integrations.updater.portable;
        self.view.integrations.update_checking = true;
        self.view.integrations.update_banner_dismissed = false;
        self.update_status = litboard_platform::UpdateStatus::Checking;
        self.view.update_status_text = "正在检查更新…".into();
        self.integrations.updater.start_check(crate::live_update::APP_CURRENT_VERSION);
        fx.toast = Some("正在后台检查 GitHub 最新版本…".into());
    }

    /// 后台下载当前形态的官方发行包。
    pub(crate) fn start_update_download(&mut self, fx: &mut DispatchEffects) {
        let view = &mut self.view.integrations;
        if view.download_busy || matches!(self.update_status, litboard_platform::UpdateStatus::Checking) { return; }
        let updater = &self.integrations.updater;
        if updater.pending.is_none() && updater.verified.is_some() {
            self.start_live_update_check(fx);
            return;
        }
        let Some(asset) = updater.pending.clone().filter(|_| !updater.mocked()) else {
            self.finish_update_download(Err("无匹配的官方更新包".into()), fx);
            return;
        };
        let Some(dir) = self.config_dir.clone() else { return };
        let cached = updater.verified.clone();
        view.install_ready = false;
        view.download_busy = true;
        view.download_status = format!("正在下载并校验 {}…", asset.name);
        self.settings_rt.bg.spawn(move |cancel| {
            BgJobResult::UpdateDownloaded(fetch_update(&asset, &dir, cached, &cancel))
        });
    }

    /// 在后台复核文件并保留失败重试回执。
    pub(crate) fn start_installer(&mut self, fx: &mut DispatchEffects) {
        let view = &self.view.integrations;
        if view.download_busy || self.housekeeping.pending_install_after_sync
            || matches!(self.update_status, litboard_platform::UpdateStatus::Checking)
        {
            return;
        }
        let Some(receipt) = self.integrations.updater.verified.clone() else {
            fx.toast = Some("尚未验证安装包".into());
            return;
        };
        if !receipt.portable() && self.defer_install_until_sync_stops(fx) { return; }
        self.housekeeping.installing_update = !receipt.portable();
        self.view.integrations.download_busy = true;
        self.settings_rt.bg.spawn(move |cancel| {
            let result = cancel.check().map_err(|e| e.to_string()).and_then(|_| receipt.prepare());
            BgJobResult::InstallerFinished(result)
        });
    }

    /// 仅在校验成功后展示文件路径。
    pub(crate) fn finish_update_download(&mut self, result: Result<crate::live_update::Receipt, String>, fx: &mut DispatchEffects) {
        self.integrations.updater.verified = result.as_ref().ok().cloned();
        self.view.integrations.install_ready = result.is_ok();
        self.view.integrations.download_busy = false;
        let msg = match result {
            Ok(path) => format!("SHA-256 校验通过，更新包已保存至 {}", path.path().display()),
            Err(e) => format!("下载失败：{e}。可打开发布页手动下载。"),
        };
        self.view.integrations.download_status = msg.clone();
        if !self.view.integrations.update_banner_dismissed { fx.toast = Some(msg); }
    }
}

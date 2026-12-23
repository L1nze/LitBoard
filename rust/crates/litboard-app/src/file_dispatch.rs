//! 文献导出及发布包下载。
#![forbid(unsafe_code)]
use crate::live_docx::write_refreshable_docx;
use crate::live_graph::export_citation_graph_html;
use crate::live_update::download_receipt;
use crate::settings_bg::BgJobResult;
use crate::state::{AppState, DispatchEffects};
use litboard_integrations::CitationStyleKind;
use litboard_net::UrlPolicy;
use litboard_platform::{DialogRequest, open_external_url};
use litboard_ui::{ExportFormat, WordStyleOption};
use std::path::Path;

impl AppState {
    /// 记住保存框打开时选定的格式。
    pub(super) fn request_library_export(&mut self, format: ExportFormat, fx: &mut DispatchEffects) {
        let name = match format {
            ExportFormat::Bibtex => "litboard.bib",
            ExportFormat::Ris => "litboard.ris",
            ExportFormat::Csv => "litboard.csv",
            ExportFormat::CslJson => "litboard.csl.json",
            ExportFormat::JsonBackup => "litboard-backup.json",
        };
        self.integrations.pending_export = Some(format);
        fx.file_dialog = Some(DialogRequest::SaveExport { default_name: name.into() });
    }

    /// 将完整数据写入文件，预览截断不影响导出。
    pub(super) fn export_library_to(&self, format: ExportFormat, path: &Path, fx: &mut DispatchEffects) {
        let text = crate::tools_bridge::export_library_text(self.workspace_ref(), format);
        fx.toast = Some(match crate::cred_vault::atomic_write_bytes(path, text.as_bytes()) {
            Ok(()) => format!("已导出文献库：{}", path.display()),
            Err(e) => format!("导出失败：{e}"),
        });
    }

    /// 导出带可刷新引文域的 Word 文档。
    pub(super) fn handle_export_word_docx(&mut self, path: &str, fx: &mut DispatchEffects) {
        let style = match self.view.integrations.word.style { WordStyleOption::Gbt7714 | WordStyleOption::Ieee => CitationStyleKind::Numeric, _ => CitationStyleKind::AuthorYear };
        match write_refreshable_docx(Path::new(path), self.workspace_ref(), style) {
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
        self.update_status = litboard_platform::UpdateStatus::Checking;
        self.integrations.updater.start_delayed_check(crate::live_update::APP_CURRENT_VERSION, delay_secs);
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
        if self.view.integrations.download_busy || matches!(self.update_status, litboard_platform::UpdateStatus::Checking) { return; }
        self.integrations.updater.silent_check = false;
        self.integrations.updater.pending = None;
        self.integrations.updater.verified = None;
        self.integrations.updater.latest_notes.clear();
        self.view.integrations.update_checking = true;
        self.view.integrations.update_banner_dismissed = false;
        self.view.integrations.install_ready = false;
        self.view.integrations.update_release_url = None;
        self.view.integrations.update_available_version = None;
        self.view.integrations.update_release_notes.clear();
        self.view.integrations.download_status.clear();
        self.update_status = litboard_platform::UpdateStatus::Checking;
        self.view.update_status_text = "正在检查更新…".into();
        self.integrations.updater.start_check(crate::live_update::APP_CURRENT_VERSION);
        fx.toast = Some("正在后台检查 GitHub 最新版本…".into());
    }

    /// 按用户请求异步下载已识别的安装包。
    pub(super) fn start_update_download(&mut self, fx: &mut DispatchEffects) {
        if self.view.integrations.download_busy { return; }
        let Some(asset) = self.integrations.updater.pending.clone() else {
            self.finish_update_download(Err("无匹配的官方安装包".into()), fx);
            return;
        };
        self.integrations.updater.verified = None;
        self.view.integrations.install_ready = false;
        self.view.integrations.download_busy = true;
        self.view.integrations.download_status = format!("正在下载并校验 {}…", asset.name);
        let dir = self.settings_rt.config_dir.join("updates");
        self.settings_rt.bg.spawn(move |cancel| {
            BgJobResult::UpdateDownloaded(download_receipt(&asset, &dir, UrlPolicy::PublicHttpsOnly, &cancel))
        });
    }

    /// 点击后消费一次校验记录并异步复核启动。
    pub(super) fn start_installer(&mut self, fx: &mut DispatchEffects) {
        let Some(receipt) = self.integrations.updater.verified.take() else {
            fx.toast = Some("尚未验证安装包".into());
            return;
        };
        self.view.integrations.install_ready = false;
        self.view.integrations.download_busy = true;
        self.settings_rt.bg.spawn(move |cancel| {
            let result = cancel.check().map_err(|e| e.to_string())
                .and_then(|_| crate::live_update::launch_verified_installer(Some(&receipt)));
            BgJobResult::InstallerFinished(result.unwrap_or_else(|e| e))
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
        fx.toast = Some(msg);
    }
}

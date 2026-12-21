//! 文献导出及发布包下载。
#![forbid(unsafe_code)]
use crate::live_docx::write_refreshable_docx;
use crate::live_graph::export_citation_graph_html;
use crate::live_update::download_verified_update;
use crate::settings_bg::BgJobResult;
use crate::state::{AppState, DispatchEffects};
use litboard_integrations::CitationStyleKind;
use litboard_net::UrlPolicy;
use litboard_platform::{DialogRequest, open_external_url};
use litboard_ui::{ExportFormat, WordStyleOption};
use std::path::{Path, PathBuf};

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

    /// 打开或复制手动下载链接。
    pub(super) fn handle_open_release_url(&mut self, fx: &mut DispatchEffects) {
        let Some(url) = self.view.integrations.update_release_url.clone() else { return };
        if open_external_url(&url).is_ok() { fx.toast = Some(format!("已在浏览器打开下载页：{url}")); }
        else { self.copy_text_effect("update:copy-url", url, fx); }
    }

    /// 检查版本并显示手动和校验下载选项。
    pub(crate) fn start_live_update_check(&mut self, fx: &mut DispatchEffects) {
        self.view.integrations.update_open = true;
        if self.view.integrations.download_busy || matches!(self.update_status, litboard_platform::UpdateStatus::Checking) { return; }
        self.integrations.updater.pending = None;
        self.view.integrations.update_release_url = None;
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
        self.view.integrations.download_busy = true;
        self.view.integrations.download_status = format!("正在下载并校验 {}…", asset.name);
        let dir = self.settings_rt.config_dir.join("updates");
        self.settings_rt.bg.spawn(move |cancel| {
            BgJobResult::UpdateDownloaded(download_verified_update(&asset, &dir, UrlPolicy::PublicHttpsOnly, &cancel))
        });
    }

    /// 仅在校验成功后展示文件路径。
    pub(crate) fn finish_update_download(&mut self, result: Result<PathBuf, String>, fx: &mut DispatchEffects) {
        self.view.integrations.download_busy = false;
        let msg = match result {
            Ok(path) => format!("SHA-256 校验通过，更新包已保存至 {}", path.display()),
            Err(e) => format!("下载失败：{e}。可打开发布页手动下载。"),
        };
        self.view.integrations.download_status = msg.clone();
        fx.toast = Some(msg);
    }
}

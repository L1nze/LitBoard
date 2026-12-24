//! 按登记查找用户明确点击的文件链接。

use crate::state::{AppState, DispatchEffects};
use litboard_agent::file_tools::session_links::{RegisteredOutput, checked_link_file, checked_local_path};
use litboard_platform::deep_link::{FileLinkTarget, parse_file_link};
use litboard_types::PaperId;
use std::path::{Path, PathBuf};

impl AppState {
    /// 验证文件登记后内置预览网页或打开文档。
    pub(crate) fn click_registered_file(&mut self, url: &str, fx: &mut DispatchEffects) {
        let opened = self.resolve_registered_file(url).and_then(|path| {
            if crate::attachment_ops::snapshot_preview::is_web_page(&path) {
                let title = path.file_name().unwrap_or_default().to_string_lossy();
                return self.preview_snapshot(&path, &title);
            }
            let open = openable_document(&path);
            if open { self.os_launcher.open_path(&path)?; }
            else { self.os_launcher.reveal_in_folder(&path)?; }
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            Ok(if open { format!("已打开文件：{name}") } else { format!("已定位文件：{name}") })
        });
        fx.toast = Some(opened.unwrap_or_else(|error| error));
    }

    /// 用文件登记身份解析目标。
    fn resolve_registered_file(&self, url: &str) -> Result<PathBuf, String> {
        match parse_file_link(url).ok_or("无效的文件链接")? {
            FileLinkTarget::Item { paper_id, attachment_id } => self.item_link_file(&paper_id, &attachment_id),
            FileLinkTarget::SessionFile { session_id, name } => {
                self.agent_store.registered_session_file(&session_id, &name).map_err(|e| e.to_string())
            }
            FileLinkTarget::Output { session_id, output_id } => {
                match self.agent_store.registered_output(&session_id, &output_id).map_err(|e| e.to_string())? {
                    RegisteredOutput::File(path) => Ok(path),
                    RegisteredOutput::Item { paper_id, attachment_id } => {
                        let paper = PaperId::new(paper_id).map_err(|e| e.to_string())?;
                        self.item_link_file(&paper, &attachment_id)
                    }
                }
            }
        }
    }

    /// 读取有效文献中的精确附件登记。
    fn item_link_file(&self, id: &PaperId, attachment: &str) -> Result<PathBuf, String> {
        let paper = self.workspace_ref().papers.iter().find(|p| &p.id == id && p.deleted_at.is_none());
        let att = paper.and_then(|p| p.attachments.iter().find(|a| a.id.as_str() == attachment))
            .ok_or("指定文献附件不存在或已移除")?;
        let path = checked_local_path(Path::new(&att.path)).map_err(|e| e.to_string())?;
        let candidate = if att.kind == "snapshot" && path.is_dir() {
            crate::attachment_ops::resolve_snapshot_entry(&path)?
        } else if att.kind == "snapshot" && !crate::attachment_ops::snapshot_preview::is_web_page(&path) {
            return Err("网页快照缺少可预览的 HTML 入口".into());
        } else { path };
        checked_link_file(&candidate).map_err(|e| e.to_string())
    }
}

/// 文档类型可打开，其他文件只定位。
fn openable_document(path: &Path) -> bool {
    let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("").to_ascii_lowercase();
    matches!(ext.as_str(), "md" | "markdown" | "txt" | "csv" | "tsv" | "bib" | "ris" | "json"
        | "xml" | "yaml" | "yml" | "toml" | "ini" | "log" | "tex" | "rst" | "rtf" | "pdf" | "epub"
        | "docx" | "xlsx" | "pptx" | "png" | "jpg" | "jpeg" | "gif" | "webp")
}

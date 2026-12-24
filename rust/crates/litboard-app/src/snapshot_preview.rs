//! 受管快照与历史网页附件的离线纯文本预览。
use crate::state::AppState;
use litboard_agent::file_tools::session_links::{checked_link_file, checked_local_path};
use std::io::Read;
use std::path::Path;

/// 只处理快照、HTML 和本工具登记的会话正文。
pub(crate) fn is_web_page(path: &Path) -> bool {
    let file = path.file_name().and_then(|s| s.to_str()).unwrap_or_default();
    let lower = file.to_ascii_lowercase();
    lower.ends_with(".html") || lower.ends_with(".htm") || lower.ends_with(".xhtml")
        || (lower.starts_with("web-snapshot-") && lower.ends_with(".md"))
}

/// 读取本地普通文件，限制体积且拒绝重解析点。
pub(crate) fn read_snapshot(path: &Path) -> Result<String, String> {
    const LIMIT: u64 = 16 * 1024 * 1024;
    let file = checked_link_file(path).map_err(|e| e.to_string())?;
    let mut bytes = Vec::new();
    std::fs::File::open(file).map_err(|e| e.to_string())?.take(LIMIT + 1)
        .read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    if bytes.len() as u64 > LIMIT { return Err("快照超过 16 MiB 预览上限".into()); }
    let source = String::from_utf8_lossy(&bytes);
    let text = if path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("md")) {
        source.into_owned()
    } else { litboard_reader_epub::xhtml_to_text(&source) };
    if text.trim().is_empty() { return Err("快照没有可显示的正文".into()); }
    Ok(text)
}

impl AppState {
    /// 仅解析已登记的本地入口，原生组件分页显示。
    pub(crate) fn preview_snapshot(&mut self, path: &Path, title: &str) -> Result<String, String> {
        let path = checked_local_path(path).map_err(|e| e.to_string())?;
        let entry = if path.is_dir() {
            let markdown = path.join("page.md");
            if markdown.is_file() { markdown } else { super::resolve_snapshot_entry(&path)? }
        } else { path };
        let text = read_snapshot(&entry)?;
        let mut chars = text.chars();
        let mut pages = Vec::new();
        while !chars.as_str().is_empty() { pages.push(chars.by_ref().take(4000).collect()); }
        self.view.reader_workbench.snapshot_preview = Some((title.to_owned(), pages, 0));
        Ok(format!("已打开只读快照：{title}"))
    }
}

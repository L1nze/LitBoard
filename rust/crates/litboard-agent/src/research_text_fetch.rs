//! 使用本地 PDF 阅读器提取有界调研正文，无文件落盘或 OCR 上传。

use crate::error::AgentError;
use litboard_net::CancelToken;
use litboard_reader_pdf::PdfTextSource;
use litboard_research::{LiveDiscoveryClient, ResearchError, SharedResearchDb, discovery_live::MAX_CACHED_CHARS};

const MAX_PAGES: usize = 400;

/// 仅供通过显式正文获取审批后的调用使用。
pub(crate) fn fetch_research_text(disc: &LiveDiscoveryClient, db: &SharedResearchDb, work_id: &str, cancel: &CancelToken) -> Result<bool, AgentError> {
    let result = disc.fetch_pdf_text(db, work_id, cancel, extract_text);
    match result {
        Err(_) if cancel.is_cancelled() => Err(AgentError::Cancelled),
        Err(ResearchError::Sqlite(e)) => Err(AgentError::PersistenceFailed(e.to_string())),
        Err(_) => Err(AgentError::UpstreamError("未获取到可安全缓存的 PDF 正文".into())),
        Ok(saved) => Ok(saved),
    }
}

/// 在页数和字符限额内提取 PDF 正文。
fn extract_text(bytes: &[u8], cancel: &CancelToken) -> Result<String, ResearchError> {
    let doc = PdfTextSource::open(bytes).map_err(|_| ResearchError::InvalidInput("PDF 无法解析".into()))?;
    let mut text = String::new();
    let mut remaining = MAX_CACHED_CHARS;
    for index in 0..doc.page_count().min(MAX_PAGES) {
        cancel.check().map_err(|_| ResearchError::InvalidInput("正文提取已取消".into()))?;
        let Ok(page) = doc.page_text(index) else { continue };
        if page.trim().is_empty() { continue; }
        if !text.is_empty() {
            text.push('\n');
            remaining -= 1;
        }
        for ch in page.chars().take(remaining) {
            text.push(ch);
            remaining -= 1;
        }
        if remaining == 0 { break; }
    }
    Ok(text)
}

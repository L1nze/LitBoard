//! 会话参考正文的限幅读取与格式解码。
#[path = "session_reference_office.rs"]
mod office;

use crate::error::AgentError;
use crate::extra_tools::pdf_vision::read_bounded;
use litboard_net::CancelToken;
use litboard_reader_core::ReaderDocument;
use litboard_reader_epub::EpubDocument;
use litboard_reader_pdf::PdfTextSource;
use std::ops::Range;
use std::path::Path;

const MAX_BYTES: u64 = 20 * 1024 * 1024;
const MAX_CHARS: usize = 1_000_000;
const MAX_PAGES: usize = 400;
const MAX_PAGE_CHARS: usize = 200_000;

#[derive(Default)]
pub(super) struct ReferenceText {
    pub text: String,
    pub extraction_truncated: bool,
    pub kind: &'static str,
    pub total_pages: Option<usize>,
    pub spans: Vec<Range<usize>>,
    pub has_text: bool,
}

/// 按已登记文件格式抽取有界正文。
pub(super) fn read_reference_text(path: &Path, cancel: &CancelToken) -> Result<ReferenceText, AgentError> {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    let bytes = read_bounded(path, MAX_BYTES, cancel)?;
    let (kind, text, clipped) = match ext.as_str() {
        "pdf" => return extract_pdf_text(&bytes, cancel),
        "epub" => return extract_epub_text(&bytes, cancel),
        "docx" | "xlsx" | "pptx" => {
            let document = office::extract(&bytes, &ext, cancel)?;
            ("office", document.text, document.truncated)
        }
        _ if is_text_reference(path, &ext) => ("text", decode_reference_text(&bytes)?, false),
        _ => return Err(AgentError::InvalidInput("此参考文档格式暂不支持正文提取".into())),
    };
    let extraction_truncated = clipped || text.chars().count() > MAX_CHARS;
    let has_text = !text.trim().is_empty();
    Ok(ReferenceText { text: text.chars().take(MAX_CHARS).collect(), extraction_truncated,
        kind, has_text, ..Default::default() })
}

/// 支持旧版文本、代码及常见配置文件扩展名。
fn is_text_reference(path: &Path, ext: &str) -> bool {
    const EXT: &str = "txt md markdown csv tsv json jsonl xml html htm yaml yml toml ini log tex bib ris js mjs cjs ts tsx jsx py r rs go java c h cpp hpp cs sh ps1 sql css scss vue svelte ipynb";
    EXT.split_ascii_whitespace().any(|name| name == ext)
        || path.file_name().and_then(|n| n.to_str())
            .is_some_and(|name| matches!(name, "LICENSE" | "README" | "Makefile" | "Dockerfile" | ".gitignore"))
}

/// UTF-8 与两种 UTF-16 BOM 严格解码并统一换行。
fn decode_reference_text(bytes: &[u8]) -> Result<String, AgentError> {
    let invalid = || AgentError::InvalidInput("参考文件不是有效的 UTF-8/UTF-16 文本".into());
    let text = if bytes.starts_with(&[0xFF, 0xFE]) || bytes.starts_with(&[0xFE, 0xFF]) {
        if !bytes.len().is_multiple_of(2) { return Err(invalid()); }
        let little = bytes[0] == 0xFF;
        let (pairs, _) = bytes[2..].as_chunks::<2>();
        let units: Vec<u16> = pairs.iter().map(|&pair| {
            if little { u16::from_le_bytes(pair) } else { u16::from_be_bytes(pair) }
        }).collect();
        String::from_utf16(&units).map_err(|_| invalid())?
    } else {
        let body = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
        std::str::from_utf8(body).map_err(|_| invalid())?.to_owned()
    };
    if text.chars().any(|c| c.is_control() && !matches!(c, '\t' | '\r' | '\n')) {
        return Err(invalid());
    }
    Ok(text.replace("\r\n", "\n").replace('\r', "\n"))
}

/// 从 PDF 提取物理页和真实正文。
fn extract_pdf_text(bytes: &[u8], cancel: &CancelToken) -> Result<ReferenceText, AgentError> {
    let doc = PdfTextSource::open(bytes).map_err(|_| AgentError::InvalidInput("无法读取参考 PDF".into()))?;
    extract_pages("pdf", doc.page_count(), cancel, |page| doc.page_text(page).ok())
}

/// 从 EPUB 提取阅读顺序中的章节原文。
fn extract_epub_text(bytes: &[u8], cancel: &CancelToken) -> Result<ReferenceText, AgentError> {
    let doc = EpubDocument::open(bytes).map_err(|_| AgentError::InvalidInput("无法读取参考 EPUB".into()))?;
    extract_pages("epub", doc.page_count(), cancel, |page| doc.research_page_text(page).ok())
}

/// 保留空页、未提取页和每页在原文中的范围。
fn extract_pages(kind: &'static str, total: usize, cancel: &CancelToken, read: impl Fn(usize) -> Option<String>)
    -> Result<ReferenceText, AgentError> {
    let mut result = ReferenceText { kind, total_pages: Some(total), extraction_truncated: total > MAX_PAGES, ..Default::default() };
    let mut offset = 0;
    for page in 0..total.min(MAX_PAGES) {
        cancel.check()?;
        let body = read(page);
        if body.is_none() { result.extraction_truncated = true; }
        let body = body.as_deref().unwrap_or_default();
        let label = if kind == "pdf" { "页" } else { "章" };
        let header = format!("【第 {} {label}】\n", page + 1);
        let start = offset + header.chars().count();
        if start >= MAX_CHARS { result.extraction_truncated = true; break; }
        let cap = MAX_PAGE_CHARS.min(MAX_CHARS - start - 1);
        let part: String = body.chars().take(cap).collect();
        result.extraction_truncated |= body.chars().count() > cap;
        result.has_text |= !part.trim().is_empty();
        result.spans.push(start..start + part.chars().count());
        result.text.push_str(&header);
        result.text.push_str(&part);
        result.text.push('\n');
        offset = result.spans.last().expect("已加入页范围").end + 1;
    }
    Ok(result)
}

//! 本地 `.pdf`/`.epub` 直接导入、受管附件目录复制、模板自动重命名与全文索引入库。

#![forbid(unsafe_code)]

#[path = "pdf_document_commit.rs"]
mod commit;
#[path = "pdf_managed_storage.rs"]
mod storage;
#[path = "pdf_import_metadata.rs"]
mod metadata;
#[cfg(test)]
#[path = "pdf_direct_import_tests.rs"]
mod tests;

use self::metadata::inspect_document;
pub use self::storage::{copy_into_managed_item_dir, sanitize_item_dir_name, sha256_hex};
pub(crate) use self::storage::{apply_auto_rename_if_enabled, is_managed_copy, pdf_target, store_document_bytes, render_safe_pdf_stem, rename_target, repair_managed_attachment, same_selected_path};
use litboard_model::{AttachmentSnapshot, PaperSnapshot, normalize_doi};
use litboard_search::{FulltextEntry, SharedFulltextStore};
use litboard_types::AttachmentId;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// 单个文档导入的已提交结果；匹配文献新增归属与附件分别计数。
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct DocumentImportResult {
    pub(crate) added: usize,
    pub(crate) matched: usize,
    pub(crate) attached: usize,
    pub(crate) filed: usize,
    pub(crate) indexed: usize,
    pub(crate) index_failed: usize,
}

/// 将单条已保存 PDF/EPUB 附件的逐页正文写入全文索引，其他附件无需索引。
pub(crate) fn index_attachment_pages(
    fulltext: Option<&Arc<SharedFulltextStore>>, paper_id: &str,
    att: &AttachmentSnapshot, pages_override: Option<Vec<String>>, now: i64,
) -> Result<bool, String> {
    if !matches!(att.kind.as_str(), "pdf" | "epub") { return Ok(false); }
    let store = fulltext.ok_or("全文索引未就绪")?;
    let pages = match pages_override {
        Some(pages) => pages,
        None => {
            let bytes = fs::read(&att.path).map_err(|e| format!("读取附件失败：{e}"))?;
            inspect_document(&att.kind, &bytes)?.pages
        }
    };
    if pages.is_empty() { return Err("解析文档未获得可索引页面".into()); }
    let entry = FulltextEntry {
        paper_id: paper_id.to_owned(), attachment_id: att.id.as_str().to_owned(),
        fingerprint: att.fingerprint.clone(),
        method: if att.kind == "epub" { "epub".into() } else { "extract".into() },
        pages, updated_at: now,
    };
    store.with_store(|s| s.put(&entry)).map(|_| true).map_err(|e| e.to_string())
}

/// 补建既有附件缺失的正文，保留 OCR 及已有全文索引。
pub(crate) fn index_attachment_if_missing(
    fulltext: Option<&Arc<SharedFulltextStore>>, paper_id: &str,
    att: &AttachmentSnapshot, pages_override: Option<Vec<String>>, now: i64,
) -> Result<bool, String> {
    if !matches!(att.kind.as_str(), "pdf" | "epub") { return Ok(false); }
    let store = fulltext.ok_or("全文索引未就绪")?;
    if store.with_store(|s| s.entry_meta(paper_id, att.id.as_str())).map_err(|e| e.to_string())?.is_some() {
        return Ok(false);
    }
    index_attachment_pages(Some(store), paper_id, att, pages_override, now)
}

/// 从文本中提取首个标准 DOI（`10.\d{4,9}/[^\s"'<>]+`，去除尾随标点）。
pub fn extract_doi_from_text(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    for i in 0..bytes.len().saturating_sub(8) {
        if &bytes[i..i + 3] == b"10." && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric())
            && let Some(raw) = scan_doi_at(text, i)
        {
            let norm = normalize_doi(&raw);
            if !norm.is_empty() { return Some(norm); }
        }
    }
    None
}

/// 从指定字节偏移扫描合法 DOI 串。
fn scan_doi_at(text: &str, start: usize) -> Option<String> {
    let rest = &text[start + 3..];
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    if !(4..=9).contains(&digits) || rest.as_bytes().get(digits) != Some(&b'/') { return None; }
    let suffix = &rest[digits + 1..];
    let end = suffix.find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>')).unwrap_or(suffix.len());
    if end == 0 { return None; }
    let trimmed = text[start..start + 3 + digits + 1 + end].trim_end_matches(['.', ',', ';', ')', ']']);
    (trimmed.len() > 8).then(|| trimmed.to_owned())
}

/// 从首页文本或文件名主干推导简洁文献标题。
pub fn derive_clean_title(meta_title: &str, first_page: &str, path: &Path) -> String {
    let mt = meta_title.trim();
    if !mt.is_empty() && !mt.eq_ignore_ascii_case("untitled") { return mt.to_owned(); }
    first_page_title(first_page).map(str::to_owned).unwrap_or_else(|| clean_file_stem(path))
}

/// 从可读版面中跳过常见元数据标签及编号等非标题行。
fn first_page_title(first_page: &str) -> Option<&str> {
    for line in first_page.lines().map(str::trim) {
        let l = line.to_ascii_lowercase();
        let skip = line.chars().count() < 4 || line.chars().count() > 220
            || l.starts_with("arxiv:") || l.starts_with("doi:") || l.starts_with("http://") || l.starts_with("https://")
            || metadata::is_metadata_line(line)
            || line.chars().all(|c| c.is_ascii_digit() || c.is_ascii_punctuation());
        if !skip { return Some(line); }
    }
    None
}

/// 清洗文件名主干作为标题兜底（去除 arXiv 编号前缀与下划线）。
fn clean_file_stem(path: &Path) -> String {
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("Untitled").trim();
    let collapsed = strip_arxiv_prefix(stem).replace(['_', '-'], " ").split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.is_empty() { stem.to_owned() } else { collapsed }
}

/// 剥离形如 `arXiv_2401.12345v2_` 或 `2401.12345_` 的前缀。
fn strip_arxiv_prefix(stem: &str) -> &str {
    let rest = if stem.to_ascii_lowercase().starts_with("arxiv") { &stem[5..] } else { stem };
    let rest = rest.trim_start_matches([':', '_', '-', ' ']);
    let b = rest.as_bytes();
    if b.len() > 10 && b[..4].iter().all(u8::is_ascii_digit) && b[4] == b'.' {
        let mut idx = 5;
        while idx < b.len() && b[idx].is_ascii_digit() { idx += 1; }
        if idx < b.len() && matches!(b[idx], b'v' | b'V') {
            idx += 1;
            while idx < b.len() && b[idx].is_ascii_digit() { idx += 1; }
        }
        let after = rest[idx..].trim_start_matches(['_', '-', ' ']);
        if !after.is_empty() { return after; }
    }
    stem
}

/// 构造单条受管附件快照对象。
pub(crate) fn build_attachment_snap(
    id: String, kind: String, file_name: String, stored_path: PathBuf, fingerprint: &str, now: i64,
) -> AttachmentSnapshot {
    AttachmentSnapshot {
        id: AttachmentId::new(id).expect("att id"), kind, file_name,
        path: stored_path.to_string_lossy().into_owned(), fingerprint: fingerprint.to_owned(),
        cloud_name: String::new(), sync_signature: String::new(), source_library_id: String::new(),
        zotero_key: None, cloud_hash: None, cloud_size: None, added_at: now,
    }
}

/// 按主 PDF 优先规则插入附件（首个 PDF 置顶，其余追加末尾）。
pub(crate) fn insert_attachment_ordered(paper: &mut PaperSnapshot, att: AttachmentSnapshot) {
    if att.kind == "pdf" && !paper.attachments.iter().any(|a| a.kind == "pdf") {
        paper.attachments.insert(0, att);
    } else {
        paper.attachments.push(att);
    }
}

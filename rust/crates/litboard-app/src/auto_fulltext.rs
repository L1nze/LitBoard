//! 已提交的受管附件自动补全文索引，抽取在锁外、身份与 OCR 在事务内复核。
#[path = "auto_fulltext_path.rs"]
pub(crate) mod managed_path;
#[cfg(test)]
#[path = "auto_fulltext_tests.rs"]
mod tests;

use crate::actions_library::now_millis;
use crate::pdf_direct_import::sha256_hex;
use litboard_model::{AttachmentSnapshot, normalize_hex64};
use litboard_net::CancelToken;
use litboard_pdf_sys::PdfTextSource;
use litboard_reader_core::ReaderDocument;
use litboard_reader_epub::EpubDocument;
use litboard_search::{FulltextEntry, SavedAttachmentIdentity, SharedFulltextStore};
use managed_path::{managed_root, open_managed, safe_regular, same_file, same_path};
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::Read;
use std::path::Path;

const MAX_PAGES: usize = 400;
const MAX_FILE_BYTES: usize = 256 * 1024 * 1024;

/// 对单个已落库的 PDF/EPUB 补建索引，不修改主库元数据或覆盖已有正文。
pub(crate) fn index_saved_attachment(store: &SharedFulltextStore, paper_id: &str, att: &AttachmentSnapshot, config: &Path, library: &Path, cancel: &CancelToken) -> Result<bool, String> {
    use litboard_search::AutoIndexOutcome::{RetryFresh,Skipped,Written};
    for _ in 0..2 {
        match attempt_index(store,paper_id,att,config,library,cancel)? {
            Written => return Ok(true),
            Skipped => return Ok(false),
            RetryFresh => continue,
        }
    }
    Err("抽取时文献库持续变化，已保留当前索引".into())
}

use litboard_search::AutoIndexOutcome;

/// 每次重试都重新读文件、抽取并打开新的写入守卫。
fn attempt_index(store: &SharedFulltextStore, paper_id: &str, att: &AttachmentSnapshot, config: &Path, library: &Path, cancel: &CancelToken) -> Result<AutoIndexOutcome, String> {
    if cancel.is_cancelled() || !matches!(att.kind.as_str(), "pdf" | "epub") { return Ok(AutoIndexOutcome::Skipped); }
    let path = Path::new(&att.path);
    let Some(root) = managed_root(path, config, library) else { return Ok(AutoIndexOutcome::Skipped) };
    let db_path = library.join("litboard.sqlite");
    let store_path = store.with_store(|s| s.connection().path().map(str::to_owned));
    if !store_path.as_ref().is_some_and(|path| same_path(Path::new(path), &db_path)) || !safe_regular(&db_path, library) { return Ok(AutoIndexOutcome::Skipped); }
    let Ok(db_before) = db_path.metadata() else { return Ok(AutoIndexOutcome::Skipped) };
    let identity = SavedAttachmentIdentity {
        paper_id: paper_id.into(), attachment_id: att.id.as_str().into(), kind: att.kind.clone(),
        path: att.path.clone(), fingerprint: att.fingerprint.clone(), added_at: att.added_at,
    };
    let Some(guard) = store.with_store(|s| s.begin_auto_index(identity)).map_err(|e| e.to_string())? else { return Ok(AutoIndexOutcome::Skipped) };
    let Some(prepared) = prepare_index(path, &root, att, cancel)? else { return Ok(AutoIndexOutcome::Skipped) };
    if cancel.is_cancelled() || !safe_regular(&db_path, library) || !db_path.metadata().is_ok_and(|meta| same_file(&db_before, &meta)) { return Ok(AutoIndexOutcome::Skipped); }
    let entry = FulltextEntry {
        paper_id: paper_id.into(), attachment_id: att.id.as_str().into(), fingerprint: prepared.fingerprint,
        method: if att.kind == "pdf" { "extract".into() } else { "epub".into() }, pages: prepared.pages, updated_at: now_millis(),
    };
    store.with_store(|s| s.commit_auto_index_with_outcome(guard, &entry, || cancel.is_cancelled())).map_err(|e| e.to_string())
}

/// 直到 SQLite 写入完成才释放只读文件句柄。
struct PreparedIndex {
    fingerprint: String,
    pages: Vec<String>,
    _file: File,
    _verified: File,
}

/// 核验受管文件指纹，提取正文并再次确认文件身份。
fn prepare_index(path: &Path, root: &Path, att: &AttachmentSnapshot, cancel: &CancelToken) -> Result<Option<PreparedIndex>, String> {
    if cancel.is_cancelled() { return Ok(None); }
    let Some(mut file) = open_managed(path, root) else { return Ok(None) };
    let Ok(initial) = file.metadata() else { return Ok(None) };
    if initial.len() > MAX_FILE_BYTES as u64 { return Ok(None); }
    let Some(bytes) = read_bytes(&mut file, cancel)? else { return Ok(None) };
    let fingerprint = sha256_hex(&bytes);
    let expected = normalize_hex64(&att.fingerprint);
    if !att.fingerprint.trim().is_empty() && expected != fingerprint { return Ok(None); }
    let Some(pages) = extract_pages(&att.kind, &bytes, cancel) else { return Ok(None) };
    drop(bytes);
    if cancel.is_cancelled() { return Ok(None); }
    let Some(verified) = verify_current_file(path, root, &initial, &fingerprint, cancel)? else { return Ok(None) };
    Ok(Some(PreparedIndex { fingerprint, pages, _file: file, _verified: verified }))
}

/// 重新打开相同路径并核对文件身份、长度及实际字节。
fn verify_current_file(path: &Path, root: &Path, initial: &std::fs::Metadata, fingerprint: &str, cancel: &CancelToken) -> Result<Option<File>, String> {
    let Some(mut file) = open_managed(path, root) else { return Ok(None) };
    let Ok(metadata) = file.metadata() else { return Ok(None) };
    if !same_file(initial, &metadata) || metadata.len() != initial.len() { return Ok(None); }
    if read_hash(&mut file, cancel)?.as_deref() != Some(fingerprint) || cancel.is_cancelled() { return Ok(None); }
    Ok(Some(file))
}

/// 分块读取，取消时不继续读取大文件或交给解析器。
fn read_bytes(file: &mut File, cancel: &CancelToken) -> Result<Option<Vec<u8>>, String> {
    let mut bytes = Vec::new();
    let mut chunk = [0u8; 64 * 1024];
    loop {
        if cancel.is_cancelled() { return Ok(None); }
        let n = file.read(&mut chunk).map_err(|e| e.to_string())?;
        if n == 0 { return Ok(Some(bytes)); }
        if bytes.len().saturating_add(n) > MAX_FILE_BYTES { return Ok(None); }
        bytes.extend_from_slice(&chunk[..n]);
    }
}

/// 抽取后再流式核对当前字节，拒绝迟到的旧文件结果。
fn read_hash(file: &mut File, cancel: &CancelToken) -> Result<Option<String>, String> {
    let mut digest = Sha256::new();
    let mut total = 0usize;
    let mut chunk = [0u8; 64 * 1024];
    loop {
        if cancel.is_cancelled() { return Ok(None); }
        let n = file.read(&mut chunk).map_err(|e| e.to_string())?;
        if n == 0 { return Ok(Some(hex::encode(digest.finalize()))); }
        total = total.saturating_add(n);
        if total > MAX_FILE_BYTES { return Ok(None); }
        digest.update(&chunk[..n]);
    }
}

/// 保留实际物理页/EPUB 章节位置，没有可读正文时不写元数据占位。
fn extract_pages(kind: &str, bytes: &[u8], cancel: &CancelToken) -> Option<Vec<String>> {
    if cancel.is_cancelled() { return None; }
    let pages = if kind == "pdf" {
        let doc = PdfTextSource::open(bytes).ok()?;
        let mut pages = Vec::new();
        for i in 0..doc.page_count().min(MAX_PAGES) {
            if cancel.is_cancelled() { return None; }
            pages.push(doc.read(i,false).map(|p|p.0).unwrap_or_default());
        }
        pages
    } else {
        let doc = EpubDocument::open(bytes).ok()?;
        let mut pages = Vec::new();
        for page in 0..doc.page_count().min(MAX_PAGES) {
            if cancel.is_cancelled() { return None; }
            pages.push(doc.research_page_text(page).unwrap_or_default());
        }
        pages
    };
    (!cancel.is_cancelled() && pages.iter().any(|page| !page.trim().is_empty())).then_some(pages)
}

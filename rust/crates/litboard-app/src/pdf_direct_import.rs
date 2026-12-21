//! 本地 `.pdf`/`.epub` 直接导入、受管附件目录复制、模板自动重命名与全文索引入库。

#![forbid(unsafe_code)]

use crate::actions_library::now_millis;
use crate::state::AppState;
use litboard_model::{
    AttachmentSnapshot, PaperSnapshot, attachment_kind_for_file, normalize_doi, normalize_paper,
};
use litboard_reader_core::ReaderDocument;
use litboard_reader_epub::EpubDocument;
use litboard_reader_pdf::PdfDocument;
use litboard_search::{FulltextEntry, SharedFulltextStore};
use litboard_types::{AttachmentId, PaperId};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// 计算字节切片的小写十六进制 SHA-256 指纹。
pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(64);
    for b in Sha256::digest(bytes) {
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

/// 将文献 ID 消毒为安全的受管附件子目录名（仅保留字母数字、下划线与连字符）。
pub fn sanitize_item_dir_name(paper_id: &str) -> String {
    let clean: String = paper_id.chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' }).take(120).collect();
    if clean.is_empty() { "item".into() } else { clean }
}

/// 将源字节复制到 `<config_dir>/synced-attachments/items/<paper_id>/z<8位>.<ext>`。
pub fn copy_into_managed_item_dir(
    config_dir: &Path, paper_id: &str, src: &Path, bytes: &[u8], sha256: &str,
) -> Result<PathBuf, String> {
    let dir = config_dir.join("synced-attachments").join("items").join(sanitize_item_dir_name(paper_id));
    fs::create_dir_all(&dir).map_err(|e| format!("创建附件目录失败：{e}"))?;
    let ext = src.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    let target = pick_managed_file_path(&dir, &ext, sha256, bytes);
    if !target.exists() {
        fs::write(&target, bytes).map_err(|e| format!("写入受管附件失败：{e}"))?;
    }
    Ok(target)
}

/// 在条目受管目录内挑选 `z<8位>.<ext>` 目标路径（同内容复用，异内容避让）。
fn pick_managed_file_path(dir: &Path, ext: &str, sha256: &str, bytes: &[u8]) -> PathBuf {
    let suffix = if ext.is_empty() { String::new() } else { format!(".{ext}") };
    for shift in (0..=56).step_by(8) {
        let cand = dir.join(format!("z{}{suffix}", &sha256[shift..shift + 8]));
        if !cand.exists() || fs::read(&cand).is_ok_and(|old| old == bytes) { return cand; }
    }
    dir.join(format!("z{}{suffix}", &sha256[..12]))
}

/// 若启用导入自动重命名，则按模板在原目录安全重命名指定 PDF 附件。
pub(crate) fn apply_auto_rename_if_enabled(paper: &mut PaperSnapshot, att_id: &str, template: &str) {
    let tpl = if template.trim().is_empty() { "{author} - {year} - {title}" } else { template.trim() };
    let Some(pos) = paper.attachments.iter().position(|a| a.id.as_str() == att_id && a.kind == "pdf") else { return };
    let old_path = PathBuf::from(&paper.attachments[pos].path);
    let Some(parent) = old_path.parent().filter(|_| old_path.is_file()) else { return };
    let target = unique_pdf_target(parent, &render_safe_pdf_stem(paper, tpl), &old_path);
    if target != old_path && fs::rename(&old_path, &target).is_ok() {
        paper.attachments[pos].path = target.to_string_lossy().into_owned();
        if let Some(name) = target.file_name().and_then(|n| n.to_str()) {
            paper.attachments[pos].file_name = name.to_owned();
        }
    }
}

/// 渲染并清洗 PDF 重命名模板文件名主干。
fn render_safe_pdf_stem(paper: &PaperSnapshot, template: &str) -> String {
    let author = paper.authors.first().map(String::as_str).unwrap_or("Unknown");
    let year = paper.year.map(|y| y.to_string()).unwrap_or_else(|| "nd".into());
    let raw = template.replace("{author}", author).replace("{year}", &year).replace("{title}", &paper.title);
    let cleaned: String = raw.chars()
        .map(|c| if matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control() { '_' } else { c }).collect();
    let trimmed: String = cleaned.split_whitespace().collect::<Vec<_>>().join(" ").trim_matches([' ', '.']).chars().take(120).collect();
    if trimmed.is_empty() { format!("paper_{}", paper.id.as_str()) } else { trimmed }
}

/// 在同目录生成无冲突 `.pdf` 目标路径。
fn unique_pdf_target(dir: &Path, stem: &str, current: &Path) -> PathBuf {
    let first = dir.join(format!("{stem}.pdf"));
    if first == current || !first.exists() { return first; }
    for idx in 2..=999 {
        let cand = dir.join(format!("{stem} ({idx}).pdf"));
        if cand == current || !cand.exists() { return cand; }
    }
    dir.join(format!("{stem}_renamed.pdf"))
}

/// 从 PDF 或 EPUB 字节流提取逐页正文、可选标题、作者与语种元数据。
pub(crate) fn extract_doc_metadata_and_pages(ext: &str, bytes: &[u8]) -> Option<(Vec<String>, String, String, String)> {
    if ext == "pdf" {
        let doc = PdfDocument::open(bytes).ok()?;
        let pages = (0..doc.page_count()).map(|i| doc.page_plain_text(i).unwrap_or_default()).collect();
        return Some((pages, String::new(), String::new(), String::new()));
    }
    if ext == "epub" {
        let doc = EpubDocument::open(bytes).ok()?;
        return Some((doc.chapter_plain_texts(), doc.title().trim().to_owned(), doc.creator().trim().to_owned(), doc.language().trim().to_owned()));
    }
    None
}

/// 将单条本地 PDF/EPUB 附件的逐页正文写入 `SharedFulltextStore`。
pub(crate) fn index_attachment_pages(
    fulltext: Option<&Arc<SharedFulltextStore>>, paper_id: &str,
    att: &AttachmentSnapshot, pages_override: Option<Vec<String>>, now: i64,
) -> usize {
    let Some(store) = fulltext.filter(|_| matches!(att.kind.as_str(), "pdf" | "epub")) else { return 0 };
    let pages = match pages_override {
        Some(p) if !p.is_empty() => p,
        _ => fs::read(&att.path).ok()
            .and_then(|b| extract_doc_metadata_and_pages(&att.kind, &b).map(|r| r.0))
            .unwrap_or_default(),
    };
    if pages.is_empty() { return 0; }
    let entry = FulltextEntry {
        paper_id: paper_id.to_owned(), attachment_id: att.id.as_str().to_owned(),
        fingerprint: att.fingerprint.clone(),
        method: if att.kind == "epub" { "epub".into() } else { "extract".into() },
        pages, updated_at: now,
    };
    usize::from(store.with_store(|s| s.put(&entry)).is_ok())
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
    for line in first_page.lines().map(str::trim) {
        let l = line.to_ascii_lowercase();
        let skip = line.chars().count() < 4 || line.chars().count() > 220
            || l.starts_with("arxiv:") || l.starts_with("doi:") || l.starts_with("http://") || l.starts_with("https://")
            || line.chars().all(|c| c.is_ascii_digit() || c.is_ascii_punctuation());
        if !skip { return line.to_owned(); }
    }
    clean_file_stem(path)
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

impl AppState {
    /// 直接导入单个本地 `.pdf` 或 `.epub` 文件（去重、提 DOI/标题、受管收纳并建全文索引）。
    pub(crate) fn import_direct_document_file(&mut self, path: &Path, ext: &str) -> usize {
        let Ok(bytes) = fs::read(path) else { return 0 };
        let fp = sha256_hex(&bytes);
        if self.has_active_fingerprint(&fp) { return 0; }
        let Some((pages, meta_title, meta_author, meta_lang)) = extract_doc_metadata_and_pages(ext, &bytes) else { return 0 };
        let doi = pages.iter().take(2).find_map(|p| extract_doi_from_text(p)).unwrap_or_default();
        if let Some(existing_id) = self.find_active_paper_by_doi(&doi) {
            self.attach_imported_doc_to_existing(&existing_id, path, &bytes, &fp, pages);
            return 0;
        }
        let title = derive_clean_title(&meta_title, pages.first().map(String::as_str).unwrap_or(""), path);
        self.create_paper_from_imported_doc(path, &bytes, &fp, (title, doi, meta_author, meta_lang), pages)
    }

    /// 检查活跃文献库是否已包含指定 SHA-256 指纹附件。
    fn has_active_fingerprint(&self, hash: &str) -> bool {
        self.workspace_ref().papers.iter().filter(|p| p.deleted_at.is_none()).any(|p| {
            p.pdf_fingerprint.eq_ignore_ascii_case(hash)
                || p.attachments.iter().any(|a| a.fingerprint.eq_ignore_ascii_case(hash))
        })
    }

    /// 按规范化 DOI 查找已有活跃文献 ID。
    fn find_active_paper_by_doi(&self, doi: &str) -> Option<PaperId> {
        if doi.is_empty() { return None; }
        self.workspace_ref().papers.iter()
            .find(|p| p.deleted_at.is_none() && normalize_doi(&p.doi).eq_ignore_ascii_case(doi))
            .map(|p| p.id.clone())
    }

    /// 将新导入文档挂载到已有同 DOI 文献并立即建立全文索引。
    fn attach_imported_doc_to_existing(&mut self, paper_id: &PaperId, src: &Path, bytes: &[u8], fp: &str, pages: Vec<String>) {
        let Some(mut paper) = self.workspace_ref().papers.iter().find(|p| &p.id == paper_id).cloned() else { return };
        let Ok(stored) = copy_into_managed_item_dir(&self.settings_rt.config_dir, paper.id.as_str(), src, bytes, fp) else { return };
        let now = now_millis();
        let file_name = src.file_name().and_then(|n| n.to_str()).unwrap_or("document").to_owned();
        let att = build_attachment_snap(format!("att_{now}_{}", self.next_seq()), attachment_kind_for_file(&file_name).into(), file_name, stored, fp, now);
        insert_attachment_ordered(&mut paper, att.clone());
        if self.settings.auto_rename_on_import { apply_auto_rename_if_enabled(&mut paper, att.id.as_str(), &self.settings.pdf_rename_template); }
        paper.updated_at = now;
        normalize_paper(&mut paper);
        let indexed_att = paper.attachments.iter().find(|a| a.id == att.id).cloned().unwrap_or(att);
        self.upsert_paper_and_persist(paper);
        self.ensure_fulltext_loaded();
        index_attachment_pages(self.fulltext.as_ref(), paper_id.as_str(), &indexed_att, Some(pages), now);
    }

    /// 为直接导入的 PDF/EPUB 新建文献条目、落盘受管附件并建立全文索引。
    fn create_paper_from_imported_doc(
        &mut self, src: &Path, bytes: &[u8], fp: &str, meta: (String, String, String, String), pages: Vec<String>,
    ) -> usize {
        let (title, doi, author, language) = meta;
        let now = now_millis();
        let id = PaperId::new(format!("p_imp_{now}_{}", self.next_seq())).expect("paper id");
        let Ok(stored) = copy_into_managed_item_dir(&self.settings_rt.config_dir, id.as_str(), src, bytes, fp) else { return 0 };
        let mut paper: PaperSnapshot = serde_json::from_str(&format!(r#"{{"id":"{}"}}"#, id.as_str())).expect("paper");
        paper.title = title; paper.doi = doi; paper.language = language;
        if !author.is_empty() { paper.authors = vec![author]; }
        paper.added_at = now; paper.updated_at = now;
        let file_name = src.file_name().and_then(|n| n.to_str()).unwrap_or("document").to_owned();
        let att = build_attachment_snap(format!("att_{now}_{}", self.next_seq()), attachment_kind_for_file(&file_name).into(), file_name, stored, fp, now);
        paper.attachments.push(att.clone());
        if self.settings.auto_rename_on_import { apply_auto_rename_if_enabled(&mut paper, att.id.as_str(), &self.settings.pdf_rename_template); }
        normalize_paper(&mut paper);
        let indexed_att = paper.attachments.first().cloned().unwrap_or(att);
        self.upsert_paper_and_persist(paper);
        self.ensure_fulltext_loaded();
        index_attachment_pages(self.fulltext.as_ref(), id.as_str(), &indexed_att, Some(pages), now);
        1
    }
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

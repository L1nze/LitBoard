//! 新导入 PDF 的身份及目标题录补空字段校验。

use crate::DbError;
use litboard_model::{AttachmentSnapshot, PaperSnapshot, normalize_doi, normalize_hex64, normalize_paper};

/// 核验新导入文献资格并返回唯一的本地PDF附件。
pub(super) fn source_attachment(paper: &PaperSnapshot) -> Result<&AttachmentSnapshot, DbError> {
    let [att] = paper.attachments.as_slice() else { return Err(invalid_source()) };
    if !paper.id.as_str().starts_with("p_imp_") || !paper.doi.is_empty() || paper.deleted_at.is_some()
        || paper.key_pinned || paper.rating != 0 || paper.status != "unread" || paper.last_read_at.is_some()
        || paper.added_at <= 0 || paper.updated_at != paper.added_at || !paper.tags.is_empty()
        || !paper.notes.is_empty() || !paper.pdf_annotations.is_empty() || !paper.related_ids.is_empty()
        || !paper.research_ids.is_empty() || !paper.source_meta.is_empty() || !paper.source_library_id.is_empty()
        || !paper.zotero_key.is_empty() || !paper.zotero_attachment_key.is_empty() || paper.journal_rank.is_some()
        || att.kind != "pdf" || att.path.is_empty() || att.file_name.is_empty()
        || normalize_hex64(&att.fingerprint).is_empty() || !att.cloud_name.is_empty() || !att.sync_signature.is_empty()
        || !att.source_library_id.is_empty() || att.zotero_key.is_some() || att.cloud_hash.is_some() || att.cloud_size.is_some()
        || paper.pdf_path != att.path || paper.pdf_file_name != att.file_name || paper.pdf_fingerprint != att.fingerprint
        || !paper.pdf_cloud_name.is_empty() || !paper.pdf_sync_signature.is_empty() {
        return Err(invalid_source());
    }
    Ok(att)
}

/// 构造来源不符合自动归并条件的错误。
fn invalid_source() -> DbError {
    DbError::Io("仅允许归并未经编辑、无 DOI 且只有一个本地 PDF 的新导入文献".into())
}

/// 仅允许附加来源 PDF、归属并集及受控补空，保留目标题录其他字段。
pub(super) fn validate_proposal(source: &PaperSnapshot, target: &PaperSnapshot, merged: &PaperSnapshot) -> Result<(), DbError> {
    let att = source_attachment(source)?;
    if source.id == target.id || target.id != merged.id || target.deleted_at.is_some()
        || !valid_doi(&target.doi) || normalize_doi(&target.doi) != normalize_doi(&merged.doi)
        || merged.updated_at < target.updated_at || merged.updated_at <= 0 {
        return Err(DbError::Io("自动归并的目标 DOI、身份或时间戳无效".into()));
    }
    let mut expected = target.clone();
    if expected.attachments.iter().any(|a| a.kind == "pdf") {
        expected.attachments.push(att.clone());
    } else {
        expected.attachments.insert(0, att.clone());
    }
    for folder in &source.folder_ids {
        if !expected.folder_ids.contains(folder) { expected.folder_ids.push(folder.clone()); }
    }
    expected.updated_at = merged.updated_at;
    allow_metadata_fills(&mut expected, source, merged);
    normalize_paper(&mut expected);
    if &expected != merged || expected.pdf_annotations != target.pdf_annotations {
        return Err(DbError::Io("自动归并会修改原目标信息、主附件或批注，已拒绝".into()));
    }
    Ok(())
}

/// 检查规范化后的DOI注册前缀和后缀是否合法。
fn valid_doi(raw: &str) -> bool {
    let doi = normalize_doi(raw);
    let Some((prefix, suffix)) = doi.split_once('/') else { return false };
    let Some(registrant) = prefix.strip_prefix("10.") else { return false };
    (4..=9).contains(&registrant.len()) && registrant.bytes().all(|b| b.is_ascii_digit())
        && !suffix.is_empty() && !suffix.chars().any(char::is_whitespace)
}

/// 按字段来源及缺失条件补齐目标题录元数据。
fn allow_metadata_fills(expected: &mut PaperSnapshot, source: &PaperSnapshot, merged: &PaperSnapshot) {
    allow_local_metadata(expected, source, merged);
    fill_empty(&mut expected.venue, &merged.venue);
    fill_empty(&mut expected.abstract_text, &merged.abstract_text);
    fill_empty(&mut expected.url, &merged.url);
    fill_empty(&mut expected.volume, &merged.volume);
    fill_empty(&mut expected.issue, &merged.issue);
    fill_empty(&mut expected.pages, &merged.pages);
    fill_empty(&mut expected.issn, &merged.issn);
    if expected.year.is_none() { expected.year = merged.year; }
    if expected.date.is_empty() { expected.date.clone_from(&merged.date); }
    if expected.citations.is_none() { expected.citations = merged.citations; }
    allow_missing_creators(expected, source, merged);
    for (name, value) in &source.bibtex_extra {
        if merged.bibtex_extra.get(name) == Some(value) {
            fill_empty(expected.bibtex_extra.entry(name.clone()).or_default(), value);
        }
    }
}

/// 仅在原字符串为空时填入新值。
fn fill_empty(old: &mut String, new: &str) {
    if old.is_empty() { old.push_str(new); }
}

/// 其他出版字段只允许从原 PDF 已有的元数据补空。
fn allow_local_metadata(expected: &mut PaperSnapshot, source: &PaperSnapshot, merged: &PaperSnapshot) {
    for (old, local, candidate) in [
        (&mut expected.publisher, &source.publisher, &merged.publisher),
        (&mut expected.place, &source.place, &merged.place),
        (&mut expected.series, &source.series, &merged.series),
        (&mut expected.isbn, &source.isbn, &merged.isbn),
        (&mut expected.edition, &source.edition, &merged.edition),
        (&mut expected.language, &source.language, &merged.language),
        (&mut expected.access_date, &source.access_date, &merged.access_date),
        (&mut expected.oa_url, &source.oa_url, &merged.oa_url),
        (&mut expected.openalex_id, &source.openalex_id, &merged.openalex_id),
    ] {
        if local == candidate { fill_empty(old, candidate); }
    }
}

/// 仅允许补充目标缺失的作者及来源已有的编者。
fn allow_missing_creators(expected: &mut PaperSnapshot, source: &PaperSnapshot, merged: &PaperSnapshot) {
    let author_missing = expected.authors.is_empty() && !expected.creators.iter().any(|c| c.creator_type == "author");
    let editor_missing = !expected.creators.iter().any(|c| c.creator_type == "editor");
    let Some(additions) = merged.creators.strip_prefix(expected.creators.as_slice()) else { return };
    if additions.iter().all(|c| (author_missing && c.creator_type == "author")
        || (editor_missing && c.creator_type == "editor" && source.creators.contains(c))) {
        expected.creators.extend_from_slice(additions);
        if author_missing { expected.authors.clone_from(&merged.authors); }
    }
}

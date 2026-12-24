//! Zotero 幂等合并：按 `sourceLibraryId + zoteroKey` 精准匹配，补缺且不覆盖本机编辑。

use crate::zotero::{
    ZoteroImportBatch, ZoteroRawAnnotation, ZoteroRawAttachment, ZoteroRawItem, ZoteroRawNote,
};
use litboard_protocol::{
    AnnotationPositionSnapshot, AnnotationSnapshot, AttachmentSnapshot, NoteSnapshot, PaperSnapshot,
    WorkspaceSnapshot,
};
use litboard_types::{AttachmentId, PaperId};
#[path = "zotero_merge_fields.rs"]
mod fields;
use fields::fill_extra_fields;

/// 单项 Zotero 导入失败记录（失败隔离，不阻断整批）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZoteroItemFailure {
    /// 失败条目的 Zotero 键。
    pub zotero_key: String,
    /// 失败原因。
    pub reason: String,
}

/// Zotero 合并统计数据。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ZoteroMergeStats {
    /// 新增文献数。
    pub papers_added: usize,
    /// 已有文献补缺更新数。
    pub papers_filled: usize,
    /// 补挂的新附件数。
    pub attachments_added: usize,
    /// 补挂的新批注数。
    pub annotations_added: usize,
    /// 补挂的新笔记数。
    pub notes_added: usize,
    /// 幂等跳过数。
    pub skipped: usize,
}

/// Zotero 合并结果。
#[derive(Debug, Clone, PartialEq)]
pub struct ZoteroMergeOutcome {
    /// 合并后的工作区快照。
    pub workspace: WorkspaceSnapshot,
    /// 统计信息。
    pub stats: ZoteroMergeStats,
    /// 单项失败列表。
    pub failures: Vec<ZoteroItemFailure>,
}

/// 按 `(sourceLibraryId, zoteroKey)` 将 Zotero 批次幂等合并到工作区，补缺不覆盖本机编辑。
pub fn merge_zotero_into_workspace(
    local: &WorkspaceSnapshot,
    batch: &ZoteroImportBatch,
    now: i64,
) -> ZoteroMergeOutcome {
    let mut ws = local.clone();
    let mut stats = ZoteroMergeStats::default();
    let mut failures = Vec::new();
    for item in &batch.items {
        if item.zotero_key.trim().is_empty() {
            failures.push(ZoteroItemFailure {
                zotero_key: String::new(),
                reason: "缺少 zoteroKey".into(),
            });
            continue;
        }
        merge_single_item(&mut ws, &batch.source_library_id, item, now, &mut stats, &mut failures);
    }
    fields::merge_related(&mut ws, batch);
    ZoteroMergeOutcome { workspace: ws, stats, failures }
}

/// 合并单条 Zotero 文献及其附件、批注与笔记。
fn merge_single_item(
    ws: &mut WorkspaceSnapshot,
    lib_id: &str,
    item: &ZoteroRawItem,
    now: i64,
    stats: &mut ZoteroMergeStats,
    failures: &mut Vec<ZoteroItemFailure>,
) {
    let found_idx = ws.papers.iter().position(|p| {
        p.deleted_at.is_none() && p.source_library_id == lib_id && p.zotero_key == item.zotero_key
    });
    let paper_idx = if let Some(idx) = found_idx {
        if fill_missing_paper_fields(&mut ws.papers[idx], item) {
            stats.papers_filled += 1;
        } else {
            stats.skipped += 1;
        }
        idx
    } else {
        match create_paper_from_zotero(lib_id, item, now) {
            Ok(paper) => {
                ws.papers.push(paper);
                stats.papers_added += 1;
                ws.papers.len() - 1
            }
            Err(reason) => {
                failures.push(ZoteroItemFailure { zotero_key: item.zotero_key.clone(), reason });
                return;
            }
        }
    };
    let paper_id = ws.papers[paper_idx].id.as_str().to_owned();
    merge_attachments(&mut ws.papers[paper_idx], lib_id, &item.attachments, now, stats);
    merge_annotations(&mut ws.papers[paper_idx], lib_id, &item.annotations, now, stats);
    merge_notes(&mut ws.notes, &paper_id, lib_id, &item.notes, now, stats);
}

/// 仅补填本机为空的元数据字段，绝不覆盖用户本机已编辑内容。
fn fill_missing_paper_fields(target: &mut PaperSnapshot, item: &ZoteroRawItem) -> bool {
    let mut changed = false;
    for (dst, src) in [
        (&mut target.title, &item.title),
        (&mut target.venue, &item.venue),
        (&mut target.doi, &item.doi),
        (&mut target.abstract_text, &item.abstract_text),
    ] {
        if dst.is_empty() && !src.is_empty() {
            *dst = src.clone();
            changed = true;
        }
    }
    if target.authors.is_empty() && target.creators.is_empty() && !item.authors.is_empty() {
        target.authors = item.authors.clone();
        target.creators = item.creators.clone();
        changed = true;
    }
    if target.year.is_none() && item.year.is_some() {
        target.year = item.year;
        changed = true;
    }
    fill_extra_fields(target, item) || changed
}

/// 构造来自 Zotero 的新 `PaperSnapshot`。
fn create_paper_from_zotero(
    lib_id: &str,
    item: &ZoteroRawItem,
    now: i64,
) -> Result<PaperSnapshot, String> {
    let id = PaperId::new(format!("z_{}", item.zotero_key)).map_err(|e| e.to_string())?;
    let primary_att_key = item
        .attachments
        .iter()
        .find(|a| a.kind == "pdf")
        .map(|a| a.zotero_key.clone())
        .unwrap_or_default();
    let mut paper: PaperSnapshot = serde_json::from_value(serde_json::json!({
        "id": id, "key": format!("z_{}", item.zotero_key.to_ascii_lowercase()),
        "entryType": map_entry_type(&item.item_type), "originalType": item.item_type,
        "title": item.title, "authors": item.authors, "creators": item.creators,
        "year": item.year, "venue": item.venue, "doi": item.doi, "abstract": item.abstract_text,
        "sourceLibraryId": lib_id, "zoteroKey": item.zotero_key,
        "zoteroAttachmentKey": primary_att_key, "tags": item.tags, "addedAt": now, "updatedAt": now
    })).map_err(|e| e.to_string())?;
    fill_extra_fields(&mut paper, item);
    fields::apply_legacy_extra(&mut paper, item);
    if paper.date.is_empty() { paper.date = item.year.map(|y| y.to_string()).unwrap_or_default(); }
    Ok(paper)
}

/// 按 `(sourceLibraryId, zoteroKey)` 幂等补挂附件。
fn merge_attachments(
    paper: &mut PaperSnapshot,
    lib_id: &str,
    incoming: &[ZoteroRawAttachment],
    now: i64,
    stats: &mut ZoteroMergeStats,
) {
    for raw in incoming {
        let exists = paper.attachments.iter().any(|a| {
            a.source_library_id == lib_id && a.zotero_key.as_deref() == Some(&raw.zotero_key)
        });
        if exists {
            continue;
        }
        let Ok(att_id) = AttachmentId::new(format!("zat_{}", raw.zotero_key)) else {
            continue;
        };
        if paper.zotero_attachment_key.is_empty() && raw.kind == "pdf" {
            paper.zotero_attachment_key = raw.zotero_key.clone();
        }
        paper.attachments.push(AttachmentSnapshot {
            id: att_id,
            kind: raw.kind.clone(),
            file_name: raw.file_name.clone(),
            path: raw.source_path.clone(),
            fingerprint: String::new(),
            cloud_name: String::new(),
            sync_signature: String::new(),
            source_library_id: lib_id.to_owned(),
            zotero_key: Some(raw.zotero_key.clone()),
            cloud_hash: None,
            cloud_size: None,
            added_at: now,
        });
        stats.attachments_added += 1;
    }
}

/// 按 `(sourceLibraryId, zoteroKey)` 幂等补挂批注。
fn merge_annotations(
    paper: &mut PaperSnapshot,
    lib_id: &str,
    incoming: &[ZoteroRawAnnotation],
    now: i64,
    stats: &mut ZoteroMergeStats,
) {
    for raw in incoming {
        let exists = paper.pdf_annotations.iter().any(|a| {
            a.source_library_id.as_deref() == Some(lib_id)
                && a.zotero_key.as_deref() == Some(&raw.zotero_key)
        });
        if exists {
            continue;
        }
        let Some(att_id) = paper
            .attachments
            .iter()
            .find(|a| a.source_library_id == lib_id && a.zotero_key.as_deref() == Some(&raw.parent_attachment_key))
            .map(|a| a.id.as_str().to_owned()) else { continue };
        paper.pdf_annotations.push(annotation_snapshot(raw, lib_id, att_id, now));
        stats.annotations_added += 1;
    }
}

/// 构造已关联本地附件的 Zotero 批注快照。
fn annotation_snapshot(
    raw: &ZoteroRawAnnotation,
    lib_id: &str,
    att_id: String,
    now: i64,
) -> AnnotationSnapshot {
    AnnotationSnapshot {
        id: format!("zann_{}", raw.zotero_key), kind: raw.kind.clone(), color: raw.color.clone(),
        attachment_id: att_id, tags: Vec::new(), text: raw.text.clone(), comment: raw.comment.clone(),
        position: AnnotationPositionSnapshot {
            page_index: raw.page_index, rects: raw.rects.clone(), cfi: None, text_anchor: None, points: raw.points.clone(),
        },
        created_at: now, updated_at: now,
        source_library_id: Some(lib_id.to_owned()), zotero_key: Some(raw.zotero_key.clone()),
        image_path: None, cloud_name: None, cloud_hash: None, cloud_size: None, source_status: None,
    }
}

/// 按来源键补挂没有父文献的笔记。
pub fn merge_zotero_topic_notes(ws: &mut WorkspaceSnapshot, source: &str, notes: &[ZoteroRawNote], now: i64) -> usize {
    let mut stats = ZoteroMergeStats::default();
    merge_notes(&mut ws.notes, "", source, notes, now, &mut stats);
    stats.notes_added
}

/// 按 `(sourceLibraryId, zoteroKey)` 幂等补挂笔记。
fn merge_notes(
    notes: &mut Vec<NoteSnapshot>,
    paper_id: &str,
    lib_id: &str,
    incoming: &[ZoteroRawNote],
    now: i64,
    stats: &mut ZoteroMergeStats,
) {
    for raw in incoming {
        if notes.iter().any(|n| n.source_library_id.as_deref() == Some(lib_id) && n.zotero_key.as_deref() == Some(&raw.zotero_key)) { continue; }
        notes.push(NoteSnapshot {
            id: format!("zn_{}", raw.zotero_key), paper_id: paper_id.to_owned(),
            source_library_id: Some(lib_id.to_owned()), zotero_key: Some(raw.zotero_key.clone()),
            title: raw.title.clone(), content: raw.content.clone(),
            format: if raw.markdown { "markdown".into() } else { "richtext".into() },
            source_markdown: raw.markdown.then(|| raw.content.clone()),
            source_html: (!raw.markdown).then(|| raw.content.clone()),
            source_meta: None, assets: Some(Vec::new()),
            created_at: now, updated_at: now, deleted_at: None,
        });
        stats.notes_added += 1;
    }
}

/// 将 Zotero 条目类型映射为 LitBoard 规范类型。
fn map_entry_type(zotero_type: &str) -> &'static str {
    match zotero_type {
        "conferencePaper" => "inproceedings",
        "book" => "book",
        "bookSection" => "incollection",
        "thesis" => "phdthesis",
        "report" => "report",
        "webpage" => "webpage",
        "newspaperArticle" => "newspaper",
        "preprint" => "preprint",
        "patent" => "patent",
        "attachment" => "misc",
        _ => "article",
    }
}

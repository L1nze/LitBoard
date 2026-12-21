//! 实体级增量 `WorkspaceDelta` 提交与跨连接按需冲突检测（O(|delta|) 快路径）。

use crate::read::{
    read_folder_by_id, read_note_by_id, read_paper_by_id, read_saved_search_by_id,
    read_tag_color_by_tag,
};
use crate::write::{write_folder, write_note, write_paper, write_saved_search, write_tag_color};
use crate::{DbError, SaveConflict, SaveReceipt};
use litboard_core::{SaveVerdict, WorkspaceSignatures, decide_entity_save, entity_signature};
use litboard_model::{
    FolderSnapshot, NoteSnapshot, PaperSnapshot, SavedSearchSnapshot, TagColorRecordSnapshot,
    normalize_paper,
};
use rusqlite::Connection;
use std::collections::BTreeMap;

/// 仅携带发生变更的实体的增量载荷，避免大库全量克隆与全库重签。
#[derive(Debug, Default, Clone)]
pub struct WorkspaceDelta {
    /// 由撤销移除且需校验基线的实体。
    pub removed: Vec<crate::RemovedId>,
    /// 待写入或校验的文献集合。
    pub papers: Vec<PaperSnapshot>,
    /// 待写入或校验的笔记集合。
    pub notes: Vec<NoteSnapshot>,
    /// 待写入或校验的文件夹集合。
    pub folders: Vec<FolderSnapshot>,
    /// 待写入或校验的智能检索集合。
    pub saved_searches: Vec<SavedSearchSnapshot>,
    /// 待写入或校验的标签颜色记录集合。
    pub tag_color_records: Vec<TagColorRecordSnapshot>,
}

impl WorkspaceDelta {
    /// 判断增量批次是否不含任何实体。
    pub fn is_empty(&self) -> bool {
        self.removed.is_empty() && self.papers.is_empty()
            && self.notes.is_empty()
            && self.folders.is_empty()
            && self.saved_searches.is_empty()
            && self.tag_color_records.is_empty()
    }
}

/// 在写事务内提交变更及删除。
pub(crate) fn apply_delta_tx(
    conn: &Connection,
    delta: &WorkspaceDelta,
    base: Option<&WorkspaceSignatures>,
    mut cache: Option<&mut WorkspaceSignatures>,
    rcpt: &mut SaveReceipt,
    now: i64,
) -> Result<(), DbError> {
    crate::removals::apply(conn, &delta.removed, base, rcpt)?;
    if let Some(sigs) = cache.as_deref_mut() { crate::forget(sigs, &rcpt.removed); }
    apply_delta_papers(conn, &delta.papers, base, cache.as_deref_mut(), rcpt, now)?;
    apply_delta_notes(conn, &delta.notes, base, cache.as_deref_mut(), rcpt)?;
    apply_delta_folders(conn, &delta.folders, base, cache.as_deref_mut(), rcpt, now)?;
    apply_delta_searches(conn, &delta.saved_searches, base, cache.as_deref_mut(), rcpt)?;
    apply_delta_tag_colors(conn, &delta.tag_color_records, base, cache, rcpt)
}

/// 裁决并写入增量文献。
fn apply_delta_papers(
    conn: &Connection,
    papers: &[PaperSnapshot],
    base: Option<&WorkspaceSignatures>,
    mut cache: Option<&mut WorkspaceSignatures>,
    rcpt: &mut SaveReceipt,
    now: i64,
) -> Result<(), DbError> {
    for p in papers {
        let key = p.id.as_str();
        let next_sig = entity_signature(p);
        let db_sig = resolve_db_sig(cache.as_deref().map(|c| &c.papers), key, || {
            Ok(read_paper_by_id(conn, key)?.map(|mut row| {
                normalize_paper(&mut row);
                entity_signature(&row)
            }))
        })?;
        let base_sig = base.and_then(|b| b.papers.get(key)).map(String::as_str);
        match decide_entity_save(base_sig, db_sig.as_deref(), &next_sig) {
            SaveVerdict::Skip => {}
            SaveVerdict::Conflict => {
                rcpt.conflicts.push(SaveConflict { collection: "papers", id: key.to_owned() });
            }
            SaveVerdict::Write => {
                write_paper(conn, p, now).map_err(DbError::Io)?;
                record_written(&mut rcpt.signatures.papers, cache.as_deref_mut().map(|c| &mut c.papers), key, next_sig);
                rcpt.papers_written += 1;
            }
        }
    }
    Ok(())
}

/// 裁决并写入增量笔记。
fn apply_delta_notes(
    conn: &Connection,
    notes: &[NoteSnapshot],
    base: Option<&WorkspaceSignatures>,
    mut cache: Option<&mut WorkspaceSignatures>,
    rcpt: &mut SaveReceipt,
) -> Result<(), DbError> {
    for n in notes {
        let key = n.id.as_str();
        let next_sig = entity_signature(n);
        let db_sig = resolve_db_sig(cache.as_deref().map(|c| &c.notes), key, || {
            Ok(read_note_by_id(conn, key)?.map(|row| entity_signature(&row)))
        })?;
        let base_sig = base.and_then(|b| b.notes.get(key)).map(String::as_str);
        match decide_entity_save(base_sig, db_sig.as_deref(), &next_sig) {
            SaveVerdict::Skip => {}
            SaveVerdict::Conflict => {
                rcpt.conflicts.push(SaveConflict { collection: "notes", id: key.to_owned() });
            }
            SaveVerdict::Write => {
                write_note(conn, n).map_err(DbError::Io)?;
                record_written(&mut rcpt.signatures.notes, cache.as_deref_mut().map(|c| &mut c.notes), key, next_sig);
                rcpt.notes_written += 1;
            }
        }
    }
    Ok(())
}

/// 裁决并写入增量文件夹。
fn apply_delta_folders(
    conn: &Connection,
    folders: &[FolderSnapshot],
    base: Option<&WorkspaceSignatures>,
    mut cache: Option<&mut WorkspaceSignatures>,
    rcpt: &mut SaveReceipt,
    now: i64,
) -> Result<(), DbError> {
    for f in folders {
        let key = f.id.as_str();
        let next_sig = entity_signature(f);
        let db_sig = resolve_db_sig(cache.as_deref().map(|c| &c.folders), key, || {
            Ok(read_folder_by_id(conn, key)?.map(|row| entity_signature(&row)))
        })?;
        let base_sig = base.and_then(|b| b.folders.get(key)).map(String::as_str);
        match decide_entity_save(base_sig, db_sig.as_deref(), &next_sig) {
            SaveVerdict::Skip => {}
            SaveVerdict::Conflict => {
                rcpt.conflicts.push(SaveConflict { collection: "folders", id: key.to_owned() });
            }
            SaveVerdict::Write => {
                write_folder(conn, f, now).map_err(DbError::Io)?;
                record_written(&mut rcpt.signatures.folders, cache.as_deref_mut().map(|c| &mut c.folders), key, next_sig);
                rcpt.folders_written += 1;
            }
        }
    }
    Ok(())
}

/// 裁决并写入增量智能检索。
fn apply_delta_searches(
    conn: &Connection,
    searches: &[SavedSearchSnapshot],
    base: Option<&WorkspaceSignatures>,
    mut cache: Option<&mut WorkspaceSignatures>,
    rcpt: &mut SaveReceipt,
) -> Result<(), DbError> {
    for s in searches {
        let key = s.id.as_str();
        let next_sig = entity_signature(s);
        let db_sig = resolve_db_sig(cache.as_deref().map(|c| &c.saved_searches), key, || {
            Ok(read_saved_search_by_id(conn, key)?.map(|row| entity_signature(&row)))
        })?;
        let base_sig = base.and_then(|b| b.saved_searches.get(key)).map(String::as_str);
        match decide_entity_save(base_sig, db_sig.as_deref(), &next_sig) {
            SaveVerdict::Skip => {}
            SaveVerdict::Conflict => {
                rcpt.conflicts.push(SaveConflict { collection: "savedSearches", id: key.to_owned() });
            }
            SaveVerdict::Write => {
                write_saved_search(conn, s).map_err(DbError::Io)?;
                record_written(&mut rcpt.signatures.saved_searches, cache.as_deref_mut().map(|c| &mut c.saved_searches), key, next_sig);
                rcpt.searches_written += 1;
            }
        }
    }
    Ok(())
}

/// 裁决并写入增量标签颜色记录。
fn apply_delta_tag_colors(
    conn: &Connection,
    records: &[TagColorRecordSnapshot],
    base: Option<&WorkspaceSignatures>,
    mut cache: Option<&mut WorkspaceSignatures>,
    rcpt: &mut SaveReceipt,
) -> Result<(), DbError> {
    for r in records {
        let key = r.tag.as_str();
        let next_sig = entity_signature(r);
        let db_sig = resolve_db_sig(cache.as_deref().map(|c| &c.tag_color_records), key, || {
            Ok(read_tag_color_by_tag(conn, key)?.map(|row| entity_signature(&row)))
        })?;
        let base_sig = base.and_then(|b| b.tag_color_records.get(key)).map(String::as_str);
        match decide_entity_save(base_sig, db_sig.as_deref(), &next_sig) {
            SaveVerdict::Skip => {}
            SaveVerdict::Conflict => {
                rcpt.conflicts.push(SaveConflict { collection: "tagColorRecords", id: key.to_owned() });
            }
            SaveVerdict::Write => {
                write_tag_color(conn, r).map_err(DbError::Io)?;
                record_written(&mut rcpt.signatures.tag_color_records, cache.as_deref_mut().map(|c| &mut c.tag_color_records), key, next_sig);
                rcpt.tag_colors_written += 1;
            }
        }
    }
    Ok(())
}

/// 优先从有效内存签名缓存取值，缓存失效时回表读取单条实体签名。
fn resolve_db_sig<F>(
    cached_map: Option<&BTreeMap<String, String>>,
    key: &str,
    load_from_db: F,
) -> Result<Option<String>, DbError>
where
    F: FnOnce() -> Result<Option<String>, DbError>,
{
    match cached_map {
        Some(map) => Ok(map.get(key).cloned()),
        None => load_from_db(),
    }
}

/// 同步更新回执与内存缓存中的实体签名。
fn record_written(
    rcpt_map: &mut BTreeMap<String, String>,
    cache_map: Option<&mut BTreeMap<String, String>>,
    key: &str,
    sig: String,
) {
    if let Some(map) = cache_map {
        map.insert(key.to_owned(), sig.clone());
    }
    rcpt_map.insert(key.to_owned(), sig);
}

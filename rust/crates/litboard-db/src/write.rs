//! SQLite 实体写入、硬删除级联与冲突裁决辅助操作。

use crate::{DbError, SaveConflict, SaveReceipt};
use litboard_core::{SaveVerdict, WorkspaceSignatures, decide_entity_save, entity_sha1_hash};
use litboard_model::{
    FolderSnapshot, NoteSnapshot, PaperSnapshot, SavedSearchSnapshot, TagColorRecordSnapshot,
    WorkspaceSnapshot,
};
use rusqlite::{Connection, params};

#[path = "write_attachment_indexes.rs"]
mod attachment_indexes;

/// 写入单篇文献及其全部子表（authors、tags、folder_items、attachments、annotations）。
pub(crate) fn write_paper(conn: &Connection, paper: &PaperSnapshot, now: i64) -> Result<(), String> {
    attachment_indexes::prune_merged_indexes(conn, paper)?;
    let hash = entity_sha1_hash(paper);
    let updated_at = if paper.updated_at > 0 { paper.updated_at } else { now };
    let mut stored = paper.clone();
    stored.updated_at = updated_at;
    let json = serde_json::to_string(&stored).map_err(|e| e.to_string())?;
    conn.prepare_cached(
        "INSERT INTO papers(id, citekey, entry_type, title, year, venue, doi, citations, rating, status, added_at, updated_at, deleted_at, hash, data)
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15)
         ON CONFLICT(id) DO UPDATE SET citekey=excluded.citekey, entry_type=excluded.entry_type, title=excluded.title,
           year=excluded.year, venue=excluded.venue, doi=excluded.doi, citations=excluded.citations,
           rating=excluded.rating, status=excluded.status, added_at=excluded.added_at, updated_at=excluded.updated_at,
           deleted_at=excluded.deleted_at, hash=excluded.hash,
           data=CASE WHEN json_type(papers.data,'$.lastReadAt')='integer' AND
              (json_type(excluded.data,'$.lastReadAt') IS NOT 'integer' OR
               json_extract(papers.data,'$.lastReadAt') > json_extract(excluded.data,'$.lastReadAt'))
             THEN json_set(excluded.data,'$.lastReadAt',json_extract(papers.data,'$.lastReadAt'))
             ELSE excluded.data END",
    ).map_err(|e| e.to_string())?.execute(params![
        paper.id.as_str(), &paper.key, &paper.entry_type, &paper.title, paper.year, &paper.venue,
        &paper.doi, paper.citations, paper.rating, &paper.status, paper.added_at, updated_at,
        paper.deleted_at, hash, json
    ]).map_err(|e| e.to_string())?;
    write_paper_children(conn, paper)
}

/// 写入成功裁决的文献，并记录本次是否使文献进入活跃集合。
pub(crate) fn write_paper_with_receipt(conn: &Connection, paper: &PaperSnapshot, now: i64,
    rcpt: &mut SaveReceipt) -> Result<(), DbError> {
    let id = paper.id.as_str();
    let newly_active = paper.deleted_at.is_none() && !conn.prepare_cached(
        "SELECT EXISTS(SELECT 1 FROM papers WHERE id=?1 AND deleted_at IS NULL)",
    ).map_err(crate::io)?.query_row([id], |row| row.get::<_, bool>(0)).map_err(crate::io)?;
    write_paper(conn, paper, now).map_err(DbError::Io)?;
    rcpt.saved_papers.push((id.to_owned(), newly_active));
    rcpt.papers_written += 1;
    Ok(())
}

/// 同步更新文献的 5 张派生子表。
fn write_paper_children(conn: &Connection, p: &PaperSnapshot) -> Result<(), String> {
    let pid = p.id.as_str();
    for sql in [
        "DELETE FROM authors WHERE paper_id = ?1",
        "DELETE FROM tags WHERE paper_id = ?1",
        "DELETE FROM folder_items WHERE paper_id = ?1",
        "DELETE FROM attachments WHERE paper_id = ?1",
        "DELETE FROM annotations WHERE paper_id = ?1",
    ] {
        conn.prepare_cached(sql).map_err(|e| e.to_string())?.execute([pid]).map_err(|e| e.to_string())?;
    }
    let mut s_auth = conn.prepare_cached("INSERT OR IGNORE INTO authors(paper_id, ord, name) VALUES(?1,?2,?3)").map_err(|e| e.to_string())?;
    for (ord, name) in p.authors.iter().enumerate() {
        s_auth.execute(params![pid, ord as i64, name]).map_err(|e| e.to_string())?;
    }
    let mut s_tag = conn.prepare_cached("INSERT OR IGNORE INTO tags(paper_id, tag) VALUES(?1,?2)").map_err(|e| e.to_string())?;
    for tag in &p.tags { s_tag.execute(params![pid, tag]).map_err(|e| e.to_string())?; }
    let mut s_fi = conn.prepare_cached("INSERT OR IGNORE INTO folder_items(paper_id, folder_id) VALUES(?1,?2)").map_err(|e| e.to_string())?;
    for fid in &p.folder_ids { s_fi.execute(params![pid, fid]).map_err(|e| e.to_string())?; }
    let mut s_att = conn.prepare_cached("INSERT INTO attachments(id, paper_id, kind, file_name, path, fingerprint, cloud_name, sync_signature, added_at) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)").map_err(|e| e.to_string())?;
    for a in &p.attachments {
        s_att.execute(params![a.id.as_str(), pid, &a.kind, &a.file_name, &a.path, &a.fingerprint, &a.cloud_name, &a.sync_signature, a.added_at]).map_err(|e| e.to_string())?;
    }
    let mut s_ann = conn.prepare_cached("INSERT INTO annotations(id, paper_id, type, color, page_index, attachment_id, created_at, updated_at) VALUES(?1,?2,?3,?4,?5,?6,?7,?8)").map_err(|e| e.to_string())?;
    for a in &p.pdf_annotations {
        s_ann.execute(params![&a.id, pid, &a.kind, &a.color, a.position.page_index, &a.attachment_id, a.created_at, a.updated_at]).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// 硬删除单篇文献及其子表、全文索引、附属笔记与阅读位置（对齐 `electron/db.js::deletePaper`）。
pub(crate) fn delete_paper_cascade(conn: &Connection, id: &str) -> Result<(), String> {
    for sql in [
        "DELETE FROM papers WHERE id = ?1",
        "DELETE FROM authors WHERE paper_id = ?1",
        "DELETE FROM tags WHERE paper_id = ?1",
        "DELETE FROM folder_items WHERE paper_id = ?1",
        "DELETE FROM attachments WHERE paper_id = ?1",
        "DELETE FROM annotations WHERE paper_id = ?1",
        "DELETE FROM notes WHERE paper_id = ?1",
        "DELETE FROM pdf_text WHERE paper_id = ?1",
        "DELETE FROM pdf_fts WHERE paper_id = ?1",
    ] {
        conn.prepare_cached(sql).map_err(|e| e.to_string())?.execute([id]).map_err(|e| e.to_string())?;
    }
    conn.prepare_cached(
        "DELETE FROM settings WHERE key = 'readpos:' || ?1
         OR (substr(key, 1, length('readpos:' || ?1 || ':')) = 'readpos:' || ?1 || ':'
             AND substr(key, 1, 13) <> 'readpos:epub:')",
    )
    .map_err(|e| e.to_string())?
    .execute([id])
    .map_err(|e| e.to_string())?;
    conn.prepare_cached(
        "DELETE FROM settings WHERE substr(key, 1, length('readpos:epub:' || ?1 || ':')) = 'readpos:epub:' || ?1 || ':'",
    )
    .map_err(|e| e.to_string())?
    .execute([id])
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// 写入独立笔记。
pub(crate) fn write_note(conn: &Connection, note: &NoteSnapshot) -> Result<(), String> {
    let hash = entity_sha1_hash(note);
    let json = serde_json::to_string(note).map_err(|e| e.to_string())?;
    conn.prepare_cached(
        "INSERT INTO notes(id, paper_id, title, format, created_at, updated_at, deleted_at, hash, data)
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)
         ON CONFLICT(id) DO UPDATE SET paper_id=excluded.paper_id, title=excluded.title, format=excluded.format,
           created_at=excluded.created_at, updated_at=excluded.updated_at, deleted_at=excluded.deleted_at,
           hash=excluded.hash, data=excluded.data",
    ).map_err(|e| e.to_string())?.execute(params![
        &note.id, &note.paper_id, &note.title, &note.format, note.created_at, note.updated_at,
        note.deleted_at, hash, json
    ]).map_err(|e| e.to_string())?;
    Ok(())
}

/// 写入文件夹。
pub(crate) fn write_folder(conn: &Connection, folder: &FolderSnapshot, now: i64) -> Result<(), String> {
    let updated_at = if folder.updated_at > 0 { folder.updated_at } else { now };
    let hash = entity_sha1_hash(folder);
    conn.prepare_cached(
        "INSERT INTO folders(id, name, parent_id, sort_index, updated_at, deleted_at, hash)
         VALUES(?1,?2,?3,?4,?5,?6,?7)
         ON CONFLICT(id) DO UPDATE SET name=excluded.name, parent_id=excluded.parent_id,
           sort_index=excluded.sort_index, updated_at=excluded.updated_at, deleted_at=excluded.deleted_at, hash=excluded.hash",
    ).map_err(|e| e.to_string())?.execute(params![
        &folder.id, &folder.name, &folder.parent_id, folder.sort_index, updated_at, folder.deleted_at, hash
    ]).map_err(|e| e.to_string())?;
    Ok(())
}

/// 写入智能检索。
pub(crate) fn write_saved_search(conn: &Connection, s: &SavedSearchSnapshot) -> Result<(), String> {
    conn.prepare_cached(
        "INSERT INTO saved_searches(id, name, query, ast, sort_index, updated_at, deleted_at)
         VALUES(?1,?2,?3,?4,?5,?6,?7)
         ON CONFLICT(id) DO UPDATE SET name=excluded.name, query=excluded.query, ast=excluded.ast,
           sort_index=excluded.sort_index, updated_at=excluded.updated_at, deleted_at=excluded.deleted_at",
    ).map_err(|e| e.to_string())?.execute(params![
        &s.id, &s.name, &s.query, &s.ast, s.sort_index, s.updated_at, s.deleted_at
    ]).map_err(|e| e.to_string())?;
    Ok(())
}

/// 写入标签颜色记录。
pub(crate) fn write_tag_color(conn: &Connection, r: &TagColorRecordSnapshot) -> Result<(), String> {
    conn.prepare_cached(
        "INSERT INTO tag_colors(tag, color, updated_at, deleted_at) VALUES(?1,?2,?3,?4)
         ON CONFLICT(tag) DO UPDATE SET color=excluded.color, updated_at=excluded.updated_at, deleted_at=excluded.deleted_at",
    ).map_err(|e| e.to_string())?.execute(params![&r.tag, &r.color, r.updated_at, r.deleted_at])
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// 已知基线没有的同名主键可能来自另一窗口。
pub(crate) fn paper_verdict(base: Option<&WorkspaceSignatures>, id: &str, current: Option<&str>, incoming: &str) -> SaveVerdict {
    let original = base.and_then(|b| b.papers.get(id)).map(String::as_str);
    if base.is_some() && original.is_none() && current.is_some_and(|sig| sig != incoming) {
        return SaveVerdict::Conflict;
    }
    decide_entity_save(original, current, incoming)
}

/// 在事务内写入全量快照的差异。
#[allow(clippy::too_many_arguments)]
pub(crate) fn apply_incremental(
    conn: &Connection, ws: &WorkspaceSnapshot, base: Option<&WorkspaceSignatures>,
    current: &WorkspaceSignatures, next: &WorkspaceSignatures,
    result_sigs: &mut WorkspaceSignatures, rcpt: &mut SaveReceipt, now: i64,
) -> Result<(), DbError> {
    if let Some(known) = base {
        let removed = crate::removals::missing(known, next);
        crate::removals::apply(conn, &removed, base, Some(current), rcpt)?;
        crate::forget(result_sigs, &rcpt.removed);
    }
    apply_incremental_papers(conn, ws, base, current, next, result_sigs, rcpt, now)?;
    for n in &ws.notes {
        let sig = &next.notes[&n.id];
        match decide_entity_save(base.and_then(|b| b.notes.get(&n.id)).map(String::as_str), current.notes.get(&n.id).map(String::as_str), sig) {
            SaveVerdict::Skip => {}
            SaveVerdict::Conflict => rcpt.conflicts.push(SaveConflict { collection: "notes", id: n.id.clone() }),
            SaveVerdict::Write => { write_note(conn, n).map_err(DbError::Io)?; result_sigs.notes.insert(n.id.clone(), sig.clone()); rcpt.notes_written += 1; }
        }
    }
    apply_incremental_meta(conn, ws, base, current, next, result_sigs, rcpt, now)
}

/// 裁决并写入全量保存中的文献差异。
#[allow(clippy::too_many_arguments)]
fn apply_incremental_papers(
    conn: &Connection, ws: &WorkspaceSnapshot, base: Option<&WorkspaceSignatures>,
    current: &WorkspaceSignatures, next: &WorkspaceSignatures,
    result_sigs: &mut WorkspaceSignatures, rcpt: &mut SaveReceipt, now: i64,
) -> Result<(), DbError> {
    for p in &ws.papers {
        let k = p.id.as_str();
        let sig = &next.papers[k];
        match paper_verdict(base, k, current.papers.get(k).map(String::as_str), sig) {
            SaveVerdict::Skip => {}
            SaveVerdict::Conflict => rcpt.conflicts.push(SaveConflict { collection: "papers", id: k.to_owned() }),
            SaveVerdict::Write => {
                write_paper_with_receipt(conn, p, now, rcpt)?;
                result_sigs.papers.insert(k.to_owned(), sig.clone());
            }
        }
    }
    Ok(())
}

/// 裁决并写入目录、智能检索与标签颜色差异。
#[allow(clippy::too_many_arguments)]
fn apply_incremental_meta(
    conn: &Connection,
    ws: &WorkspaceSnapshot,
    base: Option<&WorkspaceSignatures>,
    current: &WorkspaceSignatures,
    next: &WorkspaceSignatures,
    result_sigs: &mut WorkspaceSignatures,
    rcpt: &mut SaveReceipt,
    now: i64,
) -> Result<(), DbError> {
    for f in &ws.folders {
        let sig = &next.folders[&f.id];
        match decide_entity_save(base.and_then(|b| b.folders.get(&f.id)).map(String::as_str), current.folders.get(&f.id).map(String::as_str), sig) {
            SaveVerdict::Skip => {}
            SaveVerdict::Conflict => rcpt.conflicts.push(SaveConflict { collection: "folders", id: f.id.clone() }),
            SaveVerdict::Write => { write_folder(conn, f, now).map_err(DbError::Io)?; result_sigs.folders.insert(f.id.clone(), sig.clone()); rcpt.folders_written += 1; }
        }
    }
    apply_incremental_searches_and_tags(conn, ws, base, current, next, result_sigs, rcpt)
}

/// 裁决并写入智能检索与标签颜色差异。
fn apply_incremental_searches_and_tags(
    conn: &Connection,
    ws: &WorkspaceSnapshot,
    base: Option<&WorkspaceSignatures>,
    current: &WorkspaceSignatures,
    next: &WorkspaceSignatures,
    result_sigs: &mut WorkspaceSignatures,
    rcpt: &mut SaveReceipt,
) -> Result<(), DbError> {
    for s in &ws.saved_searches {
        let sig = &next.saved_searches[&s.id];
        match decide_entity_save(base.and_then(|b| b.saved_searches.get(&s.id)).map(String::as_str), current.saved_searches.get(&s.id).map(String::as_str), sig) {
            SaveVerdict::Skip => {}
            SaveVerdict::Conflict => rcpt.conflicts.push(SaveConflict { collection: "savedSearches", id: s.id.clone() }),
            SaveVerdict::Write => { write_saved_search(conn, s).map_err(DbError::Io)?; result_sigs.saved_searches.insert(s.id.clone(), sig.clone()); rcpt.searches_written += 1; }
        }
    }
    for r in &ws.tag_color_records {
        let sig = &next.tag_color_records[&r.tag];
        match decide_entity_save(base.and_then(|b| b.tag_color_records.get(&r.tag)).map(String::as_str), current.tag_color_records.get(&r.tag).map(String::as_str), sig) {
            SaveVerdict::Skip => {}
            SaveVerdict::Conflict => rcpt.conflicts.push(SaveConflict { collection: "tagColorRecords", id: r.tag.clone() }),
            SaveVerdict::Write => { write_tag_color(conn, r).map_err(DbError::Io)?; result_sigs.tag_color_records.insert(r.tag.clone(), sig.clone()); rcpt.tag_colors_written += 1; }
        }
    }
    Ok(())
}

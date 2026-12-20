//! SQLite 实体写入、硬删除级联与冲突裁决辅助操作。

use litboard_core::entity_sha1_hash;
use litboard_model::{
    FolderSnapshot, NoteSnapshot, PaperSnapshot, SavedSearchSnapshot, TagColorRecordSnapshot,
};
use rusqlite::{Connection, params};

/// 写入单篇文献及其全部子表（authors、tags、folder_items、attachments、annotations）。
pub(crate) fn write_paper(conn: &Connection, paper: &PaperSnapshot, now: i64) -> Result<(), String> {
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
           deleted_at=excluded.deleted_at, hash=excluded.hash, data=excluded.data",
    ).map_err(|e| e.to_string())?.execute(params![
        paper.id.as_str(), &paper.key, &paper.entry_type, &paper.title, paper.year, &paper.venue,
        &paper.doi, paper.citations, paper.rating, &paper.status, paper.added_at, updated_at,
        paper.deleted_at, hash, json
    ]).map_err(|e| e.to_string())?;
    write_paper_children(conn, paper)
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
    conn.prepare_cached("DELETE FROM settings WHERE key = 'readpos:' || ?1 OR (key LIKE 'readpos:' || ?1 || ':%' AND key NOT LIKE 'readpos:epub:%')")
        .map_err(|e| e.to_string())?.execute([id]).map_err(|e| e.to_string())?;
    conn.prepare_cached("DELETE FROM settings WHERE key LIKE 'readpos:epub:' || ?1 || ':%'")
        .map_err(|e| e.to_string())?.execute([id]).map_err(|e| e.to_string())?;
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

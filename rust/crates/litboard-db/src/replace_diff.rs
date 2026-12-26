//! 核验替换时的实体级增量差异写回，避免全表清空重写。

use crate::write::{
    delete_paper_cascade, write_folder, write_note, write_paper, write_saved_search,
    write_tag_color,
};
use crate::{DbError, io};
use litboard_model::WorkspaceSnapshot;
use rusqlite::Connection;
use std::collections::{HashMap, HashSet};

#[cfg(test)]
#[path = "replace_diff_tests.rs"]
mod tests;

/// 整库清空并写入全部工作区实体。
pub(crate) fn overwrite(conn: &Connection, ws: &WorkspaceSnapshot, now: i64) -> Result<(), DbError> {
    conn.execute_batch(
        "DELETE FROM papers; DELETE FROM authors; DELETE FROM tags; DELETE FROM folder_items;
         DELETE FROM attachments; DELETE FROM annotations; DELETE FROM notes;
         DELETE FROM folders; DELETE FROM saved_searches; DELETE FROM tag_colors;",
    ).map_err(io)?;
    for p in &ws.papers { write_paper(conn, p, now).map_err(io)?; }
    for n in &ws.notes { write_note(conn, n).map_err(io)?; }
    for f in &ws.folders { write_folder(conn, f, now).map_err(io)?; }
    for s in &ws.saved_searches { write_saved_search(conn, s).map_err(io)?; }
    for r in &ws.tag_color_records { write_tag_color(conn, r).map_err(io)?; }
    Ok(())
}

/// 按实体比对差异，仅删改新增行并跳过未变记录。
pub(crate) fn apply(
    conn: &Connection,
    current: &WorkspaceSnapshot,
    next: &WorkspaceSnapshot,
    now: i64,
) -> Result<(), DbError> {
    let removed_papers = apply_papers(conn, current, next, now)?;
    apply_notes(conn, current, next, &removed_papers)?;
    apply_folders(conn, current, next, now)?;
    apply_searches(conn, current, next)?;
    apply_tag_colors(conn, current, next)
}

/// 增量同步文献表并级联删除已移除文献。
fn apply_papers<'a>(
    conn: &Connection,
    current: &'a WorkspaceSnapshot,
    next: &WorkspaceSnapshot,
    now: i64,
) -> Result<HashSet<&'a str>, DbError> {
    let prev: HashMap<&str, _> = current.papers.iter().map(|p| (p.id.as_str(), p)).collect();
    let keep: HashSet<&str> = next.papers.iter().map(|p| p.id.as_str()).collect();
    let mut removed = HashSet::new();
    for p in &current.papers {
        if !keep.contains(p.id.as_str()) {
            delete_paper_cascade(conn, p.id.as_str()).map_err(io)?;
            removed.insert(p.id.as_str());
        }
    }
    for p in &next.papers {
        if prev.get(p.id.as_str()).copied() != Some(p) {
            write_paper(conn, p, now).map_err(io)?;
        }
    }
    Ok(removed)
}

/// 增量同步笔记表，补写因级联删除波及的保留笔记。
fn apply_notes(
    conn: &Connection,
    current: &WorkspaceSnapshot,
    next: &WorkspaceSnapshot,
    removed_papers: &HashSet<&str>,
) -> Result<(), DbError> {
    let prev: HashMap<&str, _> = current.notes.iter().map(|n| (n.id.as_str(), n)).collect();
    let keep: HashSet<&str> = next.notes.iter().map(|n| n.id.as_str()).collect();
    let mut del = conn.prepare_cached("DELETE FROM notes WHERE id = ?1").map_err(io)?;
    for n in &current.notes {
        if !keep.contains(n.id.as_str()) && !removed_papers.contains(n.paper_id.as_str()) {
            del.execute([&n.id]).map_err(io)?;
        }
    }
    for n in &next.notes {
        if prev.get(n.id.as_str()).copied() != Some(n)
            || removed_papers.contains(n.paper_id.as_str())
        {
            write_note(conn, n).map_err(io)?;
        }
    }
    Ok(())
}

/// 增量同步文件夹及已移除文件夹的归属记录。
fn apply_folders(
    conn: &Connection,
    current: &WorkspaceSnapshot,
    next: &WorkspaceSnapshot,
    now: i64,
) -> Result<(), DbError> {
    let prev: HashMap<&str, _> = current.folders.iter().map(|f| (f.id.as_str(), f)).collect();
    let keep: HashSet<&str> = next.folders.iter().map(|f| f.id.as_str()).collect();
    let mut del_items = conn.prepare_cached("DELETE FROM folder_items WHERE folder_id = ?1").map_err(io)?;
    let mut del_folder = conn.prepare_cached("DELETE FROM folders WHERE id = ?1").map_err(io)?;
    for f in &current.folders {
        if !keep.contains(f.id.as_str()) {
            del_items.execute([&f.id]).map_err(io)?;
            del_folder.execute([&f.id]).map_err(io)?;
        }
    }
    for f in &next.folders {
        if prev.get(f.id.as_str()).copied() != Some(f) {
            write_folder(conn, f, now).map_err(io)?;
        }
    }
    Ok(())
}

/// 增量同步智能检索表。
fn apply_searches(
    conn: &Connection,
    current: &WorkspaceSnapshot,
    next: &WorkspaceSnapshot,
) -> Result<(), DbError> {
    let prev: HashMap<&str, _> = current.saved_searches.iter().map(|s| (s.id.as_str(), s)).collect();
    let keep: HashSet<&str> = next.saved_searches.iter().map(|s| s.id.as_str()).collect();
    let mut del = conn.prepare_cached("DELETE FROM saved_searches WHERE id = ?1").map_err(io)?;
    for s in &current.saved_searches {
        if !keep.contains(s.id.as_str()) {
            del.execute([&s.id]).map_err(io)?;
        }
    }
    for s in &next.saved_searches {
        if prev.get(s.id.as_str()).copied() != Some(s) {
            write_saved_search(conn, s).map_err(io)?;
        }
    }
    Ok(())
}

/// 增量同步标签颜色表。
fn apply_tag_colors(
    conn: &Connection,
    current: &WorkspaceSnapshot,
    next: &WorkspaceSnapshot,
) -> Result<(), DbError> {
    let prev: HashMap<&str, _> = current.tag_color_records.iter().map(|r| (r.tag.as_str(), r)).collect();
    let keep: HashSet<&str> = next.tag_color_records.iter().map(|r| r.tag.as_str()).collect();
    let mut del = conn.prepare_cached("DELETE FROM tag_colors WHERE tag = ?1").map_err(io)?;
    for r in &current.tag_color_records {
        if !keep.contains(r.tag.as_str()) {
            del.execute([&r.tag]).map_err(io)?;
        }
    }
    for r in &next.tag_color_records {
        if prev.get(r.tag.as_str()).copied() != Some(r) {
            write_tag_color(conn, r).map_err(io)?;
        }
    }
    Ok(())
}

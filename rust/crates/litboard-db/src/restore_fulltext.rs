//! JSON 整库恢复时保留可核实的附件正文索引。

use crate::{DbError, io};
use litboard_model::{AttachmentSnapshot, WorkspaceSnapshot, normalize_hex64};
use rusqlite::Connection;
use std::collections::HashMap;
use std::path::{Component, Path, Prefix};

#[cfg(test)]
#[path = "restore_fulltext_tests.rs"]
mod tests;

/// 待核验的旧索引行。
pub(super) struct IndexCandidate {
    rowid: i64,
    path: Option<String>,
    fingerprint: String,
}

type AttachmentIndex<'a> = HashMap<(&'a str, &'a str), &'a AttachmentSnapshot>;

/// 按文献及附件标识映射可索引附件，兼容旧主PDF。
fn indexable_attachments(workspace: &WorkspaceSnapshot) -> AttachmentIndex<'_> {
    let mut attachments = HashMap::new();
    for paper in workspace.papers.iter().filter(|p| p.deleted_at.is_none()) {
        for att in paper.attachments.iter().filter(|a| matches!(a.kind.as_str(), "pdf" | "epub")) {
            attachments.insert((paper.id.as_str(), att.id.as_str()), att);
        }
        // 旧单附件索引的空标识对应主 PDF。
        if let Some(primary) = paper.attachments.iter().find(|a| a.kind == "pdf") {
            attachments.insert((paper.id.as_str(), ""), primary);
        }
    }
    attachments
}

/// 只允许访问恢复前后关联一致的原库路径。
pub(super) fn candidates(conn: &Connection, previous: &WorkspaceSnapshot, next: &WorkspaceSnapshot) -> Result<Vec<IndexCandidate>, DbError> {
    let old = indexable_attachments(previous);
    let new = indexable_attachments(next);
    let mut stmt = conn.prepare(
        "SELECT rowid, paper_id, attachment_id, COALESCE(fingerprint, '') FROM pdf_text"
    ).map_err(io)?;
    let rows = stmt.query_map([], |row| {
        let rowid = row.get(0)?;
        let paper_id: String = row.get(1)?;
        let attachment_id: String = row.get(2)?;
        let fingerprint = normalize_hex64(&row.get::<_, String>(3)?);
        let key = (paper_id.as_str(), attachment_id.as_str());
        let path = old.get(&key).zip(new.get(&key))
            .filter(|(a, b)| same_attachment(a, b, &fingerprint))
            .map(|(a, _)| a.path.clone());
        Ok(IndexCandidate { rowid, path, fingerprint })
    }).map_err(io)?;
    rows.collect::<Result<Vec<_>, _>>().map_err(io)
}

/// 核对恢复前后附件身份、类型、路径及索引指纹。
fn same_attachment(a: &AttachmentSnapshot, b: &AttachmentSnapshot, fingerprint: &str) -> bool {
    !fingerprint.is_empty() && a.id == b.id && a.kind == b.kind && a.path == b.path
        && normalize_hex64(&a.fingerprint) == fingerprint
        && normalize_hex64(&b.fingerprint) == fingerprint
}

/// 哈希前逐级拒绝链接、重解析点和特殊文件。
fn local_regular_file(path: &Path) -> bool {
    if !valid_local_path(path) {
        return false;
    }
    let ancestors: Vec<_> = path.ancestors().filter(|p| p.is_absolute()).collect();
    #[cfg(windows)]
    if !ancestors.last().is_some_and(|root| local_disk_root(root)) {
        return false;
    }
    ancestors.into_iter().rev().all(|ancestor| valid_path_component(ancestor, ancestor == path))
}

/// 检查本地绝对路径，拒绝越级及非法路径前缀。
fn valid_local_path(path: &Path) -> bool {
    path.is_absolute() && !path.components().any(|part| match part {
        Component::ParentDir => true,
        Component::Prefix(prefix) => !matches!(prefix.kind(), Prefix::Disk(_)),
        Component::Normal(name) => cfg!(windows) && name.to_string_lossy().contains(':'),
        _ => false,
    })
}

/// 先检查盘根，避免访问映射到 UNC 的共享文件。
#[cfg(windows)]
fn local_disk_root(root: &Path) -> bool {
    let Ok(resolved) = root.canonicalize() else { return false };
    matches!(resolved.components().next(), Some(Component::Prefix(p))
        if matches!(p.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)))
}

/// 确认路径节点类型正确且无链接或重解析点。
fn valid_path_component(path: &Path, file: bool) -> bool {
    let Ok(meta) = path.symlink_metadata() else { return false };
    if meta.is_symlink() {
        return false;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // FILE_ATTRIBUTE_REPARSE_POINT 包括目录联接和占位文件。
        if meta.file_attributes() & 0x400 != 0 {
            return false;
        }
    }
    if file { meta.is_file() } else { meta.is_dir() }
}

/// 在写锁之外核验候选，无法核验的记录失效。
pub(super) fn stale_indexes(rows: Vec<IndexCandidate>, verify: &mut impl FnMut(&Path, &str) -> bool) -> Vec<i64> {
    rows.into_iter().filter_map(|row| {
        let valid = row.path.as_deref().map(Path::new).is_some_and(|path| {
            local_regular_file(path) && verify(path, &row.fingerprint)
        });
        (!valid).then_some(row.rowid)
    }).collect()
}

/// 在替换事务中清理正文及对应 FTS 行。
pub(super) fn prune(conn: &Connection, stale: &[i64]) -> Result<(), DbError> {
    let mut stmt = conn.prepare("DELETE FROM pdf_text WHERE rowid = ?1").map_err(io)?;
    for rowid in stale {
        stmt.execute([rowid]).map_err(io)?;
    }
    conn.execute(
        "DELETE FROM pdf_fts WHERE NOT EXISTS (SELECT 1 FROM pdf_text t
         WHERE t.paper_id = pdf_fts.paper_id AND t.attachment_id = pdf_fts.attachment_id)", []
    ).map_err(io)?;
    Ok(())
}

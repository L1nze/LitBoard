//! 新导入 PDF 的事务归并，保留目标题录及附件索引。

#[path = "fresh_pdf_fields.rs"]
mod fields;

use super::*;
use litboard_model::{AttachmentSnapshot, PaperSnapshot, normalize_doi};

impl LibraryDb {
    /// 仅供文献服务确认本会话新 PDF 后调用，事务内复查基线与归并条件。
    pub fn merge_fresh_pdf(&mut self, imported: &PaperSnapshot, target: &PaperSnapshot,
        merged: &PaperSnapshot, base: &WorkspaceSignatures) -> Result<WorkspaceSignatures, DbError> {
        fields::validate_proposal(imported, target, merged)?;
        let att = fields::source_attachment(imported)?;
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate).map_err(io)?;
        let current = self.load_state()?;
        validate_baselines(&tx, &current, imported, target, merged, base)?;
        validate_references(&current, imported, target, att)?;
        validate_storage(&tx, imported, target, att)?;
        merge_rows(&tx, imported, merged, att)?;
        let ver = read_data_version(&tx)?;
        tx.commit().map_err(io)?;
        let mut signatures = base.clone();
        signatures.papers.remove(imported.id.as_str());
        signatures.papers.insert(target.id.as_str().to_owned(), litboard_core::entity_signature(merged));
        self.signatures_cache = Some((ver, signatures.clone()));
        self.commit_revision += 1;
        Ok(signatures)
    }
}

/// 核对工作区基线及源、目标题录的数据库快照。
fn validate_baselines(conn: &Connection, current: &WorkspaceSnapshot, source: &PaperSnapshot,
    target: &PaperSnapshot, merged: &PaperSnapshot, base: &WorkspaceSignatures) -> Result<(), DbError> {
    if workspace_signatures(current) != *base || !current.papers.contains(source) {
        return Err(merge_conflict(source, target));
    }
    let Some(stored_target) = current.papers.iter().find(|paper| paper.id == target.id) else {
        return Err(merge_conflict(source, target));
    };
    // 首次 BibTeX 保存会在 SQLite 中生成更新时间，内存中仍可为零。
    let mut expected_target = target.clone();
    if expected_target.updated_at <= 0 {
        expected_target.updated_at = stored_target.updated_at;
    }
    if stored_target != &expected_target || merged.updated_at < stored_target.updated_at {
        return Err(merge_conflict(source, target));
    }
    for paper in [source, &expected_target] {
        if read::read_paper_by_id(conn, paper.id.as_str())?.as_ref() != Some(paper) {
            return Err(merge_conflict(source, target));
        }
    }
    Ok(())
}

/// 构造包含源、目标题录标识的保存冲突。
fn merge_conflict(source: &PaperSnapshot, target: &PaperSnapshot) -> DbError {
    DbError::Conflict(vec![SaveConflict { collection: "papers", id: source.id.as_str().to_owned() },
        SaveConflict { collection: "papers", id: target.id.as_str().to_owned() }])
}

/// 排查重复DOI、来源引用及附件身份冲突。
fn validate_references(ws: &WorkspaceSnapshot, source: &PaperSnapshot, target: &PaperSnapshot,
    att: &AttachmentSnapshot) -> Result<(), DbError> {
    let id = source.id.as_str();
    let doi = normalize_doi(&target.doi);
    let duplicate_doi = ws.papers.iter().any(|p| p.id != target.id && p.deleted_at.is_none()
        && normalize_doi(&p.doi).eq_ignore_ascii_case(&doi));
    if duplicate_doi { return Err(io("已有多条相同 DOI 的文献，无法确定归并目标")); }
    if ws.notes.iter().any(|n| n.paper_id == id || n.content.contains(id)
        || n.source_markdown.as_ref().is_some_and(|s| s.contains(id)) || n.source_html.as_ref().is_some_and(|s| s.contains(id)))
        || ws.saved_searches.iter().any(|s| s.query.contains(id) || s.ast.contains(id)) {
        return Err(io("新导入文献已被笔记或检索引用，无法自动归并"));
    }
    let path = att.path.to_lowercase();
    if ws.papers.iter().filter(|p| p.id != source.id).any(|p| {
        p.related_ids.iter().any(|related| related == id)
            || p.pdf_annotations.iter().any(|a| a.attachment_id == att.id.as_str())
            || p.attachments.iter().any(|a| a.id == att.id || a.fingerprint.eq_ignore_ascii_case(&att.fingerprint)
                || a.path.to_lowercase() == path)
    }) {
        return Err(io("新导入文献已有关联或附件身份冲突，无法自动归并"));
    }
    Ok(())
}

/// 复查附件行及归属，排除笔记、批注和阅读进度。
fn validate_storage(conn: &Connection, source: &PaperSnapshot, target: &PaperSnapshot,
    att: &AttachmentSnapshot) -> Result<(), DbError> {
    check_attachment_rows(conn, source)?;
    check_attachment_rows(conn, target)?;
    let id = source.id.as_str();
    let aid = att.id.as_str();
    if exists(conn, "SELECT EXISTS(SELECT 1 FROM attachments WHERE id=?1 AND paper_id<>?2)", params![aid, id])?
        || exists(conn, "SELECT EXISTS(SELECT 1 FROM annotations WHERE paper_id=?1 OR attachment_id=?2)", params![id, aid])?
        || exists(conn, "SELECT EXISTS(SELECT 1 FROM notes WHERE paper_id=?1)", [id])? {
        return Err(io("新导入附件的数据库归属冲突或已关联笔记、批注"));
    }
    let readpos = format!("readpos:{id}");
    let pdf_prefix = format!("{readpos}:");
    let epub_prefix = format!("readpos:epub:{id}:");
    if exists(conn, "SELECT EXISTS(SELECT 1 FROM settings WHERE key=?1 OR instr(key,?2)=1 OR instr(key,?3)=1)",
        params![readpos, pdf_prefix, epub_prefix])? {
        return Err(io("新导入文献已有阅读进度，无法自动归并"));
    }
    validate_fulltext(conn, source, target, att)
}

/// 执行带参数的存在性查询并返回布尔结果。
fn exists(conn: &Connection, sql: &str, values: impl rusqlite::Params) -> Result<bool, DbError> {
    conn.query_row(sql, values, |row| row.get(0)).map_err(io)
}

/// 核对派生附件行与已确认的文献快照。
fn check_attachment_rows(conn: &Connection, paper: &PaperSnapshot) -> Result<(), DbError> {
    let count: i64 = conn.query_row("SELECT COUNT(*) FROM attachments WHERE paper_id=?1",
        [paper.id.as_str()], |row| row.get(0)).map_err(io)?;
    if count != paper.attachments.len() as i64 { return Err(io("文献附件表与快照不一致")); }
    for att in &paper.attachments {
        if !exists(conn, "SELECT EXISTS(SELECT 1 FROM attachments WHERE paper_id=?1 AND id=?2
            AND kind=?3 AND COALESCE(file_name,'')=?4 AND COALESCE(path,'')=?5 AND COALESCE(fingerprint,'')=?6
            AND COALESCE(cloud_name,'')=?7 AND COALESCE(sync_signature,'')=?8 AND COALESCE(added_at,0)=?9)",
            params![paper.id.as_str(), att.id.as_str(), att.kind, att.file_name, att.path, att.fingerprint,
                att.cloud_name, att.sync_signature, att.added_at])? {
            return Err(io("文献附件身份、指纹或路径已变化"));
        }
    }
    Ok(())
}

/// 核对来源全文索引身份并排除目标索引冲突。
fn validate_fulltext(conn: &Connection, source: &PaperSnapshot, target: &PaperSnapshot, att: &AttachmentSnapshot) -> Result<(), DbError> {
    let (id, aid, tid) = (source.id.as_str(), att.id.as_str(), target.id.as_str());
    if exists(conn, "SELECT EXISTS(SELECT 1 FROM pdf_text WHERE paper_id=?1 AND
        (attachment_id IS NOT ?2 OR lower(trim(COALESCE(fingerprint,'')))<>lower(?3)))", params![id, aid, att.fingerprint])?
        || exists(conn, "SELECT EXISTS(SELECT 1 FROM pdf_fts WHERE paper_id=?1 AND attachment_id IS NOT ?2)", params![id, aid])?
        || exists(conn, "SELECT EXISTS(SELECT 1 FROM pdf_fts f WHERE f.paper_id=?1 AND NOT EXISTS
            (SELECT 1 FROM pdf_text t WHERE t.paper_id=f.paper_id AND t.attachment_id=f.attachment_id))", [id])? {
        return Err(io("新导入 PDF 的全文索引身份不一致"));
    }
    for table in ["pdf_text", "pdf_fts"] {
        if exists(conn, &format!("SELECT EXISTS(SELECT 1 FROM {table} WHERE paper_id=?1 AND attachment_id=?2)"), params![tid, aid])? {
            return Err(io("目标附件的全文索引标识已存在"));
        }
        if !target.attachments.iter().any(|a| a.kind == "pdf") && exists(conn,
            &format!("SELECT EXISTS(SELECT 1 FROM {table} WHERE paper_id=?1 AND attachment_id='')"), [tid])? {
            return Err(io("目标留有无法确认归属的旧全文索引"));
        }
    }
    Ok(())
}

/// 先搬移索引，再移除已确认的来源记录并保存目标；全程同一事务。
fn merge_rows(conn: &Connection, source: &PaperSnapshot, merged: &PaperSnapshot, att: &AttachmentSnapshot) -> Result<(), DbError> {
    let (id, tid, aid) = (source.id.as_str(), merged.id.as_str(), att.id.as_str());
    for table in ["pdf_text", "pdf_fts"] {
        conn.execute(&format!("UPDATE {table} SET paper_id=?1 WHERE paper_id=?2 AND attachment_id=?3"),
            params![tid, id, aid]).map_err(io)?;
    }
    delete_paper_cascade(conn, id).map_err(io)?;
    write_paper(conn, merged, now_ms()).map_err(io)
}

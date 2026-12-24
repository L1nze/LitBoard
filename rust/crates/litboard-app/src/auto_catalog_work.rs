//! 只读主库中已提交的行。首次按游标分批检查，后续按回执中的主键查找。
use super::{Batch, Report};
use crate::auto_fulltext::index_saved_attachment;
use litboard_model::PaperSnapshot;
use litboard_net::CancelToken;
use litboard_research::SharedResearchDb;
use litboard_search::SharedFulltextStore;
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use std::collections::HashSet;
use std::path::Path;

const PAGE: usize = 64;
const KEYS: &str = "SELECT rowid, id, coalesce(doi,'') FROM papers
    WHERE rowid>?1 AND rowid<=?2 AND deleted_at IS NULL ORDER BY rowid LIMIT 64";
const MISSING: &str = "SELECT a.rowid, a.paper_id, '' FROM attachments a JOIN papers p ON p.id=a.paper_id
    WHERE a.rowid>?1 AND a.rowid<=?2 AND p.deleted_at IS NULL AND a.kind IN ('pdf','epub')
    AND NOT EXISTS (SELECT 1 FROM pdf_text t WHERE t.paper_id=a.paper_id AND t.attachment_id=a.id
                    AND (t.method='ocr' OR length(t.pages)>2))
    ORDER BY a.rowid LIMIT 64";

/// 统一后台错误，保留原因供本地设置页显示。
fn error(e: impl ToString) -> String { e.to_string() }

/// 连接已有的正式库，缺失时不创建。
fn open_library(dir: &Path) -> Result<Connection, String> {
    let conn = Connection::open_with_flags(dir.join("litboard.sqlite"), OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(error)?;
    conn.busy_timeout(std::time::Duration::from_secs(2)).map_err(error)?;
    Ok(conn)
}

/// 分页读出缺失项的主键，放开读锁再处理正文。
fn next_page(conn: &Connection, cursor: &mut i64, end: i64, sql: &str) -> Result<Vec<(String,String)>, String> {
    let mut stmt = conn.prepare_cached(sql).map_err(error)?;
    let start = *cursor;
    let rows = stmt.query_map(params![start,end], |row| {
        *cursor = row.get(0)?;
        Ok((row.get(1)?, row.get(2)?))
    }).map_err(error)?;
    rows.collect::<Result<Vec<_>,_>>().map_err(error)
}

/// 只反序列化确认缺失的记录，忽略后台已删除项。
fn fetch(conn: &Connection, ids: &[String]) -> Result<Vec<PaperSnapshot>, String> {
    let mut stmt = conn.prepare_cached("SELECT data FROM papers WHERE id=?1 AND deleted_at IS NULL").map_err(error)?;
    let mut papers = Vec::new();
    for id in ids {
        let raw: Option<String> = stmt.query_row([id], |r| r.get(0)).optional().map_err(error)?;
        if let Some(data) = raw {
            let p: PaperSnapshot = serde_json::from_str(&data).map_err(error)?;
            if p.id.as_str() == id && p.deleted_at.is_none() { papers.push(p); }
        }
    }
    Ok(papers)
}

/// 首次分页不追逐后续新增行，增量按主键分批。
fn process(
    dir: &Path, batch: &Batch, catalog: Option<&SharedResearchDb>, cancel: &CancelToken,
    mut visit: impl FnMut(&Connection, &[String], &mut Report) -> Result<(),String>,
) -> Result<Report, String> {
    let db = open_library(dir)?;
    let mut report = Report::default();
    if let Batch::Ids(ids) = batch {
        for chunk in Vec::from_iter(ids.iter().cloned()).chunks(PAGE) {
            if cancel.is_cancelled() { break; }
            report.checked += chunk.len();
            visit(&db, chunk, &mut report)?;
        }
        return Ok(report);
    }
    let (query, table) = if catalog.is_some() { (KEYS, "papers") } else { (MISSING, "attachments") };
    let end = db.query_row(&format!("SELECT coalesce(max(rowid),0) FROM {table}"), [], |r| r.get(0)).map_err(error)?;
    let mut cursor = i64::MIN;
    while !cancel.is_cancelled() && cursor < end {
        let rows = next_page(&db, &mut cursor, end, query)?;
        if rows.is_empty() { break; }
        report.checked += rows.len();
        let ids = missing(catalog, rows)?;
        if !ids.is_empty() { visit(&db, &ids, &mut report)?; }
    }
    Ok(report)
}

/// 用轻量索引跳过已关联题录，同篇多个附件只载入一次。
fn missing(db: Option<&SharedResearchDb>, rows: Vec<(String,String)>) -> Result<Vec<String>,String> {
    if let Some(db) = db { return db.with_db(|d| d.missing_local_ids(&rows)).map_err(error); }
    let ids: HashSet<_> = rows.into_iter().map(|(id,_)| id).collect();
    Ok(ids.into_iter().collect())
}

/// 有未返回的 DOI 查询时暂缓该篇登记。
pub(super) fn register(
    dir: &Path, db: &SharedResearchDb, batch: &Batch, waiting: HashSet<String>, cancel: &CancelToken,
) -> Result<Report, String> {
    process(dir, batch, Some(db), cancel, |main,ids,report| {
        let active:Vec<_>=ids.iter().filter(|id|!waiting.contains(id.as_str())).cloned().collect();
        if active.is_empty() {return Ok(());}
        db.with_db_mut(|d| {
            if cancel.is_cancelled() {return Ok(());}
            let version=version(main)?;
            let papers=fetch(main, &active)?;
            let receipt=d.register_if_current(&papers, ||{
                !cancel.is_cancelled() && still_current(main,version,&active,&papers)
            }).map_err(error)?;
            let receipt=receipt.ok_or("登记期间文献发生变化，正在重新核对")?;
            report.added+=receipt.added;
            Ok(())
        })
    })
}

/// 串行抽字，单个损坏文件不阻塞后续条目。
pub(super) fn index(
    cfg: &Path, dir: &Path, store: &SharedFulltextStore, batch: &Batch, cancel: &CancelToken,
) -> Result<Report, String> {
    process(dir, batch, None, cancel, |main,ids,report| {
        for paper in fetch(main,ids)? {
            for att in &paper.attachments {
                if cancel.is_cancelled() { return Ok(()); }
                match index_saved_attachment(store, paper.id.as_str(), att, cfg, dir, cancel) {
                    Ok(written) => report.added += usize::from(written),
                    Err(_) => report.failures += 1,
                }
            }
        }
        Ok(())
    })
}

/// 跨连接版本只在同一只读连接上比较。
fn version(main:&Connection)->Result<i64,String> {
    main.query_row("PRAGMA data_version",[],|r|r.get(0)).map_err(error)
}

/// 版本变化时仅重读受影响的主键，区分索引写入与实际题录变动。
fn still_current(main:&Connection, before:i64, ids:&[String], papers:&[PaperSnapshot])->bool {
    version(main).is_ok_and(|now|now==before || fetch(main,ids).is_ok_and(|fresh|fresh==papers))
}

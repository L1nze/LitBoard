//! 全文检索 SQL 辅助层：表布局探测、FTS5 候选查询、分批页扫描与 `has_cjk` 惰性回填。

use crate::SearchError;
use crate::storage::unpack_value_ref;
use rusqlite::{Connection, OptionalExtension, params};

/// 只读模式下活文献过滤子句。
pub(crate) const LIVE_PAPER_SQL: &str =
    "EXISTS (SELECT 1 FROM papers p WHERE p.id = paper_id AND p.deleted_at IS NULL)";

/// 表结构列检测结果（兼容旧库无 `attachment_id` 或 `has_cjk` 列）。
pub(crate) struct TableLayout {
    pub attachment_expr: &'static str,
    pub has_cjk: bool,
}

/// 单条扫描行的解包结果。
pub(crate) type ScanRow = (i64, String, String, Vec<String>, Option<i64>);

/// 探测表的 `attachment_id` 与 `has_cjk` 列布局。
pub(crate) fn table_layout(conn: &Connection, table: &str) -> Result<TableLayout, SearchError> {
    let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})"))?;
    let names: Vec<String> = stmt
        .query_map([], |r| r.get::<_, String>(1))?
        .filter_map(Result::ok)
        .collect();
    Ok(TableLayout {
        attachment_expr: if names.iter().any(|n| n == "attachment_id") {
            "attachment_id"
        } else {
            "''"
        },
        has_cjk: names.iter().any(|n| n == "has_cjk"),
    })
}

/// 组装附件与只读活文献过滤 SQL 片段。
pub(crate) fn filter_sql(has_att: bool, read_only: bool, att_expr: &str) -> String {
    let mut sql = String::new();
    if has_att {
        sql.push_str(&format!(" AND {att_expr} = ?2"));
    }
    if read_only {
        sql.push_str(&format!(" AND {LIVE_PAPER_SQL}"));
    }
    sql
}

/// 查询 FTS5 候选 `rowid` 列表。
pub(crate) fn query_fts_rowids(
    conn: &Connection,
    sql: &str,
    fts_expr: &str,
    att_filter: Option<&str>,
) -> Result<Vec<i64>, SearchError> {
    let mut stmt = conn.prepare(sql)?;
    let rows = if let Some(att) = att_filter {
        stmt.query_map(params![fts_expr, att], |r| r.get::<_, i64>(0))?
            .collect::<Result<Vec<_>, _>>()?
    } else {
        stmt.query_map(params![fts_expr], |r| r.get::<_, i64>(0))?
            .collect::<Result<Vec<_>, _>>()?
    };
    Ok(rows)
}

/// 按 `rowid` 读取单条 FTS5 候选页。
pub(crate) fn query_fts_page(
    stmt: &mut rusqlite::Statement<'_>,
    rowid: i64,
    att_filter: Option<&str>,
) -> Result<Option<(String, String, usize, String)>, SearchError> {
    let mapper = |r: &rusqlite::Row<'_>| -> rusqlite::Result<(String, String, usize, String)> {
        let page: i64 = r.get(2)?;
        Ok((r.get(0)?, r.get(1)?, page.max(0) as usize, r.get(3)?))
    };
    let row = if let Some(att) = att_filter {
        stmt.query_row(params![rowid, att], mapper).optional()?
    } else {
        stmt.query_row(params![rowid], mapper).optional()?
    };
    Ok(row)
}

/// 读取一批 `pdf_text` 行并解压页数组。
pub(crate) fn query_scan_batch(
    stmt: &mut rusqlite::Statement<'_>,
    cursor: i64,
    att_filter: Option<&str>,
) -> Result<Vec<ScanRow>, SearchError> {
    let mapper = |r: &rusqlite::Row<'_>| -> rusqlite::Result<ScanRow> {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            unpack_value_ref(r.get_ref(3)?),
            r.get::<_, Option<i64>>(4)?,
        ))
    };
    let out = if let Some(att) = att_filter {
        stmt.query_map(params![cursor, att], mapper)?
            .collect::<Result<Vec<_>, _>>()?
    } else {
        stmt.query_map(params![cursor], mapper)?
            .collect::<Result<Vec<_>, _>>()?
    };
    Ok(out)
}

/// 惰性回填 `has_cjk IS NULL` 的历史行。
pub(crate) fn backfill_has_cjk(conn: &Connection, flags: &[(i64, i64)]) {
    if flags.is_empty() {
        return;
    }
    let Ok(tx) = conn.unchecked_transaction() else {
        return;
    };
    if let Ok(mut stmt) =
        tx.prepare("UPDATE pdf_text SET has_cjk = ?1 WHERE rowid = ?2 AND has_cjk IS NULL")
    {
        for &(rowid, flag) in flags {
            let _ = stmt.execute(params![flag, rowid]);
        }
    }
    let _ = tx.commit();
}

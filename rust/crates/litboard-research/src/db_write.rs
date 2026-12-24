//! 调研题录写入和字段来源维护。

use crate::db_ops::now_ms;
use crate::error::ResearchError;
use crate::models::ResearchWork;
use crate::normalize::{normalize_doi, normalize_title_key};
use rusqlite::{Connection, OptionalExtension, params};

const UPSERT_WORK_SQL: &str = "
INSERT INTO works(id, doi, title, title_norm, year, pubdate, type, source_id, source_name,
    abstract, snippet, page_url, lang, cited_by, is_oa, oa_url, authors_json, refs_json,
    concepts_json, keywords_json, created_at, updated_at)
VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?21)
ON CONFLICT(id) DO UPDATE SET
    doi = CASE WHEN excluded.doi != '' THEN excluded.doi ELSE works.doi END,
    title = CASE WHEN excluded.title != '' THEN excluded.title ELSE works.title END,
    title_norm = CASE WHEN excluded.title != '' THEN excluded.title_norm ELSE works.title_norm END,
    year = COALESCE(excluded.year, works.year),
    pubdate = CASE WHEN excluded.pubdate != '' THEN excluded.pubdate ELSE works.pubdate END,
    type = CASE WHEN excluded.type != '' THEN excluded.type ELSE works.type END,
    source_id = CASE WHEN excluded.source_id != '' THEN excluded.source_id ELSE works.source_id END,
    source_name = CASE WHEN excluded.source_name != '' THEN excluded.source_name ELSE works.source_name END,
    abstract = CASE WHEN length(trim(excluded.abstract)) > length(trim(works.abstract))
        THEN excluded.abstract ELSE works.abstract END,
    snippet = CASE WHEN excluded.snippet != '' THEN excluded.snippet ELSE works.snippet END,
    page_url = CASE WHEN excluded.page_url != '' THEN excluded.page_url ELSE works.page_url END,
    lang = CASE WHEN excluded.lang != '' THEN excluded.lang ELSE works.lang END,
    cited_by = MAX(excluded.cited_by, works.cited_by),
    is_oa = MAX(excluded.is_oa, works.is_oa),
    oa_url = CASE WHEN excluded.oa_url != '' THEN excluded.oa_url ELSE works.oa_url END,
    authors_json = CASE WHEN excluded.authors_json != '[]' THEN excluded.authors_json ELSE works.authors_json END,
    refs_json = CASE WHEN excluded.refs_json != '[]' THEN excluded.refs_json ELSE works.refs_json END,
    concepts_json = CASE WHEN excluded.concepts_json != '[]' THEN excluded.concepts_json ELSE works.concepts_json END,
    keywords_json = CASE WHEN excluded.keywords_json != '[]' THEN excluded.keywords_json ELSE works.keywords_json END,
    updated_at = excluded.updated_at";

/// 读取 `(title, abstract, snippet)` 三元组以判断是否触发 FTS 重建。
pub(crate) fn read_text_triple(
    conn: &Connection,
    id: &str,
) -> Result<Option<(String, String, String)>, ResearchError> {
    Ok(conn
        .query_row("SELECT title, abstract, snippet FROM works WHERE id = ?1", [id], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .optional()?)
}

/// 执行单条文献的 `INSERT ... ON CONFLICT DO UPDATE`。
pub(crate) fn exec_upsert_row(
    conn: &Connection,
    id: &str,
    row: &ResearchWork,
) -> Result<(), ResearchError> {
    let doi = normalize_doi(&row.doi);
    let title_norm = normalize_title_key(&row.title);
    conn.prepare_cached(UPSERT_WORK_SQL)?.execute(
        params![
            id, doi, row.title, title_norm,
            row.year, row.pubdate, row.work_type,
            row.source_id, row.source_name,
            row.abstract_text,
            row.snippet,
            row.page_url,
            row.lang,
            row.cited_by,
            if row.is_oa { 1i64 } else { 0i64 },
            row.oa_url,
            serde_json::to_string(&row.authors)?,
            serde_json::to_string(&row.refs)?,
            serde_json::to_string(&row.concepts)?,
            serde_json::to_string(&row.keywords)?,
            now_ms(),
        ],
    )?;
    save_journal(conn, id, row)
}

/// 更新期刊信息，更换期刊或 ISSN 后不能沿用旧等级。
fn save_journal(conn: &Connection, id: &str, row: &ResearchWork) -> Result<(), ResearchError> {
    if row.source_name.is_empty() && row.issns.is_empty() && row.rank_badge.is_empty() { return Ok(()); }
    conn.execute(
        "INSERT INTO work_journals(work_id,venue,issns_json,rank_badge) VALUES(?1,?2,?3,?4)
         ON CONFLICT(work_id) DO UPDATE SET
             venue=CASE WHEN ?2='' THEN venue ELSE ?2 END,
             issns_json=CASE WHEN ?3<>'[]' THEN ?3 WHEN ?2<>'' AND venue<>?2 THEN '[]' ELSE issns_json END,
             rank_badge=CASE WHEN ?4<>'' THEN ?4
                 WHEN (?2<>'' AND venue<>?2) OR (?3<>'[]' AND issns_json<>?3) THEN ''
                 ELSE rank_badge END",
        params![id,row.source_name,serde_json::to_string(&row.issns)?,row.rank_badge],
    )?;
    Ok(())
}

/// 更新单字段溯源来源。
pub(crate) fn upsert_provenance(
    conn: &Connection,
    id: &str,
    field: &str,
    source: &str,
    now: i64,
) -> Result<(), ResearchError> {
    conn.execute(
        "INSERT INTO field_provenance(work_id, field, source, fetched_at) VALUES(?1, ?2, ?3, ?4)
         ON CONFLICT(work_id, field) DO UPDATE SET source = excluded.source, fetched_at = excluded.fetched_at",
        params![id, field, source, now],
    )?;
    Ok(())
}

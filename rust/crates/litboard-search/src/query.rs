//! 全文检索执行引擎：FTS5 trigram 候选核验、CJK/短词回退扫描、片段生成与命中排序。

use crate::SearchError;
use crate::matcher::{FulltextMatcher, MatchMode, has_cjk_pages};
use crate::query_sql::{
    LIVE_PAPER_SQL, backfill_has_cjk, filter_sql, query_fts_page, query_fts_rowids,
    query_scan_batch, table_layout,
};
use crate::storage::unpack_value_ref;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// FTS5 候选页上限（多取 1 行判断是否截断）。
const PAGE_LIMIT: i64 = 2000;
/// 默认立即生成片段的命中条目上限。
const SNIPPET_LIMIT: usize = 24;
/// 每条命中最多返回的片段数。
const SNIPPETS_PER_HIT: usize = 3;
/// 扫描批大小。
const BATCH_ROWS: i64 = 16;

/// 全文查询选项。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FulltextSearchOptions {
    /// 匹配模式（子串或全词）。
    pub match_mode: MatchMode,
    /// 可选限定单个附件 ID。
    pub attachment_id: Option<String>,
    /// 是否延迟生成片段（稍后经 `fill_snippets` 按需回填）。
    pub defer_snippets: bool,
}

/// 单页高亮片段。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FulltextSnippet {
    /// 0 基页索引。
    pub page: usize,
    /// 带 `⟪...⟫` 高亮标记的片段文本。
    pub text: String,
}

/// 单个 `(paper_id, attachment_id)` 维度的全文命中。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FulltextHit {
    /// 文献 ID。
    pub paper_id: String,
    /// 附件 ID。
    pub attachment_id: String,
    /// 升序去重的 0 基命中页索引列表。
    pub pages: Vec<usize>,
    /// 命中页数。
    pub count: usize,
    /// 片段列表。
    pub snippets: Vec<FulltextSnippet>,
    /// 候选页是否触发 `PAGE_LIMIT` 截断。
    pub truncated: bool,
}

/// 全文搜索完整返回结果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FulltextSearchResult {
    /// 按命中页数降序排列的命中列表。
    pub hits: Vec<FulltextHit>,
    /// 是否发生 FTS5 候选截断。
    pub truncated: bool,
}

/// 执行全文搜索并在未延迟时填充前 24 条命中片段。
pub fn search_fulltext(
    conn: &Connection,
    read_only: bool,
    query: &str,
    options: FulltextSearchOptions,
) -> Result<FulltextSearchResult, SearchError> {
    let Some(matcher) = FulltextMatcher::new(query, options.match_mode) else {
        return Ok(FulltextSearchResult {
            hits: Vec::new(),
            truncated: false,
        });
    };
    let mut groups: BTreeMap<(String, String), BTreeSet<usize>> = BTreeMap::new();
    let att_filter = options.attachment_id.as_deref().filter(|s| !s.is_empty());
    let truncated = if let Some(fts_expr) = matcher.fts_match() {
        search_fts(conn, read_only, fts_expr, att_filter, &matcher, &mut groups)?
    } else {
        search_scan(conn, read_only, att_filter, &matcher, &mut groups)?
    };
    let mut hits = materialize_hits(groups, truncated);
    if !options.defer_snippets {
        let count = hits.len().min(SNIPPET_LIMIT);
        fill_snippets_with_matcher(conn, read_only, &matcher, &mut hits[..count])?;
    }
    Ok(FulltextSearchResult { hits, truncated })
}

/// 按调用方给定查询为命中切片回填片段。
pub fn fill_snippets(
    conn: &Connection,
    read_only: bool,
    query: &str,
    mode: MatchMode,
    hits: &mut [FulltextHit],
) -> Result<(), SearchError> {
    let Some(matcher) = FulltextMatcher::new(query, mode) else {
        return Ok(());
    };
    fill_snippets_with_matcher(conn, read_only, &matcher, hits)
}

/// 经 FTS5 trigram 取候选页并逐页精确核验。
fn search_fts(
    conn: &Connection,
    read_only: bool,
    fts_expr: &str,
    att_filter: Option<&str>,
    matcher: &FulltextMatcher,
    groups: &mut BTreeMap<(String, String), BTreeSet<usize>>,
) -> Result<bool, SearchError> {
    let layout = table_layout(conn, "pdf_fts")?;
    let where_sql = filter_sql(att_filter.is_some(), read_only, layout.attachment_expr);
    let id_sql = format!(
        "SELECT rowid FROM pdf_fts WHERE pdf_fts MATCH ?1{where_sql} LIMIT {}",
        PAGE_LIMIT + 1
    );
    let rowids = query_fts_rowids(conn, &id_sql, fts_expr, att_filter)?;
    let truncated = rowids.len() > PAGE_LIMIT as usize;
    let read_sql = format!(
        "SELECT paper_id, {} AS attachment_id, page, text FROM pdf_fts WHERE rowid = ?1{where_sql}",
        layout.attachment_expr
    );
    let mut read_stmt = conn.prepare(&read_sql)?;
    for &rowid in rowids.iter().take(PAGE_LIMIT as usize) {
        if let Some((paper_id, att_id, page, text)) =
            query_fts_page(&mut read_stmt, rowid, att_filter)?
            && matcher.matches_page(&text)
        {
            groups.entry((paper_id, att_id)).or_default().insert(page);
        }
    }
    Ok(truncated)
}

/// 按 rowid 分批扫描 `pdf_text`（供 CJK 查询与短词回退，含 `has_cjk` 惰性回填）。
fn search_scan(
    conn: &Connection,
    read_only: bool,
    att_filter: Option<&str>,
    matcher: &FulltextMatcher,
    groups: &mut BTreeMap<(String, String), BTreeSet<usize>>,
) -> Result<bool, SearchError> {
    let layout = table_layout(conn, "pdf_text")?;
    let where_sql = filter_sql(att_filter.is_some(), read_only, layout.attachment_expr);
    let cjk_filter = if matcher.is_cjk() && layout.has_cjk {
        " AND (has_cjk IS NULL OR has_cjk = 1)"
    } else {
        ""
    };
    let cjk_col = if layout.has_cjk { "has_cjk" } else { "NULL" };
    let scan_sql = format!(
        "SELECT rowid, paper_id, {} AS attachment_id, pages, {cjk_col}
         FROM pdf_text WHERE rowid > ?1{where_sql}{cjk_filter}
         ORDER BY rowid LIMIT {BATCH_ROWS}",
        layout.attachment_expr
    );
    let mut scan_stmt = conn.prepare(&scan_sql)?;
    let mut cursor = i64::MIN;

    loop {
        let rows = query_scan_batch(&mut scan_stmt, cursor, att_filter)?;
        let count = rows.len() as i64;
        let mut backfill = Vec::new();
        for (rowid, paper_id, att_id, pages, has_cjk_opt) in rows {
            cursor = rowid;
            if !read_only && layout.has_cjk && has_cjk_opt.is_none() {
                backfill.push((rowid, has_cjk_pages(&pages)));
            }
            for (page_idx, text) in pages.iter().enumerate() {
                if matcher.matches_page(text) {
                    groups
                        .entry((paper_id.clone(), att_id.clone()))
                        .or_default()
                        .insert(page_idx);
                }
            }
        }
        backfill_has_cjk(conn, &backfill);
        if count < BATCH_ROWS {
            break;
        }
    }
    Ok(false)
}

/// 为命中列表读取压缩页并生成最多 `SNIPPETS_PER_HIT` 条片段。
fn fill_snippets_with_matcher(
    conn: &Connection,
    read_only: bool,
    matcher: &FulltextMatcher,
    hits: &mut [FulltextHit],
) -> Result<(), SearchError> {
    if hits.is_empty() {
        return Ok(());
    }
    let layout = table_layout(conn, "pdf_text")?;
    let live = if read_only {
        format!(" AND {LIVE_PAPER_SQL}")
    } else {
        String::new()
    };
    let sql = format!(
        "SELECT pages FROM pdf_text WHERE paper_id = ?1 AND {} = ?2{live}",
        layout.attachment_expr
    );
    let mut stmt = conn.prepare(&sql)?;
    for hit in hits {
        hit.snippets.clear();
        let pages: Option<Vec<String>> = stmt
            .query_row(params![hit.paper_id, hit.attachment_id], |r| {
                Ok(unpack_value_ref(r.get_ref(0)?))
            })
            .optional()?;
        let Some(pages) = pages else { continue };
        for &page_idx in &hit.pages {
            let Some(text) = pages.get(page_idx) else { continue };
            if let Some(snippet) = matcher.snippet_for_page(text) {
                hit.snippets.push(FulltextSnippet {
                    page: page_idx,
                    text: snippet,
                });
                if hit.snippets.len() >= SNIPPETS_PER_HIT {
                    break;
                }
            }
        }
    }
    Ok(())
}

/// 将分组结果汇总并按命中页数降序、文献/附件 ID 升序稳定排序。
fn materialize_hits(
    groups: BTreeMap<(String, String), BTreeSet<usize>>,
    truncated: bool,
) -> Vec<FulltextHit> {
    let mut hits: Vec<FulltextHit> = groups
        .into_iter()
        .map(|((paper_id, attachment_id), page_set)| {
            let pages: Vec<usize> = page_set.into_iter().collect();
            let count = pages.len();
            FulltextHit {
                paper_id,
                attachment_id,
                pages,
                count,
                snippets: Vec::new(),
                truncated,
            }
        })
        .collect();
    hits.sort_by(|a, b| {
        b.count
            .cmp(&a.count)
            .then_with(|| a.paper_id.cmp(&b.paper_id))
            .then_with(|| a.attachment_id.cmp(&b.attachment_id))
    });
    hits
}

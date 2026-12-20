//! 调研库内部 SQLite 辅助：行映射、身份解析、FTS 带全文重建与查询子句组装。

use crate::error::ResearchError;
use crate::models::{AuthorEntry, EvidenceProviders, ExtId, ResearchWork, WorkQuery};
use crate::normalize::{
    ext_ids_for_work, generate_local_id, normalize_doi, normalize_ext_value, normalize_title_key,
    openalex_work_id,
};
use rusqlite::{Connection, OptionalExtension, Row, params};

/// 读取当前毫秒时间戳。
pub(crate) fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

/// 将查询行映射为 `ResearchWork`。
pub(crate) fn row_to_work(row: &Row<'_>) -> rusqlite::Result<ResearchWork> {
    let authors_raw: String = row.get("authors_json")?;
    let refs_raw: String = row.get("refs_json")?;
    let concepts_raw: String = row.get("concepts_json")?;
    let keywords_raw: String = row.get("keywords_json")?;
    let abstract_provider: Option<String> = row.get("abstract_provider").ok().flatten();
    let snippet_provider: Option<String> = row.get("snippet_provider").ok().flatten();
    let fulltext_chars: i64 = row.get("fulltext_chars").unwrap_or(0);
    Ok(ResearchWork {
        id: row.get("id")?,
        doi: row.get("doi")?,
        title: row.get("title")?,
        year: row.get("year")?,
        pubdate: row.get("pubdate")?,
        work_type: row.get("type")?,
        source_id: row.get("source_id")?,
        source_name: row.get("source_name")?,
        abstract_text: row.get("abstract")?,
        snippet: row.get("snippet")?,
        page_url: row.get("page_url")?,
        lang: row.get("lang")?,
        cited_by: row.get("cited_by")?,
        is_oa: row.get::<_, i64>("is_oa")? != 0,
        oa_url: row.get("oa_url")?,
        authors: serde_json::from_str::<Vec<AuthorEntry>>(&authors_raw).unwrap_or_default(),
        refs: serde_json::from_str::<Vec<String>>(&refs_raw).unwrap_or_default(),
        concepts: serde_json::from_str::<Vec<String>>(&concepts_raw).unwrap_or_default(),
        keywords: serde_json::from_str::<Vec<String>>(&keywords_raw).unwrap_or_default(),
        extra_ids: Vec::new(),
        evidence_providers: EvidenceProviders { abstract_provider, snippet_provider },
        fulltext_chars: fulltext_chars.max(0) as usize,
    })
}

/// 沿 `merge_log` 解析存活文献 ID（最多 8 跳）。
pub(crate) fn resolve_redirect(conn: &Connection, id: &str) -> Result<String, ResearchError> {
    let mut current = id.to_string();
    for _ in 0..8 {
        let next: Option<String> = conn
            .query_row("SELECT new_id FROM merge_log WHERE old_id = ?1", [&current], |r| r.get(0))
            .optional()?;
        match next {
            Some(target) if target != current => current = target,
            _ => break,
        }
    }
    Ok(current)
}

/// 按 DOI -> 代理键 -> 外部别名 -> 唯一规范化标题顺序解析调研行归属 ID。
pub(crate) fn resolve_work_id(
    conn: &Connection,
    work: &ResearchWork,
    exts: &[ExtId],
) -> Result<String, ResearchError> {
    let doi = normalize_doi(&work.doi);
    if !doi.is_empty()
        && let Some(id) = find_by_doi(conn, &doi)?
    {
        return resolve_redirect(conn, &id);
    }
    let req_id = canonical_requested_id(&work.id);
    if !req_id.is_empty() {
        let target = resolve_redirect(conn, &req_id)?;
        if work_exists(conn, &target)? {
            return Ok(target);
        }
    }
    for ext in exts {
        if ext.kind == "doi" {
            continue;
        }
        let owner: Option<String> = conn
            .query_row(
                "SELECT work_id FROM ext_ids WHERE kind = ?1 AND value = ?2",
                params![ext.kind, ext.value],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(found) = owner {
            let resolved = resolve_redirect(conn, &found)?;
            if compatible_doi(conn, &resolved, &doi)? {
                return Ok(resolved);
            }
        }
    }
    if let Some(title_owner) = find_unique_by_title(conn, &work.title, &doi)? {
        return Ok(title_owner);
    }
    Ok(if !req_id.is_empty() { req_id } else { generate_local_id() })
}

/// 规范化请求中自带的 ID（支持 OpenAlex 链接转 `W...`）。
fn canonical_requested_id(raw: &str) -> String {
    let oa = openalex_work_id(raw);
    if !oa.is_empty() { oa } else { raw.trim().to_string() }
}

/// 通过 DOI 查 `ext_ids` 或 `works.doi`。
fn find_by_doi(conn: &Connection, doi: &str) -> Result<Option<String>, ResearchError> {
    let from_ext: Option<String> = conn
        .query_row("SELECT work_id FROM ext_ids WHERE kind = 'doi' AND value = ?1", [doi], |r| r.get(0))
        .optional()?;
    if from_ext.is_some() {
        return Ok(from_ext);
    }
    Ok(conn.query_row("SELECT id FROM works WHERE doi = ?1 LIMIT 1", [doi], |r| r.get(0)).optional()?)
}

/// 判断目标 ID 是否已在 `works` 表中存在。
fn work_exists(conn: &Connection, id: &str) -> Result<bool, ResearchError> {
    Ok(conn.query_row("SELECT 1 FROM works WHERE id = ?1", [id], |_| Ok(())).optional()?.is_some())
}

/// 确认目标行与新 DOI 不冲突。
fn compatible_doi(conn: &Connection, id: &str, doi: &str) -> Result<bool, ResearchError> {
    if doi.is_empty() {
        return Ok(true);
    }
    let stored: Option<String> =
        conn.query_row("SELECT doi FROM works WHERE id = ?1", [id], |r| r.get(0)).optional()?;
    Ok(stored.as_deref().is_none_or(|d| d.is_empty() || d == doi))
}

/// 按规范化标题匹配唯一且 DOI 兼容的既有条目。
fn find_unique_by_title(
    conn: &Connection,
    title: &str,
    doi: &str,
) -> Result<Option<String>, ResearchError> {
    let norm = normalize_title_key(title);
    if norm.chars().count() < 8 {
        return Ok(None);
    }
    let mut stmt = conn.prepare("SELECT id, doi FROM works WHERE title_norm = ?1 LIMIT 4")?;
    let rows = stmt
        .query_map([norm], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
        .collect::<Result<Vec<_>, _>>()?;
    let matches: Vec<String> = rows
        .into_iter()
        .filter(|(_, d)| doi.is_empty() || d.is_empty() || d == doi)
        .map(|(id, _)| id)
        .collect();
    Ok(if matches.len() == 1 { matches.into_iter().next() } else { None })
}

/// 重建单条文献的 `works_fts` 行，必须联表带出 `works_fulltext.content`。
pub(crate) fn rebuild_fts_with_fulltext(conn: &Connection, work_id: &str) -> Result<(), ResearchError> {
    conn.execute("DELETE FROM works_fts WHERE work_id = ?1", [work_id])?;
    conn.execute(
        "INSERT INTO works_fts(work_id, title, abstract, snippet, fulltext)
         SELECT w.id, w.title, w.abstract, w.snippet, COALESCE(f.content, '')
         FROM works w LEFT JOIN works_fulltext f ON f.work_id = w.id
         WHERE w.id = ?1",
        [work_id],
    )?;
    Ok(())
}

/// 保存外部标识与摘要/片段来源溯源（仅在实际保留的原文发生变化时覆盖对应字段来源）。
pub(crate) fn save_aliases_and_provenance(
    conn: &Connection,
    work_id: &str,
    work: &ResearchWork,
    now: i64,
    abstract_changed: bool,
    snippet_changed: bool,
) -> Result<(), ResearchError> {
    for ext in ext_ids_for_work(work) {
        conn.execute(
            "INSERT OR IGNORE INTO ext_ids(work_id, kind, value) VALUES(?1, ?2, ?3)",
            params![work_id, ext.kind, ext.value],
        )?;
    }
    if abstract_changed
        && let Some(src) = &work.evidence_providers.abstract_provider
        && !work.abstract_text.trim().is_empty()
        && !src.trim().is_empty()
    {
        conn.execute(
            "INSERT OR REPLACE INTO field_provenance(work_id, field, source, fetched_at) VALUES(?1, 'abstract', ?2, ?3)",
            params![work_id, src.trim(), now],
        )?;
    }
    if snippet_changed
        && let Some(src) = &work.evidence_providers.snippet_provider
        && !work.snippet.trim().is_empty()
        && !src.trim().is_empty()
    {
        conn.execute(
            "INSERT OR REPLACE INTO field_provenance(work_id, field, source, fetched_at) VALUES(?1, 'snippet', ?2, ?3)",
            params![work_id, src.trim(), now],
        )?;
    }
    Ok(())
}

/// 构建 `query_works` 的 SQL FROM/WHERE 与绑定参数（支持 DOI、OpenAlex ID、FTS5 与短词 LIKE）。
pub(crate) fn build_query_sql(query: &WorkQuery) -> (String, Vec<String>, Vec<rusqlite::types::Value>) {
    let mut from = "works".to_string();
    let mut clauses = Vec::new();
    let mut values: Vec<rusqlite::types::Value> = Vec::new();
    if let Some(yf) = query.year_from {
        values.push(yf.into());
        clauses.push(format!("works.year >= ?{}", values.len()));
    }
    if let Some(yt) = query.year_to {
        values.push(yt.into());
        clauses.push(format!("works.year <= ?{}", values.len()));
    }
    append_text_filter(&query.q, &mut from, &mut clauses, &mut values);
    (from, clauses, values)
}

/// 按关键词长度与形态追加精确匹配、FTS5 trigram 或 LIKE 过滤条件。
fn append_text_filter(
    raw_q: &str,
    from: &mut String,
    clauses: &mut Vec<String>,
    values: &mut Vec<rusqlite::types::Value>,
) {
    let q = raw_q.trim();
    if q.is_empty() {
        return;
    }
    let doi = normalize_doi(q);
    if !doi.is_empty() {
        values.push(doi.into());
        clauses.push(format!("works.doi = ?{}", values.len()));
        return;
    }
    let oa = openalex_work_id(q);
    if !oa.is_empty() {
        values.push(oa.into());
        clauses.push(format!("works.id = ?{}", values.len()));
        return;
    }
    let mut fts_terms = Vec::new();
    let mut like_terms = Vec::new();
    for token in q.split_whitespace() {
        let bare = token.trim_matches('"');
        if bare.chars().count() >= 3 {
            fts_terms.push(format!("\"{}\"", bare.replace('"', "\"\"")));
        } else if !bare.is_empty() {
            like_terms.push(bare.to_string());
        }
    }
    if !fts_terms.is_empty() {
        *from = "works JOIN works_fts ON works.id = works_fts.work_id".to_string();
        values.push(fts_terms.join(" AND ").into());
        clauses.push(format!("works_fts MATCH ?{}", values.len()));
    }
    for term in like_terms {
        values.push(format!("%{term}%").into());
        let idx = values.len();
        clauses.push(format!(
            "(works.title LIKE ?{idx} OR works.abstract LIKE ?{idx} OR works.snippet LIKE ?{idx} \
             OR EXISTS (SELECT 1 FROM works_fulltext wf WHERE wf.work_id = works.id AND wf.content LIKE ?{idx}))"
        ));
    }
}

/// 按外部种类规范化并查询 `ext_ids`。
pub(crate) fn lookup_ext_id(
    conn: &Connection,
    kind: &str,
    value: &str,
) -> Result<Option<String>, ResearchError> {
    let kind_lc = kind.trim().to_ascii_lowercase();
    let norm = normalize_ext_value(&kind_lc, value);
    if kind_lc.is_empty() || norm.is_empty() {
        return Ok(None);
    }
    let raw: Option<String> = conn
        .query_row(
            "SELECT work_id FROM ext_ids WHERE kind = ?1 AND value = ?2",
            params![kind_lc, norm],
            |r| r.get(0),
        )
        .optional()?;
    match raw {
        Some(id) => Ok(Some(resolve_redirect(conn, &id)?)),
        None => Ok(None),
    }
}

//! 将调研库查询行映射回题录、期刊和证据字段。
use crate::models::{AuthorEntry, EvidenceProviders, ResearchWork};
use rusqlite::Row;

/// 将查询行映射为 `ResearchWork`。
pub(crate) fn row_to_work(row: &Row<'_>) -> rusqlite::Result<ResearchWork> {
    let json = |name: &str| row.get::<_, String>(name);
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
        issns: journal_issns(row)?,
        rank_badge: row.get::<_, Option<String>>("rank_badge")?.unwrap_or_default(),
        abstract_text: row.get("abstract")?,
        snippet: row.get("snippet")?,
        page_url: row.get("page_url")?,
        lang: row.get("lang")?,
        cited_by: row.get("cited_by")?,
        is_oa: row.get::<_, i64>("is_oa")? != 0,
        oa_url: row.get("oa_url")?,
        authors: serde_json::from_str::<Vec<AuthorEntry>>(&json("authors_json")?).unwrap_or_default(),
        refs: serde_json::from_str::<Vec<String>>(&json("refs_json")?).unwrap_or_default(),
        concepts: serde_json::from_str::<Vec<String>>(&json("concepts_json")?).unwrap_or_default(),
        keywords: serde_json::from_str::<Vec<String>>(&json("keywords_json")?).unwrap_or_default(),
        extra_ids: Vec::new(),
        evidence_providers: EvidenceProviders { abstract_provider: row.get("abstract_provider")?, snippet_provider: row.get("snippet_provider")? },
        fulltext_chars: fulltext_chars.max(0) as usize,
    })
}

/// 旧题录缺少期刊侧表时按空列表读取。
fn journal_issns(row:&Row<'_>)->rusqlite::Result<Vec<String>> {
    Ok(row.get::<_,Option<String>>("issns_json")?.and_then(|s|serde_json::from_str(&s).ok()).unwrap_or_default())
}

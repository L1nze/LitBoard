//! 全文搜索的页数、候选截断和索引覆盖状态。
use litboard_model::WorkspaceSnapshot;
use litboard_search::{FulltextHit, FulltextSearchOptions, FulltextStore};
use std::collections::{HashMap, HashSet};

/// 只检索已落库的索引，保留首个命中附件页号。
pub(super) fn search(store: &FulltextStore, ws: &WorkspaceSnapshot, query: &str) -> (HashMap<String, FulltextHit>, String) {
    let Ok(result) = store.search(query, FulltextSearchOptions::default()) else {
        return (HashMap::new(), "全文索引未就绪".into());
    };
    let mut hits: HashMap<String, FulltextHit> = HashMap::new();
    for hit in result.hits {
        hits.entry(hit.paper_id.clone()).and_modify(|first| first.count += hit.count).or_insert(hit);
    }
    let pages: usize = hits.values().map(|hit| hit.count).sum();
    let mut status = format!("全文命中 {} 篇 · {pages} 页", hits.len());
    if result.truncated { status.push_str(" · 候选页已截断，请缩小关键词"); }
    match missing_attachments(store, ws) {
        Some(0) => {}
        Some(n) => status.push_str(&format!(" · {n} 份 PDF/EPUB 未索引")),
        None => status.push_str(" · 索引覆盖未知"),
    }
    (hits, status)
}

/// 按附件身份核对索引，避免不同附件相互抵消。
fn missing_attachments(store: &FulltextStore, ws: &WorkspaceSnapshot) -> Option<usize> {
    let mut stmt = store.connection().prepare(
        "SELECT paper_id, attachment_id FROM pdf_text WHERE IFNULL(method, '') <> 'snapshot'"
    ).ok()?;
    let indexed = stmt.query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))
        .ok()?.collect::<Result<HashSet<_>, _>>().ok()?;
    let mut missing = 0;
    for paper in ws.papers.iter().filter(|p| p.deleted_at.is_none()) {
        let id = paper.id.as_str();
        let attachments = paper.attachments.iter().filter(|a| matches!(a.kind.as_str(), "pdf" | "epub"));
        let mut has_pdf = false;
        for att in attachments {
            has_pdf |= att.kind == "pdf";
            if !indexed.contains(&(id.to_owned(), att.id.as_str().to_owned())) { missing += 1; }
        }
        if !has_pdf && (!paper.pdf_path.is_empty() || !paper.pdf_cloud_name.is_empty() || !paper.pdf_file_name.is_empty())
            && !indexed.contains(&(id.to_owned(), String::new())) { missing += 1; }
    }
    Some(missing)
}

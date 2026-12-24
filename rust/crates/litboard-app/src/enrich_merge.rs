//! 可信题录补丁仅填缺失字段，精确 DOI 可以补全已截断的摘要。
use super::EnrichedMetadata;
use litboard_model::{PaperSnapshot, normalize_doi};

/// 检查已知或疑似截断摘要。
fn clipped(p: &PaperSnapshot) -> bool {
    p.source_meta.get("abstractPreview").and_then(serde_json::Value::as_str) == Some(p.abstract_text.as_str())
        || clipped_ending(&p.abstract_text)
}

/// 识别旧版摘要的省略号标记。
fn clipped_ending(text: &str) -> bool {
    let text = text.trim_end();
    text.ends_with('…') || text.ends_with("...")
}

/// 缺失的被引次数和截断摘要也需补查。
pub fn needs_metadata_enrich(p: &PaperSnapshot) -> bool {
    p.authors.is_empty() || p.abstract_text.trim().is_empty() || p.doi.trim().is_empty()
        || p.venue.trim().is_empty() || p.year.is_none() || p.citations.is_none()
        || (!p.doi.is_empty() && clipped(p))
}

/// 仅精确 DOI 的完整候选可替换截断摘要。
fn can_complete(p: &PaperSnapshot, m: &EnrichedMetadata) -> bool {
    if p.doi.is_empty() || !normalize_doi(&p.doi).eq_ignore_ascii_case(&normalize_doi(&m.doi))
        || !clipped(p) || m.abstract_text.trim().is_empty() || clipped_ending(&m.abstract_text) { return false; }
    if p.source_meta.get("abstractPreview").and_then(serde_json::Value::as_str) == Some(p.abstract_text.as_str()) { return true; }
    let prefix = p.abstract_text.trim_end().trim_end_matches(['…','.']).split_whitespace().collect::<Vec<_>>().join(" ");
    let full = m.abstract_text.split_whitespace().collect::<Vec<_>>().join(" ");
    prefix.chars().count() >= 8 && full.len() > prefix.len() && full.starts_with(&prefix)
}

/// 仅补缺；现有标识冲突则拒绝整个补丁。
pub fn merge_enriched_into_paper(paper: &mut PaperSnapshot, meta: &EnrichedMetadata) -> bool {
    if !paper.doi.is_empty() && !meta.doi.is_empty()
        && !normalize_doi(&paper.doi).eq_ignore_ascii_case(&normalize_doi(&meta.doi)) { return false; }
    let mut changed = false;
    if paper.authors.is_empty() && !meta.authors.is_empty() {
        paper.creators.extend(meta.authors.iter().filter_map(|a| litboard_model::parse_creator_name(a)));
        paper.authors.clone_from(&meta.authors);
        changed = true;
    }
    if paper.year.is_none() && meta.year.is_some() { paper.year = meta.year; changed = true; }
    if paper.citations.is_none() && meta.citations.is_some() {
        paper.citations = meta.citations; paper.citation_source.clone_from(&meta.citation_source); changed = true;
    }
    if can_complete(paper,meta) {
        paper.abstract_text.clone_from(&meta.abstract_text);
        paper.source_meta.remove("abstractPreview");
        changed = true;
    }
    for (dest, value) in [(&mut paper.title, &meta.title), (&mut paper.venue, &meta.venue),
        (&mut paper.doi, &meta.doi), (&mut paper.abstract_text, &meta.abstract_text), (&mut paper.url, &meta.url),
        (&mut paper.volume, &meta.volume), (&mut paper.issue, &meta.issue), (&mut paper.pages, &meta.pages),
        (&mut paper.issn, &meta.issn), (&mut paper.publisher, &meta.publisher), (&mut paper.isbn, &meta.isbn),
        (&mut paper.oa_url, &meta.oa_url), (&mut paper.openalex_id, &meta.openalex_id)] {
        if dest.trim().is_empty() && !value.is_empty() { dest.clone_from(value); changed = true; }
    }
    changed
}

//! MCP 全文检索模式、可见附件分组与代表片段。

use crate::McpError;
use crate::budget::{budget_error, fits_response, offset_of, resolve_offset, result_limit};
use crate::fulltext_page::SearchPage;
use crate::store::McpLibraryStore;
use litboard_protocol::PaperSnapshot;
use litboard_search::{FulltextHit, FulltextMatcher, FulltextSearchResult, FulltextSnippet, MatchMode};
use serde_json::{Value, json};
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

pub(crate) const SNIPPET_GROUPS: usize = 24;
pub(crate) const SNIPPETS_PER_GROUP: usize = 3;

pub(crate) struct HitGroup {
    pub fingerprint: String,
    pub members: Vec<FulltextHit>,
    pub positions: usize,
}

/// 检索后按内容合并，返回可续读的位置窗。
pub fn search_fulltext(store: &dyn McpLibraryStore, args: &Value) -> Result<Value, McpError> {
    let query = args.get("query").and_then(Value::as_str).unwrap_or("").trim();
    let (name, mode) = match_mode(args.get("matchMode"), query)?;
    let offset = resolve_offset(args);
    let position = offset_of(args.get("positionOffset"));
    let mut page = SearchPage::new(query, name, offset, position);
    if !fits_response(&page.value) {
        return Err(budget_error("查询超出字节预算"));
    }
    let ws = store.workspace()?;
    let papers: BTreeMap<_, _> = ws.papers.iter().filter(|p| p.deleted_at.is_none()).map(|p| (p.id.as_str(), p)).collect();
    page.value["coverage"] = coverage(store, &papers)?;
    if query.is_empty() {
        return Ok(page.value);
    }
    let matcher = FulltextMatcher::new(query, mode)
        .ok_or_else(|| McpError::InvalidParams("全文匹配表达式过长".into()))?;
    let (mut groups, matched, truncated) = collect_groups(store, query, mode, &matcher, &papers)?;
    page.set_totals(groups.len(), matched, truncated);
    let limit = result_limit(args, 20);
    for group in groups.iter_mut().skip(offset).take(limit.min(SNIPPET_GROUPS)) {
        fill_snippets(store, &matcher, &mut group.members[0])?;
    }
    page.finish(groups, limit)
}

/// 解析显式模式与短英文整词默认值。
fn match_mode(mode: Option<&Value>, query: &str) -> Result<(&'static str, MatchMode), McpError> {
    match mode.map(Value::as_str) {
        Some(Some("word")) => Ok(("word", MatchMode::Word)),
        Some(Some("substring")) => Ok(("substring", MatchMode::Substring)),
        None | Some(Some("auto")) if (1..=2).contains(&query.len()) && query.bytes().all(|b| b.is_ascii_alphabetic()) => {
            Ok(("word", MatchMode::Word))
        }
        None | Some(Some("auto")) => Ok(("substring", MatchMode::Substring)),
        _ => Err(McpError::InvalidParams("matchMode must be auto, word or substring".into())),
    }
}

/// 统计活文献的索引行与可索引附件。
fn coverage(store: &dyn McpLibraryStore, papers: &BTreeMap<&str, &PaperSnapshot>) -> Result<Value, McpError> {
    let active = papers.keys().copied().collect();
    let attachments = papers
        .values()
        .flat_map(|p| &p.attachments)
        .filter(|a| matches!(a.kind.as_str(), "pdf" | "epub") && !a.path.is_empty())
        .count();
    Ok(json!({"indexed": store.indexed_count(&active)?, "attachments": attachments}))
}

/// 优先使用已有索引候选并按活挂载合并。
fn collect_groups(
    store: &dyn McpLibraryStore,
    query: &str,
    mode: MatchMode,
    matcher: &FulltextMatcher,
    papers: &BTreeMap<&str, &PaperSnapshot>,
) -> Result<(Vec<HitGroup>, usize, bool), McpError> {
    let fts = if matcher.fts_match().is_some() { store.fts_hits(query, mode)? } else { None };
    let FulltextSearchResult { hits, truncated } = match fts {
        Some(result) => result,
        None => scan_hits(store, matcher, papers)?,
    };
    let mut groups = BTreeMap::new();
    let mut matched = 0;
    for hit in hits {
        if let Some(paper) = papers.get(hit.paper_id.as_str()) {
            insert_hit(&mut groups, paper, hit);
            matched += 1;
        }
    }
    let mut grouped: Vec<_> = groups.into_values().collect();
    for group in &mut grouped {
        group.members.sort_by(|a, b| compare_members(a, b, papers));
    }
    grouped.sort_by(|a, b| compare_hits(&a.members[0], &b.members[0]));
    Ok((grouped, matched, truncated))
}

/// 核验没有 FTS 锚点或旧库中的正文。
fn scan_hits(
    store: &dyn McpLibraryStore,
    matcher: &FulltextMatcher,
    papers: &BTreeMap<&str, &PaperSnapshot>,
) -> Result<FulltextSearchResult, McpError> {
    let mut groups: BTreeMap<_, BTreeSet<_>> = BTreeMap::new();
    store.visit_indexed_pages(&mut |(paper_id, attachment_id, pages)| {
        if papers.contains_key(paper_id.as_str()) {
            let matched = pages.iter().enumerate().filter(|(_, text)| matcher.matches_page(text)).map(|(page, _)| page).peekable();
            let mut matched = matched;
            if matched.peek().is_some() {
                groups.entry((paper_id, attachment_id)).or_default().extend(matched);
            }
        }
    })?;
    let hits = groups
        .into_iter()
        .map(|((paper_id, attachment_id), pages)| FulltextHit {
            paper_id,
            attachment_id,
            count: pages.len(),
            pages: pages.into_iter().collect(),
            snippets: Vec::new(),
            truncated: false,
        })
        .collect();
    Ok(FulltextSearchResult { hits, truncated: false })
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum ContentKey {
    Hash(String),
    Mount(String, String),
}

/// 仅以当前挂载自身的有效哈希进行合并。
fn insert_hit(groups: &mut BTreeMap<ContentKey, HitGroup>, paper: &PaperSnapshot, hit: FulltextHit) {
    let fingerprint = paper
        .attachments
        .iter()
        .find(|a| a.id.as_str() == hit.attachment_id)
        .and_then(|a| {
            [Some(a.fingerprint.as_str()), a.cloud_hash.as_deref()]
                .into_iter()
                .flatten()
                .find(|hash| hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
        })
        .unwrap_or_default()
        .to_ascii_lowercase();
    let key = if fingerprint.is_empty() {
        ContentKey::Mount(hit.paper_id.clone(), hit.attachment_id.clone())
    } else {
        ContentKey::Hash(fingerprint.clone())
    };
    let group = groups.entry(key).or_insert_with(|| HitGroup { fingerprint, members: Vec::new(), positions: 0 });
    group.positions += hit.pages.len();
    group.members.push(hit);
}

/// 先按主附件再按命中和标识选代表。
fn compare_members(a: &FulltextHit, b: &FulltextHit, papers: &BTreeMap<&str, &PaperSnapshot>) -> Ordering {
    is_primary(b, papers[b.paper_id.as_str()]).cmp(&is_primary(a, papers[a.paper_id.as_str()])).then_with(|| compare_hits(a, b))
}

/// 判断命中是否来自主 PDF 或 EPUB。
fn is_primary(hit: &FulltextHit, paper: &PaperSnapshot) -> bool {
    paper
        .attachments
        .iter()
        .find(|a| a.kind == "pdf")
        .or_else(|| paper.attachments.iter().find(|a| a.kind == "epub"))
        .is_some_and(|a| a.id.as_str() == hit.attachment_id)
}

/// 排序命中页数和标识。
fn compare_hits(a: &FulltextHit, b: &FulltextHit) -> Ordering {
    b.count.cmp(&a.count).then_with(|| a.paper_id.cmp(&b.paper_id)).then_with(|| a.attachment_id.cmp(&b.attachment_id))
}

/// 仅为当前窗口的代表项生成高亮片段。
fn fill_snippets(store: &dyn McpLibraryStore, matcher: &FulltextMatcher, hit: &mut FulltextHit) -> Result<(), McpError> {
    let Some(pages) = store.indexed_pages(&hit.paper_id, &hit.attachment_id, false)? else {
        return Ok(());
    };
    hit.snippets = hit
        .pages
        .iter()
        .filter_map(|&page| {
            let text = matcher.snippet_for_page(pages.get(page)?)?;
            Some(FulltextSnippet { page, text })
        })
        .take(SNIPPETS_PER_GROUP)
        .collect();
    Ok(())
}

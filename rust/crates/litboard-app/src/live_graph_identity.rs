//! 依据可靠身份查询本地主库种子的真实引用图。

use litboard_model::{PaperSnapshot, WorkspaceSnapshot};
use litboard_net::CancelToken;
use litboard_research::{CitationGraph, GraphBuildOptions, ResearchDb, ResearchWork, build_citation_graph,
    normalize_doi, openalex_work_id};
use std::collections::{HashMap, HashSet};

/// 选择工作区种子并读取调研库真实引用。
pub(super) fn build(ws: &WorkspaceSnapshot, ids: &[String], db: Option<&ResearchDb>, options: GraphBuildOptions) -> CitationGraph {
    let active: HashMap<_,_> = ws.papers.iter().filter(|p| p.deleted_at.is_none()).map(|p| (p.id.as_str(),p)).collect();
    let papers: Vec<_> = ids.iter().filter_map(|id| active.get(id.as_str()).copied()).collect();
    let capped = papers.len().saturating_sub(500);
    let papers = &papers[..papers.len().min(500)];
    let aliases = db.map(|db| resolved_aliases(db, papers)).unwrap_or_default();
    let mut seeds = Vec::new();
    let mut known = Vec::new();
    let mut local = HashMap::new();
    for paper in papers {
        let id = if let Some(id) = canonical(paper, &aliases) {
            known.push(id.clone()); id
        } else { format!("workspace:{}",paper.id.as_str()) };
        seeds.push(id.clone());
        local.entry(id.clone()).or_insert_with(|| paper_work(paper, id));
    }
    let selected = db.filter(|_| !known.is_empty()).and_then(|db| db.graph_selection(&known, options.depth, options.max_nodes, &CancelToken::new()).ok());
    let omitted = selected.as_ref().map_or(0, |s| s.expansion_omitted) + capped;
    if let Some(selection) = selected { merge_verified(&mut local, selection.works); }
    let mut graph = build_citation_graph(&seeds, &local, options);
    graph.meta.hidden_nodes += omitted;
    graph.meta.total_nodes += omitted;
    graph
}

/// 仅纳入两端均由调研库解析的引用。
fn merge_verified(local: &mut HashMap<String,ResearchWork>, mut works: HashMap<String,ResearchWork>) {
    let verified: HashSet<_> = works.keys().cloned().collect();
    for work in works.values_mut() { work.refs.retain(|id| verified.contains(id)); }
    local.extend(works);
}

/// 仅使用本地登记 ID、显式调研 ID、DOI、OpenAlex ID。
fn keys(p: &PaperSnapshot) -> Vec<String> {
    let mut keys = vec![format!("local:{}",p.id.as_str())];
    keys.extend(p.research_ids.iter().filter(|id| !id.trim().is_empty()).cloned());
    let doi = normalize_doi(&p.doi);
    if !doi.is_empty() { keys.push(doi); }
    let oa = openalex_work_id(&p.openalex_id);
    if !oa.is_empty() { keys.push(oa); }
    keys
}

/// 通过调研库身份索引批量解析别名。
fn resolved_aliases(db: &ResearchDb, papers: &[&PaperSnapshot]) -> HashMap<String,String> {
    let mut seen = HashSet::new();
    let keys: Vec<_> = papers.iter().flat_map(|p| keys(p)).filter(|id| seen.insert(id.clone())).collect();
    keys.chunks(500).filter_map(|chunk| db.graph_selection(chunk,0,500,&CancelToken::new()).ok())
        .flat_map(|s| s.resolved).collect()
}

/// 矛盾身份不能作为引用来源。
fn canonical(p: &PaperSnapshot, aliases: &HashMap<String,String>) -> Option<String> {
    let keys = keys(p);
    let mut found = keys.iter().filter_map(|key| aliases.get(key));
    let first = found.next()?;
    found.all(|id| id==first).then(|| first.clone())
}

/// 主库题录没有参考文献，保留为孤立节点。
fn paper_work(p: &PaperSnapshot, id: String) -> ResearchWork {
    ResearchWork { id, title:p.title.clone(), year:p.year.and_then(|year| year.try_into().ok()),
        cited_by:p.citations.unwrap_or_default(), ..Default::default() }
}

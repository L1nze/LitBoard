//! 为显式种子和直接邻接读取稳定、最小化的调研库图快照。

#[path = "graph_query_identity.rs"]
mod identity;
#[path = "graph_query_neighbors.rs"]
mod neighbors;
use crate::{ResearchDb, ResearchError, ResearchWork};
use identity::GraphIdentity;
use litboard_net::CancelToken;
pub use neighbors::{GraphNeighborLinks, GraphNeighbors};
use rusqlite::{Connection, OptionalExtension};
use std::collections::{HashMap, HashSet};

/// 图分析的单次显式选中 ID 上限（与现有图计算上限一致）。
pub const MAX_GRAPH_IDS: usize = 500;

/// 图中的实际种子、已解析标识和最小化题录。
pub struct GraphSelection {
    /// 去重后的存活种子 ID。
    pub seeds: Vec<String>,
    /// 请求 ID 与真实存活 ID 的对应。
    pub resolved: Vec<(String, String)>,
    /// 不存在的请求 ID。
    pub missing: Vec<String>,
    /// 选中及扩展节点，仅含引文图所需元数据。
    pub works: HashMap<String, ResearchWork>,
    /// 因扩展预算被省略的、已知库内直接候选数。
    pub expansion_omitted: usize,
}

impl ResearchDb {
    /// 直接解析选中 ID，再从其引用前沿按预算扩展，不使用全文检索分页。
    pub fn graph_selection(
        &self,
        ids: &[String],
        depth: usize,
        limit: usize,
        cancel: &CancelToken,
    ) -> Result<GraphSelection, ResearchError> {
        check_ids(ids)?;
        check(cancel)?;
        let tx = self.connection().unchecked_transaction()?;
        let identity = GraphIdentity::load(&tx, cancel)?;
        let mut selected = select(&tx, &identity, ids, cancel)?;
        expand(
            &tx,
            &identity,
            &mut selected,
            depth.min(3),
            limit.clamp(10, MAX_GRAPH_IDS),
            cancel,
        )?;
        tx.commit()?;
        Ok(selected)
    }
}

/// 验证显式种子列表的范围及合法性。
fn check_ids(ids: &[String]) -> Result<(), ResearchError> {
    if ids.is_empty()
        || ids.len() > MAX_GRAPH_IDS
        || ids
            .iter()
            .any(|id| id.trim().is_empty() || id.len() > 256 || id == "*")
    {
        return Err(ResearchError::InvalidInput(
            "须明确选择 1–500 个有效图谱文献 ID".into(),
        ));
    }
    Ok(())
}

/// 将取消令牌错误转换为调研操作错误。
fn check(cancel: &CancelToken) -> Result<(), ResearchError> {
    cancel
        .check()
        .map_err(|_| ResearchError::InvalidInput("引文图操作已取消".into()))
}

/// 按请求次序去重并读取实际种子。
fn select(
    conn: &Connection,
    identity: &GraphIdentity,
    requested: &[String],
    cancel: &CancelToken,
) -> Result<GraphSelection, ResearchError> {
    let mut selected = GraphSelection {
        seeds: Vec::new(),
        resolved: Vec::new(),
        missing: Vec::new(),
        works: HashMap::new(),
        expansion_omitted: 0,
    };
    let mut seen = HashSet::new();
    for raw in requested {
        check(cancel)?;
        if seen.insert(raw.as_str()) {
            select_seed(conn, identity, &mut selected, raw)?;
        }
    }
    Ok(selected)
}

/// 解析单个种子，记录别名与缺失项并保留孤立节点。
fn select_seed(
    conn: &Connection,
    identity: &GraphIdentity,
    selected: &mut GraphSelection,
    raw: &str,
) -> Result<(), ResearchError> {
    let Some(id) = identity.resolve(raw) else {
        selected.missing.push(raw.to_owned());
        return Ok(());
    };
    if !selected.works.contains_key(id) {
        let Some(work) = read_work(conn, id, identity, true)? else {
            selected.missing.push(raw.to_owned());
            return Ok(());
        };
        selected.seeds.push(id.to_owned());
        selected.works.insert(id.to_owned(), work);
    }
    selected.resolved.push((raw.to_owned(), id.to_owned()));
    Ok(())
}

/// 扩展按前沿共引次数排序，与图构建器使用同一候选优先级。
fn expand(
    conn: &Connection,
    identity: &GraphIdentity,
    selected: &mut GraphSelection,
    depth: usize,
    limit: usize,
    cancel: &CancelToken,
) -> Result<(), ResearchError> {
    let mut frontier = selected.seeds.clone();
    for _ in 0..depth {
        check(cancel)?;
        if frontier.is_empty() {
            break;
        }
        extend_frontier(conn, identity, selected, &mut frontier, limit, cancel)?;
        if selected.works.len() >= limit {
            break;
        }
    }
    Ok(())
}

/// 加载一跳候选并计算超出扩展预算的数量。
fn extend_frontier(
    conn: &Connection,
    identity: &GraphIdentity,
    selected: &mut GraphSelection,
    frontier: &mut Vec<String>,
    limit: usize,
    cancel: &CancelToken,
) -> Result<(), ResearchError> {
    let candidates = frontier_candidates(frontier, &selected.works, identity);
    let budget = limit.saturating_sub(selected.works.len());
    selected.expansion_omitted += candidates.len().saturating_sub(budget);
    frontier.clear();
    for id in candidates.into_iter().take(budget) {
        check(cancel)?;
        if let Some(work) = read_work(conn, &id, identity, true)? {
            frontier.push(id.clone());
            selected.works.insert(id, work);
        }
    }
    Ok(())
}

/// 统计前沿共引频次并按稳定次序排列候选。
fn frontier_candidates(
    frontier: &[String],
    works: &HashMap<String, ResearchWork>,
    identity: &GraphIdentity,
) -> Vec<String> {
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for id in frontier {
        for reference in &works[id].refs {
            if !works.contains_key(reference) && identity.contains(reference) {
                *counts.entry(reference).or_default() += 1;
            }
        }
    }
    let mut candidates: Vec<_> = counts.into_iter().collect();
    candidates.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
    candidates
        .into_iter()
        .map(|(id, _)| id.to_owned())
        .collect()
}

/// 仅选取安全的展示字段和边，绝不读取全文、链接、凭据或原始外部响应。
fn read_work(
    conn: &Connection,
    id: &str,
    identity: &GraphIdentity,
    detailed: bool,
) -> Result<Option<ResearchWork>, ResearchError> {
    let sql = if detailed {
        "SELECT id,substr(title,1,500),year,cited_by,substr(source_name,1,200),authors_json,substr(abstract,1,4000),refs_json FROM works WHERE id=?1"
    } else {
        "SELECT id,substr(title,1,500),year,cited_by,substr(source_name,1,200),authors_json,'','[]' FROM works WHERE id=?1"
    };
    let row = conn.query_row(sql, [id], graph_row).optional()?;
    Ok(row.map(|(mut work, authors, refs)| {
        work.authors = serde_json::from_str(&authors).unwrap_or_default();
        work.authors.truncate(10);
        for author in &mut work.authors {
            author.name = author.name.chars().take(200).collect();
            author.orcid = None;
        }
        work.refs = references(&refs, identity, &work.id);
        work
    }))
}

/// 将图查询的投影列读取为题录及待解析 JSON。
fn graph_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<(ResearchWork, String, String)> {
    Ok((
        ResearchWork {
            id: r.get(0)?,
            title: r.get(1)?,
            year: r.get(2)?,
            cited_by: r.get::<_, Option<i64>>(3)?.unwrap_or_default(),
            source_name: r.get::<_, Option<String>>(4)?.unwrap_or_default(),
            abstract_text: r.get::<_, Option<String>>(6)?.unwrap_or_default(),
            ..Default::default()
        },
        r.get::<_, Option<String>>(5)?.unwrap_or_default(),
        r.get::<_, Option<String>>(7)?.unwrap_or_default(),
    ))
}

/// 统一引用别名，去掉自环和重复边；库外标识保留用于邻接计数。
fn references(raw: &str, identity: &GraphIdentity, id: &str) -> Vec<String> {
    let raw: Vec<String> = serde_json::from_str(raw).unwrap_or_default();
    let mut seen = HashSet::new();
    raw.into_iter()
        .map(|raw| {
            identity
                .resolve(&raw)
                .map(str::to_owned)
                .unwrap_or_else(|| identity::external_key(&raw))
        })
        .filter(|r| !r.is_empty() && r != id && seen.insert(r.clone()))
        .collect()
}

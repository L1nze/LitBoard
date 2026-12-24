//! 从直接引用快照计算指定种子的前驱、后继和库外引用数。

use super::{
    CancelToken, GraphIdentity, GraphSelection, ResearchDb, ResearchError, ResearchWork, check,
    check_ids, read_work, references, select,
};
use std::collections::{HashMap, HashSet};

/// 单篇文献的直接邻接，规范 ID 已去重。
pub struct GraphNeighborLinks {
    /// 存活种子 ID。
    pub work_id: String,
    /// 施引论文（入边）。
    pub incoming: Vec<String>,
    /// 被引论文（出边）。
    pub outgoing: Vec<String>,
    /// 该文献引用但库中未存储的唯一标识数。
    pub external_out: usize,
    /// 库内存在但未纳入所选范围的出边数。
    pub outside_selection: usize,
}

/// 指定文献的邻接及所需的局部题录元数据。
pub struct GraphNeighbors {
    /// 直接读回的种子及身份映射。
    pub selection: GraphSelection,
    /// 每个种子的邻接。
    pub links: Vec<GraphNeighborLinks>,
    /// 全部种子的入边去重集合。
    pub incoming: Vec<String>,
    /// 全部种子的出边去重集合。
    pub outgoing: Vec<String>,
    /// 全部种子引用的库外标识去重数量。
    pub external_out: usize,
    /// 全部种子指向库内但不在所选范围的唯一标识数量。
    pub outside_selection: usize,
    /// 邻近文献的精简题录（每方向优先被引最多的 30 篇）。
    pub metadata: HashMap<String, ResearchWork>,
}

impl ResearchDb {
    /// 所选诱导邻接或整个本地库的直接邻接，无需先建立图槽。
    pub fn graph_neighbors(
        &self,
        ids: &[String],
        selected_only: bool,
        cancel: &CancelToken,
    ) -> Result<GraphNeighbors, ResearchError> {
        check_ids(ids)?;
        check(cancel)?;
        let tx = self.connection().unchecked_transaction()?;
        let identity = GraphIdentity::load(&tx, cancel)?;
        let selected = select(&tx, &identity, ids, cancel)?;
        let incoming = if selected_only {
            selected_incoming(&selected)
        } else {
            library_incoming(&tx, &identity, &selected, cancel)?
        };
        let result = assemble_neighbors(&tx, &identity, selected, incoming, selected_only, cancel)?;
        tx.commit()?;
        Ok(result)
    }
}

/// 汇总逐种子邻接、排名与局部题录。
fn assemble_neighbors(
    conn: &rusqlite::Connection,
    identity: &GraphIdentity,
    selected: GraphSelection,
    incoming: HashMap<String, Vec<String>>,
    selected_only: bool,
    cancel: &CancelToken,
) -> Result<GraphNeighbors, ResearchError> {
    let (links, external_out, outside_selection) =
        make_links(&selected, identity, incoming, selected_only);
    let incoming = identity.rank_ids(links.iter().flat_map(|link| link.incoming.iter().cloned()));
    let outgoing = identity.rank_ids(links.iter().flat_map(|link| link.outgoing.iter().cloned()));
    let metadata = load_metadata(
        conn, identity, &selected, &links, &incoming, &outgoing, cancel,
    )?;
    Ok(GraphNeighbors {
        selection: selected,
        links,
        incoming,
        outgoing,
        external_out,
        outside_selection,
        metadata,
    })
}

/// 计算所选诱导图中的入边。
fn selected_incoming(selected: &GraphSelection) -> HashMap<String, Vec<String>> {
    let mut incoming: HashMap<String, Vec<String>> = HashMap::new();
    for id in &selected.seeds {
        for target in &selected.works[id].refs {
            if selected.works.contains_key(target) {
                incoming.entry(target.clone()).or_default().push(id.clone());
            }
        }
    }
    incoming
}

/// 全库只扫描轻量引用列，选中无引用论文仍由显式题录读取保留。
fn library_incoming(
    conn: &rusqlite::Connection,
    identity: &GraphIdentity,
    selected: &GraphSelection,
    cancel: &CancelToken,
) -> Result<HashMap<String, Vec<String>>, ResearchError> {
    let mut incoming: HashMap<String, Vec<String>> = HashMap::new();
    if selected.seeds.is_empty() {
        return Ok(incoming);
    }
    let mut stmt = conn.prepare("SELECT id,refs_json FROM works WHERE refs_json != '[]'")?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        check(cancel)?;
        let id: String = row.get(0)?;
        let raw: String = row.get(1)?;
        for target in references(&raw, identity, &id) {
            if selected.works.contains_key(&target) {
                incoming.entry(target).or_default().push(id.clone());
            }
        }
    }
    Ok(incoming)
}

/// 逐种子计数并按全局集合去重库外及选区外邻居。
fn make_links(
    selected: &GraphSelection,
    identity: &GraphIdentity,
    mut incoming: HashMap<String, Vec<String>>,
    selected_only: bool,
) -> (Vec<GraphNeighborLinks>, usize, usize) {
    let mut external = HashSet::new();
    let mut outside = HashSet::new();
    let mut links = Vec::new();
    for id in &selected.seeds {
        links.push(seed_links(
            selected,
            identity,
            id,
            incoming.remove(id).unwrap_or_default(),
            selected_only,
            &mut external,
            &mut outside,
        ));
    }
    (links, external.len(), outside.len())
}

/// 区分指定种子的库外、选区外及图内出边。
fn seed_links<'a>(
    selected: &'a GraphSelection,
    identity: &GraphIdentity,
    id: &str,
    incoming: Vec<String>,
    selected_only: bool,
    external: &mut HashSet<&'a str>,
    outside: &mut HashSet<&'a String>,
) -> GraphNeighborLinks {
    let mut outgoing = Vec::new();
    let (mut external_out, mut outside_selection) = (0, 0);
    for target in &selected.works[id].refs {
        if !identity.contains(target) {
            external_out += 1;
            external.insert(target.as_str());
        } else if selected_only && !selected.works.contains_key(target) {
            outside_selection += 1;
            outside.insert(target);
        } else {
            outgoing.push(target.clone());
        }
    }
    GraphNeighborLinks {
        work_id: id.to_owned(),
        incoming: identity.rank_ids(incoming),
        outgoing: identity.rank_ids(outgoing),
        external_out,
        outside_selection,
    }
}

/// 仅加载可能展示的邻居标题等字段，不读取全文或网络地址。
fn load_metadata(
    conn: &rusqlite::Connection,
    identity: &GraphIdentity,
    selected: &GraphSelection,
    links: &[GraphNeighborLinks],
    incoming: &[String],
    outgoing: &[String],
    cancel: &CancelToken,
) -> Result<HashMap<String, ResearchWork>, ResearchError> {
    let ids = metadata_ids(links, incoming, outgoing);
    let mut metadata = HashMap::new();
    for id in ids {
        check(cancel)?;
        if !selected.works.contains_key(id)
            && let Some(work) = read_work(conn, id, identity, false)?
        {
            metadata.insert(id.to_owned(), work);
        }
    }
    Ok(metadata)
}

/// 汇集总表和逐篇方向前 30 项需要展示的 ID。
fn metadata_ids<'a>(
    links: &'a [GraphNeighborLinks],
    incoming: &'a [String],
    outgoing: &'a [String],
) -> HashSet<&'a str> {
    let mut ids: HashSet<&str> = incoming
        .iter()
        .take(30)
        .chain(outgoing.iter().take(30))
        .map(String::as_str)
        .collect();
    for link in links {
        ids.extend(
            link.incoming
                .iter()
                .take(30)
                .chain(link.outgoing.iter().take(30))
                .map(String::as_str),
        );
    }
    ids
}

//! 期刊身份归一化与跨文献去重，ISSN 优先、唯一刊名兜底。

use crate::ResearchWork;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(super) struct JournalRef {
    pub issns: Vec<String>,
    pub names: Vec<String>,
}

impl JournalRef {
    /// 从文献提取期刊名称及去重规范 ISSN。
    fn from_work(work: &ResearchWork) -> Self {
        let mut issns = Vec::new();
        for raw in &work.issns {
            if let Some(code) = normalize_issn(raw)
                && !issns.contains(&code)
            {
                issns.push(code);
            }
        }
        let name = work.source_name.trim();
        Self {
            issns,
            names: if name.is_empty() {
                Vec::new()
            } else {
                vec![name.into()]
            },
        }
    }

    /// 获取期刊的首选刊名。
    pub(super) fn name(&self) -> Option<&str> {
        self.names.first().map(String::as_str)
    }

    /// 从期刊 ISSN 和规范刊名生成缓存键。
    pub(super) fn keys(&self) -> Vec<String> {
        let mut keys: Vec<_> = self.issns.iter().map(|id| format!("issn:{id}")).collect();
        keys.extend(
            self.names
                .iter()
                .map(|name| format!("name:{}", normalize_name(name))),
        );
        keys
    }

    /// 判断期刊是否缺少编号和刊名。
    pub(super) fn is_empty(&self) -> bool {
        self.issns.is_empty() && self.names.is_empty()
    }

    /// 合并不同题录中同一期刊的去重身份信息。
    fn merge(&mut self, other: Self) {
        for issn in other.issns {
            if !self.issns.contains(&issn) {
                self.issns.push(issn);
            }
        }
        for name in other.names {
            let norm = normalize_name(&name);
            if !self.names.iter().any(|old| normalize_name(old) == norm) {
                self.names.push(name);
            }
        }
    }
}

/// ISSN 格式与旧版一致，保留末位 X，拒绝非法字符及连字符位置。
pub(super) fn normalize_issn(raw: &str) -> Option<String> {
    let cleaned: String = raw
        .chars()
        .filter(|ch| !ch.is_whitespace())
        .collect::<String>()
        .to_ascii_uppercase();
    let bytes = cleaned.as_bytes();
    let compact = match bytes.len() {
        8 => cleaned,
        9 if bytes[4] == b'-' => format!("{}{}", &cleaned[..4], &cleaned[5..]),
        _ => return None,
    };
    let bytes = compact.as_bytes();
    if !bytes[..7].iter().all(u8::is_ascii_digit)
        || !(bytes[7].is_ascii_digit() || bytes[7] == b'X')
    {
        return None;
    }
    Some(format!("{}-{}", &compact[..4], &compact[4..]))
}

/// 折叠刊名空白并统一大小写。
pub(super) fn normalize_name(name: &str) -> String {
    name.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

pub(super) struct JournalGroup {
    pub reference: JournalRef,
    pub works: Vec<usize>,
}

/// 首先合并有交集的 ISSN，再把无 ISSN 文献连接到唯一同名期刊。
pub(super) fn group_works(works: &[ResearchWork]) -> Vec<JournalGroup> {
    let refs: Vec<_> = works.iter().map(JournalRef::from_work).collect();
    let mut sets = Groups::new(refs.len());
    let mut issns = HashMap::new();
    for (idx, reference) in refs.iter().enumerate() {
        for issn in &reference.issns {
            if let Some(prev) = issns.insert(issn, idx) {
                sets.join(idx, prev);
            }
        }
    }
    link_names(&refs, &mut sets);
    let mut groups = BTreeMap::new();
    for (idx, reference) in refs.into_iter().enumerate() {
        if reference.is_empty() {
            continue;
        }
        let entry = groups
            .entry(sets.root(idx))
            .or_insert_with(|| JournalGroup {
                reference: JournalRef::default(),
                works: Vec::new(),
            });
        entry.reference.merge(reference);
        entry.works.push(idx);
    }
    groups.into_values().collect()
}

/// 按刊名为无 ISSN 文献关联唯一期刊或归组。
fn link_names(refs: &[JournalRef], sets: &mut Groups) {
    let mut named: HashMap<String, HashSet<usize>> = HashMap::new();
    for (idx, reference) in refs.iter().enumerate().filter(|(_, r)| !r.issns.is_empty()) {
        for name in &reference.names {
            named
                .entry(normalize_name(name))
                .or_default()
                .insert(sets.root(idx));
        }
    }
    let mut nameless_issn = HashMap::new();
    for (idx, reference) in refs.iter().enumerate().filter(|(_, r)| r.issns.is_empty()) {
        let Some(name) = reference.name().map(normalize_name) else {
            continue;
        };
        if let Some(roots) = named.get(&name)
            && roots.len() == 1
        {
            sets.join(idx, *roots.iter().next().unwrap());
        } else if let Some(previous) = nameless_issn.insert(name, idx) {
            sets.join(idx, previous);
        }
    }
}

/// 按首次文献位置稳定排列；路径压缩避免重复查找长链。
struct Groups(Vec<usize>);
impl Groups {
    /// 初始化每篇文献独立的期刊并查集。
    fn new(n: usize) -> Self {
        Self((0..n).collect())
    }
    /// 查找期刊分组根节点并压缩路径。
    fn root(&mut self, mut idx: usize) -> usize {
        while self.0[idx] != idx {
            self.0[idx] = self.0[self.0[idx]];
            idx = self.0[idx];
        }
        idx
    }
    /// 将两个期刊分组按最早文献位置合并。
    fn join(&mut self, a: usize, b: usize) {
        let (a, b) = (self.root(a), self.root(b));
        self.0[a.max(b)] = a.min(b);
    }
}

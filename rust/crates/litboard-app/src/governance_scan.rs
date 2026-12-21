//! 文献库治理扫描、作者变体聚类、相关文献投影与 Excel 兼容 CSV 导出算法。

use litboard_core::{completeness_score, normalize_title_key, paper_pdf_fingerprints};
use litboard_model::{PaperSnapshot, WorkspaceSnapshot, normalize_doi};
use litboard_types::PaperId;
use litboard_ui::{
    AuthorGroupView, AuthorVariantItem, DedupeGroupView, DedupePaperItem, RelatedPaperView,
};
use std::collections::{BTreeMap, HashMap};

/// 简单并查集，用于查重与作者变体传递聚类。
struct UnionFind(Vec<usize>);

impl UnionFind {
    /// 初始化 `n` 个单元素集合。
    fn new(n: usize) -> Self {
        Self((0..n).collect())
    }

    /// 路径压缩查找根节点。
    fn find(&mut self, mut x: usize) -> usize {
        while self.0[x] != x {
            self.0[x] = self.0[self.0[x]];
            x = self.0[x];
        }
        x
    }

    /// 合并两个元素所在集合。
    fn union(&mut self, a: usize, b: usize) {
        let (ra, rb) = (self.find(a), self.find(b));
        if ra != rb {
            self.0[rb] = ra;
        }
    }
}

/// 调用 `litboard-core` 查重逻辑按 PDF 指纹 / DOI / 规范化标题+年份扫描疑似重复分组。
pub(crate) fn scan_dedupe_groups(ws: &WorkspaceSnapshot) -> Vec<DedupeGroupView> {
    let active: Vec<&PaperSnapshot> = ws.papers.iter().filter(|p| p.deleted_at.is_none()).collect();
    let mut uf = UnionFind::new(active.len());
    let mut reasons = vec![String::new(); active.len()];
    let mut by_fp: HashMap<String, usize> = HashMap::new();
    let mut by_doi: HashMap<String, usize> = HashMap::new();
    let mut by_title_yr: HashMap<(String, Option<i64>), usize> = HashMap::new();
    for (idx, p) in active.iter().enumerate() {
        for fp in paper_pdf_fingerprints(p) {
            link_key(&mut uf, &mut reasons, &mut by_fp, fp, idx, "PDF 指纹");
        }
        let doi = normalize_doi(&p.doi).to_ascii_lowercase();
        if !doi.is_empty() {
            link_key(&mut uf, &mut reasons, &mut by_doi, doi, idx, "DOI");
        }
        let tk = normalize_title_key(&p.title);
        if !tk.is_empty() {
            link_key(&mut uf, &mut reasons, &mut by_title_yr, (tk, p.year), idx, "标题+年份");
        }
    }
    collect_dedupe_views(ws, &active, &mut uf, &reasons)
}

/// 登记索引键并在命中已有条目时合并分组并记录依据。
fn link_key<K: Eq + std::hash::Hash>(
    uf: &mut UnionFind,
    reasons: &mut [String],
    map: &mut HashMap<K, usize>,
    key: K,
    idx: usize,
    label: &str,
) {
    if let Some(&prev) = map.get(&key) {
        uf.union(prev, idx);
        if reasons[prev].is_empty() {
            reasons[prev] = label.to_owned();
        }
        if reasons[idx].is_empty() {
            reasons[idx] = label.to_owned();
        }
    } else {
        map.insert(key, idx);
    }
}

/// 将并查集连通块投影为按完整度降序排列的查重分组视图。
fn collect_dedupe_views(
    ws: &WorkspaceSnapshot,
    active: &[&PaperSnapshot],
    uf: &mut UnionFind,
    reasons: &[String],
) -> Vec<DedupeGroupView> {
    let mut buckets: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for idx in 0..active.len() {
        buckets.entry(uf.find(idx)).or_default().push(idx);
    }
    let mut groups = Vec::new();
    for (root, members) in buckets {
        if members.len() < 2 {
            continue;
        }
        let reason = members.iter().find_map(|&i| (!reasons[i].is_empty()).then(|| reasons[i].clone()))
            .unwrap_or_else(|| "相似条目".into());
        let mut items: Vec<DedupePaperItem> = members.iter().map(|&i| to_dedupe_item(ws, active[i])).collect();
        items.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.id.cmp(&b.id)));
        let keep_id = items[0].id.clone();
        groups.push(DedupeGroupView { group_key: format!("dup_{root}"), reason, keep_id, items });
    }
    groups
}

/// 构造单篇查重候选文献投影。
fn to_dedupe_item(ws: &WorkspaceSnapshot, p: &PaperSnapshot) -> DedupePaperItem {
    let ind_notes = ws.notes.iter().filter(|n| n.deleted_at.is_none() && n.paper_id == p.id.as_str()).count();
    let has_pdf = !p.pdf_path.is_empty() || p.attachments.iter().any(|a| a.kind == "pdf");
    DedupePaperItem {
        id: p.id.clone(),
        title: p.title.clone(),
        authors: p.authors.join(", "),
        year: p.year,
        doi: p.doi.clone(),
        score: completeness_score(p),
        has_pdf,
        tag_count: p.tags.len(),
        note_count: ind_notes + p.pdf_annotations.len() + usize::from(!p.notes.trim().is_empty()),
    }
}

/// 扫描全库作者写法变体（大小写、姓名顺序、首字母缩写差异）并按频次聚类。
pub(crate) fn scan_author_groups(ws: &WorkspaceSnapshot) -> Vec<AuthorGroupView> {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for p in ws.papers.iter().filter(|p| p.deleted_at.is_none()) {
        for raw in &p.authors {
            let trimmed = raw.trim();
            if !trimmed.is_empty() {
                *counts.entry(trimmed.to_owned()).or_insert(0) += 1;
            }
        }
    }
    let entries: Vec<(String, usize, (String, String))> = counts
        .into_iter()
        .map(|(name, cnt)| {
            let parsed = parse_author_parts(&name);
            (name, cnt, parsed)
        })
        .collect();
    let mut by_family: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (idx, (_, _, (fam, _))) in entries.iter().enumerate() {
        if !fam.is_empty() {
            by_family.entry(fam.clone()).or_default().push(idx);
        }
    }
    build_author_group_views(&entries, by_family)
}

/// 对同姓氏桶内作者执行精确/首字母缩写聚类并生成视图分组。
fn build_author_group_views(
    entries: &[(String, usize, (String, String))],
    by_family: BTreeMap<String, Vec<usize>>,
) -> Vec<AuthorGroupView> {
    let mut groups = Vec::new();
    for (fam, indices) in by_family {
        if indices.len() < 2 {
            continue;
        }
        let mut uf = UnionFind::new(indices.len());
        for i in 0..indices.len() {
            for j in (i + 1)..indices.len() {
                if given_names_compatible(&entries[indices[i]].2.1, &entries[indices[j]].2.1) {
                    uf.union(i, j);
                }
            }
        }
        let mut sub: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for (pos, &entry_idx) in indices.iter().enumerate() {
            sub.entry(uf.find(pos)).or_default().push(entry_idx);
        }
        for (root, members) in sub {
            if members.len() < 2 {
                continue;
            }
            let mut variants: Vec<AuthorVariantItem> = members
                .into_iter()
                .map(|i| AuthorVariantItem { name: entries[i].0.clone(), count: entries[i].1, selected: true })
                .collect();
            variants.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.name.cmp(&b.name)));
            let canonical = variants[0].name.clone();
            groups.push(AuthorGroupView { group_key: format!("auth_{fam}_{root}"), canonical, variants });
        }
    }
    groups.sort_by(|a, b| {
        let sa: usize = a.variants.iter().map(|v| v.count).sum();
        let sb: usize = b.variants.iter().map(|v| v.count).sum();
        sb.cmp(&sa).then_with(|| a.canonical.cmp(&b.canonical))
    });
    groups
}

/// 将作者名拆为归一化 `(family, given)`（支持 `Last, First` 与 `First Last` 顺序互认）。
fn parse_author_parts(raw: &str) -> (String, String) {
    let clean = |s: &str| -> String {
        s.chars().filter(|c| c.is_alphanumeric()).flat_map(|c| c.to_lowercase()).collect()
    };
    if let Some((last, first)) = raw.split_once(',') {
        let given_first = first.split_whitespace().next().unwrap_or("");
        return (clean(last), clean(given_first));
    }
    let parts: Vec<&str> = raw.split_whitespace().collect();
    if parts.len() >= 2 {
        return (clean(parts.last().copied().unwrap_or("")), clean(parts[0]));
    }
    (clean(raw), String::new())
}

/// 判断两个归一化名（given）是否匹配（相同或一方为另一方的首字母缩写）。
fn given_names_compatible(a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    if a.is_empty() || b.is_empty() {
        return false;
    }
    (a.chars().count() == 1 && b.starts_with(a)) || (b.chars().count() == 1 && a.starts_with(b))
}

/// 投影全库活跃文献候选列表（仅在工作区或筛选投影重建时调用，不在每次点选行时重复全库克隆）。
pub(crate) fn project_all_active_refs(ws: &WorkspaceSnapshot) -> Vec<RelatedPaperView> {
    ws.papers.iter().filter(|p| p.deleted_at.is_none()).map(to_related_view).collect()
}

/// 仅投影当前选中文献直接关联的相关文献（O(|related_ids|)，点击切换行零全库扫描）。
pub(crate) fn project_selected_related(
    ws: &WorkspaceSnapshot,
    selected_id: Option<&PaperId>,
) -> Vec<RelatedPaperView> {
    let Some(pid) = selected_id else { return Vec::new() };
    let Some(paper) = ws.papers.iter().find(|p| p.deleted_at.is_none() && &p.id == pid) else {
        return Vec::new();
    };
    if paper.related_ids.is_empty() {
        return Vec::new();
    }
    paper.related_ids.iter().filter_map(|rid| {
        ws.papers.iter().find(|p| p.deleted_at.is_none() && p.id.as_str() == rid).map(to_related_view)
    }).collect()
}

/// 将单篇文献投影为相关文献轻量项。
fn to_related_view(p: &PaperSnapshot) -> RelatedPaperView {
    RelatedPaperView {
        id: p.id.clone(),
        title: p.title.clone(),
        authors: p.authors.join(", "),
        year: p.year,
    }
}

/// 导出 Excel 兼容 CSV（带 UTF-8 BOM `\u{FEFF}` 与 RFC 4180 字段转义）。
pub fn export_csv(papers: &[PaperSnapshot]) -> String {
    let mut out = String::from("\u{FEFF}ID,CiteKey,Title,Authors,Year,Venue,DOI,Status,Rating,Tags,Notes\r\n");
    for p in papers.iter().filter(|p| p.deleted_at.is_none()) {
        let yr = p.year.map(|y| y.to_string()).unwrap_or_default();
        let fields = [
            p.id.as_str(),
            &p.key,
            &p.title,
            &p.authors.join("; "),
            &yr,
            &p.venue,
            &p.doi,
            &p.status,
            &p.rating.to_string(),
            &p.tags.join("; "),
            &p.notes,
        ];
        for (i, field) in fields.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            out.push_str(&csv_escape(field));
        }
        out.push_str("\r\n");
    }
    out
}

/// 按 RFC 4180 转义单个 CSV 单元格（含逗号、引号或换行时双引号包裹并双写内部引号）。
fn csv_escape(field: &str) -> String {
    if field.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", field.replace('"', "\"\""))
    } else {
        field.to_owned()
    }
}

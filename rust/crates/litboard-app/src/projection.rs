//! 将领域 `WorkspaceSnapshot` 投影为 `litboard-ui` 视图行、统计面板、标签汇总与实体命中。
//! 统一接入 `litboard-query` 完整查询 AST（`missing:doi`、`tag:`、`year>=`、`ann()` 等）。

use cpui::Sort;
use litboard_library::WorkspaceService;
use litboard_model::{FolderSnapshot, PaperSnapshot, WorkspaceSnapshot};
#[path = "projection_filter.rs"]
mod filter;
pub use filter::filter_and_sort_papers;
pub(crate) use filter::matches_scope;
use litboard_ui::{
    FolderItemView, LibraryScope, LibraryStatsView, PaperAnnotationView,
    PaperAttachmentView, PaperNoteView, PaperRowView, StatusFilter, TagSummaryView,
    YearBucketView,
};
use std::collections::{BTreeMap, HashMap};

/// 视图筛选参数包。
pub struct FilterParams<'a> {
    /// 左侧顶层范围。
    pub scope: LibraryScope,
    /// 中间阅读状态筛选。
    pub status: StatusFilter,
    /// 当前主要目录（普通单选的直接成员筛选）。
    pub folder: Option<&'a str>,
    /// 多选目录及其后代 ID，并集筛选优先于普通单选。
    pub folder_ids: &'a std::collections::BTreeSet<String>,
    /// 当前标签筛选。
    pub tag: Option<&'a str>,
    /// 当前年份柱筛选。
    pub year: Option<i64>,
    /// 原始搜索词（支持 `litboard-query` 语法）。
    pub query: &'a str,
    /// 专用弹窗提交的完整引用键集合。
    pub exact_bibkeys: &'a std::collections::BTreeSet<String>,
    /// 命中的首个附件、页号及文献内匹配总数。
    pub fulltext_pages: Option<&'a HashMap<String, litboard_search::FulltextHit>>,
    /// 用户选中的字段排序。
    pub sort: Option<Sort>,
    /// 当前检索由表头排序优先。
    pub search_sort_override: bool,
}

/// 将单篇领域文献快照投影为表格与详情共用视图行。
pub fn project_paper_row(p: &PaperSnapshot) -> PaperRowView {
    let rank = format_paper_rank(p);
    let has_local_pdf = !p.pdf_path.is_empty() || !p.pdf_file_name.is_empty() || p.attachments.iter().any(|a| a.kind == "pdf" && !a.path.is_empty());
    let has_online_link = !p.url.is_empty() || !p.oa_url.is_empty() || !p.doi.is_empty();
    let primary_pdf_id = p.attachments.iter().find(|a| a.kind == "pdf").map(|a| a.id.as_str());
    let attachments = p.attachments.iter().map(|a| PaperAttachmentView {
        id: a.id.as_str().to_owned(), kind: a.kind.clone(), file_name: a.file_name.clone(),
        path: a.path.clone(), cloud_name: a.cloud_name.clone(), is_local: !a.path.is_empty(), is_primary: primary_pdf_id == Some(a.id.as_str()),
    }).collect();
    let annotations = p.pdf_annotations.iter().map(|a| PaperAnnotationView {
        id: a.id.clone(), kind: a.kind.clone(), color_hex: parse_hex_color(&a.color).unwrap_or(0xf59e0b),
        page_label: a.position.page_index.map(|i| format!("第 {} 页", i + 1)).unwrap_or_else(|| "EPUB".into()),
        text: a.text.clone(), comment: a.comment.clone(),
    }).collect();
    PaperRowView {
        id: p.id.clone(), citekey: p.key.clone(), title: p.title.clone(), authors: p.authors.join(", "),
        author_input: p.authors.join("; "), year: p.year,
        venue: p.venue.clone(), entry_type: p.entry_type.clone(), volume: p.volume.clone(), issue: p.issue.clone(),
        pages: p.pages.clone(), language: p.language.clone(), publisher: p.publisher.clone(), issn: p.issn.clone(),
        isbn: p.isbn.clone(), url: p.url.clone(), oa_url: p.oa_url.clone(), openalex_id: p.openalex_id.clone(),
        journal_rank: rank, status: p.status.clone(), rating: p.rating.clamp(0, 5) as u8,
        doi: p.doi.clone(), abstract_text: p.abstract_text.clone(), notes: p.notes.clone(), tags: p.tags.clone(),
        folder_ids: p.folder_ids.clone(), has_local_pdf, has_online_link, attachments, annotations,
        fulltext_hit_pages: Vec::new(), fulltext_attachment_id: None, deleted: p.deleted_at.is_some(), last_read_at: p.last_read_at,
        added_at: p.added_at, updated_at: p.updated_at,
    }
}

/// 投影工作区所有未删除文献行。
pub fn project_workspace_papers(ws: &WorkspaceSnapshot) -> Vec<PaperRowView> {
    ws.papers.iter().filter(|p| p.deleted_at.is_none()).map(project_paper_row).collect()
}

/// 兼容旧入口：从真实 `WorkspaceService` 提取未删除文献与目录树投影。
pub fn project_from_service(svc: &WorkspaceService) -> (Vec<PaperRowView>, Vec<FolderItemView>) {
    let ws = svc.workspace();
    (project_workspace_papers(ws), project_folders(&ws.folders, &ws.papers))
}

/// 将领域目录与活跃篇数按 `(sort_index, name)` 投影为左侧目录树节点。
pub fn project_folders(folders: &[FolderSnapshot], papers: &[PaperSnapshot]) -> Vec<FolderItemView> {
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for p in papers.iter().filter(|p| p.deleted_at.is_none()) {
        for fid in &p.folder_ids {
            *counts.entry(fid.as_str()).or_insert(0) += 1;
        }
    }
    let mut active: Vec<&FolderSnapshot> = folders.iter().filter(|f| f.deleted_at.is_none()).collect();
    active.sort_by(|a, b| a.sort_index.cmp(&b.sort_index).then_with(|| a.name.cmp(&b.name)));
    active.into_iter().map(|f| FolderItemView {
        id: f.id.clone(), name: f.name.clone(), parent_id: f.parent_id.clone(),
        count: counts.get(f.id.as_str()).copied().unwrap_or(0),
    }).collect()
}

/// 统计活跃文献的常用标签与颜色覆盖。
pub fn project_tags(ws: &WorkspaceSnapshot) -> Vec<TagSummaryView> {
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for p in ws.papers.iter().filter(|p| p.deleted_at.is_none()) {
        for tag in &p.tags {
            *counts.entry(tag.as_str()).or_insert(0) += 1;
        }
    }
    let mut list: Vec<TagSummaryView> = counts.into_iter().map(|(name, count)| TagSummaryView {
        name: name.to_owned(),
        count,
        color_hex: ws.tag_colors.get(name).and_then(|c| parse_hex_color(c)),
    }).collect();
    list.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.name.cmp(&b.name)));
    list
}

/// 计算学术仪表盘统计卡片与发表年份柱状图数据。
pub fn compute_stats(ws: &WorkspaceSnapshot) -> LibraryStatsView {
    let mut stats = LibraryStatsView::default();
    let mut year_map: BTreeMap<i64, usize> = BTreeMap::new();
    let mut filled_fields = 0usize;
    let now = crate::actions_library::now_millis();
    for p in &ws.papers {
        if p.deleted_at.is_some() {
            stats.trash_count += usize::from(crate::folder_ops::trash::in_trash(p, now));
            continue;
        }
        stats.total_active += 1;
        if p.added_at >= now.saturating_sub(30 * 86_400_000) { stats.added_last_30_days += 1; }
        if p.status == "reading" { stats.reading_count += 1; } else { stats.unread_count += 1; }
        if p.folder_ids.is_empty() { stats.unfiled_count += 1; }
        if p.last_read_at.is_some() { stats.recent_count += 1; }
        if !p.pdf_path.is_empty() || !p.pdf_file_name.is_empty() { stats.local_pdf_count += 1; }
        if p.doi.trim().is_empty() { stats.missing_doi_count += 1; } else { filled_fields += 1; }
        if p.abstract_text.trim().is_empty() { stats.missing_abstract_count += 1; } else { filled_fields += 1; }
        if !p.authors.is_empty() { filled_fields += 1; }
        if !p.venue.trim().is_empty() { filled_fields += 1; }
        if let Some(y) = p.year { filled_fields += 1; *year_map.entry(y).or_insert(0) += 1; }
    }
    stats.pdf_coverage_pct = (stats.local_pdf_count * 100).checked_div(stats.total_active).unwrap_or(0) as u8;
    stats.metadata_completeness_pct = (filled_fields * 100).checked_div(stats.total_active * 5).unwrap_or(0) as u8;
    stats.year_buckets = year_map.into_iter().map(|(year, count)| YearBucketView { year, count }).collect();
    stats.peak_year = stats.year_buckets.iter().max_by_key(|b| (b.count, std::cmp::Reverse(b.year))).map(|b| (b.year, b.count));
    stats
}

#[path = "projection_entities.rs"]
mod entities;
pub use entities::build_entity_hits;
pub(crate) use entities::project_results;

/// 提取指定文献关联的独立笔记投影。
pub fn project_paper_notes(ws: &WorkspaceSnapshot, paper_id: &str) -> Vec<PaperNoteView> {
    let papers = crate::rich_note::sources(&ws.papers);
    ws.notes.iter().filter(|n| n.deleted_at.is_none() && n.paper_id == paper_id).map(|n| PaperNoteView {
        id: n.id.clone(), paper_id: n.paper_id.clone(), title: n.title.clone(),
        content: crate::reader_note_export::export_note_markdown(n, &papers),
        legacy_html: crate::rich_note::is_html(n),
    }).collect()
}

/// 格式化期刊多级分区标签（对齐发布版：北核 / 中科院或新锐分区 / Top / JCR / IF / 预印本）。
fn format_paper_rank(p: &PaperSnapshot) -> String {
    if let Some(r) = &p.journal_rank {
        let mut chips = Vec::new();
        if !r.beihe.trim().is_empty() { chips.push("北核".to_owned()); }
        let tier = if !r.cas.trim().is_empty() { r.cas.trim() } else { r.xr.trim() };
        if !tier.is_empty() { chips.push(tier.trim_start_matches("中科院").trim_start_matches("新锐").trim().to_owned()); }
        if !r.cas_top.trim().is_empty() || !r.xr_top.trim().is_empty() { chips.push("Top".to_owned()); }
        let jcr = r.jcr.trim();
        if !jcr.is_empty() {
            chips.push(if jcr.to_ascii_uppercase().starts_with("JCR") { jcr.to_owned() } else { format!("JCR {jcr}") });
        }
        if let Some(imf) = r.imf.filter(|&v| v > 0.0) {
            let s = format!("{imf:.1}");
            chips.push(format!("IF {}", s.strip_suffix(".0").unwrap_or(&s)));
        }
        return chips.join(" | ");
    }
    let (doi, venue) = (p.doi.to_ascii_lowercase(), p.venue.to_ascii_lowercase());
    let is_arxiv = doi.contains("arxiv") || doi.contains("10.48550")
        || p.entry_type.eq_ignore_ascii_case("preprint")
        || venue == "arxiv" || venue.contains("arxiv preprint") || venue.contains("arxiv.org");
    if is_arxiv { "预印本".into() } else { String::new() }
}

/// 计算期刊分区综合排序分值（Top > 北核 > 1区 > 2区 > 3区 > 4区 > JCR Q1..Q4）。
fn rank_quality_score(rank: &str) -> i32 {
    if rank.is_empty() { return -1; }
    let u = rank.to_ascii_uppercase();
    let mut s = if u.contains("TOP") { 100 } else { 0 };
    if rank.contains("北核") { s += 50; }
    s += if rank.contains("1区") || u.contains("CCF-A") { 40 }
        else if rank.contains("2区") || u.contains("CCF-B") { 30 }
        else if rank.contains("3区") || u.contains("CCF-C") { 20 }
        else if rank.contains("4区") { 10 } else { 0 };
    s + if u.contains("Q1") { 4 } else if u.contains("Q2") { 3 } else if u.contains("Q3") { 2 } else if u.contains("Q4") { 1 } else { 0 }
}

/// 将 `#rrggbb` 十六进制色串解析为 `u32`。
fn parse_hex_color(raw: &str) -> Option<u32> {
    let trimmed = raw.trim().trim_start_matches('#');
    (trimmed.len() == 6).then(|| u32::from_str_radix(trimmed, 16).ok()).flatten()
}

//! 将领域 `WorkspaceSnapshot` 投影为 `litboard-ui` 视图行、统计面板、标签汇总与实体命中。
//! 统一接入 `litboard-query` 完整查询 AST（`missing:doi`、`tag:`、`year>=`、`ann()` 等）。

use cpui::Sort;
use litboard_library::WorkspaceService;
use litboard_model::{FolderSnapshot, PaperSnapshot, WorkspaceSnapshot};
use litboard_query::{QueryContext, matches_query, parse_query};
use litboard_ui::{
    EntityHitView, FolderItemView, LibraryScope, LibraryStatsView, PaperAnnotationView,
    PaperAttachmentView, PaperNoteView, PaperRowView, ResultViewMode, StatusFilter, TagSummaryView,
    YearBucketView,
};
use std::collections::{BTreeMap, HashMap};

/// 视图筛选参数包。
pub struct FilterParams<'a> {
    /// 左侧顶层范围。
    pub scope: LibraryScope,
    /// 中间阅读状态筛选。
    pub status: StatusFilter,
    /// 当前目录筛选。
    pub folder: Option<&'a str>,
    /// 当前标签筛选。
    pub tag: Option<&'a str>,
    /// 当前年份柱筛选。
    pub year: Option<i64>,
    /// 原始搜索词（支持 `litboard-query` 语法）。
    pub query: &'a str,
    /// 可选全文检索命中论文与 1 基页码映射。
    pub fulltext_pages: Option<&'a HashMap<String, Vec<usize>>>,
    /// 表格排序配置。
    pub sort: Option<Sort>,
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
        id: p.id.clone(), citekey: p.key.clone(), title: p.title.clone(), authors: p.authors.join(", "), year: p.year,
        venue: p.venue.clone(), entry_type: p.entry_type.clone(), volume: p.volume.clone(), issue: p.issue.clone(),
        pages: p.pages.clone(), language: p.language.clone(), publisher: p.publisher.clone(), issn: p.issn.clone(),
        isbn: p.isbn.clone(), url: p.url.clone(), journal_rank: rank, status: p.status.clone(), rating: p.rating.clamp(0, 5) as u8,
        doi: p.doi.clone(), abstract_text: p.abstract_text.clone(), notes: p.notes.clone(), tags: p.tags.clone(),
        folder_ids: p.folder_ids.clone(), has_local_pdf, has_online_link, attachments, annotations,
        fulltext_hit_pages: Vec::new(), deleted: p.deleted_at.is_some(), last_read_at: p.last_read_at,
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
    for p in &ws.papers {
        if p.deleted_at.is_some() { stats.trash_count += 1; continue; }
        stats.total_active += 1;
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
    stats.peak_year = stats.year_buckets.iter().max_by_key(|b| (b.count, b.year)).map(|b| (b.year, b.count));
    stats
}

/// 按全部筛选条件、查询 AST、全文命中与排序条件构建可见文献行。
pub fn filter_and_sort_papers(ws: &WorkspaceSnapshot, params: &FilterParams<'_>) -> Vec<PaperRowView> {
    let q = params.query.trim();
    let parsed = (!q.is_empty() && params.fulltext_pages.is_none()).then(|| parse_query(q).ok()).flatten();
    let q_lower = q.to_lowercase();
    let ctx = QueryContext { folders: &ws.folders, notes: &ws.notes };
    let mut matched: Vec<&PaperSnapshot> = ws.papers.iter().filter(|p| {
        matches_scope(p, params.scope)
            && matches_status(p, params.status)
            && params.folder.is_none_or(|f| p.folder_ids.iter().any(|id| id == f))
            && params.tag.is_none_or(|t| p.tags.iter().any(|x| x == t))
            && params.year.is_none_or(|y| p.year == Some(y))
            && matches_search(p, q, &q_lower, parsed.as_ref(), &ctx, params.fulltext_pages)
    }).collect();
    if params.scope == LibraryScope::Recent && params.sort.is_none() {
        matched.sort_by_key(|a| std::cmp::Reverse(a.last_read_at));
    }
    let mut rows: Vec<PaperRowView> = matched.into_iter().map(|p| {
        let mut row = project_paper_row(p);
        if let Some(ft_map) = params.fulltext_pages && let Some(pages) = ft_map.get(p.id.as_str()) {
            row.fulltext_hit_pages = pages.clone();
        }
        row
    }).collect();
    if let Some(sort) = params.sort { apply_sort(&mut rows, sort); }
    rows
}

/// 为批注/笔记/附件结果视图构建跨文献命中列表。
pub fn build_entity_hits(ws: &WorkspaceSnapshot, mode: ResultViewMode, query: &str) -> Vec<EntityHitView> {
    let q = query.trim().to_lowercase();
    let mut hits = Vec::new();
    match mode {
        ResultViewMode::Annotations => collect_annotation_hits(ws, &q, &mut hits),
        ResultViewMode::Notes => collect_note_hits(ws, &q, &mut hits),
        ResultViewMode::Attachments => collect_attachment_hits(ws, &q, &mut hits),
        ResultViewMode::Papers => {}
    }
    hits
}

/// 提取指定文献关联的独立笔记投影。
pub fn project_paper_notes(ws: &WorkspaceSnapshot, paper_id: &str) -> Vec<PaperNoteView> {
    ws.notes.iter().filter(|n| n.deleted_at.is_none() && n.paper_id == paper_id).map(|n| PaperNoteView {
        id: n.id.clone(), paper_id: n.paper_id.clone(), title: n.title.clone(), content: n.content.clone(),
    }).collect()
}

/// 收集批注视图命中。
fn collect_annotation_hits(ws: &WorkspaceSnapshot, q: &str, out: &mut Vec<EntityHitView>) {
    for p in ws.papers.iter().filter(|p| p.deleted_at.is_none()) {
        for a in &p.pdf_annotations {
            if !q.is_empty() && !a.text.to_lowercase().contains(q) && !a.comment.to_lowercase().contains(q) { continue; }
            let page = a.position.page_index.map(|i| format!("P.{}", i + 1)).unwrap_or_else(|| "EPUB".into());
            out.push(EntityHitView {
                paper_id: p.id.clone(), attachment_id: None, paper_title: p.title.clone(), badge: page,
                title: a.kind.clone(), snippet: if a.comment.is_empty() { a.text.clone() } else { format!("{} — {}", a.text, a.comment) },
            });
        }
    }
}

/// 收集独立笔记视图命中。
fn collect_note_hits(ws: &WorkspaceSnapshot, q: &str, out: &mut Vec<EntityHitView>) {
    let titles: HashMap<&str, &str> = ws.papers.iter().map(|p| (p.id.as_str(), p.title.as_str())).collect();
    for n in ws.notes.iter().filter(|n| n.deleted_at.is_none()) {
        if !q.is_empty() && !n.title.to_lowercase().contains(q) && !n.content.to_lowercase().contains(q) { continue; }
        let Ok(pid) = litboard_types::PaperId::new(n.paper_id.clone()) else { continue };
        out.push(EntityHitView {
            paper_id: pid, attachment_id: None, badge: "笔记".into(), title: n.title.clone(), snippet: n.content.clone(),
            paper_title: titles.get(n.paper_id.as_str()).copied().unwrap_or("主题笔记").to_owned(),
        });
    }
}

/// 收集附件视图命中。
fn collect_attachment_hits(ws: &WorkspaceSnapshot, q: &str, out: &mut Vec<EntityHitView>) {
    for p in ws.papers.iter().filter(|p| p.deleted_at.is_none()) {
        for a in &p.attachments {
            if !q.is_empty() && !a.file_name.to_lowercase().contains(q) && !p.title.to_lowercase().contains(q) { continue; }
            out.push(EntityHitView {
                paper_id: p.id.clone(), attachment_id: Some(a.id.as_str().to_owned()),
                paper_title: p.title.clone(), badge: a.kind.to_uppercase(), title: a.file_name.clone(), snippet: a.path.clone(),
            });
        }
    }
}

/// 判断文献是否符合左侧导航范围。
fn matches_scope(p: &PaperSnapshot, scope: LibraryScope) -> bool {
    match scope {
        LibraryScope::All => p.deleted_at.is_none(),
        LibraryScope::Unfiled => p.deleted_at.is_none() && p.folder_ids.is_empty(),
        LibraryScope::Recent => p.deleted_at.is_none() && p.last_read_at.is_some(),
        LibraryScope::Trash => p.deleted_at.is_some(),
    }
}

/// 判断文献是否符合阅读状态筛选。
fn matches_status(p: &PaperSnapshot, status: StatusFilter) -> bool {
    match status { StatusFilter::All => true, StatusFilter::Unread => p.status != "reading", StatusFilter::Reading => p.status == "reading" }
}

/// 判断文献是否命中全文检索或 `litboard-query` AST。
fn matches_search(
    p: &PaperSnapshot, raw: &str, lower: &str, ast: Option<&litboard_query::QueryAst>,
    ctx: &QueryContext<'_>, ft_pages: Option<&HashMap<String, Vec<usize>>>,
) -> bool {
    if raw.is_empty() { return true; }
    if let Some(map) = ft_pages { return map.contains_key(p.id.as_str()); }
    if let Some(parsed) = ast { return matches_query(parsed, p, ctx); }
    p.title.to_lowercase().contains(lower)
        || p.authors.iter().any(|a| a.to_lowercase().contains(lower))
        || p.venue.to_lowercase().contains(lower)
}

/// 按 8 列矩阵配置排序可见文献行。
fn apply_sort(rows: &mut [PaperRowView], sort: Sort) {
    rows.sort_by(|a, b| {
        let ord = match sort.column {
            1 => a.title.cmp(&b.title),
            2 => a.status.cmp(&b.status),
            3 => a.authors.cmp(&b.authors),
            4 => a.year.cmp(&b.year),
            5 => a.venue.cmp(&b.venue),
            6 => rank_quality_score(&a.journal_rank).cmp(&rank_quality_score(&b.journal_rank)),
            7 => a.rating.cmp(&b.rating),
            _ => a.id.cmp(&b.id),
        };
        sort.order(ord)
    });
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

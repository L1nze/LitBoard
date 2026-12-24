//! 在当前文献筛选范围内查找批注、笔记与附件。主题笔记按自身内容独立匹配。

use super::{FilterParams, filter::{self, SearchPlan}};
use litboard_model::{NoteSnapshot, PaperSnapshot, WorkspaceSnapshot};
use litboard_query::{QUERY_AST_VERSION, QueryAst, QueryContext, QueryEntity, matches_entity_query, matches_topic_note, parse_query};
use litboard_ui::{EntityHitView, PaperRowView, ResultViewMode};
use std::collections::HashMap;

/// 同步构造表格、实体结果和查询错误。
pub(crate) fn project_results(ws: &WorkspaceSnapshot, params: &FilterParams<'_>, mode: ResultViewMode)
    -> (Vec<PaperRowView>, Vec<EntityHitView>, Option<String>)
{
    let (plan, error) = SearchPlan::new(params);
    let rows = filter::project_rows(ws, params, &plan);
    if mode == ResultViewMode::Papers { return (rows, Vec::new(), error); }
    let empty = QueryAst { version: QUERY_AST_VERSION, root: None };
    let plain;
    let ast = match &plan {
        SearchPlan::Structured(ast) => ast,
        SearchPlan::Plain(_) => {
            plain = parse_query(params.query).unwrap_or(empty);
            &plain
        }
        _ => &empty,
    };
    let fulltext = matches!(plan, SearchPlan::Fulltext(_));
    let papers = ws.papers.iter().filter(|p| filter::matches_filters(p, params)
        && (!fulltext || params.fulltext_pages.is_some_and(|pages| pages.contains_key(p.id.as_str()))));
    let topics = !fulltext && params.exact_bibkeys.is_empty();
    let mut hits = collect(ws, mode, ast, papers, topics);
    order_hits(&mut hits, &rows, ws, params);
    (rows, hits, error)
}

/// 按文献排序，保留仅对象文本命中的文献。
fn order_hits(hits: &mut [EntityHitView], rows: &[PaperRowView], ws: &WorkspaceSnapshot, params: &FilterParams<'_>) {
    let mut positions: HashMap<_, _> = rows.iter().enumerate().map(|(i, row)| (row.id.clone(), i)).collect();
    if hits.iter().any(|hit| hit.paper_id.as_ref().is_some_and(|id| !positions.contains_key(id))) {
        let scoped = filter::project_rows(ws, params, &SearchPlan::Empty);
        positions = scoped.into_iter().enumerate().map(|(i, row)| (row.id, i)).collect();
    }
    hits.sort_by_key(|hit| hit.paper_id.as_ref().and_then(|id| positions.get(id)).copied().unwrap_or(usize::MAX));
}

/// 独立调用时返回全库活动文献命中。
pub fn build_entity_hits(ws: &WorkspaceSnapshot, mode: ResultViewMode, query: &str) -> Vec<EntityHitView> {
    let Ok(ast) = parse_query(query) else { return Vec::new() };
    collect(ws, mode, &ast, ws.papers.iter(), true)
}

/// 每篇只遍历相关笔记，避免逐条扫描全库。
fn collect<'a>(ws: &WorkspaceSnapshot, mode: ResultViewMode, ast: &QueryAst, papers: impl Iterator<Item = &'a PaperSnapshot>, topics: bool)
    -> Vec<EntityHitView>
{
    let mut hits = Vec::new();
    if mode == ResultViewMode::Papers { return hits; }
    let mut notes: HashMap<&str, Vec<&NoteSnapshot>> = HashMap::new();
    if mode == ResultViewMode::Notes {
        for n in ws.notes.iter().filter(|n| n.deleted_at.is_none()) {
            notes.entry(n.paper_id.as_str()).or_default().push(n);
        }
    }
    let ctx = QueryContext { folders: &ws.folders, notes: &ws.notes };
    for p in papers.filter(|p| p.deleted_at.is_none()) {
        match mode {
            ResultViewMode::Annotations => annotations(&mut hits, p, ast, &ctx),
            ResultViewMode::Attachments => attachments(&mut hits, p, ast, &ctx),
            ResultViewMode::Notes => {
                for n in notes.get(p.id.as_str()).into_iter().flatten() {
                    if matches_entity_query(ast, p, &ctx, QueryEntity::Note(n)) { hits.push(note_hit(Some(p), n)); }
                }
            }
            ResultViewMode::Papers => {}
        }
    }
    for n in notes.get("").into_iter().flatten().filter(|_| topics) {
        if matches_topic_note(ast, n) { hits.push(note_hit(None, n)); }
    }
    hits
}

/// 通过批注标识在跳转时重新核对页码或章节。
fn annotations(hits: &mut Vec<EntityHitView>, p: &PaperSnapshot, ast: &QueryAst, ctx: &QueryContext<'_>) {
    for a in &p.pdf_annotations {
        if !matches_entity_query(ast, p, ctx, QueryEntity::Annotation(a)) { continue; }
        let page = a.position.page_index.map(|i| format!("P.{}", i + 1)).unwrap_or_else(|| "EPUB".into());
        hits.push(EntityHitView {
            paper_id: Some(p.id.clone()), entity_id: a.id.clone(),
            attachment_id: (!a.attachment_id.is_empty()).then(|| a.attachment_id.clone()),
            paper_title: p.title.clone(), badge: page,
            title: if a.text.is_empty() { a.kind.clone() } else { a.text.clone() },
            snippet: a.comment.clone(),
        });
    }
}

/// 显示关联笔记或无所属文献的主题笔记。
fn note_hit(paper: Option<&PaperSnapshot>, note: &NoteSnapshot) -> EntityHitView {
    EntityHitView {
        paper_id: paper.map(|p| p.id.clone()), entity_id: note.id.clone(), attachment_id: None,
        paper_title: paper.map_or_else(|| "主题笔记".into(), |p| p.title.clone()), badge: "笔记".into(),
        title: if note.title.is_empty() { "未命名笔记".into() } else { note.title.clone() },
        snippet: note.content.chars().take(160).collect(),
    }
}

/// 附件命中保留独立附件 ID。
fn attachments(hits: &mut Vec<EntityHitView>, p: &PaperSnapshot, ast: &QueryAst, ctx: &QueryContext<'_>) {
    for a in &p.attachments {
        if !matches_entity_query(ast, p, ctx, QueryEntity::Attachment(a)) { continue; }
        hits.push(EntityHitView {
            paper_id: Some(p.id.clone()), entity_id: a.id.as_str().into(), attachment_id: Some(a.id.as_str().into()),
            paper_title: p.title.clone(), badge: a.kind.to_uppercase(), title: a.file_name.clone(), snippet: a.path.clone(),
        });
    }
}

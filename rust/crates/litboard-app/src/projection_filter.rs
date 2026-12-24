//! 文献表筛选与旧版默认排序。

use super::{FilterParams, project_paper_row};
#[path = "projection_sort.rs"]
mod sort;
use litboard_model::{PaperSnapshot, WorkspaceSnapshot};
use litboard_query::{
    QueryAst, QueryContext, QueryExpr, QUERY_AST_VERSION, matches_query, parse_query, plain_score, plain_terms,
};
use litboard_ui::{LibraryScope, PaperRowView, StatusFilter};
use std::collections::HashMap;

pub(super) enum SearchPlan<'a> {
    Empty,
    Fulltext(&'a HashMap<String, litboard_search::FulltextHit>),
    Plain(Vec<String>),
    Structured(QueryAst),
}

impl<'a> SearchPlan<'a> {
    /// 语法错误回退到整段字面匹配，保留提示。
    pub(super) fn new(params: &FilterParams<'a>) -> (Self, Option<String>) {
        let query = params.query.trim();
        if query.is_empty() || !params.exact_bibkeys.is_empty() {
            return (Self::Empty, None);
        }
        if let Some(pages) = params.fulltext_pages {
            return (Self::Fulltext(pages), None);
        }
        if let Some(terms) = plain_terms(query) {
            return (Self::Plain(terms), None);
        }
        match parse_query(query) {
            Ok(ast) => (Self::Structured(ast), None),
            Err(error) => {
                let root = Some(QueryExpr::Term { value: query.to_owned() });
                let fallback = QueryAst { version: QUERY_AST_VERSION, root };
                (Self::Structured(fallback), Some(error.to_string()))
            }
        }
    }

    /// 计算普通查询及全文匹配的排序权重。
    fn score(&self, p: &PaperSnapshot, ctx: &QueryContext<'_>) -> Option<usize> {
        match self {
            Self::Empty => Some(0),
            Self::Fulltext(pages) => pages.get(p.id.as_str()).map(|h| h.count),
            Self::Plain(terms) => plain_score(p, ctx, terms),
            Self::Structured(ast) => matches_query(ast, p, ctx).then_some(0),
        }
    }
}

/// 检索默认按相关度排序，同分沿用字段顺序。
pub fn filter_and_sort_papers(
    ws: &WorkspaceSnapshot,
    params: &FilterParams<'_>,
) -> Vec<PaperRowView> {
    project_rows(ws, params, &SearchPlan::new(params).0)
}

/// 按预先解析的查询和当前范围排列文献。
pub(super) fn project_rows(ws: &WorkspaceSnapshot, params: &FilterParams<'_>, plan: &SearchPlan<'_>) -> Vec<PaperRowView> {
    let ctx = QueryContext {
        folders: &ws.folders,
        notes: &ws.notes,
    };
    let mut rows: Vec<_> = ws.papers.iter()
        .filter(|p| matches_filters(p, params))
        .filter_map(|p| plan.score(p, &ctx).map(|score| (project_row(p, params), score)))
        .collect();
    sort::order_rows(&mut rows, params);
    rows.into_iter().map(|(row, _)| row).collect()
}

/// 保留首个命中附件及其自身的页号。
fn project_row(p: &PaperSnapshot, params: &FilterParams<'_>) -> PaperRowView {
    let mut row = project_paper_row(p);
    if let Some(ft_map) = params.fulltext_pages
        && let Some(hit) = ft_map.get(p.id.as_str())
    {
        row.fulltext_hit_pages = hit.pages.iter().map(|page| page + 1).collect();
        row.fulltext_attachment_id = (!hit.attachment_id.is_empty()).then(|| hit.attachment_id.clone());
    }
    row
}

/// 文献表与各实体结果使用相同的筛选范围。
pub(super) fn matches_filters(p: &PaperSnapshot, params: &FilterParams<'_>) -> bool {
    matches_scope(p, params.scope)
        && matches_status(p, params.status)
        && matches_folder(p, params)
        && params.tag.is_none_or(|t| p.tags.iter().any(|x| x == t))
        && params.year.is_none_or(|y| p.year == Some(y))
        && (params.exact_bibkeys.is_empty() || params.exact_bibkeys.contains(&p.key.trim().to_lowercase()))
}

/// 按单目录或多目录并集筛选文献归属。
fn matches_folder(p: &PaperSnapshot, params: &FilterParams<'_>) -> bool {
    if params.folder_ids.is_empty() {
        params.folder.is_none_or(|f| p.folder_ids.iter().any(|id| id == f))
    } else {
        p.folder_ids.iter().any(|id| params.folder_ids.contains(id))
    }
}

/// 按全部、未归档、最近阅读或回收站范围筛选文献。
pub(crate) fn matches_scope(p: &PaperSnapshot, scope: LibraryScope) -> bool {
    match scope {
        LibraryScope::All => p.deleted_at.is_none(),
        LibraryScope::Unfiled => p.deleted_at.is_none() && p.folder_ids.is_empty(),
        LibraryScope::Recent => p.deleted_at.is_none() && p.last_read_at.is_some(),
        LibraryScope::Trash => crate::folder_ops::trash::in_trash(p, crate::actions_library::now_millis()),
    }
}

/// 根据现有未读及在读分组规则筛选阅读状态。
fn matches_status(p: &PaperSnapshot, status: StatusFilter) -> bool {
    match status {
        StatusFilter::All => true,
        StatusFilter::Unread => p.status != "reading",
        StatusFilter::Reading => p.status == "reading",
    }
}

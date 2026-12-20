//! 查询 AST 执行器：支持目录子树、数值比较与 `ann(...)` / `note(...)` 同对象约束。

use crate::ast::{CmpOp, QueryAst, QueryExpr, SubCond};
use litboard_model::{AnnotationSnapshot, FolderSnapshot, NoteSnapshot, PaperSnapshot};
use std::collections::HashSet;

/// 查询执行上下文（用于文件夹子树与独立笔记匹配）。
pub struct QueryContext<'a> {
    /// 工作区目录列表。
    pub folders: &'a [FolderSnapshot],
    /// 工作区独立笔记列表。
    pub notes: &'a [NoteSnapshot],
}

/// 判断单篇文献是否满足查询 AST。
pub fn matches_query(ast: &QueryAst, paper: &PaperSnapshot, ctx: &QueryContext<'_>) -> bool {
    match &ast.root {
        None => true,
        Some(expr) => eval_expr(expr, paper, ctx),
    }
}

/// 递归求值单个查询节点。
fn eval_expr(expr: &QueryExpr, paper: &PaperSnapshot, ctx: &QueryContext<'_>) -> bool {
    match expr {
        QueryExpr::And { children } => children.iter().all(|c| eval_expr(c, paper, ctx)),
        QueryExpr::Or { children } => children.iter().any(|c| eval_expr(c, paper, ctx)),
        QueryExpr::Not { child } => !eval_expr(child, paper, ctx),
        QueryExpr::Term { value } => matches_free_term(paper, ctx, value),
        QueryExpr::Field { field, op, value } => matches_field(paper, ctx, field, *op, value),
        QueryExpr::Has { target } => matches_has(paper, ctx, target),
        QueryExpr::Missing { target } => !matches_has(paper, ctx, target),
        QueryExpr::Is { state } => matches_is(paper, state),
        QueryExpr::Folder { name } => matches_folder(paper, ctx.folders, name),
        QueryExpr::AnnGroup { conds } => paper.pdf_annotations.iter().any(|a| conds.iter().all(|c| match_ann_cond(a, c))),
        QueryExpr::NoteGroup { conds } => ctx
            .notes.iter().filter(|n| n.deleted_at.is_none() && n.paper_id == paper.id.as_str())
            .any(|n| conds.iter().all(|c| match_note_cond(n, c))),
    }
}

/// 检查文献关联的所有未删除笔记（含首条投影与多条独立笔记）是否包含子串。
fn matches_any_note(p: &PaperSnapshot, ctx: &QueryContext<'_>, q: &str) -> bool {
    if p.notes.to_lowercase().contains(q) {
        return true;
    }
    ctx.notes.iter().any(|n| {
        n.deleted_at.is_none()
            && n.paper_id == p.id.as_str()
            && (n.title.to_lowercase().contains(q) || n.content.to_lowercase().contains(q))
    })
}

/// 自由检索词跨标题、作者、期刊、摘要、全部关联笔记、标签与引用键匹配。
fn matches_free_term(p: &PaperSnapshot, ctx: &QueryContext<'_>, term: &str) -> bool {
    let q = term.to_lowercase();
    p.title.to_lowercase().contains(&q)
        || p.key.to_lowercase().contains(&q)
        || p.venue.to_lowercase().contains(&q)
        || p.abstract_text.to_lowercase().contains(&q)
        || matches_any_note(p, ctx, &q)
        || p.authors.iter().any(|a| a.to_lowercase().contains(&q))
        || p.tags.iter().any(|t| t.to_lowercase().contains(&q))
}

/// 匹配指定字段或数值比较条件。
fn matches_field(p: &PaperSnapshot, ctx: &QueryContext<'_>, field: &str, op: CmpOp, value: &str) -> bool {
    let q = value.to_lowercase();
    match field {
        "year" => compare_opt_i64(p.year, op, value),
        "citations" => compare_opt_i64(p.citations, op, value),
        "rating" => compare_opt_i64(Some(p.rating), op, value),
        "title" => p.title.to_lowercase().contains(&q),
        "authors" => p.authors.iter().any(|a| a.to_lowercase().contains(&q)),
        "venue" => p.venue.to_lowercase().contains(&q),
        "tags" => p.tags.iter().any(|t| t.to_lowercase().contains(&q)),
        "entryType" => p.entry_type.eq_ignore_ascii_case(value),
        "status" => p.status.eq_ignore_ascii_case(if value.eq_ignore_ascii_case("read") { "reading" } else { value }),
        "doi" => p.doi.to_lowercase().contains(&q),
        "key" => p.key.to_lowercase().contains(&q),
        "notes" => matches_any_note(p, ctx, &q),
        "abstract" => p.abstract_text.to_lowercase().contains(&q),
        _ => false,
    }
}

/// 比较可选整型字段。
fn compare_opt_i64(actual: Option<i64>, op: CmpOp, raw: &str) -> bool {
    let (Some(lhs), Ok(rhs)) = (actual, raw.parse::<i64>()) else { return false };
    match op {
        CmpOp::Eq => lhs == rhs,
        CmpOp::Gt => lhs > rhs,
        CmpOp::Ge => lhs >= rhs,
        CmpOp::Lt => lhs < rhs,
        CmpOp::Le => lhs <= rhs,
    }
}

/// 判断文献是否具备指定维度资源（`has:` / `missing:`）。
fn matches_has(p: &PaperSnapshot, ctx: &QueryContext<'_>, target: &str) -> bool {
    match target {
        "pdf" => p.attachments.iter().any(|a| a.kind == "pdf") || !p.pdf_path.is_empty(),
        "epub" => p.attachments.iter().any(|a| a.kind == "epub"),
        "attachment" | "attachments" => !p.attachments.is_empty(),
        "doi" => !p.doi.is_empty(),
        "venue" => !p.venue.is_empty(),
        "abstract" => !p.abstract_text.trim().is_empty(),
        "annotations" => !p.pdf_annotations.is_empty(),
        "notes" => !p.notes.trim().is_empty()
            || ctx.notes.iter().any(|n| n.deleted_at.is_none() && n.paper_id == p.id.as_str() && !n.content.trim().is_empty()),
        "lastread" => p.last_read_at.is_some(),
        _ => false,
    }
}

/// 判断快捷状态条件（`is:unread|reading|read|trash`）。
fn matches_is(p: &PaperSnapshot, state: &str) -> bool {
    match state {
        "trash" => p.deleted_at.is_some(),
        "unread" => p.deleted_at.is_none() && p.status == "unread",
        "reading" | "read" => p.deleted_at.is_none() && p.status == "reading",
        _ => false,
    }
}

/// 匹配指定文件夹及其全部后代子文件夹。
fn matches_folder(p: &PaperSnapshot, folders: &[FolderSnapshot], name: &str) -> bool {
    let target = name.to_lowercase();
    let mut allowed: HashSet<&str> = folders
        .iter().filter(|f| f.deleted_at.is_none() && (f.name.to_lowercase() == target || f.id.to_lowercase() == target))
        .map(|f| f.id.as_str()).collect();
    let mut expanded = true;
    while expanded {
        expanded = false;
        for f in folders.iter().filter(|f| f.deleted_at.is_none()) {
            if !f.parent_id.is_empty() && allowed.contains(f.parent_id.as_str()) && allowed.insert(f.id.as_str()) {
                expanded = true;
            }
        }
    }
    p.folder_ids.iter().any(|fid| allowed.contains(fid.as_str()))
}

/// 校验单个批注对象是否满足 `ann(...)` 内的子条件（支持 `!` 取反）。
fn match_ann_cond(ann: &AnnotationSnapshot, cond: &SubCond) -> bool {
    let q = cond.value.to_lowercase();
    let matched = match cond.field.as_str() {
        "" => ann.text.to_lowercase().contains(&q) || ann.comment.to_lowercase().contains(&q),
        "text" | "quote" => ann.text.to_lowercase().contains(&q),
        "comment" | "note" => ann.comment.to_lowercase().contains(&q),
        "color" => ann.color.eq_ignore_ascii_case(&cond.value),
        "type" => ann.kind.eq_ignore_ascii_case(&cond.value),
        "tag" | "tags" => ann.tags.iter().any(|t| t.to_lowercase().contains(&q)),
        "page" => compare_opt_i64(ann.position.page_index.map(|i| i + 1), cond.op, &cond.value),
        _ => false,
    };
    if cond.negated { !matched } else { matched }
}

/// 校验单个笔记对象是否满足 `note(...)` 内的子条件（支持 `!` 取反）。
fn match_note_cond(note: &NoteSnapshot, cond: &SubCond) -> bool {
    let q = cond.value.to_lowercase();
    let matched = match cond.field.as_str() {
        "" => note.title.to_lowercase().contains(&q) || note.content.to_lowercase().contains(&q),
        "title" => note.title.to_lowercase().contains(&q),
        "content" | "text" => note.content.to_lowercase().contains(&q),
        "format" => note.format.eq_ignore_ascii_case(&cond.value),
        _ => false,
    };
    if cond.negated { !matched } else { matched }
}

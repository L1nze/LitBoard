//! 查询 AST 执行器，含目录子树、数值比较和同对象布尔组。

use crate::ast::{CmpOp, QueryAst, QueryExpr};
use crate::object_match::{legacy_condition, match_ann, match_note, matches_group};
use crate::text::{date_matches, normalize};
use litboard_model::{AttachmentSnapshot, FolderSnapshot, NoteSnapshot, PaperSnapshot};
use std::collections::HashSet;

/// 查询执行上下文（目录和独立笔记）。
pub struct QueryContext<'a> {
    /// 工作区目录列表。
    pub folders: &'a [FolderSnapshot],
    /// 工作区独立笔记列表。
    pub notes: &'a [NoteSnapshot],
}

/// 判断文献是否满足查询 AST。
pub fn matches_query(ast: &QueryAst, paper: &PaperSnapshot, ctx: &QueryContext<'_>) -> bool {
    ast.root
        .as_ref()
        .is_none_or(|expr| eval_expr(expr, paper, ctx))
}

/// 递归执行文献查询语法树的各类条件。
pub(crate) fn eval_expr(expr: &QueryExpr, p: &PaperSnapshot, ctx: &QueryContext<'_>) -> bool {
    match expr {
        QueryExpr::And { children } => children.iter().all(|c| eval_expr(c, p, ctx)),
        QueryExpr::Or { children } => children.iter().any(|c| eval_expr(c, p, ctx)),
        QueryExpr::Not { child } => !eval_expr(child, p, ctx),
        QueryExpr::Term { value } => contains(&paper_search_text(p, ctx), value),
        QueryExpr::Regex { pattern } => pattern.matches(&paper_search_text(p, ctx)),
        QueryExpr::Field { field, op, value } => matches_field(p, ctx, field, *op, value),
        QueryExpr::Count { target, op, value } => {
            compare_number(count(p, ctx, target) as i64, *op, *value)
        }
        QueryExpr::Has { target } => matches_has(p, ctx, target),
        QueryExpr::Missing { target } => !field_present(p, ctx, target),
        QueryExpr::Is { state } => matches_is(p, state),
        QueryExpr::Folder { name } => matches_folder(p, ctx.folders, name, false),
        QueryExpr::FolderId { id } => matches_folder(p, ctx.folders, id, true),
        QueryExpr::AnnGroup { conds } => p.pdf_annotations.iter().any(|a| {
            conds
                .iter()
                .all(|c| legacy_condition(c, |e| match_ann(a, e)))
        }),
        QueryExpr::NoteGroup { conds } => active_notes(p, ctx).any(|n| {
            conds
                .iter()
                .all(|c| legacy_condition(c, |e| match_note(n, e)))
        }),
        QueryExpr::ObjectGroup { scope, child } => matches_group(p, ctx, *scope, child),
    }
}

/// 筛选属于当前文献且未删除的关联笔记。
pub(crate) fn active_notes<'a>(
    p: &'a PaperSnapshot,
    ctx: &'a QueryContext<'_>,
) -> impl Iterator<Item = &'a NoteSnapshot> {
    ctx.notes
        .iter()
        .filter(|n| n.deleted_at.is_none() && n.paper_id == p.id.as_str())
}

/// 拼接关联笔记标题正文，无内容时取旧笔记字段。
pub(crate) fn note_text(p: &PaperSnapshot, ctx: &QueryContext<'_>) -> String {
    let text = active_notes(p, ctx)
        .map(|n| format!("{} {}", n.title, n.content))
        .collect::<Vec<_>>()
        .join(" ");
    if text.is_empty() {
        p.notes.clone()
    } else {
        text
    }
}

/// 汇集文献可供普通关键词及正则检索的文本。
fn paper_search_text(p: &PaperSnapshot, ctx: &QueryContext<'_>) -> String {
    [
        p.key.as_str(),
        &p.title,
        &p.authors.join(" "),
        &p.venue,
        &p.abstract_text,
        &note_text(p, ctx),
        &p.tags.join(" "),
    ]
    .join(" ")
}

/// 按字段类型执行数值、日期或文本条件匹配。
fn matches_field(
    p: &PaperSnapshot,
    ctx: &QueryContext<'_>,
    field: &str,
    op: CmpOp,
    value: &str,
) -> bool {
    match field {
        "year" => compare_opt(p.year, op, value),
        "citations" => compare_opt(p.citations, op, value),
        "rating" => compare_opt(Some(p.rating), op, value),
        "lastread" => date_matches(p.last_read_at, op, value),
        "authors" => contains(&p.authors.join(" "), value),
        "tags" => p.tags.iter().any(|t| equal(t, value)),
        "status" => matches_is(p, value) || equal(&p.status, value),
        "notes" => contains(&note_text(p, ctx), value),
        _ => paper_text_field(p, field).is_some_and(|s| contains(s, value)),
    }
}

/// 将支持的文献文本字段名映射为实际值。
fn paper_text_field<'a>(p: &'a PaperSnapshot, field: &str) -> Option<&'a str> {
    Some(match field {
        "title" => &p.title,
        "venue" => &p.venue,
        "entryType" => &p.entry_type,
        "doi" => &p.doi,
        "key" => &p.key,
        "abstract" => &p.abstract_text,
        "publisher" => &p.publisher,
        "place" => &p.place,
        "series" => &p.series,
        "sourceType" => &p.source_type,
        _ => return None,
    })
}

/// 按指定比较符判断数值是否满足条件。
fn compare_number(lhs: i64, op: CmpOp, rhs: i64) -> bool {
    match op {
        CmpOp::Eq => lhs == rhs,
        CmpOp::Gt => lhs > rhs,
        CmpOp::Ge => lhs >= rhs,
        CmpOp::Lt => lhs < rhs,
        CmpOp::Le => lhs <= rhs,
    }
}
/// 在数值存在且查询值可解析时执行比较。
pub(crate) fn compare_opt(actual: Option<i64>, op: CmpOp, raw: &str) -> bool {
    actual
        .zip(raw.parse().ok())
        .is_some_and(|(lhs, rhs)| compare_number(lhs, op, rhs))
}
/// 对规范化文本进行子串匹配。
pub(crate) fn contains(raw: &str, query: &str) -> bool {
    normalize(raw).contains(&normalize(query))
}
/// 比较两个文本的规范化结果。
pub(crate) fn equal(raw: &str, query: &str) -> bool {
    normalize(raw) == normalize(query)
}

/// 判断附件是否有本地路径或云端对象。
fn available_attachment(a: &AttachmentSnapshot) -> bool {
    !a.path.is_empty() || !a.cloud_name.is_empty()
}

/// 统计指定文献下的目标实体。
fn count(p: &PaperSnapshot, ctx: &QueryContext<'_>, target: &str) -> usize {
    match target {
        "annotations" => p.pdf_annotations.len(),
        "notes" => {
            let n = active_notes(p, ctx).count();
            if n == 0 && !p.notes.is_empty() { 1 } else { n }
        }
        "attachments" => p
            .attachments
            .iter()
            .filter(|a| available_attachment(a))
            .count(),
        "pdfs" => p
            .attachments
            .iter()
            .filter(|a| a.kind == "pdf" && available_attachment(a))
            .count(),
        _ => 0,
    }
}

/// 判断文献是否具有指定附件、内容或状态。
fn matches_has(p: &PaperSnapshot, ctx: &QueryContext<'_>, target: &str) -> bool {
    match target {
        "pdf" => {
            !p.pdf_path.is_empty()
                || !p.pdf_file_name.is_empty()
                || !p.pdf_cloud_name.is_empty()
                || count(p, ctx, "pdfs") > 0
        }
        "epub" | "snapshot" | "supp" => p
            .attachments
            .iter()
            .any(|a| a.kind == target && available_attachment(a)),
        "attachment" | "attachments" => count(p, ctx, "attachments") > 0,
        "notes" | "annotations" => count(p, ctx, target) > 0,
        "unread" | "reading" | "read" | "trash" | "trashed" | "deleted" => matches_is(p, target),
        "doi" | "abstract" | "venue" | "lastread" => field_present(p, ctx, target),
        _ => false,
    }
}

/// 检查指定字段或关联对象是否存在有效内容。
fn field_present(p: &PaperSnapshot, ctx: &QueryContext<'_>, target: &str) -> bool {
    match target {
        "pdf" | "epub" | "snapshot" | "supp" | "attachment" | "attachments" | "notes"
        | "annotations" => matches_has(p, ctx, target),
        "lastread" | "lastreadat" | "readat" => p.last_read_at.is_some(),
        "year" => p.year.is_some(),
        "citations" | "cited" => p.citations.is_some(),
        "rating" => true,
        "status" => !p.status.trim().is_empty(),
        "folder" | "folderid" => !p.folder_ids.is_empty(),
        "author" | "authors" => !p.authors.is_empty(),
        "tag" | "tags" => !p.tags.is_empty(),
        "journal" => !p.venue.trim().is_empty(),
        "type" | "entrytype" => !p.entry_type.is_empty(),
        "bibkey" => !p.key.is_empty(),
        "sourcetype" => !p.source_type.is_empty(),
        _ => paper_text_field(p, target).is_some_and(|s| !s.trim().is_empty()),
    }
}

/// 判断文献阅读或回收站状态是否符合条件。
fn matches_is(p: &PaperSnapshot, state: &str) -> bool {
    match state.to_ascii_lowercase().as_str() {
        "trash" | "trashed" | "deleted" => p.deleted_at.is_some(),
        "unread" => p.status == "unread",
        "reading" | "read" => p.status == "reading" || p.status == "read",
        _ => false,
    }
}

/// 按目录名称或标识及其子树匹配文献归属。
fn matches_folder(
    p: &PaperSnapshot,
    folders: &[FolderSnapshot],
    name: &str,
    stable_id: bool,
) -> bool {
    let mut allowed: HashSet<&str> = folders
        .iter()
        .filter(|f| {
            f.deleted_at.is_none()
                && if stable_id {
                    f.id == name
                } else {
                    equal(&f.name, name)
                }
        })
        .map(|f| f.id.as_str())
        .collect();
    expand_folders(folders, &mut allowed);
    p.folder_ids.iter().any(|id| allowed.contains(id.as_str()))
}

/// 遍历未删除的目录后代并扩充匹配范围。
fn expand_folders<'a>(folders: &'a [FolderSnapshot], allowed: &mut HashSet<&'a str>) {
    let mut children: std::collections::HashMap<&str, Vec<&str>> = std::collections::HashMap::new();
    for f in folders.iter().filter(|f| f.deleted_at.is_none()) {
        children
            .entry(f.parent_id.as_str())
            .or_default()
            .push(f.id.as_str());
    }
    let mut queue: Vec<_> = allowed.iter().copied().collect();
    while let Some(parent) = queue.pop() {
        if let Some(ids) = children.get(parent) {
            queue.extend(ids.iter().copied().filter(|id| allowed.insert(id)));
        }
    }
}

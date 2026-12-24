//! 批注、笔记与附件同对象布尔组求值。

use crate::ast::{ObjectScope, QueryExpr, SubCond};
use crate::matcher::{QueryContext, active_notes, compare_opt, contains, equal};
use litboard_model::{AnnotationSnapshot, AttachmentSnapshot, NoteSnapshot, PaperSnapshot};

/// 判断是否存在满足组内条件的同一个对象。
pub(crate) fn matches_group(
    p: &PaperSnapshot,
    ctx: &QueryContext<'_>,
    scope: ObjectScope,
    child: &QueryExpr,
) -> bool {
    match scope {
        ObjectScope::Annotation => p
            .pdf_annotations
            .iter()
            .any(|a| object_expr(child, &|e| match_ann(a, e))),
        ObjectScope::Note => {
            active_notes(p, ctx).any(|n| object_expr(child, &|e| match_note(n, e)))
        }
        ObjectScope::Attachment => p
            .attachments
            .iter()
            .any(|a| object_expr(child, &|e| match_attachment(a, e))),
    }
}

/// 以指定叶节点规则递归求值对象布尔条件。
pub(crate) fn object_expr(expr: &QueryExpr, leaf: &impl Fn(&QueryExpr) -> bool) -> bool {
    match expr {
        QueryExpr::And { children } => children.iter().all(|c| object_expr(c, leaf)),
        QueryExpr::Or { children } => children.iter().any(|c| object_expr(c, leaf)),
        QueryExpr::Not { child } => !object_expr(child, leaf),
        _ => leaf(expr),
    }
}

/// 将旧版子条件转为查询表达式并应用否定标记。
pub(crate) fn legacy_condition(cond: &SubCond, leaf: impl Fn(&QueryExpr) -> bool) -> bool {
    let expr = if cond.field.is_empty() {
        QueryExpr::Term {
            value: cond.value.clone(),
        }
    } else {
        QueryExpr::Field {
            field: cond.field.clone(),
            op: cond.op,
            value: cond.value.clone(),
        }
    };
    leaf(&expr) != cond.negated
}

/// 匹配批注文本、颜色、类型、标签及实际页码。
pub(crate) fn match_ann(ann: &AnnotationSnapshot, expr: &QueryExpr) -> bool {
    match expr {
        QueryExpr::Term { value } => contains(&ann.text, value) || contains(&ann.comment, value),
        QueryExpr::Field { field, op, value } => match field.as_str() {
            "text" | "quote" => contains(&ann.text, value),
            "comment" | "note" => contains(&ann.comment, value),
            "color" => equal(&ann.color, value),
            "type" => equal(&ann.kind, value),
            "tag" | "tags" => ann.tags.iter().any(|t| equal(t, value)),
            "page" => compare_opt(ann.position.page_index.map(|i| i + 1), *op, value),
            _ => false,
        },
        _ => false,
    }
}

/// 匹配笔记标题、正文或内容格式。
pub(crate) fn match_note(note: &NoteSnapshot, expr: &QueryExpr) -> bool {
    match expr {
        QueryExpr::Term { value } => contains(&note.title, value) || contains(&note.content, value),
        QueryExpr::Field { field, value, .. } => match field.as_str() {
            "title" => contains(&note.title, value),
            "content" | "text" => contains(&note.content, value),
            "format" => equal(&note.format, value),
            _ => false,
        },
        _ => false,
    }
}

/// 匹配附件名称、路径、类型及Zotero标识。
pub(crate) fn match_attachment(att: &AttachmentSnapshot, expr: &QueryExpr) -> bool {
    match expr {
        QueryExpr::Term { value } => [
            att.file_name.as_str(),
            &att.path,
            &att.kind,
            att.zotero_key.as_deref().unwrap_or(""),
        ]
        .iter()
        .any(|s| contains(s, value)),
        QueryExpr::Field { field, value, .. } => match field.as_str() {
            "kind" => contains(&att.kind, value),
            "fileName" => contains(&att.file_name, value),
            "path" => contains(&att.path, value),
            "zotero" => contains(att.zotero_key.as_deref().unwrap_or(""), value),
            _ => false,
        },
        _ => false,
    }
}

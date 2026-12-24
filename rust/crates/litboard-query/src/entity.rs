//! 依照文献查询 AST 下钻批注、笔记和附件对象。

use crate::ast::{ObjectScope, QueryAst, QueryExpr};
use crate::matcher::{QueryContext, active_notes, eval_expr};
use crate::object_match::{match_ann, match_attachment, match_note, object_expr};
use litboard_model::{AnnotationSnapshot, AttachmentSnapshot, NoteSnapshot, PaperSnapshot};

/// 选定的跨层级匹配对象。
#[derive(Clone, Copy)]
pub enum QueryEntity<'a> {
    /// 批注。
    Annotation(&'a AnnotationSnapshot),
    /// 关联笔记。
    Note(&'a NoteSnapshot),
    /// 附件。
    Attachment(&'a AttachmentSnapshot),
}

impl QueryEntity<'_> {
    /// 返回待检索实体所属的对象范围。
    fn scope(self) -> ObjectScope {
        match self {
            Self::Annotation(_) => ObjectScope::Annotation,
            Self::Note(_) => ObjectScope::Note,
            Self::Attachment(_) => ObjectScope::Attachment,
        }
    }
    /// 按实体类型执行正则或对象条件匹配。
    fn matches(self, expr: &QueryExpr) -> bool {
        if let QueryExpr::Regex { pattern } = expr {
            let raw = match self {
                Self::Annotation(a) => format!("{} {}", a.text, a.comment),
                Self::Note(n) => format!("{} {}", n.title, n.content),
                Self::Attachment(a) => format!("{} {} {}", a.file_name, a.path, a.kind),
            };
            return pattern.matches(&raw);
        }
        object_expr(expr, &|e| match self {
            Self::Annotation(a) => match_ann(a, e),
            Self::Note(n) => match_note(n, e),
            Self::Attachment(a) => match_attachment(a, e),
        })
    }
}

/// 文献级条件须满足，正向实体条件决定显示哪些对象。
pub fn matches_entity_query(
    ast: &QueryAst,
    paper: &PaperSnapshot,
    ctx: &QueryContext<'_>,
    entity: QueryEntity<'_>,
) -> bool {
    ast.root.as_ref().is_none_or(|expr| {
        paper_matches(expr, paper, ctx, entity.scope())
            && positive_match(expr, entity).unwrap_or(true)
    })
}

/// 判断文献及指定实体范围是否满足查询条件。
fn paper_matches(
    expr: &QueryExpr,
    p: &PaperSnapshot,
    ctx: &QueryContext<'_>,
    scope: ObjectScope,
) -> bool {
    match expr {
        QueryExpr::And { children } => children.iter().all(|c| paper_matches(c, p, ctx, scope)),
        QueryExpr::Or { children } => children.iter().any(|c| paper_matches(c, p, ctx, scope)),
        QueryExpr::Not { child } => !paper_matches(child, p, ctx, scope),
        QueryExpr::Term { .. } | QueryExpr::Regex { .. } => {
            eval_expr(expr, p, ctx)
                || match scope {
                    ObjectScope::Annotation => p
                        .pdf_annotations
                        .iter()
                        .any(|a| QueryEntity::Annotation(a).matches(expr)),
                    ObjectScope::Note => {
                        active_notes(p, ctx).any(|n| QueryEntity::Note(n).matches(expr))
                    }
                    ObjectScope::Attachment => p
                        .attachments
                        .iter()
                        .any(|a| QueryEntity::Attachment(a).matches(expr)),
                }
        }
        _ => eval_expr(expr, p, ctx),
    }
}

/// 提取正向实体条件并判断当前对象是否命中。
fn positive_match(expr: &QueryExpr, entity: QueryEntity<'_>) -> Option<bool> {
    match expr {
        QueryExpr::And { children } | QueryExpr::Or { children } => children
            .iter()
            .filter_map(|c| positive_match(c, entity))
            .reduce(|a, b| a || b),
        QueryExpr::ObjectGroup { scope, child } if *scope == entity.scope() => {
            Some(entity.matches(child))
        }
        QueryExpr::Term { .. } | QueryExpr::Regex { .. } => Some(entity.matches(expr)),
        _ => None,
    }
}

/// 主题笔记独立检索，不借用任意文献的元数据。
pub fn matches_topic_note(ast: &QueryAst, note: &NoteSnapshot) -> bool {
    if !note.paper_id.is_empty() || note.deleted_at.is_some() { return false; }
    let entity = QueryEntity::Note(note);
    ast.root.as_ref().is_none_or(|root| object_expr(root, &|expr| match expr {
        QueryExpr::ObjectGroup { scope: ObjectScope::Note, child } => entity.matches(child),
        QueryExpr::NoteGroup { conds } => conds.iter().all(|c| {
            crate::object_match::legacy_condition(c, |e| match_note(note, e))
        }),
        _ => entity.matches(expr),
    }))
}

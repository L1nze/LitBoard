//! Word 引文转换与文献排序。
#![forbid(unsafe_code)]
use litboard_integrations::{DocumentFieldSnapshot, convert_zotero_field_code, format_citation_field_code, parse_citation_field_code};
use litboard_model::{PaperSnapshot, WorkspaceSnapshot};
use std::collections::BTreeMap;

/// 按首次出现顺序提取引用文献。
pub(super) fn collect_cited_papers<'a>(fields: &[DocumentFieldSnapshot], ws: &'a WorkspaceSnapshot) -> Vec<&'a PaperSnapshot> {
    let mut out = Vec::new();
    for f in fields {
        if let Ok(payload) = parse_citation_field_code(&f.code) {
            for item in payload.items {
                if let Some(p) = ws.papers.iter().find(|p| p.id.as_str() == item.paper_id)
                    && !out.iter().any(|x: &&PaperSnapshot| x.id == p.id) { out.push(p); }
            }
        }
    }
    out
}

/// 原位转换可解析的 Zotero 引文。
pub(super) fn convert_fields_from_zotero(mut fields: Vec<DocumentFieldSnapshot>, ws: &WorkspaceSnapshot) -> (usize, Vec<DocumentFieldSnapshot>) {
    let zmap: BTreeMap<&str, String> = ws.papers.iter().filter(|p| p.deleted_at.is_none() && !p.zotero_key.is_empty())
        .map(|p| (p.zotero_key.as_str(), p.id.as_str().to_owned())).collect();
    let mut converted = 0;
    for field in &mut fields {
        if let Ok(payload) = convert_zotero_field_code(&field.code, |k| zmap.get(k).cloned())
            && let Ok(code) = format_citation_field_code(&payload) {
            converted += 1;
            field.code = code;
        }
    }
    (converted, fields)
}

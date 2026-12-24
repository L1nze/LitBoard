//! MCP 目录检索与详情，按预算缩减摘要或延迟读取大字段。

use crate::McpError;
use crate::budget::{
    budget_error, encode_cursor, fits_response, fitting_utf16_end, offset_of, resolve_offset, result_limit, slice_utf16, utf16_len,
};
use crate::store::McpLibraryStore;
use litboard_protocol::{NoteSnapshot, PaperSnapshot};
use serde_json::{Value, json};

/// 按关键词、年份和标签分页返回摘要。
pub fn search_papers(store: &dyn McpLibraryStore, args: &Value) -> Result<Value, McpError> {
    let ws = store.workspace()?;
    let matches: Vec<_> = ws.papers.iter().filter(|p| p.deleted_at.is_none() && paper_matches(p, args)).collect();
    let offset = resolve_offset(args).min(matches.len());
    let end = (offset + result_limit(args, 20)).min(matches.len());
    let mut rows = Vec::new();
    for paper in &matches[offset..end] {
        rows.push(paper_summary(paper));
        let page = build_search_page(matches.len(), offset, &rows);
        if !fits_response(&page) {
            let oversized = rows.pop().expect("appended summary");
            if rows.is_empty() {
                rows.push(compact_summary(oversized));
            }
            break;
        }
    }
    let page = build_search_page(matches.len(), offset, &rows);
    if !fits_response(&page) {
        return Err(budget_error("文献标识超出字节预算"));
    }
    Ok(page)
}

/// 按实际返回条数计算列表续页位置。
fn build_search_page(total: usize, offset: usize, papers: &[Value]) -> Value {
    let end = offset + papers.len();
    let next = (end < total).then_some(end);
    json!({"total":total, "offset":offset, "nextOffset":next, "nextCursor":next.map(encode_cursor), "papers":papers})
}

/// 对书目、标签和年份执行组合筛选。
fn paper_matches(paper: &PaperSnapshot, args: &Value) -> bool {
    let from = args.get("yearFrom").and_then(Value::as_i64);
    let to = args.get("yearTo").and_then(Value::as_i64);
    if from.is_some_and(|y| paper.year.is_none_or(|actual| actual < y))
        || to.is_some_and(|y| paper.year.is_none_or(|actual| actual > y))
    {
        return false;
    }
    let tag = parameter(args, "tag").to_lowercase();
    if !tag.is_empty() && !paper.tags.iter().any(|t| t.to_lowercase() == tag) {
        return false;
    }
    let query = parameter(args, "query").to_lowercase();
    query.is_empty()
        || format!("{} {} {} {} {}", paper.title, paper.authors.join(" "), paper.venue, paper.doi, paper.key)
            .to_lowercase()
            .contains(&query)
}

/// 读取去除首尾空白的参数。
fn parameter<'a>(args: &'a Value, key: &str) -> &'a str {
    args.get(key).and_then(Value::as_str).unwrap_or("").trim()
}

/// 投影列表使用的书目字段。
fn paper_summary(paper: &PaperSnapshot) -> Value {
    json!({
        "id":paper.id.as_str(), "citekey":paper.key, "title":paper.title, "authors":paper.authors,
        "year":paper.year, "venue":paper.venue, "doi":paper.doi, "tags":paper.tags, "attachmentCount":paper.attachments.len()
    })
}

/// 缩减长字符串和列表并保留原始文献 ID。
fn compact_summary(mut row: Value) -> Value {
    let shorten = |v: &Value| slice_utf16(v.as_str().unwrap_or_default(), 0, 240).0;
    for key in ["title", "citekey", "venue", "doi"] {
        row[key] = json!(shorten(&row[key]));
    }
    for key in ["authors", "tags"] {
        let items: Vec<_> = row[key].as_array().into_iter().flatten().take(4).map(shorten).collect();
        row[key] = json!(items);
    }
    row["summaryTruncated"] = json!(true);
    row
}

/// 按 ID 优先匹配，并支持延迟字段续读。
pub fn get_paper(store: &dyn McpLibraryStore, args: &Value) -> Result<Value, McpError> {
    let ws = store.workspace()?;
    let id = parameter(args, "id");
    let key = parameter(args, "citekey").to_lowercase();
    let visible = || ws.papers.iter().filter(|p| p.deleted_at.is_none());
    let paper = visible()
        .find(|p| !id.is_empty() && p.id.as_str() == id)
        .or_else(|| visible().find(|p| !key.is_empty() && p.key.to_lowercase() == key));
    let Some(paper) = paper else {
        return Ok(json!({"found":false}));
    };
    let notes: Vec<_> =
        ws.notes.iter().filter(|n| n.deleted_at.is_none() && n.paper_id == paper.id.as_str()).map(project_note).collect();
    let detail =
        json!({"found":true, "paper":project_paper(paper, notes.is_empty()), "metadataIssues":metadata_issues(paper), "notes":notes});
    let field = parameter(args, "field");
    if !field.is_empty() {
        return read_detail_field(&detail, field, offset_of(args.get("fromChar")));
    }
    bound_detail_response(detail)
}

/// 投影关联笔记的公开字段。
fn project_note(note: &NoteSnapshot) -> Value {
    json!({"id":note.id, "title":note.title, "content":note.content, "createdAt":note.created_at, "updatedAt":note.updated_at})
}

/// 投影公开详情并去除同步和本机路径。
fn project_paper(paper: &PaperSnapshot, legacy_notes: bool) -> Value {
    let mut value = serde_json::to_value(paper).expect("serializable paper");
    let fields = [
        "id",
        "key",
        "entryType",
        "sourceType",
        "originalType",
        "bibtexFlavor",
        "title",
        "authors",
        "creators",
        "date",
        "accessDate",
        "year",
        "venue",
        "volume",
        "issue",
        "pages",
        "publisher",
        "place",
        "series",
        "journalAbbreviation",
        "issn",
        "isbn",
        "edition",
        "language",
        "doi",
        "url",
        "abstract",
        "citations",
        "citationSource",
        "citationUpdatedAt",
        "oaUrl",
        "openalexId",
        "bibtexExtra",
        "folderIds",
        "relatedIds",
        "researchIds",
        "tags",
        "status",
        "rating",
        "journalRank",
        "addedAt",
        "updatedAt",
        "lastReadAt",
        "pdfAnnotations",
    ];
    value.as_object_mut().expect("paper object").retain(|key, _| fields.contains(&key.as_str()));
    if legacy_notes && !paper.notes.is_empty() {
        value["notes"] = json!(paper.notes);
    }
    if let Some(annotations) = value["pdfAnnotations"].as_array_mut() {
        for annotation in annotations.iter_mut().filter_map(Value::as_object_mut) {
            for key in ["imagePath", "cloudName", "cloudHash", "cloudSize", "sourceLibraryId", "zoteroKey"] {
                annotation.remove(key);
            }
        }
    }
    value["attachments"] = json!(
        paper.attachments.iter().map(|a| json!({"id":a.id.as_str(), "kind":a.kind, "fileName":a.file_name})).collect::<Vec<_>>()
    );
    value
}

/// 区分已标记的摘要预览和疑似截断。
fn metadata_issues(paper: &PaperSnapshot) -> Vec<&'static str> {
    let mut issues = Vec::new();
    if paper.authors.is_empty() {
        issues.push("missing_authors");
    }
    let current = paper.abstract_text.trim_end();
    if current.trim_start().is_empty() {
        issues.push("missing_abstract");
    } else if paper.source_meta.get("abstractPreview").and_then(Value::as_str) == Some(paper.abstract_text.as_str()) {
        issues.push("abstract_preview");
    } else if current.ends_with('…') || current.ends_with("...") {
        issues.push("possible_abstract_preview");
    }
    issues
}

/// 保留 ID 并从最大详情字段开始延期。
fn bound_detail_response(mut detail: Value) -> Result<Value, McpError> {
    if fits_response(&detail) {
        return Ok(detail);
    }
    let mut fields = detail_fields(&detail);
    fields.sort_by_key(|(_, bytes)| std::cmp::Reverse(*bytes));
    detail["deferredFields"] = json!([]);
    for (key, _) in fields {
        if let Some(field) = key.strip_prefix("paper.") {
            detail["paper"].as_object_mut().expect("paper object").remove(field);
        } else {
            detail.as_object_mut().expect("detail object").remove(&key);
        }
        detail["deferredFields"].as_array_mut().expect("field array").push(json!(key));
        if fits_response(&detail) {
            return Ok(detail);
        }
    }
    Err(budget_error("文献标识超出字节预算"))
}

/// 收集可延迟字段及序列化体积。
fn detail_fields(detail: &Value) -> Vec<(String, usize)> {
    let mut fields: Vec<_> = detail["paper"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(k, _)| k.as_str() != "id")
        .map(|(k, v)| (format!("paper.{k}"), v.to_string().len()))
        .collect();
    fields.push(("notes".into(), detail["notes"].to_string().len()));
    fields
}

/// 以 UTF-16 安全边界截取单个字段。
fn read_detail_field(detail: &Value, field: &str, from_char: usize) -> Result<Value, McpError> {
    let target =
        if field == "notes" { detail.get("notes") } else { field.strip_prefix("paper.").and_then(|key| detail["paper"].get(key)) };
    let value = target.ok_or_else(|| McpError::InvalidParams("未知详情字段".into()))?;
    let (encoding, text) = value.as_str().map_or_else(|| ("json", value.to_string()), |s| ("text", s.to_owned()));
    let total = utf16_len(&text);
    let (_, start) = slice_utf16(&text, from_char.min(total), from_char.min(total));
    let make = |end| {
        let (chunk, safe_end) = slice_utf16(&text, start, end);
        json!({
            "found":true, "paperId":detail["paper"]["id"], "field":field, "encoding":encoding,
            "fromChar":start, "charOffset":start, "charTotal":total, "nextFromChar":(safe_end < total).then_some(safe_end), "text":chunk
        })
    };
    let end = fitting_utf16_end(&text, start, |end| fits_response(&make(end)));
    let result = make(end);
    if (end == start && end < total) || !fits_response(&result) {
        return Err(budget_error("无法装入详情字段"));
    }
    Ok(result)
}

//! MCP 目录检索与文献详情工具：`search_papers`（游标/偏移分页）与 `get_paper`（延迟字段续读）。

use crate::McpError;
use crate::budget::{
    encode_cursor, fits_response, fitting_utf16_end, offset_of, resolve_offset, result_limit,
    slice_utf16, utf16_len,
};
use crate::store::McpLibraryStore;
use litboard_protocol::{NoteSnapshot, PaperSnapshot};
use serde_json::{Map, Value, json};

/// 检索本地文献元数据：支持子串、年份范围、精确标签与 `cursor/offset + limit` 分页。
pub fn search_papers(store: &dyn McpLibraryStore, args: &Value) -> Result<Value, McpError> {
    let ws = store.workspace()?;
    let matches: Vec<&PaperSnapshot> = ws
        .papers
        .iter()
        .filter(|p| p.deleted_at.is_none() && paper_matches(p, args))
        .collect();
    let offset = resolve_offset(args).min(matches.len());
    let limit = result_limit(args, 20);
    let end_cap = (offset + limit).min(matches.len());
    let mut rows: Vec<Value> = Vec::new();
    let mut next_offset: Option<usize> = None;

    for paper in &matches[offset..end_cap] {
        rows.push(paper_summary(paper));
        let cur_end = offset + rows.len();
        next_offset = (cur_end < matches.len()).then_some(cur_end);
        let candidate = build_search_page(matches.len(), offset, next_offset, &rows);
        if !fits_response(&candidate) {
            let oversized = rows.pop().unwrap_or(Value::Null);
            if rows.is_empty() {
                rows.push(compact_summary(oversized));
            } else {
                next_offset = Some(cur_end - 1);
            }
            break;
        }
    }
    Ok(build_search_page(matches.len(), offset, next_offset, &rows))
}

/// 组装 `search_papers` 响应对象（同时返回 `nextOffset` 与 `nextCursor`）。
fn build_search_page(
    total: usize,
    offset: usize,
    next_offset: Option<usize>,
    papers: &[Value],
) -> Value {
    json!({
        "total": total,
        "offset": offset,
        "nextOffset": next_offset,
        "nextCursor": next_offset.map(encode_cursor),
        "papers": papers
    })
}

/// 判断单篇文献是否满足检索条件。
fn paper_matches(paper: &PaperSnapshot, args: &Value) -> bool {
    if let Some(y_from) = args.get("yearFrom").and_then(Value::as_i64)
        && paper.year.is_none_or(|y| y < y_from)
    {
        return false;
    }
    if let Some(y_to) = args.get("yearTo").and_then(Value::as_i64)
        && paper.year.is_none_or(|y| y > y_to)
    {
        return false;
    }
    let tag = args.get("tag").and_then(Value::as_str).unwrap_or("").trim().to_ascii_lowercase();
    if !tag.is_empty() && !paper.tags.iter().any(|t| t.to_ascii_lowercase() == tag) {
        return false;
    }
    let query = args.get("query").and_then(Value::as_str).unwrap_or("").trim().to_ascii_lowercase();
    if query.is_empty() {
        return true;
    }
    let haystack = format!(
        "{} {} {} {} {}",
        paper.title,
        paper.authors.join(" "),
        paper.venue,
        paper.doi,
        paper.key
    )
    .to_ascii_lowercase();
    haystack.contains(&query)
}

/// 构造文献列表摘要行。
fn paper_summary(paper: &PaperSnapshot) -> Value {
    json!({
        "id": paper.id.as_str(),
        "citekey": paper.key,
        "title": paper.title,
        "authors": paper.authors,
        "year": paper.year,
        "venue": paper.venue,
        "doi": paper.doi,
        "tags": paper.tags,
        "attachmentCount": paper.attachments.len()
    })
}

/// 单行摘要超预算时截断长字段并标记 `summaryTruncated`。
fn compact_summary(mut row: Value) -> Value {
    let shorten = |s: &str| s.chars().take(240).collect::<String>();
    if let Some(obj) = row.as_object_mut() {
        for key in ["title", "citekey", "venue", "doi"] {
            if let Some(val) = obj.get(key).and_then(Value::as_str) {
                obj.insert(key.into(), Value::String(shorten(val)));
            }
        }
        obj.insert("summaryTruncated".into(), Value::Bool(true));
    }
    row
}

/// 按 ID 或大小写不敏感 citekey 读取文献详情；传入 `field` 时支持 `fromChar` 续读。
pub fn get_paper(store: &dyn McpLibraryStore, args: &Value) -> Result<Value, McpError> {
    let ws = store.workspace()?;
    let id = args.get("id").and_then(Value::as_str).unwrap_or("").trim();
    let citekey = args.get("citekey").and_then(Value::as_str).unwrap_or("").trim().to_ascii_lowercase();
    let paper = ws.papers.iter().filter(|p| p.deleted_at.is_none()).find(|p| {
        (!id.is_empty() && p.id.as_str() == id)
            || (!citekey.is_empty() && p.key.to_ascii_lowercase() == citekey)
    });
    let Some(paper) = paper else {
        return Ok(json!({ "found": false }));
    };
    let notes: Vec<Value> = ws
        .notes
        .iter()
        .filter(|n| n.deleted_at.is_none() && n.paper_id == paper.id.as_str())
        .map(project_note)
        .collect();
    let detail = build_paper_detail(paper, notes);
    if let Some(field) = args.get("field").and_then(Value::as_str)
        && !field.trim().is_empty()
    {
        return read_detail_field(&detail, field.trim(), offset_of(args.get("fromChar")));
    }
    Ok(bound_detail_response(detail))
}

/// 投影关联笔记的只读公开字段。
fn project_note(note: &NoteSnapshot) -> Value {
    json!({
        "id": note.id,
        "title": note.title,
        "content": note.content,
        "createdAt": note.created_at,
        "updatedAt": note.updated_at
    })
}

/// 构造剔除本机路径后的文献详情对象与 `metadataIssues`。
fn build_paper_detail(paper: &PaperSnapshot, notes: Vec<Value>) -> Value {
    let mut issues = Vec::new();
    if paper.authors.is_empty() {
        issues.push("missing_authors");
    }
    if paper.abstract_text.trim().is_empty() {
        issues.push("missing_abstract");
    }
    let attachments: Vec<Value> = paper
        .attachments
        .iter()
        .map(|a| json!({ "id": a.id.as_str(), "kind": a.kind, "fileName": a.file_name }))
        .collect();
    let mut paper_obj = serde_json::to_value(paper).unwrap_or_else(|_| json!({}));
    if let Some(map) = paper_obj.as_object_mut() {
        for hidden in ["pdfPath", "pdfSyncSignature", "pdfCloudName", "pdfFingerprint", "pdfFileName", "deletedAt"] {
            map.remove(hidden);
        }
        map.insert("attachments".into(), Value::Array(attachments));
    }
    json!({ "found": true, "paper": paper_obj, "metadataIssues": issues, "notes": notes })
}

/// 当详情超出响应预算时按字段字节数从大到小移入 `deferredFields`。
fn bound_detail_response(mut detail: Value) -> Value {
    if fits_response(&detail) {
        return detail;
    }
    let mut sizes: Vec<(String, usize)> = Vec::new();
    if let Some(p) = detail.get("paper").and_then(Value::as_object) {
        for (k, v) in p {
            if k != "id" {
                sizes.push((format!("paper.{k}"), serde_json::to_string(v).map_or(0, |s| s.len())));
            }
        }
    }
    if let Some(n) = detail.get("notes") {
        sizes.push(("notes".into(), serde_json::to_string(n).map_or(0, |s| s.len())));
    }
    sizes.sort_by_key(|a| std::cmp::Reverse(a.1));
    let mut deferred = Vec::new();
    for (key, _) in sizes {
        deferred.push(Value::String(key.clone()));
        if key == "notes" {
            if let Some(root) = detail.as_object_mut() { root.remove("notes"); }
        } else if let Some(field) = key.strip_prefix("paper.")
            && let Some(p) = detail.get_mut("paper").and_then(Value::as_object_mut)
        {
            p.remove(field);
        }
        if let Some(root) = detail.as_object_mut() {
            root.insert("deferredFields".into(), Value::Array(deferred.clone()));
        }
        if fits_response(&detail) {
            break;
        }
    }
    detail
}

/// 按 UTF-16 `fromChar` 续读单个延迟详情字段。
fn read_detail_field(detail: &Value, field: &str, from_char: usize) -> Result<Value, McpError> {
    let val = if field == "notes" {
        detail.get("notes")
    } else if let Some(k) = field.strip_prefix("paper.") {
        detail.get("paper").and_then(Value::as_object).and_then(|m: &Map<String, Value>| m.get(k))
    } else {
        None
    };
    let Some(target) = val else {
        return Err(McpError::InvalidParams(format!("未知详情字段：{field}")));
    };
    let (encoding, text) = match target.as_str() {
        Some(s) => ("text", s.to_owned()),
        None => ("json", serde_json::to_string(target).unwrap_or_default()),
    };
    let total = utf16_len(&text);
    let start = from_char.min(total);
    let paper_id = detail.pointer("/paper/id").and_then(Value::as_str).unwrap_or("");
    let make = |end: usize| {
        let (chunk, safe_end) = slice_utf16(&text, start, end);
        json!({
            "found": true,
            "paperId": paper_id,
            "field": field,
            "encoding": encoding,
            "fromChar": start,
            "charOffset": start,
            "charTotal": total,
            "nextFromChar": (safe_end < total).then_some(safe_end),
            "text": chunk
        })
    };
    let end = fitting_utf16_end(&text, start, |e| fits_response(&make(e)));
    Ok(make(end))
}

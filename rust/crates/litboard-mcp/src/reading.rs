//! MCP 全文续读与全文检索：`read_paper_pages`（`fromChar/charOffset/charTotal`）与 `search_fulltext`。

use crate::McpError;
use crate::budget::{
    encode_cursor, fits_response, fitting_utf16_end, offset_of, resolve_offset, result_limit,
    slice_utf16, utf16_len,
};
use crate::store::McpLibraryStore;
use litboard_protocol::PaperSnapshot;
use serde_json::{Value, json};
use std::collections::BTreeSet;

const PAGE_CHARS: usize = 3500;
const CUT_MARKER: &str = "…[截断]";

/// 读取已索引文献页（1 基页码，单页上限 3500 UTF-16 码元，支持 `fromChar/charOffset/charTotal` 续读）。
pub fn read_paper_pages(store: &dyn McpLibraryStore, args: &Value) -> Result<Value, McpError> {
    let paper_id = args.get("paperId").and_then(Value::as_str).unwrap_or("").trim();
    if paper_id.is_empty() {
        return Err(McpError::InvalidParams("paperId is required".into()));
    }
    let ws = store.workspace()?;
    let paper = ws.papers.iter().find(|p| p.id.as_str() == paper_id && p.deleted_at.is_none());
    let from_char = offset_of(args.get("fromChar"));
    let from_page = offset_of(args.get("fromPage")).max(1);
    let default_to = if from_char > 0 { from_page } else { from_page + 4 };
    let req_to = args.get("toPage").and_then(Value::as_u64).map_or(default_to, |v| v as usize);
    let to_page = req_to.clamp(from_page, from_page + 19);
    let att_id = resolve_attachment_id(paper, args);
    let Some(paper) = paper else {
        return Ok(unindexed_response(paper_id, &att_id, from_page, to_page, "paper_not_found"));
    };
    let primary_pdf = paper.attachments.iter().find(|a| a.kind == "pdf").map(|a| a.id.as_str());
    let legacy_fallback = primary_pdf == Some(att_id.as_str());
    let Some(all_pages) = store.indexed_pages(paper_id, &att_id, legacy_fallback)? else {
        return Ok(unindexed_response(paper_id, &att_id, from_page, to_page, "not_indexed"));
    };
    if all_pages.is_empty() {
        return Ok(json!({
            "paperId": paper_id, "attachmentId": att_id, "fromPage": from_page, "toPage": to_page,
            "indexed": true, "total": 0, "reason": "empty_index", "pages": [], "next": null
        }));
    }
    Ok(build_pages_window(paper_id, &att_id, from_page, to_page, from_char, &all_pages))
}

/// 组装连续页响应窗口，遇到单页字符上限或响应预算上限时停在首个未读位置。
fn build_pages_window(
    paper_id: &str,
    att_id: &str,
    from_page: usize,
    to_page: usize,
    from_char: usize,
    all_pages: &[String],
) -> Value {
    let total = all_pages.len();
    let mut pages_out: Vec<Value> = Vec::new();
    let mut next_val = Value::Null;
    for page_no in from_page..=to_page.min(total) {
        let raw = &all_pages[page_no - 1];
        let char_total = utf16_len(raw);
        let char_offset = if page_no == from_page { from_char.min(char_total) } else { 0 };
        let cap_end = (char_offset + PAGE_CHARS).min(char_total);
        let make_page = |end: usize| {
            let (slice, safe_end) = slice_utf16(raw, char_offset, end);
            let partial = safe_end < char_total;
            let text = if partial { format!("{slice}{CUT_MARKER}") } else { slice };
            let next_from = partial.then_some(safe_end);
            let page_obj = json!({
                "page": page_no,
                "charOffset": char_offset,
                "charTotal": char_total,
                "nextFromChar": next_from,
                "text": text
            });
            let next = compute_next_read(paper_id, att_id, page_no, total, next_from);
            (page_obj, next)
        };
        let (mut page_obj, mut next_obj) = make_page(cap_end);
        let candidate = wrap_pages_response(paper_id, att_id, from_page, to_page, total, &pages_out, Some(&page_obj), &next_obj);
        if !fits_response(&candidate) {
            let fit = fitting_utf16_end(raw, char_offset, |end| {
                let (p, n) = make_page(end.min(cap_end));
                fits_response(&wrap_pages_response(paper_id, att_id, from_page, to_page, total, &pages_out, Some(&p), &n))
            });
            if fit <= char_offset && !pages_out.is_empty() {
                break;
            }
            let (p, n) = make_page(fit.min(cap_end));
            page_obj = p;
            next_obj = n;
        }
        let stopped_mid_page = !page_obj.get("nextFromChar").is_none_or(Value::is_null);
        pages_out.push(page_obj);
        next_val = next_obj;
        if stopped_mid_page {
            break;
        }
    }
    wrap_pages_response(paper_id, att_id, from_page, to_page, total, &pages_out, None, &next_val)
}

/// 包装页窗口响应对象。
#[allow(clippy::too_many_arguments)]
fn wrap_pages_response(
    paper_id: &str,
    att_id: &str,
    from_page: usize,
    to_page: usize,
    total: usize,
    pages: &[Value],
    extra: Option<&Value>,
    next: &Value,
) -> Value {
    let mut all = pages.to_vec();
    if let Some(p) = extra {
        all.push(p.clone());
    }
    json!({
        "paperId": paper_id,
        "attachmentId": att_id,
        "fromPage": from_page,
        "toPage": to_page,
        "indexed": true,
        "total": total,
        "pages": all,
        "next": next
    })
}

/// 生成可直接传回 `read_paper_pages` 的续读指针。
fn compute_next_read(
    paper_id: &str,
    att_id: &str,
    page_no: usize,
    total_pages: usize,
    next_from_char: Option<usize>,
) -> Value {
    let next_page = if next_from_char.is_some() { page_no } else { page_no + 1 };
    if next_page > total_pages {
        return Value::Null;
    }
    json!({
        "paperId": paper_id,
        "attachmentId": att_id,
        "fromPage": next_page,
        "fromChar": next_from_char.unwrap_or(0)
    })
}

/// 确定目标附件 ID（缺省回退至主 PDF / EPUB）。
fn resolve_attachment_id(paper: Option<&PaperSnapshot>, args: &Value) -> String {
    if let Some(explicit) = args.get("attachmentId").and_then(Value::as_str) {
        return explicit.trim().to_owned();
    }
    paper
        .and_then(|p| p.attachments.iter().find(|a| a.kind == "pdf" || a.kind == "epub"))
        .map(|a| a.id.as_str().to_owned())
        .unwrap_or_default()
}

/// 构造未索引或文献不存在响应。
fn unindexed_response(paper_id: &str, att_id: &str, from_page: usize, to_page: usize, reason: &str) -> Value {
    json!({
        "paperId": paper_id, "attachmentId": att_id, "fromPage": from_page, "toPage": to_page,
        "indexed": false, "reason": reason, "pages": [], "next": null
    })
}

/// 检索已索引全文并返回 1 基页码位置与摘录片段（支持 `cursor/offset + limit`）。
pub fn search_fulltext(store: &dyn McpLibraryStore, args: &Value) -> Result<Value, McpError> {
    let query = args.get("query").and_then(Value::as_str).unwrap_or("").trim();
    let offset = resolve_offset(args);
    let limit = result_limit(args, 20);
    let ws = store.workspace()?;
    let active_ids: BTreeSet<&str> = ws
        .papers
        .iter()
        .filter(|p| p.deleted_at.is_none())
        .map(|p| p.id.as_str())
        .collect();
    if query.is_empty() {
        return Ok(json!({
            "query": "", "total": 0, "offset": offset, "nextOffset": null, "nextCursor": null, "hits": []
        }));
    }
    let needle = query.to_ascii_lowercase();
    let mut hits = collect_fulltext_hits(store, &active_ids, &needle)?;
    hits.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.paper_id.cmp(&b.paper_id)));
    let total = hits.len();
    let start = offset.min(total);
    let end = (start + limit).min(total);
    let next_offset = (end < total).then_some(end);
    let rows: Vec<Value> = hits[start..end]
        .iter()
        .enumerate()
        .map(|(i, h)| {
            json!({
                "paperId": h.paper_id,
                "attachmentId": h.attachment_id,
                "pages": h.pages,
                "count": h.count,
                "snippets": h.snippets,
                "offset": start + i
            })
        })
        .collect();
    Ok(json!({
        "query": query,
        "total": total,
        "offset": start,
        "nextOffset": next_offset,
        "nextCursor": next_offset.map(encode_cursor),
        "hits": rows
    }))
}

struct FulltextHit {
    paper_id: String,
    attachment_id: String,
    pages: Vec<usize>,
    count: usize,
    snippets: Vec<Value>,
}

/// 扫描全部已索引附件，收集命中页与首 3 条上下文片段。
fn collect_fulltext_hits(
    store: &dyn McpLibraryStore,
    active_ids: &BTreeSet<&str>,
    needle: &str,
) -> Result<Vec<FulltextHit>, McpError> {
    let mut hits = Vec::new();
    for (paper_id, attachment_id, pages) in store.all_indexed_pages()? {
        if !active_ids.contains(paper_id.as_str()) {
            continue;
        }
        let mut matched_pages = Vec::new();
        let mut snippets = Vec::new();
        for (idx, page_text) in pages.iter().enumerate() {
            let norm = normalize_text(page_text);
            if norm.to_ascii_lowercase().contains(needle) {
                matched_pages.push(idx + 1);
                if snippets.len() < 3 {
                    let excerpt: String = norm.chars().take(160).collect();
                    snippets.push(json!({ "page": idx + 1, "text": excerpt }));
                }
            }
        }
        if !matched_pages.is_empty() {
            let count = matched_pages.len();
            hits.push(FulltextHit { paper_id, attachment_id, pages: matched_pages, count, snippets });
        }
    }
    Ok(hits)
}

/// 归一换行与连续空白，便于跨行短语检索。
fn normalize_text(raw: &str) -> String {
    raw.split_whitespace().collect::<Vec<_>>().join(" ")
}

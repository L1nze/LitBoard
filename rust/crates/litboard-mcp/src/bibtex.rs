//! MCP BibTeX 导出：复用完整书目序列化，按条目和 UTF-16 偏移续读。

use crate::McpError;
use crate::budget::{
    budget_error, encode_cursor, fits_response, fitting_utf16_end, offset_of, resolve_offset, result_limit, slice_utf16, utf16_len,
};
use crate::store::McpLibraryStore;
use litboard_protocol::PaperSnapshot;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

/// 使用与桌面导出一致的字段及转义。
pub fn paper_to_bibtex(paper: &PaperSnapshot) -> String {
    let source = if paper.entry_type.is_empty() || paper.deleted_at.is_some() {
        let mut normalized = paper.clone();
        if normalized.entry_type.is_empty() {
            normalized.entry_type = "article".into();
        }
        normalized.deleted_at = None;
        litboard_citation::export_bibtex(std::slice::from_ref(&normalized))
    } else {
        litboard_citation::export_bibtex(std::slice::from_ref(paper))
    };
    if let Some(body) = source.strip_suffix(",\n}").filter(|body| body.contains('\n')) { format!("{body}\n}}") } else { source }
}

/// 按条目窗导出并保留精确续读偏移。
pub fn export_bibtex(store: &dyn McpLibraryStore, args: &Value) -> Result<Value, McpError> {
    let ws = store.workspace()?;
    let visible: Vec<_> = ws.papers.iter().filter(|p| p.deleted_at.is_none()).collect();
    let (selected, missing) = select_papers(visible, args.get("ids"))?;
    let slots = selected.len() + missing.len();
    let offset = resolve_offset(args).min(slots);
    let from_char = offset_of(args.get("fromChar"));
    if from_char > 0 && offset >= selected.len() {
        return Err(McpError::InvalidParams("fromChar requires a BibTeX entry".into()));
    }
    let mut page = json!({"total":selected.len(), "count":0, "offset":offset, "fromChar":from_char, "missing":[], "bibtex":""});
    set_next(&mut page, offset, from_char, slots);
    for pos in offset..(offset + result_limit(args, 100)).min(slots) {
        let next = if let Some(paper) = selected.get(pos) {
            let start = if pos == offset { from_char } else { 0 };
            let suffix = if pos + 1 == selected.len() { "\n" } else { "\n\n" };
            append_entry(&page, &format!("{}{suffix}", paper_to_bibtex(paper)), pos, start, slots)?
        } else {
            append_missing(&page, missing[pos - selected.len()], pos, slots)
        };
        let Some(next) = next else { break };
        page = next;
        if !page["nextFromChar"].is_null() {
            break;
        }
    }
    Ok(page)
}

type Selection<'a> = (Vec<&'a PaperSnapshot>, Vec<(usize, &'a str)>);

/// 优先匹配 ID，略过空引文键并去重。
fn select_papers<'a>(visible: Vec<&'a PaperSnapshot>, ids: Option<&'a Value>) -> Result<Selection<'a>, McpError> {
    let Some(ids) = ids else {
        return Ok((visible, Vec::new()));
    };
    let invalid = || McpError::InvalidParams("ids must be an array of strings".into());
    let requested = ids.as_array().ok_or_else(invalid)?;
    let by_id: BTreeSet<_> = visible.iter().map(|p| p.id.as_str()).collect();
    let mut by_key = BTreeMap::new();
    for p in &visible {
        if !p.key.trim().is_empty() {
            by_key.entry(p.key.to_lowercase()).or_insert(p.id.as_str());
        }
    }
    let mut chosen = BTreeSet::new();
    let mut unseen = BTreeSet::new();
    let mut missing = Vec::new();
    for (index, item) in requested.iter().enumerate() {
        let token = item.as_str().ok_or_else(invalid)?.trim();
        let found = by_id.get(token).or_else(|| by_key.get(&token.to_lowercase()));
        if let Some(id) = found {
            chosen.insert(*id);
        } else if unseen.insert(token) {
            missing.push((index, token));
        }
    }
    Ok((visible.into_iter().filter(|p| chosen.contains(p.id.as_str())).collect(), missing))
}

/// 追加完整条目或首条的最长可装入片段。
fn append_entry(page: &Value, text: &str, pos: usize, start: usize, slots: usize) -> Result<Option<Value>, McpError> {
    let len = utf16_len(text);
    if start > len {
        return Err(McpError::InvalidParams("fromChar exceeds BibTeX entry length".into()));
    }
    if slice_utf16(text, start, start).1 != start {
        return Err(McpError::InvalidParams("fromChar splits a UTF-16 character".into()));
    }
    let make = |end| entry_window(page, text, pos, start, end, len, slots);
    if len - start <= crate::MAX_RESPONSE_BYTES {
        let whole = make(len);
        if fits_response(&whole) {
            return Ok(Some(whole));
        }
    }
    if page["count"] != 0 {
        return Ok(None);
    }
    let end = fitting_utf16_end(text, start, |end| fits_response(&make(end)));
    if end <= start {
        return Err(budget_error("无法装入 BibTeX 片段"));
    }
    Ok(Some(make(end)))
}

/// 生成候选文本片段及其续读偏移。
fn entry_window(page: &Value, text: &str, pos: usize, start: usize, end: usize, len: usize, slots: usize) -> Value {
    let mut next = page.clone();
    let (chunk, safe_end) = slice_utf16(text, start, end);
    let done = safe_end == len;
    next["bibtex"] = json!(format!("{}{chunk}", page["bibtex"].as_str().unwrap_or_default()));
    next["count"] = json!(page["count"].as_u64().unwrap_or_default() + u64::from(done));
    set_next(&mut next, pos + usize::from(done), if done { 0 } else { safe_end }, slots);
    next
}

/// 超预算缺失标识改用原请求下标。
fn append_missing(page: &Value, (index, token): (usize, &str), pos: usize, slots: usize) -> Option<Value> {
    let mut next = page.clone();
    set_next(&mut next, pos + 1, 0, slots);
    if token.len() <= crate::MAX_RESPONSE_BYTES {
        next["missing"].as_array_mut().expect("missing array").push(json!(token));
        if fits_response(&next) {
            return Some(next);
        }
        next["missing"].as_array_mut().expect("missing array").pop();
    }
    if page["count"] != 0 || page["missing"].as_array().is_some_and(|items| !items.is_empty()) || page.get("missingIndices").is_some()
    {
        return None;
    }
    next["missingIndices"] = json!([index]);
    Some(next)
}

/// 同步条目游标、字符游标及完成标志。
fn set_next(page: &mut Value, pos: usize, char_offset: usize, slots: usize) {
    let next = (pos < slots).then_some(pos);
    page["nextOffset"] = json!(next);
    page["nextCursor"] = json!(next.map(encode_cursor));
    page["nextFromChar"] = json!((char_offset > 0).then_some(char_offset));
    page["complete"] = json!(next.is_none());
}

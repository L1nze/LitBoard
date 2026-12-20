//! MCP BibTeX 序列化与分页续读导出（兼容 ID / citekey 筛选与 `fromChar` 续传）。

use crate::McpError;
use crate::budget::{
    encode_cursor, fits_response, fitting_utf16_end, offset_of, resolve_offset, result_limit,
    slice_utf16, utf16_len,
};
use crate::store::McpLibraryStore;
use litboard_protocol::PaperSnapshot;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

/// 将单篇 `PaperSnapshot` 格式化为确定性 BibTeX 条目。
pub fn paper_to_bibtex(paper: &PaperSnapshot) -> String {
    let entry_type = if paper.entry_type.is_empty() { "article" } else { &paper.entry_type };
    let citekey = if paper.key.is_empty() { paper.id.as_str() } else { &paper.key };
    let mut fields: Vec<(&str, String)> = Vec::new();
    push_opt(&mut fields, "title", &paper.title);
    if !paper.authors.is_empty() {
        fields.push(("author", paper.authors.join(" and ")));
    }
    if let Some(year) = paper.year {
        fields.push(("year", year.to_string()));
    }
    let venue_key = if entry_type == "inproceedings" { "booktitle" } else { "journal" };
    push_opt(&mut fields, venue_key, &paper.venue);
    push_opt(&mut fields, "volume", &paper.volume);
    push_opt(&mut fields, "number", &paper.issue);
    push_opt(&mut fields, "pages", &paper.pages);
    push_opt(&mut fields, "publisher", &paper.publisher);
    push_opt(&mut fields, "doi", &paper.doi);
    push_opt(&mut fields, "url", &paper.url);
    push_opt(&mut fields, "issn", &paper.issn);
    push_opt(&mut fields, "isbn", &paper.isbn);
    push_opt(&mut fields, "abstract", &paper.abstract_text);
    format_bibtex_block(entry_type, citekey, &fields, &paper.bibtex_extra)
}

/// 将字段列表渲染为标准 BibTeX 块。
fn format_bibtex_block(
    entry_type: &str,
    citekey: &str,
    fields: &[(&str, String)],
    extra: &BTreeMap<String, String>,
) -> String {
    let mut lines = vec![format!("@{entry_type}{{{citekey},")];
    for (k, v) in fields {
        lines.push(format!("  {k} = {{{}}},", escape_bibtex(v)));
    }
    for (k, v) in extra {
        if !v.trim().is_empty() {
            lines.push(format!("  {k} = {{{}}},", escape_bibtex(v)));
        }
    }
    if lines.len() > 1
        && let Some(last) = lines.last_mut()
        && last.ends_with(',')
    {
        last.pop();
    }
    lines.push("}".into());
    lines.join("\n")
}

/// 仅在非空时追加 BibTeX 字段。
fn push_opt<'a>(fields: &mut Vec<(&'a str, String)>, key: &'a str, val: &str) {
    let trimmed = val.trim();
    if !trimmed.is_empty() {
        fields.push((key, trimmed.to_owned()));
    }
}

/// 转义 BibTeX 换行与大括号不平衡风险。
fn escape_bibtex(val: &str) -> String {
    val.replace('\r', "").replace('\n', " ")
}

/// 分页导出 BibTeX；支持 `ids`（精确 ID 或忽略大小写 citekey）、`cursor/offset`、`fromChar` 与 `limit`。
pub fn export_bibtex(store: &dyn McpLibraryStore, args: &Value) -> Result<Value, McpError> {
    let ws = store.workspace()?;
    let visible: Vec<&PaperSnapshot> = ws.papers.iter().filter(|p| p.deleted_at.is_none()).collect();
    let (selected, missing_all) = select_papers(&visible, args.get("ids"))?;
    let total_slots = selected.len() + missing_all.len();
    let offset = resolve_offset(args).min(total_slots);
    let from_char = offset_of(args.get("fromChar"));
    if from_char > 0 && offset >= selected.len() {
        return Err(McpError::InvalidParams("fromChar requires a BibTeX entry".into()));
    }
    let limit = result_limit(args, 100);
    let end = (offset + limit).min(total_slots);
    let mut state = ExportPageState::new(selected.len(), offset, from_char, total_slots);
    for pos in offset..end {
        if pos < selected.len() {
            let entry = entry_text(&selected, pos);
            let start_char = if pos == offset { from_char } else { 0 };
            if !state.try_append_entry(&entry, pos, start_char, total_slots)? {
                break;
            }
            if state.next_from_char.is_some() {
                break;
            }
        } else if !state.try_append_missing(&missing_all[pos - selected.len()], pos, total_slots) {
            break;
        }
    }
    Ok(state.to_json())
}

/// 按 ID 或 citekey 筛选目标文献并收集缺失标识。
fn select_papers<'a>(
    visible: &[&'a PaperSnapshot],
    ids_arg: Option<&Value>,
) -> Result<(Vec<&'a PaperSnapshot>, Vec<String>), McpError> {
    let Some(ids_val) = ids_arg else {
        return Ok((visible.to_vec(), Vec::new()));
    };
    let Some(arr) = ids_val.as_array() else {
        return Err(McpError::InvalidParams("ids must be an array of strings".into()));
    };
    let mut chosen = BTreeSet::new();
    let mut missing = Vec::new();
    for item in arr {
        let token = item.as_str().unwrap_or("").trim();
        let found = visible
            .iter()
            .find(|p| p.id.as_str() == token || p.key.eq_ignore_ascii_case(token));
        if let Some(paper) = found {
            chosen.insert(paper.id.as_str());
        } else if !missing.iter().any(|m| m == token) {
            missing.push(token.to_owned());
        }
    }
    let papers = visible.iter().copied().filter(|p| chosen.contains(p.id.as_str())).collect();
    Ok((papers, missing))
}

/// 构造带条目分隔换行的 BibTeX 片段。
fn entry_text(papers: &[&PaperSnapshot], idx: usize) -> String {
    let suffix = if idx + 1 == papers.len() { "\n" } else { "\n\n" };
    format!("{}{suffix}", paper_to_bibtex(papers[idx]))
}

struct ExportPageState {
    total: usize,
    count: usize,
    offset: usize,
    from_char: usize,
    missing: Vec<String>,
    bibtex: String,
    next_offset: Option<usize>,
    next_from_char: Option<usize>,
    complete: bool,
}

impl ExportPageState {
    fn new(total: usize, offset: usize, from_char: usize, total_slots: usize) -> Self {
        let complete = offset >= total_slots;
        Self {
            total,
            count: 0,
            offset,
            from_char,
            missing: Vec::new(),
            bibtex: String::new(),
            next_offset: (!complete).then_some(offset),
            next_from_char: (from_char > 0).then_some(from_char),
            complete,
        }
    }

    fn try_append_entry(
        &mut self,
        text: &str,
        pos: usize,
        start: usize,
        total_slots: usize,
    ) -> Result<bool, McpError> {
        let len = utf16_len(text);
        if start > len {
            return Err(McpError::InvalidParams("fromChar exceeds BibTeX entry length".into()));
        }
        let whole_cand = self.preview_entry(text, start, len, pos, total_slots);
        if fits_response(&whole_cand) {
            self.commit_entry(text, start, len, pos, total_slots);
            return Ok(true);
        }
        if self.count > 0 {
            return Ok(false);
        }
        let fit = fitting_utf16_end(text, start, |e| {
            fits_response(&self.preview_entry(text, start, e, pos, total_slots))
        });
        self.commit_entry(text, start, fit, pos, total_slots);
        Ok(true)
    }

    fn preview_entry(&self, text: &str, start: usize, end: usize, pos: usize, total_slots: usize) -> Value {
        let len = utf16_len(text);
        let (chunk, safe_end) = slice_utf16(text, start, end);
        let finished = safe_end == len;
        let next_pos = pos + usize::from(finished);
        let complete = next_pos >= total_slots;
        json!({
            "total": self.total, "count": self.count + usize::from(finished),
            "offset": self.offset, "fromChar": self.from_char,
            "missing": self.missing, "bibtex": format!("{}{chunk}", self.bibtex),
            "nextOffset": (!complete).then_some(next_pos),
            "nextCursor": (!complete).then(|| encode_cursor(next_pos)),
            "nextFromChar": (!finished).then_some(safe_end),
            "complete": complete
        })
    }

    fn commit_entry(&mut self, text: &str, start: usize, end: usize, pos: usize, total_slots: usize) {
        let len = utf16_len(text);
        let (chunk, safe_end) = slice_utf16(text, start, end);
        let finished = safe_end == len;
        self.bibtex.push_str(&chunk);
        if finished { self.count += 1; }
        let next_pos = pos + usize::from(finished);
        self.complete = next_pos >= total_slots;
        self.next_offset = (!self.complete).then_some(next_pos);
        self.next_from_char = (!finished).then_some(safe_end);
    }

    fn try_append_missing(&mut self, token: &str, pos: usize, total_slots: usize) -> bool {
        let mut next_missing = self.missing.clone();
        next_missing.push(token.to_owned());
        let next_pos = pos + 1;
        let complete = next_pos >= total_slots;
        let cand = json!({
            "total": self.total, "count": self.count, "offset": self.offset, "fromChar": self.from_char,
            "missing": next_missing, "bibtex": self.bibtex,
            "nextOffset": (!complete).then_some(next_pos),
            "nextCursor": (!complete).then(|| encode_cursor(next_pos)),
            "nextFromChar": null, "complete": complete
        });
        if !fits_response(&cand) && (self.count > 0 || !self.missing.is_empty()) {
            return false;
        }
        self.missing.push(token.to_owned());
        self.complete = complete;
        self.next_offset = (!complete).then_some(next_pos);
        self.next_from_char = None;
        true
    }

    fn to_json(&self) -> Value {
        json!({
            "total": self.total,
            "count": self.count,
            "offset": self.offset,
            "fromChar": self.from_char,
            "missing": self.missing,
            "bibtex": self.bibtex,
            "nextOffset": self.next_offset,
            "nextCursor": self.next_offset.map(encode_cursor),
            "nextFromChar": self.next_from_char,
            "complete": self.complete
        })
    }
}

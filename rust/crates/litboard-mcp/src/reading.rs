//! 读取已索引 PDF 页与 EPUB 章节，按字符和消息预算续读。

use crate::McpError;
use crate::budget::{budget_error, fits_response, fitting_utf16_end, offset_of, slice_utf16, utf16_len};
use crate::store::McpLibraryStore;
use litboard_protocol::PaperSnapshot;
use serde_json::{Value, json};

pub use crate::fulltext::search_fulltext;

const PAGE_CHARS: usize = 3500;
const CUT_MARKER: &str = "…[截断]";

/// 读取一基范围内的已索引正文。
pub fn read_paper_pages(store: &dyn McpLibraryStore, args: &Value) -> Result<Value, McpError> {
    let paper_id = args.get("paperId").and_then(Value::as_str).unwrap_or("").trim();
    if paper_id.is_empty() {
        return Err(McpError::InvalidParams("paperId is required".into()));
    }
    let ws = store.workspace()?;
    let paper = ws.papers.iter().find(|p| p.id.as_str() == paper_id && p.deleted_at.is_none());
    let att_id = resolve_attachment_id(paper, args);
    let from_char = offset_of(args.get("fromChar"));
    let from_page = offset_of(args.get("fromPage")).max(1);
    let default_to = from_page.saturating_add(if from_char > 0 { 0 } else { 4 });
    let to_page = args
        .get("toPage")
        .filter(|v| !v.is_null())
        .map_or(default_to, |v| offset_of(Some(v)))
        .clamp(from_page, from_page.saturating_add(19));
    let range = ReadRange { paper_id, att_id, from_page, to_page };
    let missing = range.unindexed("paper_not_found")?;
    let Some(paper) = paper else {
        return Ok(missing);
    };
    let primary_pdf = paper.attachments.iter().find(|a| a.kind == "pdf").map(|a| a.id.as_str());
    let legacy_fallback = primary_pdf == Some(range.att_id.as_str());
    let Some(pages) = store.indexed_pages(paper_id, &range.att_id, legacy_fallback)? else {
        return range.unindexed("not_indexed");
    };
    range.window(from_char, &pages)
}

struct ReadRange<'a> {
    paper_id: &'a str,
    att_id: String,
    from_page: usize,
    to_page: usize,
}

impl ReadRange<'_> {
    /// 声明查询页窗及未索引原因。
    fn unindexed(&self, reason: &str) -> Result<Value, McpError> {
        let result = json!({
            "paperId":self.paper_id, "attachmentId":self.att_id, "fromPage":self.from_page,
            "toPage":self.to_page, "indexed":false, "reason":reason, "pages":[], "next":null
        });
        if !fits_response(&result) {
            return Err(budget_error("标识超出字节预算"));
        }
        Ok(result)
    }

    /// 按预算追加连续页并保留首个未读位置。
    fn window(&self, from_char: usize, source: &[String]) -> Result<Value, McpError> {
        let mut result = self.unindexed("empty_index")?;
        result["indexed"] = json!(true);
        result["total"] = json!(source.len());
        if source.is_empty() {
            return fits_response(&result).then_some(result).ok_or_else(|| budget_error("标识超出字节预算"));
        }
        result.as_object_mut().expect("page object").remove("reason");
        for page in self.from_page..=self.to_page.min(source.len()) {
            let requested = if page == self.from_page { from_char } else { 0 };
            let Some(candidate) = self.fit_page(&result, page, source, requested) else { break };
            result = candidate;
            if result["next"]["fromChar"].as_u64().is_some_and(|n| n > 0) {
                break;
            }
        }
        if self.from_page <= source.len() && result["pages"].as_array().is_some_and(Vec::is_empty) {
            return Err(budget_error("无法装入索引页"));
        }
        Ok(result)
    }

    /// 为当前页寻找预算内的最长片段。
    fn fit_page(&self, base: &Value, page: usize, source: &[String], requested: usize) -> Option<Value> {
        let text = &source[page - 1];
        let (_, start) = slice_utf16(text, requested, requested);
        let total = utf16_len(text);
        let cap = start.saturating_add(PAGE_CHARS).min(total);
        let make = |end| self.append(base, page, source.len(), text, start, end, total);
        let candidate = make(cap);
        if fits_response(&candidate) {
            return Some(candidate);
        }
        let end = fitting_utf16_end(text, start, |end| end <= cap && fits_response(&make(end)));
        (end > start).then(|| make(end))
    }

    /// 添加一页片段及其实际续读指针。
    #[allow(clippy::too_many_arguments)]
    fn append(&self, base: &Value, page: usize, pages: usize, raw: &str, start: usize, end: usize, total: usize) -> Value {
        let (mut text, safe_end) = slice_utf16(raw, start, end);
        let next_char = (safe_end < total).then_some(safe_end);
        if next_char.is_some() {
            text.push_str(CUT_MARKER);
        }
        let mut result = base.clone();
        result["pages"].as_array_mut().expect("pages array").push(json!({
            "page":page, "charOffset":start, "charTotal":total, "nextFromChar":next_char, "text":text
        }));
        let next_page = page + usize::from(next_char.is_none());
        result["next"] = if next_page <= pages {
            json!({
                "paperId":self.paper_id, "attachmentId":self.att_id, "fromPage":next_page, "fromChar":next_char.unwrap_or(0)
            })
        } else {
            Value::Null
        };
        result
    }
}

/// 显式空附件保留旧索引键。
fn resolve_attachment_id(paper: Option<&PaperSnapshot>, args: &Value) -> String {
    if let Some(explicit) = args.get("attachmentId").and_then(Value::as_str) {
        return explicit.trim().to_owned();
    }
    paper
        .and_then(|p| p.attachments.iter().find(|a| a.kind == "pdf" || a.kind == "epub"))
        .map(|a| a.id.as_str().to_owned())
        .unwrap_or_default()
}

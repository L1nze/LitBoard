//! 会话附件正文与关键词结果的有界窗口。

use super::{reference_source, reference_text::ReferenceText};
use crate::SessionAttachment;
use crate::error::AgentError;
use crate::extra_tools::pdf_vision::required_string;
use crate::tools::fits_json;
use litboard_net::CancelToken;
use serde_json::{Value, json};

/// 将读窗调整到可序列化的工具预算。
pub(super) fn read(text: &ReferenceText, attachment: &SessionAttachment, sid: &str, args: &Value, budget: usize) -> Value {
    let total = text.text.chars().count();
    let offset = offset_arg(args).min(total);
    let cap = args["capChars"].as_u64().unwrap_or(3500).clamp(1, 12_000) as usize;
    let window: String = text.text.chars().skip(offset).take(cap).collect();
    let mut length = window.chars().count();
    let mut out = reference_source(attachment, sid);
    out["status"] = json!(if text.has_text { "ready" } else { "no_text" });
    out["kind"] = json!(text.kind);
    out["charOffset"] = json!(offset);
    out["offset"] = json!(offset);
    out["charTotal"] = json!(total);
    out["totalChars"] = json!(total);
    out["totalPages"] = json!(text.total_pages);
    out["extractionTruncated"] = json!(text.extraction_truncated);
    if !text.has_text && text.kind == "pdf" { out["note"] = json!("未提取到 PDF 正文，请使用视觉渲染或 OCR"); }
    loop {
        let end = offset + length;
        out["text"] = json!(window.chars().take(length).collect::<String>());
        out["nextFromChar"] = json!((end < total).then_some(end));
        out["truncated"] = json!(end < total);
        out["textPages"] = json!(text.spans.iter().enumerate().filter(|(_, r)| r.start < end && r.end > offset && !r.is_empty())
            .map(|(i, _)| i + 1).collect::<Vec<_>>());
        if fits_json(&out, budget) || length <= 1 { return out; }
        length /= 2;
    }
}

/// 搜索原文并按原始字符偏移分页。
pub(super) fn search(text: &ReferenceText, attachment: &SessionAttachment, sid: &str, args: &Value, budget: usize,
    cancel: &CancelToken) -> Result<Value, AgentError> {
    let query = required_string(args, "query")?;
    if query.chars().count() > 256 { return Err(AgentError::InvalidInput("关键词最多 256 字符".into())); }
    let limit = args["limit"].as_u64().unwrap_or(5).clamp(1, 10) as usize;
    let index = SearchIndex::new(&text.text);
    let offset = offset_arg(args).min(index.total());
    let mut out = reference_source(attachment, sid);
    out["query"] = json!(query);
    out["kind"] = json!(text.kind);
    out["totalChars"] = json!(index.total());
    out["totalPages"] = json!(text.total_pages);
    out["scannedOffset"] = json!(offset);
    out["extractionTruncated"] = json!(text.extraction_truncated);
    let folded_query = query.chars().flat_map(char::to_lowercase).collect::<String>();
    let start = index.folded_offsets[offset];
    let mut hits = Vec::new();
    let mut next = None;
    for (at, _) in index.folded[start..].match_indices(&folded_query) {
        cancel.check()?;
        let (from, to) = index.original_match(start + at, folded_query.len());
        if hits.len() == limit { next = Some(from); break; }
        hits.push(index.hit(from, to, text));
    }
    Ok(search_receipt(out, hits, next, budget))
}

/// 逐条缩减搜索页并保留下一条命中位置。
fn search_receipt(mut out: Value, mut hits: Vec<Value>, mut next: Option<usize>, budget: usize) -> Value {
    loop {
        out["hitCount"] = json!(hits.len());
        out["hits"] = json!(hits);
        out["matches"] = json!(hits);
        out["nextOffset"] = json!(next);
        out["truncated"] = json!(next.is_some());
        if hits.len() <= 1 || fits_json(&out, budget) { return out; }
        next = hits.pop().and_then(|hit| hit["matchOffset"].as_u64()).map(|n| n as usize);
    }
}

/// 兼容会话参考工具的两个偏移名称。
fn offset_arg(args: &Value) -> usize {
    args["fromChar"].as_u64().or_else(|| args["offset"].as_u64())
        .map_or(0, |offset| usize::try_from(offset).unwrap_or(usize::MAX))
}

struct SearchIndex<'a> {
    original: &'a str,
    folded: String,
    original_offsets: Vec<usize>,
    folded_offsets: Vec<usize>,
}

impl<'a> SearchIndex<'a> {
    /// 索引大小写折叠位置及原始字符边界。
    fn new(original: &'a str) -> Self {
        let mut index = Self { original, folded: String::new(), original_offsets: Vec::new(), folded_offsets: Vec::new() };
        for (offset, ch) in original.char_indices() {
            index.original_offsets.push(offset);
            index.folded_offsets.push(index.folded.len());
            index.folded.extend(ch.to_lowercase());
        }
        index.original_offsets.push(original.len());
        index.folded_offsets.push(index.folded.len());
        index
    }

    /// 返回原始正文字符总数。
    fn total(&self) -> usize { self.original_offsets.len() - 1 }

    /// 将匹配范围还原到原文字符坐标。
    fn original_match(&self, start: usize, bytes: usize) -> (usize, usize) {
        (self.folded_offsets.partition_point(|&n| n <= start) - 1,
         self.folded_offsets.partition_point(|&n| n < start + bytes))
    }

    /// 返回带上下文及精确字符坐标的命中。
    fn hit(&self, start: usize, end: usize, text: &ReferenceText) -> Value {
        let left = start.saturating_sub(48);
        let right = (end + 48).min(self.total());
        let page = text.spans.partition_point(|r| r.end <= start);
        let page = text.spans.get(page).filter(|r| r.contains(&start)).map(|_| page + 1);
        let line = self.original[..self.original_offsets[start]].bytes().filter(|&b| b == b'\n').count() + 1;
        json!({"offset":left,"endOffset":right,"matchOffset":start,"matchEnd":end,"page":page,"line":line,
            "text":&self.original[self.original_offsets[left]..self.original_offsets[right]]})
    }
}

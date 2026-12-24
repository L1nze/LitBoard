//! 根据实际工具回执汇总已读取的会话参考范围。

use crate::{ChatMessage, SessionAttachment};
use serde_json::{Value, json};

#[derive(Default)]
pub(super) struct Coverage {
    chars: Vec<[usize; 2]>,
    pages: Vec<[usize; 2]>,
    total_chars: Option<usize>,
    total_pages: Option<usize>,
    extraction_truncated: bool,
    image_attached: bool,
}

impl Coverage {
    /// 汇总同一会话及附件的成功读取和渲染。
    pub(super) fn record(&mut self, msg: &ChatMessage, sid: &str, attachment: &SessionAttachment) {
        if msg.role != "tool" || !matches!(msg.name.as_deref(), Some("read_session_file" | "render_session_pdf_pages")) { return; }
        let Ok(value) = serde_json::from_str::<Value>(&msg.content) else { return; };
        if !matches_file(&value, sid, attachment) || value["ok"] == false || value["error"].is_string() { return; }
        self.total_pages = number(&value["totalPages"]).or(self.total_pages);
        self.total_chars = number(&value["totalChars"]).or_else(|| number(&value["charTotal"])).or(self.total_chars);
        self.extraction_truncated |= value["extractionTruncated"] == true;
        self.image_attached |= value["status"] == "image_attached";
        if value["status"] != "no_text" && let Some(text) = value["text"].as_str()
            && let Some(from) = number(&value["offset"]).or_else(|| number(&value["charOffset"]))
            && !text.is_empty() {
            self.chars.push([from, from.saturating_add(text.chars().count())]);
        }
        if let Some(pages) = value["renderedPages"].as_array() {
            self.pages.extend(pages.iter().filter_map(number).filter(|&page| page > 0).map(|page| [page - 1, page]));
        }
    }

    /// 合并真实覆盖并为列表限制显示范围。
    pub(super) fn finish(self) -> Value {
        let chars = merge(self.chars, self.total_chars);
        let pages = merge(self.pages, self.total_pages);
        let read_chars = chars.iter().map(|[s, e]| e - s).sum::<usize>();
        let read_pages = pages.iter().map(|[s, e]| e - s).sum::<usize>();
        json!({"chars":chars.iter().take(12).collect::<Vec<_>>(),
            "pages":pages.iter().take(12).map(|[s,e]| [s+1,*e]).collect::<Vec<_>>(),
            "rangesTruncated":chars.len()>12 || pages.len()>12,
            "readChars":read_chars,"readPages":read_pages,"totalChars":self.total_chars,"totalPages":self.total_pages,
            "extractionTruncated":self.extraction_truncated,"imageAttached":self.image_attached,
            "textComplete":self.total_chars.is_some_and(|n| n>0 && n==read_chars && !self.extraction_truncated),
            "pagesComplete":self.total_pages.is_some_and(|n| n>0 && n==read_pages)})
    }
}

/// 校验归属，兼容早期仅记录文件名的回执。
fn matches_file(value: &Value, sid: &str, attachment: &SessionAttachment) -> bool {
    if let Some(session) = value["sessionId"].as_str() && session != sid { return false; }
    if let Some(id) = value["attachmentId"].as_str().filter(|s| !s.is_empty()) { return id == attachment.id; }
    value["file"].as_str().is_some_and(|file| file == attachment.name || file == attachment.rel_path || file == attachment.id)
}

/// 合并相邻区段和重叠区段。
fn merge(mut ranges: Vec<[usize; 2]>, cap: Option<usize>) -> Vec<[usize; 2]> {
    let limit = cap.unwrap_or(usize::MAX);
    ranges.sort_unstable();
    let mut merged: Vec<[usize; 2]> = Vec::new();
    for [start, end] in ranges {
        let end = end.min(limit);
        if start >= end { continue; }
        if let Some(last) = merged.last_mut() && start <= last[1] { last[1] = last[1].max(end); }
        else { merged.push([start, end]); }
    }
    merged
}

/// 读取可表示的非负整数。
fn number(value: &Value) -> Option<usize> {
    usize::try_from(value.as_u64()?).ok()
}

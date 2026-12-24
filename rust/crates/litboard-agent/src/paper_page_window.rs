//! 真实页/章节的字符窗口与续读坐标，不在 JSON 序列化后截断。

#[path = "paper_page_offsets.rs"]
mod offsets;
use super::paper_document_source::PageSource;
use crate::error::AgentError;
use litboard_net::CancelToken;
use serde::Serialize;
use serde_json::{Value, json};

pub(super) const OUTPUT_CAP: usize = 11_000;
const MAX_PAGES: usize = 8;

/// 校验非负整数参数及同义参数的一致性。
pub(crate) fn numeric_arg(args: &Value, keys: &[&str]) -> Result<Option<usize>, AgentError> {
    let mut result = None;
    for value in keys.iter().filter_map(|k| args.get(k)) {
        let number = value.as_u64().and_then(|n| usize::try_from(n).ok())
            .ok_or_else(|| AgentError::InvalidInput(format!("{} 必须为非负整数", keys[0])))?;
        if result.is_some_and(|prior| prior != number) { return Err(AgentError::InvalidInput(format!("{} 的别名参数不一致", keys[0]))); }
        result = Some(number);
    }
    Ok(result)
}

/// 解析正文窗口字符上限并限制取值范围。
pub(crate) fn char_cap(args: &Value, default: usize) -> Result<usize, AgentError> {
    Ok(numeric_arg(args, &["maxChars", "length", "capChars"])?.unwrap_or(default).clamp(1, 10_000))
}

/// 检查可选取消令牌并返回取消错误。
pub(super) fn check_cancel(cancel: Option<&CancelToken>) -> Result<(), AgentError> {
    if cancel.is_some_and(CancelToken::is_cancelled) { Err(AgentError::Cancelled) } else { Ok(()) }
}

#[derive(Default, Clone, Copy)]
struct Cursor { page: usize, in_page: usize, offset: usize, missing: usize }

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PageSlice {
    page: usize,
    char_offset: usize,
    char_total: usize,
    text: String,
    method: String,
    missing: bool,
    truncated: bool,
    next_from_char: Option<usize>,
}

impl PageSlice {
    /// 按字符截短页片段并更新续读位置。
    fn cut(&mut self, length: usize) {
        self.text = self.text.chars().take(length).collect();
        let end = self.char_offset + self.text.chars().count();
        self.truncated = end < self.char_total;
        self.next_from_char = self.truncated.then_some(end);
    }
}

struct Window { start: Cursor, pages: Vec<PageSlice>, total: usize, verified: bool }

/// `offset` 按所有实际页文字顺序累计；空白页以页码续读而非伪造字符。
fn locate(source: &PageSource, args: &Value, cancel: Option<&CancelToken>) -> Result<Cursor, AgentError> {
    let from = numeric_arg(args, &["fromPage", "from"])?;
    let char_offset = numeric_arg(args, &["fromChar"])?;
    let absolute = numeric_arg(args, &["offset"])?;
    if from.is_none() && char_offset.is_none() && let Some(offset) = absolute {
        return locate_offset(source, offset, cancel);
    }
    let page = from.unwrap_or(1).checked_sub(1).filter(|p| *p < source.count())
        .ok_or_else(|| AgentError::InvalidInput("起始页/章节超出附件范围".into()))?;
    let key = source.digest.as_deref();
    let mut cursor = offsets::resume(key, Some(page), 0);
    for index in cursor.page..page {
        check_cancel(cancel)?;
        advance(&mut cursor, &source.page(index));
        offsets::remember(key, cursor);
    }
    cursor.in_page = char_offset.unwrap_or(0);
    if cursor.in_page > source.page(page).text.chars().count() { return Err(AgentError::InvalidInput("fromChar 超出该页正文长度".into())); }
    cursor.offset += cursor.in_page;
    if absolute.is_some_and(|offset| offset != cursor.offset) { return Err(AgentError::InvalidInput("offset 与页内续读位置不一致".into())); }
    Ok(cursor)
}

/// 推进页游标并累计字符数和缺失页数。
fn advance(cursor: &mut Cursor, page: &super::paper_document_source::PageText) {
    cursor.offset += page.text.chars().count();
    cursor.missing += usize::from(page.missing);
    cursor.page += 1;
}

/// 将全文字符偏移定位到实际页内游标。
fn locate_offset(source: &PageSource, offset: usize, cancel: Option<&CancelToken>) -> Result<Cursor, AgentError> {
    let key = source.digest.as_deref();
    let mut cursor = offsets::resume(key, None, offset);
    for index in cursor.page..source.count() {
        check_cancel(cancel)?;
        let page = source.page(index);
        let size = page.text.chars().count();
        if offset < cursor.offset + size {
            cursor.in_page = offset - cursor.offset;
            cursor.offset = offset;
            return Ok(cursor);
        }
        advance(&mut cursor, &page);
        offsets::remember(key, cursor);
    }
    if offset == cursor.offset { Ok(cursor) } else { Err(AgentError::InvalidInput("offset 超出可读取正文长度".into())) }
}

/// 按页数及字符预算收集可续读的正文窗口。
fn collect(source: &PageSource, start: Cursor, args: &Value, summary: bool, cancel: Option<&CancelToken>) -> Result<Window, AgentError> {
    let end = if summary { start.page.saturating_add(MAX_PAGES) }
        else { numeric_arg(args, &["toPage", "to"])?.unwrap_or(start.page + 1).max(start.page + 1).min(start.page + MAX_PAGES) };
    let mut remaining = char_cap(args, if summary { 6000 } else { 3500 })?;
    let mut pages = Vec::new();
    let mut boundary = Cursor {offset: start.offset-start.in_page, in_page:0, ..start};
    for index in start.page..end.min(source.count()) {
        check_cancel(cancel)?;
        let raw = source.page(index);
        let offset = if index == start.page { start.in_page } else { 0 };
        let char_total = raw.text.chars().count();
        boundary.page += 1;
        boundary.offset += char_total;
        boundary.missing += usize::from(raw.missing);
        offsets::remember(source.digest.as_deref(), boundary);
        let text: String = raw.text.chars().skip(offset).take(remaining).collect();
        remaining -= text.chars().count();
        let mut slice = PageSlice { page: index + 1, char_offset: offset, char_total, text, method: raw.method, missing: raw.missing, truncated: false, next_from_char: None };
        slice.cut(slice.text.chars().count());
        let partial = slice.truncated;
        pages.push(slice);
        if partial || remaining == 0 { break; }
    }
    Ok(Window { start, pages, total: source.count(), verified: source.verified })
}

impl Window {
    /// 按页序拼接窗口中的正文片段。
    fn text(&self) -> String { self.pages.iter().map(|p| p.text.as_str()).collect() }

    /// 返回下一次续读的页码和页内字符位置。
    fn next(&self) -> (usize, usize) {
        self.pages.last().map_or((self.start.page + 1, self.start.in_page), |p| {
            p.next_from_char.map_or((p.page + 1, 0), |offset| (p.page, offset))
        })
    }

    /// 缩短末页或移除末页以压缩窗口大小。
    fn shrink(&mut self, excess: usize) -> bool {
        let count = self.pages.len();
        let Some(page) = self.pages.last_mut() else { return false };
        let len = page.text.chars().count();
        let remove = excess.div_ceil(3).max(1);
        if len <= remove && count > 1 { self.pages.pop(); return true; }
        if len <= 1 { return false; }
        page.cut(len.saturating_sub(remove).max(1));
        true
    }

    /// 生成含正文、续读坐标和覆盖状态的回执。
    fn payload(&self, meta: &Value, summary: bool) -> Value {
        let text = self.text();
        let end_offset = self.start.offset + text.chars().count();
        let (next_page, next_char) = self.next();
        let end = next_page > self.total;
        let missing = self.start.missing + self.pages.iter().filter(|p| p.missing).count();
        let complete = end && missing == 0 && end_offset > 0;
        let next_offset = (!end && end_offset > self.start.offset).then_some(end_offset);
        let mut out = meta.clone();
        out["pages"] = json!(self.pages);
        out["text"] = json!(text);
        if summary { out["fulltextExcerpt"] = out["text"].clone(); }
        out["from"] = json!(self.start.page + 1);
        out["to"] = json!(self.pages.last().map_or(self.start.page, |p| p.page));
        out["totalPages"] = json!(self.total); out["total"] = json!(self.total);
        out["offset"] = json!(self.start.offset); out["end_offset"] = json!(end_offset);
        out["next_offset"] = json!(next_offset);
        out["total_chars"] = json!(end.then_some(end_offset)); out["charTotal"] = out["total_chars"].clone();
        out["nextFrom"] = json!((!end).then_some(next_page)); out["nextFromChar"] = json!((!end).then_some(next_char));
        out["truncated"] = json!(!end); out["complete"] = json!(complete); out["end_of_source"] = json!(end);
        out["missingPagesThroughWindow"] = json!(missing);
        out["full_text_read_in_call"] = json!(complete && self.verified && self.start.page == 0 && self.start.in_page == 0);
        self.annotate_source(&mut out, end_offset);
        out["coverage_note"] = json!(coverage(end, missing, self.verified, end_offset));
        out["coverageNote"] = out["coverage_note"].clone();
        if !end { out["nextCall"] = json!({ "paperId": meta["paperId"], "attachmentId": meta["attachmentId"], "from": next_page, "fromChar": next_char, "offset": end_offset, "source":"fulltext" }); }
        out
    }

    /// 标注摘要回退及文字识别来源。
    fn annotate_source(&self, out: &mut Value, end_offset: usize) {
        let abstract_only = end_offset == 0 && out["abstract"].as_str().is_some_and(|s| !s.is_empty());
        out["abstract_only"] = json!(abstract_only);
        if end_offset == 0 { out["source"] = json!(if abstract_only { "abstract" } else { "none" }); }
        if self.pages.iter().any(|p| p.method == "ocr") {
            out["method"] = json!("ocr");
            out["indexed"] = json!(true);
        }
    }
}

/// 说明正文来源、阅读进度及缺失页数。
fn coverage(end: bool, missing: usize, verified: bool, offset: usize) -> String {
    let state = if end { "已到正文源末尾" } else { "尚未到正文源末尾，按 nextCall 续读（无字符页使用页码推进）" };
    let source = if verified { "PDF 物理页/EPUB 章节" } else { "已存索引，未校验原文件" };
    format!("{source}：{state}；累计可读字符 {offset}，截至本窗口无可读文字页面/章节 {missing}。complete 仅表示该正文源读到末尾且未发现空页，图表、公式与提取覆盖仍需核对。")
}

/// 定位并收集正文页窗口，缩减至输出预算内。
pub(super) fn read_pages(source: &PageSource, args: &Value, meta: &Value, summary: bool, cancel: Option<&CancelToken>) -> Result<Value, AgentError> {
    let start = locate(source, args, cancel)?;
    let mut window = collect(source, start, args, summary, cancel)?;
    loop {
        let payload = window.payload(meta, summary);
        let size = payload.to_string().chars().count();
        if size <= OUTPUT_CAP { return Ok(payload); }
        if !window.shrink(size - OUTPUT_CAP) { return Err(AgentError::BudgetExceeded("单页窗口元数据超过结果预算".into())); }
    }
}

/// 按 JSON 编码后的字符开销裁剪元数据，避免长备注挤占正文游标。
pub(crate) fn clip(text: &str, budget: usize) -> String {
    let mut used = 0;
    text.chars().take_while(|c| {
        used += match c { '"' | '\\' => 2, c if c.is_control() => 6, _ => 1 };
        used <= budget
    }).collect()
}

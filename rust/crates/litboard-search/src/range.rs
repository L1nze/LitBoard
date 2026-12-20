//! `pdfTextGetRange` 分页续读逻辑与 DTO（对齐 `fromChar` / `charOffset` / `charTotal` 语义）。

use crate::SearchError;
use crate::storage::get_fulltext;
use rusqlite::Connection;
use serde::{Deserialize, Serialize};

/// 默认单页读取截断上限。
pub const DEFAULT_RANGE_CAP_CHARS: usize = 3500;
/// 最小单页读取截断上限。
pub const MIN_RANGE_CAP_CHARS: usize = 200;

/// `pdfTextGetRange` 分页续读参数（对齐 `electron/db.js`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FulltextRangeOptions {
    /// 起始 1 基页码。
    pub from: usize,
    /// 结束 1 基页码（含）。
    pub to: usize,
    /// 单页最大返回字符数（最小 200，默认 3500）。
    pub cap_chars: usize,
    /// 仅作用于起始页的 0 基字符续读偏移。
    pub from_char: usize,
    /// 是否允许回退到旧单附件空 `attachment_id=''` 记录。
    pub legacy_fallback: bool,
}

impl Default for FulltextRangeOptions {
    fn default() -> Self {
        Self {
            from: 1,
            to: 1,
            cap_chars: DEFAULT_RANGE_CAP_CHARS,
            from_char: 0,
            legacy_fallback: false,
        }
    }
}

/// 分页续读中的单页片段（对齐 `charOffset` / `charTotal` 续读语义）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FulltextPageSlice {
    /// 1 基页码。
    pub page: usize,
    /// 本页返回的起始字符偏移。
    pub char_offset: usize,
    /// 本页原始总字符数。
    pub char_total: usize,
    /// 本页返回文本（超出上限时末尾带 `…[截断]`）。
    pub text: String,
    /// 本页是否被截断（需要用 `next_from_char` 续读）。
    pub truncated: bool,
    /// 若被截断，下一次续读应传入的 `from_char`。
    pub next_from_char: Option<usize>,
}

/// `pdfTextGetRange` 返回结构。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FulltextRangeResult {
    /// 文献 ID。
    pub paper_id: String,
    /// 附件 ID。
    pub attachment_id: String,
    /// 提取方式。
    pub method: String,
    /// 文档总页数。
    pub total: usize,
    /// 实际起始 1 基页码。
    pub from: usize,
    /// 实际结束 1 基页码。
    pub to: usize,
    /// 返回的页切片列表。
    pub pages: Vec<FulltextPageSlice>,
}

/// 按 1 基页区间与起始页 `from_char` 偏移读取分页切片。
pub(crate) fn get_range(
    conn: &Connection,
    paper_id: &str,
    attachment_id: &str,
    options: FulltextRangeOptions,
) -> Result<Option<FulltextRangeResult>, SearchError> {
    let Some(full) = get_fulltext(conn, paper_id, attachment_id, options.legacy_fallback)? else {
        return Ok(None);
    };
    let total = full.pages.len();
    let start = options.from.max(1);
    let end = options.to.max(start).min(total);
    let cap = if options.cap_chars == 0 {
        DEFAULT_RANGE_CAP_CHARS
    } else {
        options.cap_chars.max(MIN_RANGE_CAP_CHARS)
    };
    let mut pages = Vec::new();
    for page_num in start..=end {
        let raw = full.pages.get(page_num - 1).map(String::as_str).unwrap_or("");
        let char_offset = if page_num == start { options.from_char } else { 0 };
        pages.push(slice_page(page_num, raw, char_offset, cap));
    }
    Ok(Some(FulltextRangeResult {
        paper_id: full.paper_id,
        attachment_id: full.attachment_id,
        method: full.method,
        total,
        from: start,
        to: end,
        pages,
    }))
}

/// 按字符偏移和截断上限切分单页文本。
fn slice_page(page: usize, raw: &str, char_offset: usize, cap: usize) -> FulltextPageSlice {
    let char_total = raw.chars().count();
    let remaining: Vec<char> = raw.chars().skip(char_offset).collect();
    let truncated = remaining.len() > cap;
    let text = if truncated {
        let mut s: String = remaining[..cap].iter().collect();
        s.push_str("…[截断]");
        s
    } else {
        remaining.into_iter().collect()
    };
    let next_from_char = if truncated { Some(char_offset + cap) } else { None };
    FulltextPageSlice {
        page,
        char_offset,
        char_total,
        text,
        truncated,
        next_from_char,
    }
}

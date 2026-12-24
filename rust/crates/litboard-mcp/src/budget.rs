//! MCP 响应字节预算与 UTF-16 字符偏移切分（保证不截断 UTF-16 代理对）。

use crate::McpError;
use serde_json::Value;

/// MCP 工具结果体的最大 UTF-8 字节数。
pub const MAX_RESPONSE_BYTES: usize = 40_000;

const RESULT_WRAPPER_BYTES: usize = r#"{"content":[{"type":"text","text":}]}"#.len();

/// 生成无法装入响应的错误。
pub(crate) fn budget_error(message: &str) -> McpError {
    McpError::BudgetExceeded(message.into())
}

/// 判断含外层字符串转义的结果体是否符合预算。
pub fn fits_response(value: &Value) -> bool {
    let Ok(pretty) = serde_json::to_string_pretty(value) else {
        return false;
    };
    let Ok(escaped) = serde_json::to_string(&pretty) else {
        return false;
    };
    escaped.len() + RESULT_WRAPPER_BYTES <= MAX_RESPONSE_BYTES
}

/// 解析非负整数偏移参数。
pub fn offset_of(val: Option<&Value>) -> usize {
    val.and_then(Value::as_u64).map_or(0, |n| usize::try_from(n).unwrap_or(usize::MAX))
}

/// 兼容 `cursor`（字符串或整数）与 `offset` 参数，优先读取 `cursor`。
pub fn resolve_offset(args: &Value) -> usize {
    if let Some(cursor) = args.get("cursor") {
        if let Some(s) = cursor.as_str()
            && let Ok(n) = s.trim().strip_prefix("offset:").unwrap_or(s.trim()).parse::<usize>()
        {
            return n;
        }
        if let Some(n) = cursor.as_u64() {
            return usize::try_from(n).unwrap_or(usize::MAX);
        }
    }
    offset_of(args.get("offset"))
}

/// 将翻页偏移编码为稳定游标字符串。
pub fn encode_cursor(offset: usize) -> String {
    format!("offset:{offset}")
}

/// 限定每页条数并处理超出有符号范围的整数。
pub fn result_limit(args: &Value, default_limit: usize) -> usize {
    let limit = args.get("limit");
    if let Some(raw) = limit.and_then(Value::as_i64) {
        return raw.clamp(1, 100) as usize;
    }
    if limit.and_then(Value::as_u64).is_some() { return 100; }
    default_limit.clamp(1, 100)
}

/// 计算字符串的 UTF-16 码元总长度（与 JS `string.length` 一致）。
pub fn utf16_len(text: &str) -> usize {
    text.encode_utf16().count()
}

/// 按 UTF-16 偏移截取并向前对齐完整字符。
pub fn slice_utf16(text: &str, start: usize, end: usize) -> (String, usize) {
    let (from, _) = utf16_boundary(text, start);
    let (to, safe_end) = utf16_boundary(text, end.max(start));
    (text[from..to].to_owned(), safe_end)
}

/// 返回不超过目标偏移的字符边界。
fn utf16_boundary(text: &str, offset: usize) -> (usize, usize) {
    let mut units = 0;
    for (byte, ch) in text.char_indices() {
        if units + ch.len_utf16() > offset {
            return (byte, units);
        }
        units += ch.len_utf16();
    }
    (text.len(), units)
}

/// 二分寻找满足响应预算的最长 UTF-16 截止偏移。
pub fn fitting_utf16_end(text: &str, start: usize, mut accepts: impl FnMut(usize) -> bool) -> usize {
    let total = utf16_len(text);
    let mut low = start.min(total);
    let mut high = total.min(low.saturating_add(MAX_RESPONSE_BYTES));
    while low < high {
        let mid = low + (high - low).div_ceil(2);
        if accepts(mid) {
            low = mid;
        } else {
            high = mid - 1;
        }
    }
    utf16_boundary(text, low).1
}

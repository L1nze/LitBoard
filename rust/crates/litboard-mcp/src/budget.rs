//! MCP 响应字节预算与 UTF-16 字符偏移切分（保证不截断 UTF-16 代理对）。

use serde_json::Value;

/// 单条 MCP 工具响应文本的最大 UTF-8 字节预算（对齐 `electron/mcp-budget.js`）。
pub const MAX_RESPONSE_BYTES: usize = 40_000;

/// 判断 JSON 载荷序列化后（作为外层 text 字符串转义传输）是否处于预算内。
pub fn fits_response(value: &Value) -> bool {
    let Ok(pretty) = serde_json::to_string_pretty(value) else {
        return false;
    };
    let Ok(escaped) = serde_json::to_string(&pretty) else {
        return false;
    };
    escaped.len() <= MAX_RESPONSE_BYTES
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

/// 限定每页返回条数在 `1..=100`，默认 20。
pub fn result_limit(args: &Value, default_limit: usize) -> usize {
    let raw = args
        .get("limit")
        .and_then(Value::as_i64)
        .and_then(|v| usize::try_from(v).ok())
        .unwrap_or(default_limit);
    raw.clamp(1, 100)
}

/// 计算字符串的 UTF-16 码元总长度（与 JS `string.length` 一致）。
pub fn utf16_len(text: &str) -> usize {
    text.encode_utf16().count()
}

/// 按 UTF-16 码元区间 `[start, end)` 安全截取文本（自动避开代理对边界）。
pub fn slice_utf16(text: &str, start: usize, end: usize) -> (String, usize) {
    let units: Vec<u16> = text.encode_utf16().collect();
    let s = start.min(units.len());
    let mut e = end.min(units.len()).max(s);
    if e > s && e < units.len() && is_high_surrogate(units[e - 1]) && is_low_surrogate(units[e]) {
        e -= 1;
    }
    let slice = String::from_utf16_lossy(&units[s..e]);
    (slice, e)
}

/// 二分寻找满足响应预算的最长 UTF-16 截止偏移。
pub fn fitting_utf16_end(
    text: &str,
    start: usize,
    mut accepts: impl FnMut(usize) -> bool,
) -> usize {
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
    let (_, safe_end) = slice_utf16(text, start, low);
    safe_end
}

const fn is_high_surrogate(u: u16) -> bool {
    u >= 0xD800 && u <= 0xDBFF
}

const fn is_low_surrogate(u: u16) -> bool {
    u >= 0xDC00 && u <= 0xDFFF
}

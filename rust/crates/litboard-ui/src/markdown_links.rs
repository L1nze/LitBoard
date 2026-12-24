//! 识别 Markdown 内联链接的嵌套分隔符。

/// 读取行首内联链接及余文。
pub fn markdown_link(text: &str) -> Option<(&str, &str, &str)> {
    let label = text.strip_prefix('[')?;
    let close = closing(label, '[', ']', false)?;
    let dest = label[close + 1..].strip_prefix('(')?.trim_start();
    let (url, after) = if let Some(angle) = dest.strip_prefix('<') {
        let end = closing(angle, '<', '>', false)?;
        (&angle[..end], &angle[end + 1..])
    } else {
        let end = closing(dest, '(', ')', true)?;
        (&dest[..end], &dest[end..])
    };
    Some((&label[..close], url, link_tail(after)?))
}

/// 查找匹配的结束符或目的地址末尾。
fn closing(text: &str, open: char, close: char, stop_at_space: bool) -> Option<usize> {
    let (mut depth, mut escaped) = (0, false);
    for (idx, ch) in text.char_indices() {
        if escaped { escaped = false; continue; }
        if ch == '\\' { escaped = true; continue; }
        if depth == 0 && (ch == close || stop_at_space && ch.is_whitespace()) { return Some(idx); }
        if ch == open { depth += 1; }
        if ch == close { depth -= 1; }
    }
    None
}

/// 跳过 Markdown 链接的可选标题。
fn link_tail(after: &str) -> Option<&str> {
    if let Some(rest) = after.strip_prefix(')') { return Some(rest); }
    let title = after.trim_start();
    if let Some(rest) = title.strip_prefix(')') { return Some(rest); }
    if after.len() == title.len() { return None; }
    let first = title.chars().next()?;
    let (open, close) = match first { '"' | '\'' => (first, first), '(' => ('(', ')'), _ => return None };
    let end = 1 + closing(&title[1..], open, close, false)?;
    title[end + 1..].trim_start().strip_prefix(')')
}

/// 在正文中查找下一处可点击深链。
pub(super) fn next_internal(text: &str) -> Option<(&str, &str, &str, &str)> {
    let mut rest = text;
    while !rest.is_empty() {
        let start = text.len() - rest.len();
        if let Some(after) = skip_code(rest) { rest = after; continue; }
        if let Some((label, url, after)) = markdown_link(rest) {
            if internal(url) && !text[..start].ends_with('!') {
                return Some((&text[..start], if label.is_empty() { url } else { label }, url, after));
            }
            rest = after;
            continue;
        }
        if let Some(inner) = rest.strip_prefix('<') && internal(inner) && let Some(end) = inner.find('>') {
            return Some((&text[..start], &inner[..end], &inner[..end], &inner[end + 1..]));
        }
        if internal(rest) && !text[..start].ends_with("](") {
            let url = &rest[..bare_end(rest)];
            return Some((&text[..start], url, url, &rest[url.len()..]));
        }
        let ch = rest.chars().next()?;
        rest = &rest[ch.len_utf8()..];
        if ch == '\\' && let Some(escaped) = rest.chars().next() { rest = &rest[escaped.len_utf8()..]; }
    }
    None
}

/// 跳过等长反引号包裹的代码片段。
fn skip_code(text: &str) -> Option<&str> {
    let ticks = text.bytes().take_while(|&ch| ch == b'`').count();
    if ticks == 0 { return None; }
    let mut rest = &text[ticks..];
    while let Some(next) = rest.find('`') {
        let count = rest[next..].bytes().take_while(|&ch| ch == b'`').count();
        rest = &rest[next + count..];
        if count == ticks { return Some(rest); }
    }
    None
}

/// 判断协议前缀是否为内部地址。
fn internal(text: &str) -> bool {
    text.get(..11).is_some_and(|prefix| prefix.eq_ignore_ascii_case("litboard://"))
}

/// 保留裸 CFI 的括号与断言内容。
fn bare_end(text: &str) -> usize {
    let (mut parentheses, mut brackets) = (0, 0);
    for (idx, ch) in text.char_indices() {
        match ch {
            '(' => parentheses += 1,
            '[' => brackets += 1,
            ')' if parentheses > 0 => parentheses -= 1,
            ']' if brackets > 0 => brackets -= 1,
            ')' | ']' | ',' | ';' | '，' | '。' | '>' if parentheses == 0 && brackets == 0 => return idx,
            ch if ch.is_whitespace() => return idx,
            _ => {}
        }
    }
    text.len()
}

/// 验证嵌套标签、CFI 和可选标题。
#[test]
fn keeps_nested_destinations_intact() {
    let url = "litboard://paper/p?epubcfi=epubcfi(/6/4[ch2]!/4/2/1:0,/4/2/1:4)";
    let line = format!("正文 [原文 [第二章]]({url} \"位置(原文)\") 后文");
    assert_eq!(next_internal(&line), Some(("正文 ", "原文 [第二章]", url, " 后文")));
    assert_eq!(next_internal(&format!("`{url}`")), None);
    assert_eq!(next_internal(&format!("<{url}>。")), Some(("", url, url, "。")));
    assert_eq!(markdown_link("[Windows](<file:///C:/a(b).txt>) 后文"), Some(("Windows", "file:///C:/a(b).txt", " 后文")));
}

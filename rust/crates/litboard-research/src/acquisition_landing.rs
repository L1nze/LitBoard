//! 从公开学术落地页的 citation_pdf_url meta 标签读取 PDF 链接。
use std::collections::HashMap;

/// 提取落地页元标签声明的 PDF 地址。
pub(super) fn citation_pdf_url(html: &str) -> Option<String> {
    meta_content(html, "citation_pdf_url")
}

/// 从页面头部读取指定元标签的内容。
pub(super) fn meta_content(html: &str, key: &str) -> Option<String> {
    let lower = html.to_ascii_lowercase();
    let limit = lower.find("</head>").unwrap_or(lower.len());
    let mut pos = 0;
    while let Some(start) = lower[pos..limit].find('<') {
        let start = pos + start;
        if lower[start..].starts_with("<!--") {
            pos = lower[start..limit].find("-->").map_or(limit, |end| start + end + 3);
            continue;
        }
        let end = tag_end(&html[start..limit]).map(|end| start + end)?;
        pos = end + 1;
        let Some(tag) = lower[start..end].strip_prefix("<meta") else { continue };
        if !tag.starts_with(char::is_whitespace) { continue; }
        let attrs = attributes(&html[start + 5..end]);
        if attrs.get("name").is_some_and(|name| name.eq_ignore_ascii_case(key))
            && let Some(content) = attrs.get("content").map(|v| decode_url(v.trim())).filter(|v| !v.is_empty()) {
            return Some(content);
        }
    }
    None
}

/// PMC 页面也可能通过 HTML 文章操作栏的锚点声明公开 PDF。
pub(super) fn pdf_anchor_urls(html: &str) -> Vec<String> {
    let lower = html.to_ascii_lowercase();
    let mut urls = Vec::new();
    let mut pos = 0;
    while let Some(start) = lower[pos..].find('<') {
        let start = pos + start;
        if lower[start..].starts_with("<!--") {
            pos = lower[start..].find("-->").map_or(lower.len(), |end| start + end + 3);
            continue;
        }
        let Some(end) = tag_end(&html[start..]).map(|end| start + end) else { break };
        pos = end + 1;
        let Some(tag) = lower[start..end].strip_prefix("<a") else { continue };
        if !tag.starts_with(char::is_whitespace) { continue; }
        let attrs = attributes(&html[start + 2..end]);
        if let Some(href) = attrs.get("href").filter(|s| s.to_ascii_lowercase().contains("/pdf")) {
            urls.push(decode_url(href));
            if urls.len() == 32 { break; }
        }
    }
    urls
}

/// 属性值中的尖括号不结束标签。
fn tag_end(text: &str) -> Option<usize> {
    let mut quote = None;
    for (idx, ch) in text.char_indices() {
        match (quote, ch) {
            (Some(q), c) if q == c => quote = None,
            (None, '\'' | '"') => quote = Some(ch),
            (None, '>') => return Some(idx),
            _ => {}
        }
    }
    None
}

/// 解析 HTML 标签的属性键值。
fn attributes(mut tag: &str) -> HashMap<String, String> {
    let mut result = HashMap::new();
    while !tag.trim_start().is_empty() {
        tag = tag.trim_start();
        let end = tag.find(|ch: char| ch.is_whitespace() || ch == '=').unwrap_or(tag.len());
        if end == 0 { break; }
        let name = tag[..end].to_ascii_lowercase();
        tag = tag[end..].trim_start();
        let Some(rest) = tag.strip_prefix('=') else { continue };
        tag = rest.trim_start();
        let (value, tail) = attribute_value(tag);
        result.insert(name, value.to_owned());
        tag = tail;
    }
    result
}

/// 解析带引号或无引号的属性值及剩余内容。
fn attribute_value(text: &str) -> (&str, &str) {
    if let Some(q) = text.chars().next().filter(|ch| matches!(ch, '\'' | '"')) {
        let rest = &text[1..];
        if let Some(end) = rest.find(q) { return (&rest[..end], &rest[end + 1..]); }
        return (rest, "");
    }
    let end = text.find(char::is_whitespace).unwrap_or(text.len());
    (&text[..end], &text[end..])
}

/// 还原链接中的常用 HTML 实体转义。
fn decode_url(raw: &str) -> String {
    raw.replace("&amp;", "&").replace("&#38;", "&").replace("&#x26;", "&")
        .replace("&quot;", "\"").replace("&#39;", "'").replace("&#x27;", "'")
}

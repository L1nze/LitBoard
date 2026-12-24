//! 笔记 Markdown 行与 LitBoard 引文链接的 Word 段落计划。

use litboard_integrations::CitationItemPayload;

pub(super) enum Part {
    Text(String),
    Image(String, String),
    Citation(CitationItemPayload, String),
}

/// 识别Markdown标题行并返回去除标记后的文字。
pub(super) fn heading(line: &str) -> Option<&str> {
    let rest = line.trim_start_matches('#');
    let count = line.len() - rest.len();
    (count > 0 && count <= 6 && rest.starts_with(' ')).then(|| rest.trim_start())
}

/// 去除Markdown有序或无序列表的行首标记。
pub(super) fn strip_list_marker(line: &str) -> &str {
    if let Some(rest) = line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")).or_else(|| line.strip_prefix("+ ")) { return rest; }
    let len = line.bytes().take_while(u8::is_ascii_digit).count();
    if len > 0 && let Some(rest) = line[len..].strip_prefix(". ").or_else(|| line[len..].strip_prefix(") ")) { return rest; }
    line
}

/// 读取行内样式及剩余正文。
pub(super) fn style(line: &str) -> Option<(&str, &str, &'static str)> {
    for (marker, props) in [("**", "<w:b/>"), ("*", "<w:i/>"), ("~~", "<w:strike/>"), ("`", "<w:rFonts w:ascii=\"Consolas\"/>")] {
        if let Some(rest) = line.strip_prefix(marker) && let Some((body, tail)) = rest.split_once(marker)
            && !body.is_empty() { return Some((body, tail, props)); }
    }
    None
}

/// 将 Markdown 链接转换成引文域或显示文字。
pub(super) fn inline_parts(mut line: &str) -> Vec<Part> {
    let mut parts = Vec::new();
    while let Some(start) = line.find('[') {
        let (before, rest) = line.split_at(start);
        if let Some((label, url, tail)) = litboard_ui::markdown_link(rest) {
            if let Some(prefix) = before.strip_suffix('!') {
                parts.push(Part::Text(prefix.into()));
                parts.push(Part::Image(label.into(), url.into()));
            } else {
                parts.push(Part::Text(before.into()));
                if let Some(item) = citation_item(url, label) { parts.push(Part::Citation(item, label.to_owned())); }
                else { parts.push(Part::Text(label.into())); }
            }
            line = tail;
        } else {
            parts.push(Part::Text(format!("{before}[")));
            line = &rest[1..];
        }
    }
    if !line.is_empty() { parts.push(Part::Text(line.into())); }
    parts
}

/// 解析内部文献链接及定位参数，生成引文载荷。
fn citation_item(url: &str, display: &str) -> Option<CitationItemPayload> {
    let target = crate::excerpt_sync::parse_litboard_link(url)?;
    let mut item = CitationItemPayload { paper_id: target.paper_id, locator: target.page_1based.map(|p| p.to_string()).unwrap_or_default(), ..Default::default() };
    for pair in url.split_once('?').map_or("", |(_, query)| query).split('&') {
        let Some((key, raw)) = pair.split_once('=') else { continue; };
        let value = percent_decode(raw);
        match key {
            "locator" => item.locator = value,
            // 旧编辑器的 label 是显示文字，CSL 的 label 是定位符类型。
            "label" if value != display => item.label = value,
            "prefix" => item.prefix = value, "suffix" => item.suffix = value,
            "suppressAuthor" => item.suppress_author = value == "1", _ => {}
        }
    }
    Some(item)
}

/// 解码链接中的百分号转义字节并保留无效序列。
fn percent_decode(raw: &str) -> String {
    let mut bytes = Vec::new();
    let mut iter = raw.bytes();
    while let Some(b) = iter.next() {
        if b != b'%' { bytes.push(b); continue; }
        match (iter.next(), iter.next()) {
            (Some(a), Some(b)) => {
                if let (Some(hi), Some(lo)) = (char::from(a).to_digit(16), char::from(b).to_digit(16)) {
                    bytes.push((hi * 16 + lo) as u8);
                } else { bytes.extend([b'%', a, b]); }
            }
            (Some(a), None) => bytes.extend([b'%', a]),
            _ => bytes.push(b'%'),
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

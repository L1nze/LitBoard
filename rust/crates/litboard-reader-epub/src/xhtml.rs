//! XHTML 正文抽取、实体解码、CSS 提取与有序文本节点构建。

/// 章节内单个有序文本节点（供 CFI 偏移与 textAnchor 查找）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextNode {
    /// 节点在章节内的 0 基序号。
    pub index: usize,
    /// 解码后的纯文本内容。
    pub data: String,
}

/// 将 XHTML 转换为与 `js/epub.js` 一致的纯文本（剔除 head/script/style/svg，保留段落换行）。
pub fn xhtml_to_text(xhtml: &str) -> String {
    let mut s = strip_tag_blocks(xhtml, &["head", "script", "style", "svg"]);
    s = strip_comments(&s);
    s = mark_block_breaks(&s);
    let stripped = strip_all_tags(&s);
    let decoded = decode_html_entities(&stripped);
    collapse_xhtml_whitespace(&decoded)
}

/// 提取章节中的有序文本节点列表（剥离 head/script/style/svg 与注释）。
pub fn extract_text_nodes(xhtml: &str) -> Vec<TextNode> {
    let cleaned = strip_comments(&strip_tag_blocks(xhtml, &["head", "script", "style", "svg"]));
    let mut nodes = Vec::new();
    let mut buf = String::new();
    let mut in_tag = false;
    for ch in cleaned.chars() {
        match ch {
            '<' => {
                flush_text_node(&mut buf, &mut nodes);
                in_tag = true;
            }
            '>' => in_tag = false,
            _ if !in_tag => buf.push(ch),
            _ => {}
        }
    }
    flush_text_node(&mut buf, &mut nodes);
    nodes
}

/// 提取 XHTML 内联 `<style>` 内容与外链 `<link rel="stylesheet" href="..."/>`。
pub fn extract_css_and_links(xhtml: &str) -> (Vec<String>, Vec<String>) {
    let mut inline = Vec::new();
    let mut links = Vec::new();
    let lower = xhtml.to_ascii_lowercase();
    let mut pos = 0usize;
    while let Some(rel) = lower[pos..].find("<style") {
        let start = pos + rel;
        let Some(gt) = lower[start..].find('>') else { break };
        let body_start = start + gt + 1;
        let Some(end_rel) = lower[body_start..].find("</style>") else { break };
        let css = xhtml[body_start..body_start + end_rel].trim();
        if !css.is_empty() {
            inline.push(css.to_owned());
        }
        pos = body_start + end_rel + 8;
    }
    pos = 0;
    while let Some(rel) = lower[pos..].find("<link") {
        let start = pos + rel;
        let Some(gt) = lower[start..].find('>') else { break };
        let tag = &xhtml[start..=start + gt];
        if tag.to_ascii_lowercase().contains("stylesheet")
            && let Some(href) = extract_attr(tag, "href")
        {
            links.push(href);
        }
        pos = start + gt + 1;
    }
    (inline, links)
}

/// 解码 HTML 命名实体与十进制/十六进制字符引用。
pub fn decode_html_entities(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        if let Some(semi) = after.as_bytes().iter().take(13).position(|b| *b == b';') {
            let entity = &after[..semi];
            if let Some(decoded) = decode_single_entity(entity) {
                out.push_str(&decoded);
                rest = &after[semi + 1..];
                continue;
            }
        }
        out.push('&');
        rest = after;
    }
    out.push_str(rest);
    out
}

/// 翻译单个 HTML 实体（不含 `&` 与 `;`）。
fn decode_single_entity(body: &str) -> Option<String> {
    if let Some(hex) = body.strip_prefix("#x").or_else(|| body.strip_prefix("#X")) {
        let code = u32::from_str_radix(hex, 16).ok()?;
        return char::from_u32(code).map(|c| c.to_string());
    }
    if let Some(dec) = body.strip_prefix('#') {
        let code = dec.parse::<u32>().ok()?;
        return char::from_u32(code).map(|c| c.to_string());
    }
    let named = match body.to_ascii_lowercase().as_str() {
        "amp" => "&", "lt" => "<", "gt" => ">", "quot" => "\"", "apos" => "'", "nbsp" => " ",
        "shy" => "\u{00ad}", "hellip" => "…", "mdash" => "—", "ndash" => "–",
        "lsquo" => "‘", "rsquo" => "’", "ldquo" => "“", "rdquo" => "”",
        _ => return None,
    };
    Some(named.to_owned())
}

/// 每个标签只遍历一次正文，避免反复搬移后缀。
fn strip_tag_blocks(input: &str, tags: &[&str]) -> String {
    let mut text = input.to_owned();
    for tag in tags {
        text = strip_regions(&text, &format!("<{tag}"), &format!("</{tag}>"));
    }
    text
}

/// 线性跳过注释和不参与排版的内容。
fn strip_regions(input: &str, open: &str, close: &str) -> String {
    let lower = input.to_ascii_lowercase();
    let mut out = String::with_capacity(input.len());
    let mut pos = 0;
    while let Some(index) = lower[pos..].find(open) {
        let start = pos + index;
        let after = start + open.len();
        if open != "<!--" && !lower.as_bytes().get(after).is_some_and(|b| b.is_ascii_whitespace() || matches!(b, b'>' | b'/')) {
            out.push_str(&input[pos..after]);
            pos = after;
            continue;
        }
        out.push_str(&input[pos..start]);
        out.push(' ');
        pos = lower[after..].find(close).map_or(input.len(), |i| after + i + close.len());
    }
    out.push_str(&input[pos..]);
    out
}

/// 移除网页注释。
fn strip_comments(input: &str) -> String {
    strip_regions(input, "<!--", "-->")
}

/// 在块级结束标签与 `<br>` 处插入换行标记。
fn mark_block_breaks(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(lt) = rest.find('<') {
        out.push_str(&rest[..lt]);
        let after = &rest[lt..];
        let Some(gt) = after.find('>') else {
            out.push_str(after);
            return out;
        };
        let tag = &after[..=gt];
        if is_block_break_tag(tag) {
            out.push('\n');
        } else {
            out.push_str(tag);
        }
        rest = &after[gt + 1..];
    }
    out.push_str(rest);
    out
}

/// 判断标签是否为段/块边界。
fn is_block_break_tag(tag: &str) -> bool {
    let inner = tag.trim_matches(|c| c == '<' || c == '>' || c == ' ').to_ascii_lowercase();
    if inner.starts_with("br") && inner[2..].trim_matches('/').is_empty() {
        return true;
    }
    let Some(name) = inner.strip_prefix('/') else {
        return false;
    };
    matches!(
        name.trim(),
        "p" | "div" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "li" | "tr" | "section"
            | "article" | "blockquote" | "figcaption" | "title" | "dd" | "dt" | "table" | "ul"
            | "ol"
    )
}

/// 剥离所有尖括号标签。
fn strip_all_tags(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_tag = false;
    for ch in input.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out
}

/// 折叠行内空白并收敛多空行为单空行。
fn collapse_xhtml_whitespace(input: &str) -> String {
    let mut lines = Vec::new();
    let mut empty_run = 0usize;
    for line in input.split('\n') {
        let collapsed: String = line.split_whitespace().collect::<Vec<_>>().join(" ");
        if collapsed.is_empty() {
            empty_run += 1;
            if empty_run == 1 && !lines.is_empty() {
                lines.push(String::new());
            }
        } else {
            empty_run = 0;
            lines.push(collapsed);
        }
    }
    while lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }
    lines.join("\n")
}

/// 提交缓存中的文本节点并解码实体。
fn flush_text_node(buf: &mut String, nodes: &mut Vec<TextNode>) {
    if buf.is_empty() {
        return;
    }
    let decoded = decode_html_entities(buf);
    buf.clear();
    if !decoded.trim().is_empty() {
        nodes.push(TextNode {
            index: nodes.len(),
            data: decoded,
        });
    }
}

/// 提取单个标签属性值。
fn extract_attr(tag: &str, name: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let idx = lower.find(&name.to_ascii_lowercase())?;
    let rest = &tag[idx + name.len()..];
    let eq = rest.find('=')?;
    let after = rest[eq + 1..].trim_start();
    let q = after.chars().next()?;
    if q != '"' && q != '\'' {
        return None;
    }
    let end = after[1..].find(q)?;
    Some(after[1..1 + end].to_owned())
}

/// 为 EPUB 章节纯文本构造满足逐字 quad 不变量的 `TextGeometry`。
pub(crate) fn build_chapter_geometry(
    spine_index: usize,
    plain_text: &str,
) -> Result<litboard_reader_core::TextGeometry, litboard_reader_core::ReaderError> {
    let mut geom = litboard_reader_core::TextGeometry::new(spine_index, [0.0, 0.0, 600.0, 800.0]);
    let mut y = 24.0f64;
    for line in plain_text.lines() {
        if line.is_empty() {
            geom.push_placeholder();
            y += 14.0;
            continue;
        }
        let mut x = 24.0f64;
        let mut quads = Vec::with_capacity(line.chars().count() * 8);
        let mut sizes = Vec::with_capacity(line.chars().count());
        for ch_val in line.chars() {
            let adv = if ch_val.is_ascii() { 9.0 } else { 16.0 };
            quads.extend_from_slice(&[
                x as f32, y as f32, (x + adv) as f32, y as f32,
                x as f32, (y + 16.0) as f32, (x + adv) as f32, (y + 16.0) as f32,
            ]);
            sizes.push(16.0);
            x += adv;
        }
        let item = litboard_reader_core::TextItem::new(
            line,
            quads,
            sizes,
            [24.0, y, x, y + 16.0],
            true,
            "serif",
        )?;
        geom.push_item(item)?;
        y += 20.0;
    }
    Ok(geom)
}

//! 旧版引用节点与 Zotero 引用组转为可定位的内部链接。

use super::{Render, html::Node};
use crate::excerpt_sync::parse_litboard_link;
use litboard_platform::deep_link::encode_litboard_component;
use serde_json::Value;

/// 将旧版定位符、标签和前后缀写入深链。
fn citation(id: &str, text: &str, fields: [&str; 4], suppress: bool) -> Option<String> {
    let mut url = format!("litboard://open/paper/{}", encode_litboard_component(id));
    let mut params = Vec::new();
    for (key, value) in ["locator", "label", "prefix", "suffix"].into_iter().zip(fields) {
        if !value.is_empty() { params.push(format!("{key}={}", encode_litboard_component(value))); }
    }
    if suppress { params.push("suppressAuthor=1".into()); }
    if !params.is_empty() { url.push('?'); url.push_str(&params.join("&")); }
    parse_litboard_link(&url)?;
    Some(link(text, &url))
}

/// 保留可见标签并隔离外部目标。
pub(super) fn link(text: &str, url: &str) -> String {
    let label = text.replace(['\r', '\n'], " ").replace(']', "\\]");
    if parse_litboard_link(url).is_none() { return label; }
    let url = url.replace('(', "%28").replace(')', "%29").replace(' ', "%20");
    format!("[{label}]({url})")
}

/// 解码 Zotero 的百分号编码 JSON。
fn decode(raw: &str) -> Option<Value> {
    if let Ok(value) = serde_json::from_str(raw) { return Some(value); }
    let mut bytes = Vec::new();
    let mut iter = raw.bytes();
    while let Some(b) = iter.next() {
        if b == b'%' {
            let high = char::from(iter.next()?).to_digit(16)?;
            let low = char::from(iter.next()?).to_digit(16)?;
            bytes.push((high * 16 + low) as u8);
        } else { bytes.push(b); }
    }
    serde_json::from_slice(&bytes).ok()
}

/// 读取引文项中的 Zotero 条目键。
fn item_key(item: &Value) -> Option<&str> {
    item["uris"].as_array()?.iter().filter_map(Value::as_str).find_map(|uri| {
        let (_, key) = uri.trim_end_matches('/').rsplit_once("/items/")?;
        (!key.is_empty() && key.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))).then_some(key)
    })
}

/// 同库匹配优先，歧义时保留文字。
fn paper_id(render: &Render<'_>, key: &str) -> Option<String> {
    let mut matches = render.papers.iter().filter(|p| p.deleted_at.is_none() && p.zotero_key == key
        && render.note.source_library_id.as_ref().is_none_or(|lib| p.source_library_id == *lib));
    if let Some(paper) = matches.next() {
        return matches.next().is_none().then(|| paper.id.as_str().to_owned());
    }
    let old = format!("z{key}");
    if render.papers.iter().any(|p| p.id.as_str() == old && p.zotero_key.is_empty()) { return Some(old); }
    if render.papers.iter().any(|p| p.zotero_key == key) { return None; }
    Some(format!("z_{key}"))
}

/// 构造 Zotero 单项引文。
fn item_link(render: &Render<'_>, item: &Value, label: &str) -> Option<String> {
    let id = paper_id(render, item_key(item)?)?;
    let locator = &item["locator"];
    let number = locator.as_i64().map(|n| n.to_string()).unwrap_or_default();
    let fields = [locator.as_str().unwrap_or(&number), item["label"].as_str().unwrap_or_default(),
        item["prefix"].as_str().unwrap_or_default(), item["suffix"].as_str().unwrap_or_default()];
    let suppress = item["suppress-author"] == true || item["suppressAuthor"] == true;
    citation(&id, label, fields, suppress)
}

/// 组合引用保留每项定位和可见文字。
fn zotero(render: &Render<'_>, node: &Node, plain: &str) -> Option<String> {
    let data = decode(node.attr("data-citation"))?;
    let items = data["citationItems"].as_array()?;
    if items.is_empty() { return None; }
    if items.len() == 1 { return item_link(render, &items[0], plain); }
    let labels: Vec<_> = plain.split([';', '；']).collect();
    let aligned = labels.len() == items.len();
    let mut links = Vec::new();
    for (index, item) in items.iter().enumerate() {
        let label = if aligned { labels[index].trim() } else { item_key(item)? };
        links.push(item_link(render, item, label)?);
    }
    if !aligned { links.push(plain.into()); }
    Some(links.join("; "))
}

/// 识别两种引用格式，失败时保留原文。
pub(super) fn render(render: &mut Render<'_>, node: &Node) -> String {
    let plain = node.plain();
    let text = plain.trim();
    let result = if node.class("lb-citation") {
        let fields = ["data-locator", "data-label", "data-prefix", "data-suffix"].map(|k| node.attr(k));
        let display = if text.is_empty() { fields[1] } else { text };
        citation(node.attr("data-paperid"), display, fields, node.attr("data-suppressauthor") == "true")
    } else { zotero(render, node, text) };
    result.unwrap_or_else(|| { render.incomplete = true; text.to_owned() })
}

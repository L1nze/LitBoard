//! 手工合并中摘录元数据及深链定位的无损重定向。

use crate::excerpt_sync::parse_litboard_link;
use litboard_core::dedupe::PaperMergeAliases;
use serde_json::Value;

/// 合并前两方定位到保留条目的重定向器。
pub(super) struct Redirect<'a> {
    pub(super) base: &'a str,
    pub(super) duplicate: &'a str,
    pub(super) aliases: &'a PaperMergeAliases,
}

struct Destination<'a> {
    paper: &'a str,
    attachment: String,
    annotation: String,
}

impl Redirect<'_> {
    /// 根据原归属和别名定位真实保留的附件与批注。
    fn resolve(&self, paper: &str, attachment: &str, annotation: &str) -> Option<Destination<'_>> {
        let aliases = if paper == self.duplicate { &self.aliases.incoming }
            else if paper == self.base { &self.aliases.base } else { return None };
        let (mut att, ann) = aliases.resolve(attachment, annotation);
        if paper == self.base && attachment.is_empty() && annotation.is_empty() { att.clear(); }
        (paper != self.base || att != attachment || ann != annotation).then_some(Destination {
            paper: self.base, attachment: att, annotation: ann,
        })
    }

    /// 保留正文，仅更新摘录锚点及定位链接。
    pub(super) fn text(&self, text: &str) -> String {
        let raw = self.markers(text, "<!--lbex ", "-->");
        let escaped = self.markers(&raw, "&lt;!--lbex ", "--&gt;");
        self.links(&escaped)
    }

    /// 逐个保留标记外的原始字节并更新元数据。
    fn markers(&self, text: &str, prefix: &str, suffix: &str) -> String {
        let mut out = String::with_capacity(text.len());
        let mut rest = text;
        while let Some((before, after)) = rest.split_once(prefix) {
            out.push_str(before);
            out.push_str(prefix);
            let Some((json, next)) = after.split_once(suffix) else {
                rest = after;
                break;
            };
            out.push_str(&self.marker_json(json));
            out.push_str(suffix);
            rest = next;
        }
        out.push_str(rest);
        out
    }

    /// 兼容原始JSON及旧HTML实体转义的摘录。
    fn marker_json(&self, raw: &str) -> String {
        let (mut value, escaped) = match serde_json::from_str::<Value>(raw) {
            Ok(value) => (value, false),
            Err(_) => match serde_json::from_str::<Value>(&decode_html(raw)) {
                Ok(value) => (value, true),
                Err(_) => return raw.to_owned(),
            },
        };
        if !self.metadata(&mut value) { return raw.to_owned(); }
        let json = value.to_string();
        let json = if escaped { encode_html(&json) } else { json };
        let trimmed = raw.trim();
        let start = raw.len() - raw.trim_start().len();
        format!("{}{json}{}", &raw[..start], &raw[start + trimmed.len()..])
    }

    /// 更新三个定位字段，保留未知字段及摘录版本。
    fn metadata(&self, value: &mut Value) -> bool {
        let Some(target) = self.resolve(
            value["paperId"].as_str().unwrap_or_default(),
            value["attachmentId"].as_str().unwrap_or_default(),
            value["annotationId"].as_str().unwrap_or_default(),
        ) else { return false };
        value["paperId"] = Value::String(target.paper.to_owned());
        if target.attachment != value["attachmentId"].as_str().unwrap_or_default() {
            value["attachmentId"] = Value::String(target.attachment);
        }
        if target.annotation != value["annotationId"].as_str().unwrap_or_default() {
            value["annotationId"] = Value::String(target.annotation);
        }
        true
    }

    /// 查找正文中的两种深链及HTML属性链接。
    fn links(&self, text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        let mut rest = text;
        while let Some((before, after)) = rest.split_once("litboard://") {
            out.push_str(before);
            let end = link_end(after);
            let raw = format!("litboard://{}", &after[..end]);
            out.push_str(&self.link(&raw).unwrap_or(raw));
            rest = &after[end..];
        }
        out.push_str(rest);
        out
    }

    /// 更新深链归属并保留原查询和未知参数。
    fn link(&self, raw: &str) -> Option<String> {
        let normalized = raw.replace("&amp;", "&").replace("?att=", "?attachment=")
            .replace("&att=", "&attachment=");
        let current = parse_litboard_link(&normalized)?;
        let target = self.resolve(&current.paper_id, current.attachment_id.as_deref().unwrap_or_default(),
            current.annotation_id.as_deref().unwrap_or_default())?;
        let prefix = if raw.starts_with("litboard://open/paper/") { "litboard://open/paper/" }
            else { "litboard://paper/" };
        let query = raw.split_once('?').map_or("", |(_, query)| query);
        let mut next = query.split('&').map(|part| query_part(part, &target)).collect::<Vec<_>>().join("&");
        if current.attachment_id.is_none() && !target.attachment.is_empty() {
            if !next.is_empty() { next.push_str(if raw.contains("&amp;") { "&amp;" } else { "&" }); }
            next.push_str("attachment=");
            next.push_str(&encode_uri(&target.attachment));
        }
        let mut url = format!("{prefix}{}", encode_uri(target.paper));
        if !next.is_empty() { url.push('?'); url.push_str(&next); }
        Some(url)
    }
}

/// 保留参数名称及HTML分隔形式，替换定位值。
fn query_part(raw: &str, target: &Destination<'_>) -> String {
    let (prefix, part) = raw.strip_prefix("amp;").map_or(("", raw), |p| ("amp;", p));
    let Some((key, _)) = part.split_once('=') else { return raw.to_owned() };
    let value = match key {
        "att" | "attachment" => &target.attachment,
        "ann" | "annotation" => &target.annotation,
        _ => return raw.to_owned(),
    };
    format!("{prefix}{key}={}", encode_uri(value))
}

/// 确定正文深链的结束位置。
fn link_end(raw: &str) -> usize {
    let mut depth = 0usize;
    for (i, ch) in raw.char_indices() {
        if ch.is_whitespace() || matches!(ch, '>' | '<' | '"' | '\'')
            || ch == '&' && ["&quot;", "&#34;", "&#x22;", "&gt;"].iter().any(|s| raw[i..].starts_with(s)) {
            return i;
        }
        match ch {
            '(' => depth += 1,
            ')' if depth > 0 => depth -= 1,
            ')' | ']' if depth == 0 => return i,
            _ => {}
        }
    }
    raw.len()
}

/// 对定位标识执行URI组件编码。
fn encode_uri(raw: &str) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    for byte in raw.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) { out.push(char::from(byte)); }
        else { let _ = write!(out, "%{byte:02X}"); }
    }
    out
}

/// 解开旧笔记的一层HTML实体。
fn decode_html(raw: &str) -> String {
    raw.replace("&quot;", "\"").replace("&#34;", "\"").replace("&#x22;", "\"")
        .replace("&apos;", "'").replace("&#39;", "'").replace("&lt;", "<")
        .replace("&gt;", ">").replace("&amp;", "&")
}

/// 将JSON重新编码为原HTML文本形式。
fn encode_html(raw: &str) -> String {
    raw.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
        .replace('"', "&quot;").replace('\'', "&#39;")
}

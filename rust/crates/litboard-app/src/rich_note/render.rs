//! 将白名单富文本节点映射为现有 Markdown 渲染与摘录契约。

use super::{Render, citation, html::Node};
use crate::excerpt_sync::{ExcerptMeta, build_excerpt_block};
use std::fmt::Write;

impl Render<'_> {
    /// 按顺序合并相邻摘录与评论。
    pub(super) fn children(&mut self, parent: &Node) -> String {
        let mut out = String::new();
        let mut nodes = parent.children.iter().peekable();
        while let Some(node) = nodes.next() {
            if node.tag == "blockquote" && !node.attr("data-lbex").is_empty()
                && let Some(meta) = self.excerpt_meta(node) {
                while nodes.peek().is_some_and(|n| n.tag.is_empty() && n.text.trim().is_empty()) { nodes.next(); }
                let comment = if nodes.peek().is_some_and(|n| n.tag == "p" && n.class("lbex-comment")) {
                    nodes.next().map(Node::plain).unwrap_or_default()
                } else { String::new() };
                let block = build_excerpt_block(&meta, &node.plain(), &comment);
                let _ = write!(out, "\n\n{block}\n\n");
            } else { out.push_str(&self.node(node)); }
        }
        out
    }

    /// 检查摘录身份与元数据版本。
    fn excerpt_meta(&mut self, node: &Node) -> Option<ExcerptMeta> {
        let meta = serde_json::from_str::<ExcerptMeta>(node.attr("data-lbex")).ok()
            .filter(|m| !m.paper_id.is_empty() && m.v == 1);
        self.incomplete |= meta.is_none();
        meta
    }

    /// 分派节点，跳过不可执行的外部资源。
    fn node(&mut self, node: &Node) -> String {
        let tag = node.tag.as_str();
        match tag {
            "" => return node.text.clone(),
            "script" | "style" | "iframe" | "object" | "svg" | "embed" | "link" | "video" | "audio" => {
                self.incomplete = true;
                return String::new();
            }
            "img" => return self.image(node),
            "br" => return "\n".into(),
            "hr" => return "\n\n---\n\n".into(),
            "table" => return self.table(node),
            "ul" | "ol" => return self.list(node),
            "span" | "div" if node.class("lb-citation") || node.class("citation") || !node.attr("data-citation").is_empty() => {
                return citation::render(self, node);
            }
            _ => {}
        }
        if let Some(math) = formula(node) { return math; }
        let value = self.children(node);
        self.wrap(node, value)
    }

    /// 保留标题、段落、引文、代码及行内样式。
    fn wrap(&mut self, node: &Node, value: String) -> String {
        let body = value.trim();
        match node.tag.as_str() {
            "p" | "div" | "section" | "article" | "main" => format!("\n\n{body}\n\n"),
            "html" | "body" | "span" => value,
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                let level = usize::from(node.tag.as_bytes()[1] - b'0');
                format!("\n\n{} {body}\n\n", "#".repeat(level))
            }
            "b" | "strong" => format!("**{body}**"),
            "em" | "i" => format!("*{body}*"),
            "s" | "del" | "strike" => format!("~~{body}~~"),
            "a" => citation::link(body, node.attr("href")),
            "code" => format!("`{body}`"),
            "pre" => format!("\n\n```\n{}\n```\n\n", node.plain().trim_end()),
            "blockquote" => format!("\n\n> {}\n\n", body.replace('\n', "\n> ")),
            _ => { self.incomplete = true; value }
        }
    }

    /// 只投影当前笔记的受管图片。
    fn image(&mut self, node: &Node) -> String {
        let src = node.attr("src");
        let alt = node.attr("alt").replace(['\r', '\n'], " ").replace(']', "\\]");
        let path = src.strip_prefix("note-assets/").and_then(|p| p.split_once('/'));
        let valid = path.is_some_and(|(dir, file)| {
            !dir.is_empty() && !file.is_empty() && !src.contains(['\\', ':', '<', '>', '\r', '\n', '\0'])
                && !src.split('/').any(|part| matches!(part, "" | "." | ".."))
                && (dir == self.note.id || self.note.assets.as_ref().is_some_and(|assets| {
                    assets.iter().any(|a| a.path.replace('\\', "/").ends_with(&format!("/{src}")) || a.path == src)
                }))
        });
        if valid { return format!("\n\n![{alt}](<{src}>)\n\n"); }
        self.incomplete = true;
        format!("\n\n[图片未加载：{alt}]\n\n")
    }

    /// 生成有序或无序列表。
    fn list(&mut self, node: &Node) -> String {
        let mut out = String::from("\n\n");
        for (index, item) in node.children.iter().filter(|n| n.tag == "li").enumerate() {
            let prefix = if node.tag == "ol" { format!("{}. ", index + 1) } else { "- ".into() };
            let _ = writeln!(out, "{prefix}{}", self.children(item).trim());
        }
        out.push('\n');
        out
    }

    /// 保留表头和单元格顺序，补齐短行。
    fn table(&mut self, node: &Node) -> String {
        let mut rows = Vec::new();
        for child in &node.children {
            match child.tag.as_str() {
                "tr" => rows.push(self.row(child)),
                "thead" | "tbody" | "tfoot" => rows.extend(child.children.iter().filter(|n| n.tag == "tr").map(|n| self.row(n))),
                "" if child.text.trim().is_empty() => (),
                _ => self.incomplete = true,
            }
        }
        let width = rows.iter().map(Vec::len).max().unwrap_or_default();
        if width == 0 || width.saturating_mul(rows.len()) > 100_000 {
            self.incomplete = true;
            return node.plain();
        }
        let mut out = String::from("\n\n");
        for (i, mut row) in rows.into_iter().enumerate() {
            row.resize(width, String::new());
            let _ = writeln!(out, "| {} |", row.join(" | "));
            if i == 0 { let _ = writeln!(out, "|{}", " --- |".repeat(width)); }
        }
        out.push('\n');
        out
    }

    /// 转义表格分隔符并保留合并提示。
    fn row(&mut self, row: &Node) -> Vec<String> {
        row.children.iter().filter(|n| matches!(n.tag.as_str(), "th" | "td")).map(|cell| {
            self.incomplete |= !cell.attr("rowspan").is_empty() || !cell.attr("colspan").is_empty();
            self.children(cell).trim().replace('|', "\\|").replace(['\n', '\r'], " ")
        }).collect()
    }
}

/// 读取 TeX 注释，避免重复输出公式渲染层。
fn tex(node: &Node) -> Option<String> {
    if node.tag == "annotation" && node.attr("encoding").eq_ignore_ascii_case("application/x-tex") {
        return Some(node.plain());
    }
    node.children.iter().find_map(tex)
}

/// 保留行内或独立公式的 TeX 源码。
fn formula(node: &Node) -> Option<String> {
    let raw = if node.attr("data-tex").is_empty() { node.attr("data-latex") } else { node.attr("data-tex") };
    let value = if !raw.is_empty() { raw.to_owned() }
        else if node.tag == "math" || node.class("katex") || node.class("katex-display") { tex(node)? }
        else if node.class("math") || node.class("math-inline") || node.class("math-display") || node.class("lb-math") { node.plain() }
        else { return None };
    let body = value.trim();
    if body.starts_with('$') || body.starts_with("\\(") || body.starts_with("\\[") {
        return Some(body.into());
    }
    if node.class("math-display") || node.class("katex-display") || node.class("lb-math-block") || node.attr("display") == "block" {
        Some(format!("\n\n$$\n{body}\n$$\n\n"))
    } else { Some(format!("${body}$")) }
}

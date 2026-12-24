//! 旧笔记 HTML 片段读取，按节点保留文本和属性，不解析外部资源。

use litboard_reader_epub::decode_html_entities;
use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};

#[derive(Default)]
pub(super) struct Node {
    pub tag: String,
    pub attrs: Vec<(String, String)>,
    pub children: Vec<Node>,
    pub text: String,
}

impl Node {
    /// 读取大小写无关的属性。
    pub fn attr(&self, name: &str) -> &str {
        self.attrs.iter().find(|(k, _)| k == name).map_or("", |(_, v)| v.as_str())
    }

    /// 识别独立的类名。
    pub fn class(&self, name: &str) -> bool {
        self.attr("class").split_whitespace().any(|c| c == name)
    }

    /// 提取摘录与引文的可见文字。
    pub fn plain(&self) -> String {
        if matches!(self.tag.as_str(), "script" | "style" | "iframe" | "object" | "svg") { return String::new(); }
        if self.tag == "br" { return "\n".into(); }
        if self.tag.is_empty() { return self.text.clone(); }
        let mut text = self.children.iter().map(Self::plain).collect::<String>();
        if matches!(self.tag.as_str(), "p" | "div" | "li") { text.push('\n'); }
        text
    }
}

/// 构造节点并限制属性解析范围。
fn element(start: &BytesStart<'_>) -> Node {
    let tag = start.name().as_ref().to_ascii_lowercase();
    let attrs = start.html_attributes().filter_map(Result::ok).map(|attr| {
        let key = attr.key.as_ref().to_ascii_lowercase();
        let value = decode_html_entities(&attr.value);
        (key, value)
    }).collect();
    Node { tag, attrs, ..Default::default() }
}

/// 完成一个节点并接回父节点。
fn close(stack: &mut Vec<Node>) {
    if stack.len() > 1 && let Some(child) = stack.pop() {
        stack.last_mut().expect("root").children.push(child);
    }
}

/// 支持 HTML 空元素和省略结束标签。
fn open(stack: &mut Vec<Node>, node: Node, empty: bool) {
    let tag = node.tag.as_str();
    if matches!(tag, "p" | "li" | "tr" | "td" | "th") && stack.last().is_some_and(|p| p.tag == tag) {
        close(stack);
    }
    let leaf = empty || matches!(tag, "br" | "img" | "hr" | "input" | "link" | "meta" | "source" | "wbr");
    stack.push(node);
    if leaf { close(stack); }
}

/// 读取多根片段，损坏输入保留已解析文字。
pub(super) fn parse(html: &str) -> (Node, bool) {
    let mut reader = Reader::from_str(html);
    reader.config_mut().check_end_names = false;
    let mut stack = vec![Node::default()];
    let mut incomplete = false;
    loop {
        match reader.read_event() {
            Ok(Event::Start(tag)) => open(&mut stack, element(&tag), false),
            Ok(Event::Empty(tag)) => open(&mut stack, element(&tag), true),
            Ok(Event::End(tag)) => {
                let name = tag.name().as_ref().to_ascii_lowercase();
                if let Some(index) = stack.iter().rposition(|n| n.tag == name) {
                    while stack.len() > index && stack.len() > 1 { close(&mut stack); }
                } else { incomplete = true; }
            }
            Ok(Event::Text(text)) => push_text(&mut stack, &text),
            Ok(Event::GeneralRef(name)) => push_text(&mut stack, &format!("&{};", name.as_ref())),
            Ok(Event::Eof) => break,
            Ok(_) => incomplete = true,
            Err(_) => { incomplete = true; break; }
        }
        if stack.len() > 64 { incomplete = true; break; }
    }
    incomplete |= stack.len() > 1;
    while stack.len() > 1 { close(&mut stack); }
    (stack.pop().expect("root"), incomplete)
}

/// 合并实体与相邻文本。
fn push_text(stack: &mut [Node], raw: &str) {
    let children = &mut stack.last_mut().expect("root").children;
    let text = decode_html_entities(raw);
    if let Some(last) = children.last_mut().filter(|n| n.tag.is_empty()) {
        last.text.push_str(&text);
    } else { children.push(Node { text, ..Default::default() }); }
}

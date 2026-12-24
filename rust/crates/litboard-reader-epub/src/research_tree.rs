//! 调研正文使用独立的小型 XHTML 树，过滤非可见资源并限制递归深度。

use super::entities::{decode_attribute, reference};
use quick_xml::{
    Reader,
    events::{BytesStart, Event},
};

const MAX_DEPTH: usize = 128;

#[derive(Debug)]
pub(super) enum Node {
    Text(String),
    Element(Element),
}

#[derive(Debug, Default)]
pub(super) struct Element {
    pub name: String,
    pub children: Vec<Node>,
    attrs: Vec<(String, String)>,
}

impl Element {
    /// 按名称读取已保留的元素属性。
    pub fn attr(&self, key: &str) -> Option<&str> {
        self.attrs.iter().find(|(name, _)| name == key).map(|(_, value)| value.as_str())
    }

    /// 遍历直属元素节点，滤除文本节点。
    pub fn elements(&self) -> impl Iterator<Item = &Element> {
        self.children.iter().filter_map(|node| match node {
            Node::Element(element) => Some(element),
            Node::Text(_) => None,
        })
    }
}

struct Parser {
    stack: Vec<Element>,
    // 非正文子树只按自身标签闭合，避免脚本中伪造的标签污染正文。
    skipped: Option<(String, usize)>,
}

impl Parser {
    /// 初始化带空根节点的正文解析栈。
    fn new() -> Self {
        Self { stack: vec![Element::default()], skipped: None }
    }

    /// 将解析出的节点加入当前父元素。
    fn push(&mut self, node: Node) {
        if let Some(parent) = self.stack.last_mut() {
            parent.children.push(node);
        }
    }

    /// 仅在未跳过子树时添加非空文本节点。
    fn text(&mut self, value: String) {
        if self.skipped.is_none() && !value.is_empty() {
            self.push(Node::Text(value));
        }
    }

    /// 处理开始标签、隐藏子树、深度限制及空元素。
    fn start(&mut self, tag: &BytesStart<'_>, empty: bool) {
        let name = tag.local_name().as_ref().to_ascii_lowercase();
        if let Some((hidden, depth)) = &mut self.skipped {
            if !empty && *hidden == name {
                *depth += 1;
            }
            return;
        }
        if matches!(name.as_str(), "head" | "script" | "style" | "svg" | "template" | "annotation-xml" | "mphantom") {
            if !empty {
                self.skipped = Some((name, 1));
            }
            return;
        }
        if self.stack.len() >= MAX_DEPTH {
            self.text("…".into());
            if !empty && !void_tag(&name) {
                self.skipped = Some((name, 1));
            }
            return;
        }
        self.close_implicit_table_element(&name);
        let mut element = Element { name, ..Default::default() };
        element.attrs = attributes(tag);
        if empty || void_tag(&element.name) {
            self.push(Node::Element(element));
        } else {
            self.stack.push(element);
        }
    }

    /// 兼容 HTML 省略的单元格、行及行组结束标签，限定于最近的表格。
    fn close_implicit_table_element(&mut self, name: &str) {
        let names: &[&str] = match name {
            "td" | "th" => &["td", "th"],
            "tr" => &["tr"],
            "thead" | "tbody" | "tfoot" => &["thead", "tbody", "tfoot", "tr"],
            _ => return,
        };
        let Some(table) = self.stack.iter().rposition(|element| element.name == "table") else { return };
        if let Some(index) = self.stack[table + 1..].iter().position(|element| names.contains(&element.name.as_str())) {
            while self.stack.len() > table + 1 + index {
                self.close();
            }
        }
    }

    /// 匹配结束标签并关闭嵌套元素或结束跳过状态。
    fn end(&mut self, name: &str) {
        if let Some((hidden, depth)) = &mut self.skipped {
            if hidden.eq_ignore_ascii_case(name) {
                *depth -= 1;
                if *depth == 0 {
                    self.skipped = None;
                }
            }
            return;
        }
        if let Some(index) = self.stack.iter().rposition(|element| element.name.eq_ignore_ascii_case(name)) {
            while index > 0 && self.stack.len() > index {
                self.close();
            }
        }
    }

    /// 弹出当前元素并挂接至父元素。
    fn close(&mut self) {
        if let Some(element) = self.stack.pop() {
            self.push(Node::Element(element));
        }
    }

    /// 关闭未结束的元素并返回完整根节点。
    fn finish(mut self) -> Element {
        while self.stack.len() > 1 {
            self.close();
        }
        self.stack.pop().unwrap_or_default()
    }
}

/// 识别无需结束标签的HTML空元素。
fn void_tag(name: &str) -> bool {
    matches!(
        name,
        "area"
            | "base"
            | "br"
            | "col"
            | "embed"
            | "hr"
            | "img"
            | "input"
            | "link"
            | "meta"
            | "param"
            | "source"
            | "track"
            | "wbr"
    )
}

/// 筛选公式和表格所需属性并解码实体。
fn attributes(tag: &BytesStart<'_>) -> Vec<(String, String)> {
    tag.attributes()
        .flatten()
        .filter_map(|attribute| {
            let name = attribute.key.as_ref().to_ascii_lowercase();
            if !matches!(
                name.as_str(),
                "encoding"
                    | "data-tex"
                    | "data-latex"
                    | "rowspan"
                    | "colspan"
                    | "open"
                    | "close"
                    | "separators"
                    | "alttext"
                    | "linethickness"
                    | "accent"
                    | "accentunder"
                    | "class"
            ) {
                return None;
            }
            Some((name, decode_attribute(&attribute.value)))
        })
        .collect()
}

/// 允许常见 HTML 空标签和不匹配的闭合标签，保留已经成功解析的正文。
pub(super) fn parse(xml: &str) -> Element {
    let mut reader = Reader::from_str(xml);
    let config = reader.config_mut();
    config.check_end_names = false;
    config.allow_unmatched_ends = true;
    config.allow_dangling_amp = true;
    let mut parser = Parser::new();
    loop {
        match reader.read_event() {
            Ok(Event::Start(tag)) => parser.start(&tag, false),
            Ok(Event::Empty(tag)) => parser.start(&tag, true),
            Ok(Event::End(tag)) => parser.end(tag.local_name().as_ref()),
            Ok(Event::Text(text)) => parser.text(text.as_ref().to_owned()),
            Ok(Event::CData(text)) => parser.text(text.as_ref().to_owned()),
            Ok(Event::GeneralRef(entity)) => parser.text(reference(&entity)),
            Ok(Event::Eof) | Err(_) => break,
            _ => (),
        }
    }
    parser.finish()
}

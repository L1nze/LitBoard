//! 学术 Atom/EFetch XML 解析，保留混合内联文本顺序。
use crate::error::ResearchError;
use quick_xml::{Reader, events::{BytesStart, Event}};
use std::collections::HashMap;

/// XML 元素及其顺序内容。
pub(super) struct Node {
    pub name: String,
    attrs: HashMap<String, String>,
    parts: Vec<Part>,
}

enum Part { Text(String), Child(Node) }

impl Node {
    /// 筛选直接子元素。
    pub(super) fn children<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Node> {
        self.parts.iter().filter_map(move |part| match part {
            Part::Child(node) if node.name == name => Some(node),
            _ => None,
        })
    }

    /// 查找首个直接子元素。
    pub(super) fn child(&self, name: &str) -> Option<&Self> {
        self.parts.iter().find_map(|part| match part {
            Part::Child(node) if node.name == name => Some(node),
            _ => None,
        })
    }

    /// 沿元素路径定位。
    pub(super) fn path(&self, names: &[&str]) -> Option<&Self> {
        names.iter().try_fold(self, |node, name| node.child(name))
    }

    /// 取路径所指正文。
    pub(super) fn value(&self, names: &[&str]) -> String {
        self.path(names).map(Self::text).unwrap_or_default()
    }

    /// 取属性值。
    pub(super) fn attr(&self, name: &str) -> &str {
        self.attrs.get(name).map(String::as_str).unwrap_or("")
    }

    /// 拼接内联正文并折叠空白。
    pub(super) fn text(&self) -> String {
        let mut out = String::new();
        self.append_text(&mut out);
        out.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    /// 递归拼接内联文本。
    fn append_text(&self, out: &mut String) {
        for part in &self.parts {
            match part {
                Part::Text(text) => out.push_str(text),
                Part::Child(node) => node.append_text(out),
            }
        }
    }
}

/// 构造学术 XML 格式解析错误。
fn invalid(message: impl ToString) -> ResearchError {
    ResearchError::InvalidInput(format!("学术 XML 格式错误：{}", message.to_string()))
}

/// 只解析已下载的文本，无外部实体解析或网络行为。
pub(super) fn parse(input: &str) -> Result<Node, ResearchError> {
    let mut reader = Reader::from_str(input);
    let mut stack = Vec::<Node>::new();
    let mut root = None;
    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf).map_err(invalid)? {
            Event::Start(tag) => {
                if stack.len() >= 128 { return Err(invalid("元素嵌套过深")); }
                stack.push(new_node(&tag)?);
            }
            Event::Empty(tag) => push_node(new_node(&tag)?, &mut stack, &mut root)?,
            Event::End(_) => push_node(stack.pop().ok_or_else(|| invalid("未配对结束标签"))?, &mut stack, &mut root)?,
            Event::Text(text) => append_text(&mut stack, text.as_ref().to_owned()),
            Event::CData(text) => append_text(&mut stack, text.as_ref().to_owned()),
            Event::GeneralRef(entity) => {
                let escaped = format!("&{};", entity.as_ref());
                append_text(&mut stack, quick_xml::escape::unescape(&escaped).map_err(invalid)?.into_owned());
            }
            Event::DocType(tag) if tag.as_ref().contains('[') => return Err(invalid("不允许自定义实体")),
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    if !stack.is_empty() { return Err(invalid("未闭合标签")); }
    root.ok_or_else(|| invalid("缺少根元素"))
}

/// 解码单个元素属性。
fn new_node(tag: &BytesStart<'_>) -> Result<Node, ResearchError> {
    let mut attrs = HashMap::new();
    for attr in tag.attributes() {
        let attr = attr.map_err(invalid)?;
        attrs.insert(attr.key.as_ref().to_owned(), quick_xml::escape::unescape(attr.value.as_ref()).map_err(invalid)?.into_owned());
    }
    Ok(Node { name: tag.local_name().as_ref().to_owned(), attrs, parts: Vec::new() })
}

/// 连接已完成的元素，拒绝多根文档。
fn push_node(node: Node, stack: &mut [Node], root: &mut Option<Node>) -> Result<(), ResearchError> {
    if let Some(parent) = stack.last_mut() {
        parent.parts.push(Part::Child(node));
    } else if root.replace(node).is_some() {
        return Err(invalid("存在多个根元素"));
    }
    Ok(())
}

/// 记录当前元素的文本片段。
fn append_text(stack: &mut [Node], text: String) {
    if let Some(node) = stack.last_mut() { node.parts.push(Part::Text(text)); }
}

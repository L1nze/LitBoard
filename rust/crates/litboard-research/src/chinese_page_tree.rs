//! 有界读取用户提供的公开结果区。只保留静态文本和必要的题录属性。
use quick_xml::{Reader, events::{BytesStart, Event}};
use std::collections::HashMap;

#[derive(Default)]
pub(super) struct Node {
    pub tag: String,
    attrs: HashMap<String, String>,
    pub children: Vec<Node>,
    pub text: String,
    hidden: bool,
}

impl Node {
    /// 读取单个标签的题录字段。
    fn from_tag(tag: &BytesStart<'_>) -> Option<Self> {
        let mut node = Self { tag: tag.name().as_ref().to_ascii_lowercase(), ..Self::default() };
        for attr in tag.html_attributes() {
            let attr = attr.ok()?;
            let key = attr.key.as_ref().to_ascii_lowercase();
            if !matches!(key.as_str(), "class"|"id"|"href"|"title"|"data-filename"|"data-dbname"|"data-dbcode"|
                "hidden"|"aria-hidden"|"aria-disabled"|"disabled"|"style"|"role"|"placeholder"|"value"|"type") { continue; }
            let value = quick_xml::escape::unescape(attr.value.as_ref()).ok()?.into_owned();
            if node.attrs.insert(key, value).is_some() { return None; }
        }
        let style = node.attr("style").to_ascii_lowercase().replace(char::is_whitespace, "");
        node.hidden = node.attrs.contains_key("hidden") || node.attr("aria-hidden") == "true"
            || style.contains("display:none") || style.contains("visibility:hidden") || style.contains("opacity:0");
        Some(node)
    }

    /// 查看标签属性。
    pub fn attr(&self, key: &str) -> &str { self.attrs.get(key).map_or("", String::as_str) }

    /// 按独立类名识别结果结构。
    pub fn class(&self, name: &str) -> bool { self.attr("class").split_whitespace().any(|s| s == name) }

    /// 判定分页按钮是否可用。
    pub fn enabled(&self) -> bool {
        !self.attrs.contains_key("disabled") && self.attr("aria-disabled") != "true"
            && !["disabled", "disable", "layui-disabled"].iter().any(|c| self.class(c))
    }

    /// 遍历可见节点，跳过隐藏分支。
    pub fn visit<'a>(&'a self, f: &mut impl FnMut(&'a Node)) {
        if self.hidden { return; }
        f(self);
        for child in &self.children { child.visit(f); }
    }

    /// 找到首个匹配的可见节点。
    pub fn find(&self, test: impl Fn(&Node) -> bool) -> Option<&Node> {
        self.find_inner(&test)
    }

    /// 在当前子树内复用同一筛选条件。
    fn find_inner(&self, test: &impl Fn(&Node) -> bool) -> Option<&Node> {
        if self.hidden { return None; }
        if test(self) { return Some(self); }
        self.children.iter().find_map(|n| n.find_inner(test))
    }

    /// 读取指定字段的可见文本。
    pub fn field(&self, class: &str) -> &str {
        self.find(|n| n.class(class)).map_or("", |n| n.text.as_str())
    }
}

/// 拼接可见文本，隐藏编号仅供万方身份校验。
fn attach(stack: &mut [Node], mut node: Node) -> Option<()> {
    let parent = stack.last_mut()?;
    node.text = node.text.split_whitespace().collect::<Vec<_>>().join(" ");
    if !node.hidden { parent.text.push_str(&node.text); }
    if !node.hidden || node.class("title-id-hidden") { parent.children.push(node); }
    Some(())
}

/// 限制输入和嵌套深度，拒绝不完整片段。
pub(super) fn parse(input: &str) -> Option<Node> {
    if input.len() > 2 * 1024 * 1024 { return None; }
    let mut reader = Reader::from_str(input);
    let mut stack = vec![Node::default()];
    loop {
        match reader.read_event().ok()? {
            Event::Start(tag) => {
                let node = Node::from_tag(&tag)?;
                if matches!(node.tag.as_str(), "script"|"style"|"template"|"noscript") {
                    reader.read_to_end(tag.name()).ok()?;
                } else if matches!(node.tag.as_str(), "br"|"input"|"img"|"meta"|"link"|"hr"|"wbr"|"source") {
                    attach(&mut stack, node)?;
                } else if stack.len() < 48 { stack.push(node); } else { return None; }
            }
            Event::Empty(tag) => attach(&mut stack, Node::from_tag(&tag)?)?,
            Event::End(_) => { let node = stack.pop()?; attach(&mut stack, node)?; }
            Event::Text(text) => stack.last_mut()?.text.push_str(text.as_ref()),
            Event::GeneralRef(entity) => {
                let escaped = format!("&{};", entity.as_ref());
                let value = quick_xml::escape::unescape(&escaped).ok()?;
                stack.last_mut()?.text.push_str(&value);
            }
            Event::Eof => return (stack.len() == 1).then(|| stack.remove(0)),
            Event::DocType(tag) if tag.as_ref().contains('[') => return None,
            _ => (),
        }
    }
}

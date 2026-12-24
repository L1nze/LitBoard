//! 校验自定义 CSL 的 XML 边界及宏展开成本。

use quick_xml::events::{BytesDecl, BytesStart, Event};
use quick_xml::{Reader, XmlVersion};
use std::collections::{HashMap, HashSet};

const MAX_XML_BYTES: usize = 512 * 1024;
const MAX_DEPTH: usize = 40;
const MAX_NODES: usize = 20_000;
const CUSTOM_EXPANSION: usize = 100_000;
const RESOURCE_EXPANSION: usize = 3_000_000;
const MAX_EXPANDED_TEXT: usize = 2 * 1024 * 1024;

#[derive(Clone, Copy, Default)]
struct Cost {
    nodes: usize,
    bytes: usize,
    depth: usize,
}

#[derive(Default)]
struct Scope {
    cost: Cost,
    calls: Vec<String>,
}

#[derive(Default)]
struct Scan {
    stack: Vec<String>,
    saw_root: bool,
    nodes: usize,
    root: Scope,
    active_macro: Option<String>,
    macros: HashMap<String, Scope>,
}

/// 拒绝不安全或无法完整解析的样式 XML。
pub(super) fn validate(xml: &str, resource: bool) -> Result<(), String> {
    if xml.len() > MAX_XML_BYTES {
        return Err("CSL 样式超过 512 KiB".into());
    }
    if xml.chars().any(|c| !xml_char(c)) {
        return Err("CSL XML 含非法字符".into());
    }
    let mut reader = Reader::from_str(xml);
    reader.config_mut().enable_all_checks(true);
    let mut scan = Scan::default();
    loop {
        let pos = reader.buffer_position();
        match reader.read_event().map_err(|e| format!("CSL XML 解析失败：{e}"))? {
            Event::Start(e) => scan.open(&e, false)?,
            Event::Empty(e) => scan.open(&e, true)?,
            Event::End(_) => scan.close(),
            Event::DocType(_) | Event::PI(_) => return Err("CSL 不支持 DTD 或处理指令".into()),
            Event::Decl(e) => validate_declaration(&e, pos)?,
            Event::Text(e) => validate_text(e.as_ref(), scan.stack.is_empty())?,
            Event::GeneralRef(e) => validate_ref(e.as_ref(), scan.stack.is_empty())?,
            Event::CData(_) if scan.stack.is_empty() => return Err("CSL 样式根元素之外有非法节点".into()),
            Event::Eof => return scan.finish(if resource { RESOURCE_EXPANSION } else { CUSTOM_EXPANSION }),
            _ => {}
        }
    }
}

impl Scan {
    /// 核对元素和属性，采集宏调用关系。
    fn open(&mut self, e: &BytesStart<'_>, empty: bool) -> Result<(), String> {
        let name = e.name();
        let tag = name.as_ref();
        self.validate_top_level(tag)?;
        self.nodes += 1;
        if self.stack.len() >= MAX_DEPTH || self.nodes > MAX_NODES {
            return Err("CSL 样式的节点数或嵌套深度超限".into());
        }
        let attrs = attributes(e)?;
        let starts_macro = tag == "macro";
        if starts_macro {
            self.start_macro(attrs.get("name"))?;
        }
        let scope = self.active_macro.as_ref().and_then(|id| self.macros.get_mut(id)).unwrap_or(&mut self.root);
        scope.cost.nodes += 1;
        scope.cost.bytes += literal_bytes(&attrs);
        if let Some(target) = attrs.get("macro") {
            scope.calls.push(target.clone());
        }
        if !empty {
            self.stack.push(tag.to_owned());
        } else if starts_macro {
            self.active_macro = None;
        }
        Ok(())
    }

    /// 检查文档根及 CSL 顶层规则类型。
    fn validate_top_level(&mut self, tag: &str) -> Result<(), String> {
        if self.stack.is_empty() {
            if tag != "style" || self.saw_root {
                return Err("CSL XML 必须有且仅有一个 <style> 根元素".into());
            }
            self.saw_root = true;
        } else if self.stack.len() == 1 && !matches!(tag, "info" | "macro" | "citation" | "bibliography" | "locale") {
            return Err(format!("CSL 样式不支持顶层元素：{tag}"));
        }
        Ok(())
    }

    /// 储存顶层宏并拒绝重名定义。
    fn start_macro(&mut self, name: Option<&String>) -> Result<(), String> {
        let name = name.filter(|n| !n.trim().is_empty()).ok_or("CSL 宏缺少名称")?;
        if self.stack.len() != 1 || self.macros.contains_key(name) {
            return Err(format!("CSL 宏位置非法或重名：{name}"));
        }
        self.macros.insert(name.clone(), Scope::default());
        self.active_macro = Some(name.clone());
        Ok(())
    }

    /// 结束当前元素及宏作用域。
    fn close(&mut self) {
        if self.stack.pop().as_deref() == Some("macro") {
            self.active_macro = None;
        }
    }

    /// 核对文档结束和全部宏定义。
    fn finish(self, max_expansion: usize) -> Result<(), String> {
        if !self.saw_root || !self.stack.is_empty() {
            return Err("CSL XML 缺少完整的 <style> 根元素".into());
        }
        let mut graph = Graph { macros: &self.macros, visiting: HashSet::new(), done: HashMap::new(), max_expansion };
        for name in self.macros.keys() {
            graph.measure(name)?;
        }
        graph.scope(&self.root).map(|_| ())
    }
}

/// 校验命名空间、外联属性和属性值。
fn attributes(e: &BytesStart<'_>) -> Result<HashMap<String, String>, String> {
    let mut attrs = HashMap::new();
    let name = e.name();
    let tag = name.as_ref();
    if tag.contains(':') || tag == "include" {
        return Err("CSL 不支持外联元素或带前缀的元素".into());
    }
    for attr in e.attributes() {
        let attr = attr.map_err(|e| format!("CSL 属性无效：{e}"))?;
        let key = attr.key.as_ref();
        let value = attr.normalized_value(XmlVersion::Implicit1_0).map_err(|e| format!("CSL 属性无效：{e}"))?;
        if (key.contains(':') && key != "xml:lang") || (key == "href" && tag != "link")
            || (key == "xmlns" && value != "http://purl.org/net/xbiblio/csl")
            || (key == "rel" && value == "independent-parent") || attr.value.contains('<')
            || value.chars().any(|c| !xml_char(c))
        {
            return Err(format!("CSL 样式含无效或不支持的属性：{key}"));
        }
        attrs.insert(key.to_owned(), value.into_owned());
    }
    Ok(attrs)
}

/// 统计直接参与输出的样式文字字节数。
fn literal_bytes(attrs: &HashMap<String, String>) -> usize {
    ["value", "prefix", "suffix", "delimiter", "initialize-with", "sort-separator", "subsequent-author-substitute"]
        .into_iter().filter_map(|key| attrs.get(key)).map(String::len).sum()
}

/// 验证 XML 声明位置、版本与编码。
fn validate_declaration(decl: &BytesDecl<'_>, position: u64) -> Result<(), String> {
    let version = decl.version().map_err(|e| format!("CSL XML 声明无效：{e}"))?;
    let encoding = decl.encoding().transpose().map_err(|e| format!("CSL XML 编码无效：{e}"))?;
    if position != 0 || version != "1.0" || encoding.is_some_and(|enc| !enc.eq_ignore_ascii_case("utf-8")) {
        return Err("CSL 样式须使用 UTF-8 编码的 XML 1.0".into());
    }
    Ok(())
}

/// 拒绝根外正文和正文中的 CDATA 结束符。
fn validate_text(text: &str, outside_root: bool) -> Result<(), String> {
    if text.contains("]]>") || (outside_root && !text.trim_matches([' ', '\r', '\n', '\t']).is_empty()) {
        return Err("CSL XML 文本位置或内容非法".into());
    }
    Ok(())
}

/// 限制实体为 XML 内置项及合法字符。
fn validate_ref(entity: &str, outside_root: bool) -> Result<(), String> {
    let numeric = if let Some(hex) = entity.strip_prefix("#x") {
        u32::from_str_radix(hex, 16).ok()
    } else {
        entity.strip_prefix('#').and_then(|decimal| decimal.parse::<u32>().ok())
    };
    if !outside_root && (matches!(entity, "amp" | "lt" | "gt" | "quot" | "apos")
        || numeric.and_then(char::from_u32).is_some_and(xml_char))
    {
        Ok(())
    } else {
        Err("CSL XML 含无效或外部实体".into())
    }
}

/// 校验 XML 1.0 可用字符范围。
fn xml_char(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\r' | '\u{20}'..='\u{d7ff}' | '\u{e000}'..='\u{fffd}' | '\u{10000}'..='\u{10ffff}')
}

struct Graph<'a> {
    macros: &'a HashMap<String, Scope>,
    visiting: HashSet<&'a str>,
    done: HashMap<&'a str, Cost>,
    max_expansion: usize,
}

impl<'a> Graph<'a> {
    /// 缓存宏体积和最长调用链并检测环。
    fn measure(&mut self, name: &str) -> Result<Cost, String> {
        if let Some(&stats) = self.done.get(name) {
            return Ok(stats);
        }
        let (name, scope) = self.macros.get_key_value(name).ok_or_else(|| format!("CSL 宏未定义：{name}"))?;
        if self.visiting.len() >= MAX_DEPTH || !self.visiting.insert(name) {
            return Err(format!("CSL 宏递归或调用链过深：{name}"));
        }
        let stats = self.scope(scope)?;
        self.visiting.remove(name.as_str());
        self.done.insert(name, stats);
        Ok(stats)
    }

    /// 计算宏被重复调用后的展开上界。
    fn scope(&mut self, scope: &Scope) -> Result<Cost, String> {
        let mut cost = Cost { depth: 1, ..scope.cost };
        for target in &scope.calls {
            let child = self.measure(target)?;
            cost.nodes += child.nodes;
            cost.bytes += child.bytes;
            cost.depth = cost.depth.max(child.depth + 1);
            if cost.nodes > self.max_expansion || cost.bytes > MAX_EXPANDED_TEXT || cost.depth > MAX_DEPTH {
                return Err("CSL 宏展开复杂度超限".into());
            }
        }
        Ok(cost)
    }
}

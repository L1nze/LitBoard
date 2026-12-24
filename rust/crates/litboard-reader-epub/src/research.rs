//! 独立于阅读选区和 CFI 的调研正文，保留公式与 TSV 表格结构。

#[path = "research_entities.rs"]
mod entities;
#[path = "research_math.rs"]
mod math;
#[path = "research_table.rs"]
mod table;
#[path = "research_tree.rs"]
mod tree;

use tree::{Element, Node};

/// 解析章节正文并生成保留公式表格结构的调研文本。
pub(super) fn extract(xml: &str) -> String {
    let root = tree::parse(xml);
    let mut writer = Writer::default();
    writer.children(&root);
    writer.finish()
}

/// 单元格中的嵌套段落归入同一格，制表符仅由外层表格生成。
fn cell_text(element: &Element) -> String {
    let mut writer = Writer { cell: true, ..Default::default() };
    if let Some(tex) = math::explicit_tex(element) {
        writer.literal(&tex);
    } else {
        writer.children(element);
    }
    writer.finish()
}

#[derive(Default)]
struct Writer {
    blocks: Vec<String>,
    text: String,
    pending_space: bool,
    cell: bool,
}

impl Writer {
    /// 按原始顺序写入元素内的文本及子元素。
    fn children(&mut self, element: &Element) {
        for node in &element.children {
            match node {
                Node::Text(text) => self.text(text),
                Node::Element(element) => self.element(element),
            }
        }
    }

    /// 按元素类型输出数学公式、表格、上下标或普通正文。
    fn element(&mut self, element: &Element) {
        if element.name == "math" {
            self.literal(&math::math_text(element));
            return;
        }
        if let Some(tex) = math::explicit_tex(element) {
            self.literal(&tex);
            return;
        }
        if let Some(source) = semantic_math_child(element) {
            self.element(source);
            return;
        }
        match element.name.as_str() {
            "annotation" => (),
            "sub" | "sup" => self.script(element),
            "table" if !self.cell => {
                self.boundary();
                if let Some(table) = table::table_text(element) {
                    self.blocks.push(table);
                }
            }
            name => self.ordinary(element, block_tag(name)),
        }
    }

    /// 将HTML上下标转换为带花括号的文本结构。
    fn script(&mut self, element: &Element) {
        let text = cell_text(element);
        if !text.is_empty() {
            let marker = if element.name == "sub" { '_' } else { '^' };
            self.literal(&format!("{marker}{{{text}}}"));
        }
    }

    /// 处理普通元素内容并在块级元素前后划分段落。
    fn ordinary(&mut self, element: &Element, block: bool) {
        if block {
            self.boundary();
        }
        self.children(element);
        if block {
            self.boundary();
        }
    }

    /// 写入正文文本并按单元格或段落规则处理空白。
    fn text(&mut self, value: &str) {
        if self.cell {
            self.text.extend(single_line(value));
            return;
        }
        for ch in value.chars() {
            if ch.is_whitespace() {
                self.pending_space = true;
            } else {
                self.push_pending();
                self.text.push(ch);
            }
        }
    }

    /// 原始 TeX 的内部空白和括号保持不变，表格内只压平换行和制表符。
    fn literal(&mut self, value: &str) {
        let value = value.trim();
        if value.is_empty() {
            return;
        }
        if self.cell {
            self.text.extend(single_line(value));
        } else {
            self.push_pending();
            self.text.push_str(value);
        }
    }

    /// 在非空正文后补入待写空格并重置标记。
    fn push_pending(&mut self) {
        if self.pending_space && !self.text.is_empty() {
            self.text.push(' ');
        }
        self.pending_space = false;
    }

    /// 结束当前正文块或在单元格内补入分隔空格。
    fn boundary(&mut self) {
        if self.cell {
            if !self.text.is_empty() && !self.text.ends_with(char::is_whitespace) {
                self.text.push(' ');
            }
        } else {
            if !self.text.is_empty() {
                self.blocks.push(std::mem::take(&mut self.text));
            }
            self.pending_space = false;
        }
    }

    /// 汇总调研文本并保留表格尾部空单元格和空行。
    fn finish(mut self) -> String {
        if self.cell {
            return self.text.trim().to_owned();
        }
        self.boundary();
        // 不对拼接结果 trim，以保留表格末尾空单元格及全空行。
        self.blocks.join("\n")
    }
}

/// KaTeX / MathJax 同时携带语义 MathML 与视觉副本时，只采用语义源。
fn semantic_math_child(element: &Element) -> Option<&Element> {
    let has_class = |node: &Element, name: &str| {
        node.attr("class").is_some_and(|classes| classes.split_whitespace().any(|class| class == name))
    };
    if element.name != "mjx-container" && !has_class(element, "katex") {
        return None;
    }
    element.elements().find(|child| {
        (child.name == "mjx-assistive-mml" || has_class(child, "katex-mathml"))
            && child.elements().any(|math| math.name == "math")
    })
}

/// 将非普通空格的空白字符压平为普通空格。
fn single_line(text: &str) -> impl Iterator<Item = char> + '_ {
    text.chars().map(|ch| if ch.is_whitespace() && ch != ' ' { ' ' } else { ch })
}

/// 识别需要形成段落边界的HTML标签。
fn block_tag(name: &str) -> bool {
    matches!(
        name,
        "p" | "div"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "li"
            | "section"
            | "article"
            | "blockquote"
            | "figcaption"
            | "dd"
            | "dt"
            | "ul"
            | "ol"
            | "br"
            | "hr"
            | "table"
            | "caption"
            | "tr"
            | "td"
            | "th"
            | "pre"
    )
}

#[cfg(test)]
#[path = "research_tests.rs"]
mod tests;

//! 保守线性化明确的 MathML 结构；无法可靠解释时保留可见原文。

use super::tree::{Element, Node};

/// 线性化公式，失败时保留可见文本或替代说明。
pub(super) fn math_text(element: &Element) -> String {
    let mut text = String::new();
    if emit(element, &mut text).is_some() && !text.trim().is_empty() {
        return text;
    }
    text.clear();
    visible(element, &mut text);
    if text.trim().is_empty() {
        return element.attr("alttext").unwrap_or_default().to_owned();
    }
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// 只接受明确标为 TeX/LaTeX 的注解，不执行或猜测脚本内容。
pub(super) fn explicit_tex(element: &Element) -> Option<String> {
    for key in ["data-tex", "data-latex"] {
        if let Some(value) = element.attr(key).filter(|value| !value.trim().is_empty()) {
            return Some(value.trim().to_owned());
        }
    }
    if element.name == "annotation" {
        return tex_annotation(element);
    }
    if matches!(element.name.as_str(), "math" | "semantics") {
        return element.elements().filter(|child| child.name == "annotation").find_map(tex_annotation);
    }
    None
}

/// 提取明确标注TeX编码的非空纯文本注解。
fn tex_annotation(element: &Element) -> Option<String> {
    let encoding = element.attr("encoding")?.split(';').next()?.trim().to_ascii_lowercase();
    if !matches!(
        encoding.as_str(),
        "application/x-tex"
            | "application/x-latex"
            | "application/tex"
            | "application/latex"
            | "text/x-tex"
            | "text/x-latex"
            | "tex"
            | "latex"
    ) {
        return None;
    }
    let value = text_only(element)?;
    (!value.trim().is_empty()).then(|| value.trim().to_owned())
}

/// 提取仅含文本节点的元素内容。
fn text_only(element: &Element) -> Option<String> {
    let mut text = String::new();
    for node in &element.children {
        let Node::Text(value) = node else { return None };
        text.push_str(value);
    }
    Some(text)
}

/// 优先采用原始TeX或按已知数学元素输出公式。
fn emit(element: &Element, out: &mut String) -> Option<()> {
    if let Some(tex) = explicit_tex(element) {
        out.push_str(&tex);
        return Some(());
    }
    match element.name.as_str() {
        "math" | "mrow" | "mstyle" | "mpadded" => emit_children(element, out)?,
        "semantics" => emit_semantics(element, out)?,
        "mi" | "mn" | "ms" => out.push_str(text_only(element)?.trim()),
        "mo" => operator(element, out)?,
        "mtext" => out.push_str(&text_only(element)?),
        "mspace" => out.push(' '),
        "mfrac" => fraction(element, out)?,
        "msqrt" => {
            out.push_str("sqrt(");
            emit_nonempty_children(element, out)?;
            out.push(')');
        }
        "mroot" => root(element, out)?,
        "msub" | "msup" | "msubsup" | "munder" | "mover" | "munderover" => scripts(element, out)?,
        "mfenced" => fenced(element, out)?,
        "annotation" => {}
        _ => return None,
    }
    Some(())
}

/// 按顺序线性化公式子元素及文本。
fn emit_children(element: &Element, out: &mut String) -> Option<()> {
    for child in &element.children {
        match child {
            Node::Text(value) => out.push_str(value.trim()),
            Node::Element(child) => emit(child, out)?,
        }
    }
    Some(())
}

/// 将隐式数学运算字符转换为可读符号。
fn operator(element: &Element, out: &mut String) -> Option<()> {
    for ch in text_only(element)?.trim().chars() {
        match ch {
            '\u{2062}' => out.push('×'),
            '\u{2063}' => out.push(','),
            '\u{2064}' => out.push('+'),
            '\u{2061}' => (),
            _ => out.push(ch),
        }
    }
    Some(())
}

/// 线性化子元素并要求结果包含非空白内容。
fn emit_nonempty_children(element: &Element, out: &mut String) -> Option<()> {
    let start = out.len();
    emit_children(element, out)?;
    (!out[start..].trim().is_empty()).then_some(())
}

/// 输出单个操作数并检查结果非空。
fn operand(element: &Element, out: &mut String) -> Option<()> {
    let start = out.len();
    emit(element, out)?;
    (!out[start..].trim().is_empty()).then_some(())
}

/// 线性化语义节点中唯一的非注解展示元素。
fn emit_semantics(element: &Element, out: &mut String) -> Option<()> {
    let mut presentation = element.elements().filter(|child| child.name != "annotation");
    let first = presentation.next()?;
    if presentation.next().is_some() {
        return None;
    }
    emit(first, out)
}

/// 固定元数的算式必须具有完整且明确的子元素。
fn operands<const N: usize>(element: &Element) -> Option<[&Element; N]> {
    if element.children.iter().any(|node| matches!(node, Node::Text(text) if !text.trim().is_empty())) {
        return None;
    }
    element.elements().collect::<Vec<_>>().try_into().ok()
}

/// 将有效分式转换为带括号的分子分母表达式。
fn fraction(element: &Element, out: &mut String) -> Option<()> {
    if element.attr("linethickness").is_some_and(|value| {
        value.trim().trim_end_matches(|ch: char| ch.is_ascii_alphabetic() || ch == '%').parse::<f64>() == Ok(0.0)
    }) {
        return None;
    }
    let [numerator, denominator] = operands(element)?;
    out.push('(');
    operand(numerator, out)?;
    out.push_str(")/(");
    operand(denominator, out)?;
    out.push(')');
    Some(())
}

/// 将有效根式转换为含根指数和被开方数的文本。
fn root(element: &Element, out: &mut String) -> Option<()> {
    let [radicand, index] = operands(element)?;
    out.push_str("sqrt[");
    operand(index, out)?;
    out.push_str("](");
    operand(radicand, out)?;
    out.push(')');
    Some(())
}

/// 线性化上下标及大型运算符的上下限。
fn scripts(element: &Element, out: &mut String) -> Option<()> {
    let name = element.name.as_str();
    let (base, lower, upper) = if matches!(name, "msubsup" | "munderover") {
        let [base, lower, upper] = operands(element)?;
        (base, Some(lower), Some(upper))
    } else {
        let [base, script] = operands(element)?;
        if matches!(name, "msub" | "munder") { (base, Some(script), None) } else { (base, None, Some(script)) }
    };
    if matches!(name, "munder" | "mover" | "munderover") && (!large_operator(base) || has_accent(element)) {
        return None;
    }
    let grouped = !matches!(base.name.as_str(), "mi" | "mn" | "mo" | "ms" | "mtext");
    if grouped {
        out.push('(');
    }
    operand(base, out)?;
    if grouped {
        out.push(')');
    }
    if let Some(lower) = lower {
        script(out, "_{", lower)?;
    }
    if let Some(upper) = upper {
        script(out, "^{", upper)?;
    }
    Some(())
}

/// 以指定标记和花括号写入非空数学上下标。
fn script(out: &mut String, marker: &str, value: &Element) -> Option<()> {
    out.push_str(marker);
    operand(value, out)?;
    out.push('}');
    Some(())
}

/// 判断数学元素是否声明上下重音修饰。
fn has_accent(element: &Element) -> bool {
    ["accent", "accentunder"]
        .iter()
        .any(|key| element.attr(key).is_some_and(|value| matches!(value.trim(), "true" | "1")))
}

/// 识别支持上下限表达的数学大型运算符。
fn large_operator(base: &Element) -> bool {
    let mut text = String::new();
    visible(base, &mut text);
    matches!(text.trim(), "∑" | "∏" | "∫" | "∮" | "⋂" | "⋃" | "lim" | "min" | "max" | "sup" | "inf")
}

/// 按指定括号及分隔符拼接围栏内数学表达式。
fn fenced(element: &Element, out: &mut String) -> Option<()> {
    if element.children.iter().any(|node| matches!(node, Node::Text(text) if !text.trim().is_empty())) {
        return None;
    }
    let separators: Vec<char> =
        element.attr("separators").unwrap_or(",").chars().filter(|c| !c.is_whitespace()).collect();
    out.push_str(element.attr("open").unwrap_or("("));
    for (index, child) in element.elements().enumerate() {
        if index > 0 && !separators.is_empty() {
            out.push(separators[(index - 1).min(separators.len() - 1)]);
        }
        emit(child, out)?;
    }
    out.push_str(element.attr("close").unwrap_or(")"));
    Some(())
}

/// 只降级为可见文本，防止非 TeX 注解混入公式正文。
fn visible(element: &Element, out: &mut String) {
    if element.name == "annotation" {
        return;
    }
    for child in &element.children {
        match child {
            Node::Text(value) => out.push_str(value),
            Node::Element(child) => visible(child, out),
        }
    }
}

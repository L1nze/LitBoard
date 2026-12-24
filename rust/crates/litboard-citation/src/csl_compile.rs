//! 编译 CSL 规则并补足 Rust 处理器的短刊名选择。

use hayagriva::citationberg::{
    Choose, ChooseBranch, ElseBranch, IndependentStyle, LayoutRenderingElement as Element, LongShortForm, NamesChild, TextTarget,
};
use hayagriva::citationberg::taxonomy::{StandardVariable, Variable};
use std::borrow::Cow;

pub(crate) const GB_NUMERIC: &str = "china-national-standard-gb-t-7714-2015-numeric";
const GB_AUTHOR_DATE: &str = "china-national-standard-gb-t-7714-2015-author-date";

/// 执行结构验证并编译完整样式。
pub(crate) fn compile(xml: &str, resource: bool) -> Result<IndependentStyle, String> {
    super::csl_guard::validate(xml, resource)?;
    let normalized = normalize_empty_groups(xml);
    let mut parsed = IndependentStyle::from_xml(&normalized).map_err(|e| format!("CSL 样式无法解析：{e}"))?;
    if !matches!(parsed.version.as_str(), "1.0" | "1.0.1" | "1.0.2") {
        return Err(format!("不支持的 CSL 版本：{}", parsed.version));
    }
    if parsed.info.id.trim().is_empty() || parsed.info.title.value.trim().is_empty() {
        return Err("CSL 样式缺少 ID 或标题".into());
    }
    if parsed.citation.layout.elements.is_empty()
        || parsed.bibliography.as_ref().is_some_and(|b| b.layout.elements.is_empty())
    {
        return Err("CSL 引文或参考文献布局缺少渲染规则".into());
    }
    let order_suffix = resource && super::csl_suffix::needs_order(&parsed);
    adjust_rendering(&mut parsed, order_suffix);
    Ok(parsed)
}

/// 原国标两个空组选用等效的空文本。
fn normalize_empty_groups(xml: &str) -> Cow<'_, str> {
    if xml.contains(GB_NUMERIC) || xml.contains(GB_AUTHOR_DATE) {
        Cow::Owned(xml.replace("<group/>", r#"<text value=""/>"#)
            .replace(r#"<group delimiter=". "/>"#, r#"<text value=""/>"#))
    } else {
        Cow::Borrowed(xml)
    }
}

/// 调整布局和宏中的期刊短名与年份后缀。
fn adjust_rendering(style: &mut IndependentStyle, order_suffix: bool) {
    rewrite_elements(&mut style.citation.layout.elements, order_suffix);
    if let Some(bibliography) = &mut style.bibliography {
        rewrite_elements(&mut bibliography.layout.elements, order_suffix);
    }
    for mac in &mut style.macros {
        rewrite_elements(&mut mac.children, order_suffix);
    }
}

/// 遍历影响刊名短形与显式同年后缀的节点。
fn rewrite_elements(elements: &mut [Element], order_suffix: bool) {
    for element in elements {
        match element {
            Element::Text(text) if matches!(text.target, TextTarget::Variable {
                var: Variable::Standard(StandardVariable::ContainerTitle), form: LongShortForm::Short,
            }) => *element = short_journal(element),
            Element::Text(text) if order_suffix && matches!(text.target, TextTarget::Variable {
                var: Variable::Standard(StandardVariable::YearSuffix), ..
            }) => super::csl_suffix::mark(text),
            Element::Group(group) => rewrite_elements(&mut group.children, order_suffix),
            Element::Choose(choose) => rewrite_choose(choose, order_suffix),
            Element::Names(names) => {
                for child in &mut names.children {
                    if let NamesChild::Substitute(substitute) = child {
                        rewrite_elements(&mut substitute.children, order_suffix);
                    }
                }
            }
            _ => {}
        }
    }
}

/// 遍历条件的各个分支。
fn rewrite_choose(choose: &mut Choose, order_suffix: bool) {
    rewrite_elements(&mut choose.if_.children, order_suffix);
    for branch in &mut choose.else_if {
        rewrite_elements(&mut branch.children, order_suffix);
    }
    if let Some(branch) = &mut choose.otherwise {
        rewrite_elements(&mut branch.children, order_suffix);
    }
}

/// 优先渲染短刊名并保留原节点格式。
fn short_journal(original: &Element) -> Element {
    let variable = Variable::Standard(StandardVariable::ContainerTitleShort);
    let mut abbreviated = original.clone();
    if let Element::Text(text) = &mut abbreviated {
        text.target = TextTarget::Variable { var: variable, form: LongShortForm::Long };
    }
    Element::Choose(Choose {
        if_: ChooseBranch {
            variable: Some(vec![variable]),
            children: vec![abbreviated],
            disambiguate: None,
            is_numeric: None,
            is_uncertain_date: None,
            locator: None,
            position: None,
            type_: None,
            match_: Default::default(),
        },
        else_if: Vec::new(),
        otherwise: Some(ElseBranch { children: vec![original.clone()] }),
    })
}

//! 安全地将引文处理器的富文本节点转换成 HTML 片段。

use hayagriva::{BibliographyItem, ElemChild, ElemChildren, ElemMeta, Formatted, Formatting};
use hayagriva::citationberg::{Display, FontStyle, FontVariant, FontWeight, Layout, TextDecoration, VerticalAlign};
use hayagriva::citationberg::taxonomy::NameVariable;
use crate::csl_document::CslCite;

#[derive(Default)]
struct Runs(Vec<Formatted>);

impl Runs {
    /// 合并连续的相同样式，避免拆散上标。
    fn push(&mut self, text: &str, formatting: Formatting) {
        let text = if self.0.last().is_some_and(|last| last.text.ends_with("et al.")) {
            text.strip_prefix('.').unwrap_or(text)
        } else {
            text
        };
        if text.is_empty() {
            return;
        }
        if let Some(last) = self.0.last_mut().filter(|last| last.formatting == formatting) {
            last.text.push_str(text);
        } else {
            self.0.push(Formatted { text: text.into(), formatting });
        }
    }

    /// 遍历内容而不接收引擎生成的任意标签。
    fn nodes(&mut self, children: &ElemChildren, latin_et_al: bool) -> Result<(), String> {
        for child in &children.0 {
            self.node(child, latin_et_al, false)?;
        }
        Ok(())
    }

    /// 保留格式化内容和链接显示文字。
    fn node(&mut self, child: &ElemChild, latin_et_al: bool, in_names: bool) -> Result<(), String> {
        match child {
            ElemChild::Text(value) | ElemChild::Link { text: value, .. } => {
                let mut text = value.text.as_str();
                if latin_et_al && in_names && let Some(base) = text.strip_suffix('等') {
                    self.push(base, value.formatting);
                    text = "et al.";
                }
                self.push(text, value.formatting);
            }
            ElemChild::Elem(elem) => {
                if elem.display == Some(Display::Block) && !self.0.is_empty() {
                    self.push("\n", Formatting::default());
                }
                let names = matches!(elem.meta, Some(ElemMeta::Names(_)));
                for child in &elem.children.0 {
                    self.node(child, latin_et_al, names)?;
                }
            }
            ElemChild::Markup(_) | ElemChild::Transparent { .. } => {
                return Err("CSL 输出含无法转换的富文本节点".into());
            }
        }
        Ok(())
    }

    /// 用固定标签表示格式，并转义全部文本。
    fn html(&self) -> String {
        let mut html = String::new();
        for run in &self.0 {
            let f = run.formatting;
            let tags = [
                (f.font_weight == FontWeight::Bold, "b"),
                (f.font_style == FontStyle::Italic, "i"),
                (f.font_variant == FontVariant::SmallCaps, "sc"),
                (f.text_decoration == TextDecoration::Underline, "u"),
                (f.vertical_align == VerticalAlign::Sup, "sup"),
                (f.vertical_align == VerticalAlign::Sub, "sub"),
            ];
            for (_, tag) in tags.iter().filter(|(on, _)| *on) {
                html.push('<');
                html.push_str(tag);
                html.push('>');
            }
            escape_to(&mut html, &run.text);
            for (_, tag) in tags.iter().rev().filter(|(on, _)| *on) {
                html.push_str("</");
                html.push_str(tag);
                html.push('>');
            }
        }
        html
    }

    /// 修复布局结束处引擎多留的逗号或句点。
    fn tidy_end(&mut self, chicago: bool) {
        let prev = self.0.len().checked_sub(2);
        let Some(mut last) = self.0.pop() else { return };
        if last.text.ends_with("et al..") || (chicago && last.text.ends_with(",.")) {
            last.text.remove(last.text.len() - 2);
        } else if last.text == "." && let Some(prev) = prev.and_then(|idx| self.0.get_mut(idx)) {
            if prev.text.ends_with('.') {
                return;
            }
            if chicago && prev.text.ends_with(',') {
                prev.text.pop();
            }
        }
        self.0.push(last);
    }

    /// 删除被抑制作者后遗留的组分隔符。
    fn trim_after_author(&mut self) {
        for run in &mut self.0 {
            let rest = run.text.trim_start_matches(|c: char| c.is_whitespace() || matches!(c, ',' | '，' | ';' | ':' | '：'));
            if !rest.is_empty() {
                run.text.drain(..run.text.len() - rest.len());
                break;
            }
            run.text.clear();
        }
    }
}

/// 转义题录和用户输入的引文附加文字。
fn escape_to(out: &mut String, text: &str) {
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            '\n' | '\r' | '\t' => out.push(' '),
            c if !c.is_control() => out.push(c),
            _ => {}
        }
    }
}

/// 转义旧兼容格式器输出的文字。
pub(crate) fn escape_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    escape_to(&mut out, text);
    out
}

/// 序列化一个引文簇并保留各条目的附加文字。
pub(super) fn citation(children: &ElemChildren, cites: &[CslCite<'_>], layout: &Layout, gb: bool) -> Result<String, String> {
    let fmt = Formatting {
        font_style: layout.font_style.unwrap_or_default(),
        font_variant: layout.font_variant.unwrap_or_default(),
        font_weight: layout.font_weight.unwrap_or_default(),
        text_decoration: layout.text_decoration.unwrap_or_default(),
        vertical_align: layout.vertical_align.unwrap_or_default(),
    };
    let mut runs = Runs::default();
    for child in &children.0 {
        if let ElemChild::Elem(elem) = child && let Some(ElemMeta::Entry(idx)) = elem.meta {
            let cite = cites.get(idx).ok_or("CSL 引文索引超出输入范围")?;
            write_entry(&mut runs, &elem.children, cite, fmt, gb)?;
        } else {
            runs.node(child, false, false)?;
        }
    }
    Ok(runs.html())
}

/// 依据作者节点处理抑制与前后缀。
fn write_entry(runs: &mut Runs, children: &ElemChildren, cite: &CslCite<'_>, fmt: Formatting, gb: bool) -> Result<(), String> {
    let latin = gb && latin_author(cite.paper);
    let mut entry = Runs::default();
    let mut suppress = cite.suppress_author;
    emit_entry(&mut entry, children, latin, &mut suppress)?;
    let visible = entry.0.iter().any(|r| !r.text.is_empty());
    if !cite.prefix.is_empty() {
        runs.push(cite.prefix, fmt);
        if visible && cite.prefix.ends_with(prefix_needs_space) {
            runs.push(" ", fmt);
        }
    }
    for run in entry.0 {
        runs.push(&run.text, run.formatting);
    }
    if !cite.suffix.is_empty() {
        if visible && cite.suffix.starts_with(suffix_needs_space) {
            runs.push(" ", fmt);
        }
        runs.push(cite.suffix, fmt);
    }
    Ok(())
}

/// 西文前缀在句点和冒号后补空格。
fn prefix_needs_space(ch: char) -> bool {
    matches!(ch, '.' | ':' | ',' | ';' | '!' | '?') || (ch.is_alphanumeric() && !super::csl_item::cjk(ch))
}

/// 西文后缀文字及成对开头符号前补空格。
fn suffix_needs_space(ch: char) -> bool {
    matches!(ch, '(' | '[' | '{') || (ch.is_alphanumeric() && !super::csl_item::cjk(ch))
}

/// 递归略去第一处作者姓名及随后的分隔符。
fn emit_entry(runs: &mut Runs, children: &ElemChildren, latin: bool, suppress: &mut bool) -> Result<(), String> {
    let mut trim = false;
    for child in &children.0 {
        if *suppress && let ElemChild::Elem(elem) = child {
            if matches!(&elem.meta, Some(ElemMeta::Names(names)) if names.iter().any(|(_, var)| *var == NameVariable::Author)) {
                *suppress = false;
                trim = true;
                continue;
            }
            emit_entry(runs, &elem.children, latin, suppress)?;
            trim = !*suppress;
        } else if trim {
            let mut next = Runs::default();
            next.node(child, latin, false)?;
            next.trim_after_author();
            trim = next.0.iter().all(|run| run.text.is_empty());
            for run in next.0 {
                runs.push(&run.text, run.formatting);
            }
        } else {
            runs.node(child, latin, false)?;
        }
    }
    Ok(())
}

/// 序列化书目，保留对齐所需的编号区块。
pub(super) fn bibliography(item: &BibliographyItem, latin: bool, chicago: bool) -> Result<String, String> {
    let latin = latin && !contains_cjk(&item.content.0);
    let mut body = Runs::default();
    body.nodes(&item.content, latin)?;
    body.tidy_end(chicago);
    let body = body.html();
    let Some(first) = &item.first_field else { return Ok(body) };
    let mut label = Runs::default();
    label.node(first, latin, false)?;
    Ok(format!(r#"<div class="csl-left-margin">{}</div><div class="csl-right-inline">{body}</div>"#, label.html()))
}

/// 查找国标书目正文中的中日韩文字。
fn contains_cjk(nodes: &[ElemChild]) -> bool {
    nodes.iter().any(|node| match node {
        ElemChild::Text(t) | ElemChild::Link { text: t, .. } => {
            t.text.chars().any(|c| c != '等' && super::csl_item::cjk(c))
        }
        ElemChild::Elem(e) => contains_cjk(&e.children.0),
        _ => false,
    })
}

/// 国标的拉丁作者采用英文等人词形。
pub(super) fn latin_author(paper: &litboard_model::PaperSnapshot) -> bool {
    !paper.authors.iter().map(String::as_str)
        .chain(paper.creators.iter().flat_map(|c| [c.family.as_str(), c.given.as_str(), c.name.as_str()]))
        .any(|name| name.chars().any(super::csl_item::cjk))
}

//! 纯 Rust CSL 1.0 `.csl` XML 解析与引文/参考文献格式化引擎（零 `unsafe`）。
//! 解析 `<info>`、`<citation>` 与 `<bibliography>` 规则，输出 HTML 富文本与 Word RTF 引文。

#![forbid(unsafe_code)]

use crate::rtf::{html_or_csl_to_rtf, html_or_csl_to_rtf_fragment};
use litboard_model::PaperSnapshot;
use quick_xml::events::{BytesStart, Event};
use quick_xml::{Reader, XmlVersion};

/// CSL 样式的引文编排制式（顺序编码制 vs 著者-出版年制）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CslCitationFormat {
    /// 顺序编码制（GB/T 7714 numeric、Nature、IEEE、Vancouver）。
    #[default]
    Numeric,
    /// 著者-出版年制（APA 7th、Chicago Author-Date、GB/T 7714 author-date）。
    AuthorDate,
}

/// 从真实 CSL 1.0 `.csl` XML 文件解析得到的样式规则摘要。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CslStyle {
    #[doc = "样式唯一标识（`<info><id>`）。"] pub id: String,
    #[doc = "样式标题（`<info><title>`）。"] pub title: String,
    #[doc = "引文制式（数字制或著者-年份制）。"] pub format: CslCitationFormat,
    #[doc = "文内引文前缀（如 `[` 或 `(`）。"] pub citation_prefix: String,
    #[doc = "文内引文后缀（如 `]` 或 `)`）。"] pub citation_suffix: String,
    #[doc = "同簇多条引文分隔符（如 `,` 或 `; `）。"] pub citation_delimiter: String,
    #[doc = "文内引文是否启用上标（`vertical-align=\"sup\"`）。"] pub citation_superscript: bool,
    #[doc = "参考文献作者超过阈值时缩写为 `et al.` / `等`。"] pub et_al_min: usize,
    #[doc = "触发缩写时保留的前置作者数量。"] pub et_al_use_first: usize,
    #[doc = "期刊/容器标题是否斜体。"] pub italic_container: bool,
    #[doc = "`et al.` 是否斜体。"] pub italic_et_al: bool,
    #[doc = "参考文献是否按作者字母序排序。"] pub sort_by_author: bool,
    #[doc = "数字制参考文献是否使用制表位对齐。"] pub second_field_align: bool,
}

impl Default for CslStyle {
    fn default() -> Self {
        Self {
            id: String::new(), title: String::new(), format: CslCitationFormat::Numeric,
            citation_prefix: String::new(), citation_suffix: String::new(),
            citation_delimiter: ", ".into(), citation_superscript: false,
            et_al_min: 4, et_al_use_first: 3, italic_container: true,
            italic_et_al: false, sort_by_author: false, second_field_align: false,
        }
    }
}

/// XML 扫描状态机（隔离 `<info>`、`<citation>` 与 `<bibliography>` 区块属性）。
#[derive(Default)]
struct ParseState {
    style: CslStyle, saw_style_root: bool, has_explicit_format: bool,
    in_info: bool, in_title: bool, in_id: bool, in_citation: bool,
    in_bibliography: bool, in_bib_sort: bool, saw_citation_delim: bool, saw_sort_key: bool,
}

/// 使用 `quick-xml` 解析标准 CSL 1.0 `.csl` XML 文档。
pub fn parse_csl_xml(xml: &str) -> Result<CslStyle, String> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);
    let mut st = ParseState::default();
    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => handle_tag_open(&e, false, &mut st),
            Ok(Event::Empty(e)) => handle_tag_open(&e, true, &mut st),
            Ok(Event::End(e)) => handle_tag_close(e.local_name().as_ref(), &mut st),
            Ok(Event::Text(e)) => handle_text(e.as_ref(), &mut st),
            Ok(Event::Eof) => break,
            Err(e) => return Err(format!("CSL XML 解析失败：{e}")),
            _ => {}
        }
        buf.clear();
    }
    if !st.saw_style_root {
        return Err("不是有效的 CSL 1.0 样式文件（缺少 <style> 根节点）".into());
    }
    finalize_style_defaults(&mut st);
    Ok(st.style)
}

/// 处理单个起始或自闭合 XML 标签并抽取 CSL 规则属性。
fn handle_tag_open(e: &BytesStart<'_>, empty: bool, st: &mut ParseState) {
    match e.local_name().as_ref() {
        "style" => st.saw_style_root = true,
        "info" if !empty => st.in_info = true,
        "title" if st.in_info && !empty => st.in_title = true,
        "id" if st.in_info && !empty => st.in_id = true,
        "category" if st.in_info => apply_category_attrs(e, st),
        "citation" => { if !empty { st.in_citation = true; } apply_et_al_attrs(e, st); }
        "bibliography" => { if !empty { st.in_bibliography = true; } apply_bib_attrs(e, st); }
        "sort" if st.in_bibliography && !empty => st.in_bib_sort = true,
        "key" if st.in_bib_sort => apply_sort_key_attrs(e, st),
        "layout" if st.in_citation => apply_citation_layout_attrs(e, st),
        "text" => apply_text_attrs(e, st),
        "et-al" if attr_eq(e, "font-style", "italic") => st.style.italic_et_al = true,
        _ => {}
    }
}

/// 处理闭合标签，复位所在区块状态标志。
fn handle_tag_close(name: &str, st: &mut ParseState) {
    match name {
        "info" => st.in_info = false,
        "title" => st.in_title = false,
        "id" => st.in_id = false,
        "citation" => st.in_citation = false,
        "bibliography" => { st.in_bibliography = false; st.in_bib_sort = false; }
        "sort" => st.in_bib_sort = false,
        _ => {}
    }
}

/// 捕获 `<info><title>` 与 `<info><id>` 文本节点内容。
fn handle_text(text: &str, st: &mut ParseState) {
    if st.in_title && st.style.title.is_empty() {
        st.style.title = text.trim().to_owned();
    } else if st.in_id && st.style.id.is_empty() {
        st.style.id = text.trim().to_owned();
    }
}

/// 解析 `<category citation-format="..."/>`。
fn apply_category_attrs(e: &BytesStart<'_>, st: &mut ParseState) {
    if let Some(fmt) = attr_val(e, "citation-format") {
        st.has_explicit_format = true;
        st.style.format = if fmt.eq_ignore_ascii_case("numeric") { CslCitationFormat::Numeric } else { CslCitationFormat::AuthorDate };
    }
}

/// 解析 `<citation><layout>` 的前后缀、分隔符与上标属性。
fn apply_citation_layout_attrs(e: &BytesStart<'_>, st: &mut ParseState) {
    if let Some(p) = attr_val(e, "prefix") { st.style.citation_prefix = p; }
    if let Some(s) = attr_val(e, "suffix") { st.style.citation_suffix = s; }
    if let Some(d) = attr_val(e, "delimiter") { st.style.citation_delimiter = d; st.saw_citation_delim = true; }
    if attr_eq(e, "vertical-align", "sup") { st.style.citation_superscript = true; }
}

/// 解析 `<bibliography>` 的 `et-al` 与 `second-field-align` 属性。
fn apply_bib_attrs(e: &BytesStart<'_>, st: &mut ParseState) {
    apply_et_al_attrs(e, st);
    if attr_val(e, "second-field-align").is_some() { st.style.second_field_align = true; }
}

/// 解析标签上的 `et-al-min` 与 `et-al-use-first` 数值属性。
fn apply_et_al_attrs(e: &BytesStart<'_>, st: &mut ParseState) {
    if let Some(n) = attr_val(e, "et-al-min").and_then(|v| v.parse::<usize>().ok()) { st.style.et_al_min = n.max(2); }
    if let Some(n) = attr_val(e, "et-al-use-first").and_then(|v| v.parse::<usize>().ok()) { st.style.et_al_use_first = n.max(1); }
}

/// 解析 `<bibliography><sort><key>` 以决定是否按作者字母序排序。
fn apply_sort_key_attrs(e: &BytesStart<'_>, st: &mut ParseState) {
    let var = attr_val(e, "variable").unwrap_or_default().to_ascii_lowercase();
    let mac = attr_val(e, "macro").unwrap_or_default().to_ascii_lowercase();
    st.saw_sort_key = true;
    if var == "citation-number" { st.style.sort_by_author = false; }
    else if var == "author" || mac.contains("author") { st.style.sort_by_author = true; }
}

/// 解析 `<text>` 的 `citation-number` 上标及 `container-title` 斜体规则。
fn apply_text_attrs(e: &BytesStart<'_>, st: &mut ParseState) {
    let Some(var) = attr_val(e, "variable") else { return };
    if var == "citation-number" && st.in_citation {
        if !st.has_explicit_format { st.style.format = CslCitationFormat::Numeric; }
        if attr_eq(e, "vertical-align", "sup") { st.style.citation_superscript = true; }
    }
    if var == "container-title" && attr_eq(e, "font-style", "italic") { st.style.italic_container = true; }
}

/// 补齐未在 XML 显式声明的前后缀与分隔符默认值。
fn finalize_style_defaults(st: &mut ParseState) {
    let s = &mut st.style;
    if s.format == CslCitationFormat::AuthorDate {
        if s.citation_prefix.is_empty() && s.citation_suffix.is_empty() {
            s.citation_prefix = "(".into();
            s.citation_suffix = ")".into();
        }
        if !st.saw_citation_delim { s.citation_delimiter = "; ".into(); }
        if !st.saw_sort_key { s.sort_by_author = true; }
    } else if !st.saw_citation_delim {
        s.citation_delimiter = ",".into();
    }
}

/// 按 CSL 样式渲染文内引文簇 HTML 富文本（如 `<sup>[1,2]</sup>` 或 `(Smith, 2025; Chen, 2024)`）。
pub fn format_csl_citation(style: &CslStyle, papers: &[&PaperSnapshot], numbers: &[usize]) -> String {
    let joined = match style.format {
        CslCitationFormat::Numeric => papers.iter().enumerate()
            .map(|(i, _)| numbers.get(i).copied().unwrap_or(i + 1).to_string())
            .collect::<Vec<_>>().join(&style.citation_delimiter),
        CslCitationFormat::AuthorDate => papers.iter()
            .map(|p| format_author_year_item(p))
            .collect::<Vec<_>>().join(&style.citation_delimiter),
    };
    let core = format!("{}{joined}{}", style.citation_prefix, style.citation_suffix);
    if style.citation_superscript { format!("<sup>{core}</sup>") } else { core }
}

/// 按 CSL 样式渲染文内引文簇为 Word 兼容 RTF 文档（`{\rtf1\ansi ...}`）。
pub fn format_csl_citation_rtf(style: &CslStyle, papers: &[&PaperSnapshot], numbers: &[usize]) -> String {
    html_or_csl_to_rtf(&format_csl_citation(style, papers, numbers))
}

/// 按 CSL 样式渲染参考文献列表 HTML 富文本（含斜体期刊名、`et al.`/`等` 与排序）。
pub fn format_csl_bibliography(style: &CslStyle, papers: &[&PaperSnapshot]) -> Vec<String> {
    let mut ordered: Vec<&PaperSnapshot> = papers.to_vec();
    if style.sort_by_author && style.format == CslCitationFormat::AuthorDate {
        ordered.sort_by_key(|p| {
            let a = p.authors.first().map(|s| s.to_ascii_lowercase()).unwrap_or_default();
            (a, p.year.unwrap_or(0), p.title.to_ascii_lowercase())
        });
    }
    ordered.iter().enumerate().map(|(i, p)| format_single_bib_entry(style, p, i + 1)).collect()
}

/// 按 CSL 样式渲染参考文献列表为 Word 兼容 RTF 片段数组。
pub fn format_csl_bibliography_rtf(style: &CslStyle, papers: &[&PaperSnapshot]) -> Vec<String> {
    format_csl_bibliography(style, papers).iter().map(|h| html_or_csl_to_rtf_fragment(h)).collect()
}

/// 渲染单条参考文献 HTML（含数字编号、作者截断、斜体期刊与卷期页码）。
fn format_single_bib_entry(style: &CslStyle, p: &PaperSnapshot, num: usize) -> String {
    let authors = format_bib_authors(style, p);
    let year = p.year.map_or_else(|| "n.d.".into(), |y| y.to_string());
    let venue = format_venue_html(style, &p.venue);
    let pages = if p.pages.is_empty() { String::new() } else { format!(", {}", p.pages) };
    let body = match style.format {
        CslCitationFormat::Numeric => {
            let v_part = if venue.is_empty() { String::new() } else { format!(" {venue}") };
            format!("{authors}. {}.{v_part} ({year}){pages}.", p.title)
        }
        CslCitationFormat::AuthorDate => {
            let v_part = if venue.is_empty() { String::new() } else { format!(" {venue}.") };
            format!("{authors} ({year}). {}.{v_part}{pages}", p.title)
        }
    };
    if style.format == CslCitationFormat::Numeric {
        if style.second_field_align {
            format!(r#"<div class="csl-left-margin">[{num}]</div><div class="csl-right-inline">{body}</div>"#)
        } else {
            format!("[{num}] {body}")
        }
    } else {
        body
    }
}

/// 格式化单条著者-出版年文内引文（如 `Smith, 2025`）。
fn format_author_year_item(p: &PaperSnapshot) -> String {
    let lead = p.authors.first().map_or("Anon", |a| a.split(',').next().unwrap_or(a).trim());
    let author = if p.authors.len() > 2 {
        let et_al = if contains_cjk(&p.title) || contains_cjk(lead) { " 等" } else { " et al." };
        format!("{lead}{et_al}")
    } else if p.authors.len() == 2 {
        let second = p.authors[1].split(',').next().unwrap_or(&p.authors[1]).trim();
        format!("{lead} & {second}")
    } else {
        lead.to_owned()
    };
    let year = p.year.map_or_else(|| "n.d.".into(), |y| y.to_string());
    format!("{author}, {year}")
}

/// 按 `et-al-min` / `et-al-use-first` 与中英文习惯格式化参考文献作者串。
fn format_bib_authors(style: &CslStyle, p: &PaperSnapshot) -> String {
    if p.authors.is_empty() { return "Anonymous".into(); }
    if p.authors.len() >= style.et_al_min {
        let kept = p.authors.iter().take(style.et_al_use_first).cloned().collect::<Vec<_>>().join(", ");
        let is_cjk = contains_cjk(&p.title) || p.authors.iter().any(|a| contains_cjk(a));
        let suffix = if is_cjk { "等" } else if style.italic_et_al { "<i>et al.</i>" } else { "et al." };
        return format!("{kept}, {suffix}");
    }
    p.authors.join(", ")
}

/// 按样式决定是否用 `<i>...</i>` 包裹期刊/会议名称。
fn format_venue_html(style: &CslStyle, venue: &str) -> String {
    let v = venue.trim();
    if v.is_empty() { String::new() } else if style.italic_container { format!("<i>{v}</i>") } else { v.to_owned() }
}

/// 判断字符串是否包含 CJK 汉字或假名字符。
fn contains_cjk(s: &str) -> bool {
    s.chars().any(|c| matches!(c as u32, 0x3040..=0x30FF | 0x3400..=0x9FFF | 0xF900..=0xFAFF))
}

/// 返回内置常用学术样式的预设 `CslStyle`（`gbt7714` / `ieee` / `apa` / `mla`）。
pub fn preset_csl_style(kind: &str) -> CslStyle {
    match kind {
        "gbt7714" => CslStyle {
            id: "gbt7714".into(), title: "GB/T 7714-2015".into(), format: CslCitationFormat::Numeric,
            citation_prefix: "[".into(), citation_suffix: "]".into(), citation_delimiter: ",".into(),
            citation_superscript: true, italic_container: false, ..Default::default()
        },
        "ieee" => CslStyle {
            id: "ieee".into(), title: "IEEE".into(), format: CslCitationFormat::Numeric,
            citation_prefix: "[".into(), citation_suffix: "]".into(), citation_delimiter: ", ".into(),
            citation_superscript: false, italic_container: true, ..Default::default()
        },
        _ => CslStyle {
            id: "apa".into(), title: "APA 7th".into(), format: CslCitationFormat::AuthorDate,
            citation_prefix: "(".into(), citation_suffix: ")".into(), citation_delimiter: "; ".into(),
            citation_superscript: false, italic_container: true, sort_by_author: true, ..Default::default()
        },
    }
}

/// 读取 XML 标签上指定属性名的 UTF-8 文本值。
fn attr_val(e: &BytesStart<'_>, key: &str) -> Option<String> {
    e.attributes().flatten().find(|a| a.key.as_ref() == key)
        .and_then(|a| a.normalized_value(XmlVersion::Implicit1_0).ok().map(|v| v.into_owned()))
}

/// 判断 XML 标签上指定属性是否等于给定值（忽略大小写）。
fn attr_eq(e: &BytesStart<'_>, key: &str, expected: &str) -> bool {
    attr_val(e, key).is_some_and(|v| v.eq_ignore_ascii_case(expected))
}

//! 编译 CSL 样式并保留旧接口需要的兼容摘要。

#![forbid(unsafe_code)]

use hayagriva::citationberg::{IndependentStyle, SecondFieldAlign};
use quick_xml::events::{BytesStart, Event};
use quick_xml::{Reader, XmlVersion};
use std::sync::Arc;

pub use crate::csl_legacy::{format_csl_bibliography, format_csl_bibliography_rtf, format_csl_citation, format_csl_citation_rtf};

/// CSL 样式的引文编排制式（顺序编码制 vs 著者-出版年制）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CslCitationFormat {
    /// 顺序编码制（GB/T 7714 numeric、Nature、IEEE、Vancouver）。
    #[default]
    Numeric,
    /// 著者-出版年制（APA 7th、Chicago Author-Date、GB/T 7714 author-date）。
    AuthorDate,
}

/// 编译后的安全规则，供样式克隆和更新语法保留。
#[doc(hidden)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CslRules(Result<Arc<IndependentStyle>, String>);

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
    #[doc(hidden)] pub compiled: CslRules,
}

/// 用于 Word 书目段落的 CSL 排版参数。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CslBibliographyLayout {
    /// 正文左缩进，单位 twips。
    pub left_twips: u32,
    /// 首行相对左缩进的偏移，负值为悬挂，单位 twips。
    pub first_line_twips: i32,
    /// 编号后制表位，单位 twips，相对页边距。
    pub tab_twips: Option<u32>,
    /// 段后距，单位 twips。
    pub after_twips: u32,
    /// 自动行距单位，240 表示单倍。
    pub line_twips: u32,
}

impl CslStyle {
    /// 按实际书目标签计算段落参数。
    pub fn bibliography_layout(&self, entries: &[String]) -> Result<CslBibliographyLayout, String> {
        let Some(bib) = &self.rules()?.bibliography else { return Ok(CslBibliographyLayout::default()) };
        let mut layout = CslBibliographyLayout {
            after_twips: bib.entry_spacing.max(0) as u32 * 240,
            line_twips: bib.line_spacing.get().max(1) as u32 * 240,
            ..Default::default()
        };
        if bib.hanging_indent {
            layout.left_twips = 720;
            layout.first_line_twips = -720;
        } else if let Some(align) = bib.second_field_align {
            let max_chars = entries.iter().filter_map(|entry| label_width(entry)).max().unwrap_or(0);
            let offset = 24 + max_chars.min(263) as i32 * 120;
            layout.first_line_twips = -offset;
            if align == SecondFieldAlign::Flush {
                layout.left_twips = offset as u32;
            }
            layout.tab_twips = Some(layout.left_twips);
        }
        Ok(layout)
    }

    /// 取得已编译规则或样式加载错误。
    pub(crate) fn rules(&self) -> Result<&IndependentStyle, String> {
        self.compiled.0.as_deref().map_err(Clone::clone)
    }
}

/// 统计书目标签的可见字符，保留标点和留白。
fn label_width(entry: &str) -> Option<usize> {
    let label = entry.strip_prefix(r#"<div class="csl-left-margin">"#)?.split_once("</div>")?.0;
    let mut chunks = label.split('<');
    let first = quick_xml::escape::unescape(chunks.next()?).ok()?.chars().count();
    Some(first + chunks.filter_map(|chunk| {
        let (_, text) = chunk.split_once('>')?;
        Some(quick_xml::escape::unescape(text).ok()?.chars().count())
    }).sum::<usize>())
}

impl Default for CslStyle {
    /// 默认值保留旧摘要，完整渲染须指定样式。
    fn default() -> Self {
        Self {
            id: String::new(), title: String::new(), format: CslCitationFormat::Numeric,
            citation_prefix: String::new(), citation_suffix: String::new(),
            citation_delimiter: ", ".into(), citation_superscript: false,
            et_al_min: 4, et_al_use_first: 3, italic_container: true,
            italic_et_al: false, sort_by_author: false, second_field_align: false,
            compiled: CslRules(Err("未指定可渲染的 CSL 样式".into())),
        }
    }
}

/// XML 扫描状态机（隔离 `<info>`、`<citation>` 与 `<bibliography>` 区块属性）。
#[derive(Default)]
struct ParseState {
    style: CslStyle, has_explicit_format: bool,
    in_info: bool, in_citation: bool,
    in_bibliography: bool, in_bib_sort: bool, saw_citation_delim: bool, saw_sort_key: bool,
}

/// 解析独立 CSL 样式并缓存完整规则。
pub fn parse_csl_xml(xml: &str) -> Result<CslStyle, String> {
    super::csl_presets::by_xml(xml).unwrap_or_else(|| parse(xml, false))
}

/// 编译已确认与本地内嵌字节相同的资源。
pub(crate) fn parse_resource(xml: &str) -> Result<CslStyle, String> {
    parse(xml, true)
}

/// 同步完整样式与旧版兼容摘要。
fn parse(xml: &str, resource: bool) -> Result<CslStyle, String> {
    let compiled = super::csl_compile::compile(xml, resource)?;
    let mut style = read_summary(xml)?;
    style.id = compiled.info.id.trim().into();
    style.title = compiled.info.title.value.trim().into();
    style.compiled = CslRules(Ok(Arc::new(compiled)));
    Ok(style)
}

/// 接受原版完整 ID 与旧短别名。
pub fn preset_csl_style(kind: &str) -> CslStyle {
    super::csl_presets::preset(kind).unwrap_or_else(|error| CslStyle {
        id: kind.into(), compiled: CslRules(Err(error)), ..CslStyle::default()
    })
}

/// 从已验证 XML 提取旧格式器需要的属性。
fn read_summary(xml: &str) -> Result<CslStyle, String> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);
    let mut st = ParseState::default();
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => handle_tag_open(&e, false, &mut st),
            Ok(Event::Empty(e)) => handle_tag_open(&e, true, &mut st),
            Ok(Event::End(e)) => handle_tag_close(e.local_name().as_ref(), &mut st),
            Ok(Event::Eof) => break,
            Err(e) => return Err(format!("CSL XML 解析失败：{e}")),
            _ => {}
        }
    }
    finalize_style_defaults(&mut st);
    Ok(st.style)
}

/// 处理单个起始或自闭合 XML 标签并抽取 CSL 规则属性。
fn handle_tag_open(e: &BytesStart<'_>, empty: bool, st: &mut ParseState) {
    match e.local_name().as_ref() {
        "info" if !empty => st.in_info = true,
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
        "citation" => st.in_citation = false,
        "bibliography" => { st.in_bibliography = false; st.in_bib_sort = false; }
        "sort" => st.in_bib_sort = false,
        _ => {}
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

/// 读取 XML 标签上指定属性名的 UTF-8 文本值。
fn attr_val(e: &BytesStart<'_>, key: &str) -> Option<String> {
    e.attributes().flatten().find(|a| a.key.as_ref() == key)
        .and_then(|a| a.normalized_value(XmlVersion::Implicit1_0).ok().map(|v| v.into_owned()))
}

/// 判断 XML 标签上指定属性是否等于给定值（忽略大小写）。
fn attr_eq(e: &BytesStart<'_>, key: &str, expected: &str) -> bool {
    attr_val(e, key).is_some_and(|v| v.eq_ignore_ascii_case(expected))
}

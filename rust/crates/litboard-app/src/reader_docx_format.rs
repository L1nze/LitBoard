//! CSL 富文本、Word 段落和可刷新域的共用序列化。

use litboard_citation::{CslCite, CslStyle, html_or_csl_to_rtf_fragment};
use litboard_citation::csl_xml::CslBibliographyLayout;
use litboard_integrations::{BibliographyFieldPayload, CitationFieldPayload, CitationItemPayload,
    format_bibliography_field_code, format_citation_field_code};
use litboard_model::PaperSnapshot;
use std::fmt::Write;

const FIELD_END: &str = r#"<w:r><w:fldChar w:fldCharType="end"/></w:r>"#;
const BREAK: &str = "<w:r><w:br/></w:r>";
const TAB: &str = "<w:r><w:tab/></w:r>";

pub(crate) struct Citation<'a> {
    pub(crate) paper: &'a PaperSnapshot,
    pub(crate) item: CitationItemPayload,
}

impl Citation<'_> {
    /// 将域的定位参数完整转交给引文引擎。
    pub(crate) fn cite(&self) -> CslCite<'_> {
        CslCite {
            paper: self.paper, locator: &self.item.locator, label: &self.item.label,
            prefix: &self.item.prefix, suffix: &self.item.suffix, suppress_author: self.item.suppress_author,
        }
    }

    /// 生成引文指令及富文本显示区。
    pub(crate) fn field(&self, display: &str) -> Result<String, String> {
        let code = format_citation_field_code(&CitationFieldPayload {
            version: 1, zotero_citation_id: None, items: vec![self.item.clone()],
        }).map_err(|e| e.to_string())?;
        Ok(format!("{}{}{FIELD_END}", field_start(&code), styled_runs(display)?))
    }
}

/// 每条书目独立排版，所有结果放进同一个可刷新域。
pub(crate) fn bibliography(style: &CslStyle, entries: &[String]) -> Result<String, String> {
    if entries.is_empty() { return Ok(String::new()); }
    let props = paragraph_props(style.bibliography_layout(entries)?);
    let code = format_bibliography_field_code(&BibliographyFieldPayload {
        version: 1,
        entries: entries.iter().map(|entry| html_or_csl_to_rtf_fragment(entry)).collect(),
    }).map_err(|e| e.to_string())?;
    let mut out = heading("参考文献", 26);
    for (index, entry) in entries.iter().enumerate() {
        out.push_str("<w:p>");
        out.push_str(&props);
        if index == 0 { out.push_str(&field_start(&code)); }
        out.push_str(&styled_runs(entry)?);
        if index + 1 == entries.len() { out.push_str(FIELD_END); }
        out.push_str("</w:p>");
    }
    Ok(out)
}

/// 将 CSL 悬挂缩进、编号制表位和间距写为段落属性。
fn paragraph_props(layout: CslBibliographyLayout) -> String {
    let mut out = String::from("<w:pPr>");
    if let Some(tab) = layout.tab_twips {
        let _ = write!(out, r#"<w:tabs><w:tab w:val="left" w:pos="{tab}"/></w:tabs>"#);
    }
    let _ = write!(out, r#"<w:spacing w:after="{}" w:line="{}" w:lineRule="auto"/>"#,
        layout.after_twips, layout.line_twips);
    if layout.first_line_twips < 0 {
        let _ = write!(out, r#"<w:ind w:left="{}" w:hanging="{}"/>"#,
            layout.left_twips, layout.first_line_twips.unsigned_abs());
    }
    out.push_str("</w:pPr>");
    out
}

/// 拆分长域指令，写入起始和结果分界标记。
fn field_start(mut code: &str) -> String {
    let mut out = String::from(r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r>"#);
    while !code.is_empty() {
        let mut end = code.len().min(1024);
        while !code.is_char_boundary(end) { end -= 1; }
        let (segment, tail) = code.split_at(end);
        let _ = write!(out, r#"<w:r><w:instrText xml:space="preserve">{}</w:instrText></w:r>"#, xml_escape(segment));
        code = tail;
    }
    out.push_str(r#"<w:r><w:fldChar w:fldCharType="separate"/></w:r>"#);
    out
}

const TAGS: [(&str, &str); 6] = [
    ("b", "<w:b/>"), ("i", "<w:i/>"), ("sc", "<w:smallCaps/>"),
    ("u", r#"<w:u w:val="single"/>"#), ("sup", r#"<w:vertAlign w:val="superscript"/>"#),
    ("sub", r#"<w:vertAlign w:val="subscript"/>"#),
];

/// 只识别引擎约定标签，文字实体只解码一次。
fn styled_runs(mut html: &str) -> Result<String, String> {
    let mut out = String::new();
    let mut open_tags = Vec::new();
    while let Some((text, rest)) = html.split_once('<') {
        styled_text(&mut out, text, &open_tags)?;
        let (tag, tail) = rest.split_once('>').ok_or("CSL 富文本标签缺少结束符")?;
        match tag {
            r#"div class="csl-left-margin""# | "/div" => {},
            r#"div class="csl-right-inline""# => out.push_str(TAB),
            "br" | "br/" | "br /" => out.push_str(BREAK),
            _ => update_tags(tag, &mut open_tags)?,
        }
        html = tail;
    }
    if !open_tags.is_empty() { return Err("CSL 富文本标签未闭合".into()); }
    styled_text(&mut out, html, &open_tags)?;
    Ok(out)
}

/// 检查引擎的格式标签成对嵌套。
fn update_tags(tag: &str, stack: &mut Vec<usize>) -> Result<(), String> {
    let (closing, name) = tag.strip_prefix('/').map_or((false, tag), |name| (true, name));
    let index = TAGS.iter().position(|&(tag, _)| tag == name).ok_or("不支持的 CSL 富文本标签")?;
    if closing {
        if stack.pop() != Some(index) { return Err("CSL 富文本标签嵌套错误".into()); }
    } else {
        stack.push(index);
    }
    Ok(())
}

/// 解码可见文字并保留段内换行和生效字符属性。
fn styled_text(out: &mut String, text: &str, tags: &[usize]) -> Result<(), String> {
    let text = quick_xml::escape::unescape(text).map_err(|e| format!("无效的 CSL 文本实体：{e}"))?;
    let props: String = TAGS.iter().enumerate().filter_map(|(i, &(_, xml))| tags.contains(&i).then_some(xml)).collect();
    push_text(out, &text, &props);
    Ok(())
}

/// 写入带字号的加粗标题。
pub(crate) fn heading(text: &str, size: u16) -> String {
    let mut out = String::from("<w:p>");
    push_text(&mut out, text, &format!(r#"<w:b/><w:sz w:val="{size}"/>"#));
    out.push_str("</w:p>");
    out
}

/// 写入纯文本段落。
pub(crate) fn paragraph(text: &str) -> String { format!("<w:p>{}</w:p>", text_run(text)) }

/// 写入带字符属性的纯文本片段。
pub(crate) fn styled_run(text: &str, props: &str) -> String {
    let mut out = String::new();
    push_text(&mut out, text, props);
    out
}

/// 写入纯文本片段。
pub(crate) fn text_run(text: &str) -> String { styled_run(text, "") }

/// 保留空格、换行、制表符及指定字符属性。
fn push_text(out: &mut String, text: &str, props: &str) {
    let normalized = text.replace("\r\n", "\n");
    for (ln, line) in normalized.split(['\r', '\n']).enumerate() {
        if ln > 0 { out.push_str(BREAK); }
        for (col, chunk) in line.split('\t').enumerate() {
            if col > 0 { out.push_str(TAB); }
            if chunk.is_empty() { continue; }
            out.push_str("<w:r>");
            if !props.is_empty() { let _ = write!(out, "<w:rPr>{props}</w:rPr>"); }
            let _ = write!(out, r#"<w:t xml:space="preserve">{}</w:t></w:r>"#, xml_escape(chunk));
        }
    }
}

/// 过滤非法 XML 码点并转义文本内容。
fn xml_escape(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '&' => out.push_str("&amp;"), '<' => out.push_str("&lt;"), '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"), '\'' => out.push_str("&apos;"),
            '\t' | '\n' | '\r' | '\u{20}'..='\u{d7ff}' | '\u{e000}'..='\u{fffd}' | '\u{10000}'..='\u{10ffff}' => out.push(ch),
            _ => out.push('\u{fffd}'),
        }
    }
    out
}

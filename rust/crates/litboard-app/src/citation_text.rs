//! 用统一 CSL 引擎生成可复制的文献书目文本。

use litboard_citation::{CslCite, CslStyle, export_bibtex, preset_csl_style, render_csl_document};
use litboard_model::PaperSnapshot;
use litboard_ui::CitationStyle;

/// 生成单篇文献的快捷格式预览。
pub fn build_citation_previews(paper: &PaperSnapshot) -> Vec<(String, CitationStyle, String)> {
    [
        ("GB/T 7714-2015", CitationStyle::Gbt7714), ("APA 7th", CitationStyle::Apa),
        ("MLA 9th", CitationStyle::Mla), ("BibTeX", CitationStyle::Bibtex),
    ].into_iter().filter_map(|(label, style)| {
        format_citation(paper, style).ok().filter(|text| !text.is_empty()).map(|text| (label.into(), style, text))
    }).collect()
}

/// 用公共引擎格式化指定引文样式。
pub fn format_citation(paper: &PaperSnapshot, style: CitationStyle) -> Result<String, String> {
    let key = match style {
        CitationStyle::Gbt7714 => "gbt7714",
        CitationStyle::Apa => "apa",
        CitationStyle::Mla => "mla",
        CitationStyle::Bibtex => return Ok(export_bibtex(std::slice::from_ref(paper))),
    };
    citation_bibliography(paper, &preset_csl_style(key))
}

/// 渲染单条书目作为预览和剪贴板文本。
pub(crate) fn citation_bibliography(paper: &PaperSnapshot, style: &CslStyle) -> Result<String, String> {
    let rendered = render_csl_document(style, &[vec![CslCite::new(paper)]])?;
    Ok(rendered.bibliography.first().map_or_else(String::new, |html| citation_plain_text(html)))
}

/// 去除引擎标记并保留题录原有文字。
pub(crate) fn citation_plain_text(html: &str) -> String {
    let mut chunks = html.trim().split('<');
    let mut text = chunks.next().unwrap_or_default().to_owned();
    for (tag, content) in chunks.filter_map(|chunk| chunk.split_once('>')) {
        if tag.contains("csl-right-inline") { text.push(' '); }
        text.push_str(content);
    }
    quick_xml::escape::unescape(text.trim()).map_or_else(|_| text.trim().to_owned(), |plain| plain.into_owned())
}

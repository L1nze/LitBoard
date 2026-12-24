//! 为旧调用方保留可指定编号的轻量格式器。

use crate::csl_html::escape_text;
use crate::csl_xml::{CslCitationFormat, CslStyle};
use crate::rtf::{html_or_csl_to_rtf, html_or_csl_to_rtf_fragment};
use litboard_model::PaperSnapshot;

/// 按旧接口的指定编号生成引文片段。
pub fn format_csl_citation(style: &CslStyle, papers: &[&PaperSnapshot], numbers: &[usize]) -> String {
    let joined = match style.format {
        CslCitationFormat::Numeric => papers.iter().enumerate()
            .map(|(i, _)| numbers.get(i).copied().unwrap_or(i + 1).to_string())
            .collect::<Vec<_>>().join(&escape_text(&style.citation_delimiter)),
        CslCitationFormat::AuthorDate => papers.iter()
            .map(|p| format_author_year_item(p))
            .collect::<Vec<_>>().join(&escape_text(&style.citation_delimiter)),
    };
    let core = format!("{}{joined}{}", escape_text(&style.citation_prefix), escape_text(&style.citation_suffix));
    if style.citation_superscript { format!("<sup>{core}</sup>") } else { core }
}

/// 将旧接口的文内引文转换为 RTF。
pub fn format_csl_citation_rtf(style: &CslStyle, papers: &[&PaperSnapshot], numbers: &[usize]) -> String {
    html_or_csl_to_rtf(&format_csl_citation(style, papers, numbers))
}

/// 按旧格式保留作者截断及书目排序。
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

/// 将旧接口的书目转成 RTF 片段。
pub fn format_csl_bibliography_rtf(style: &CslStyle, papers: &[&PaperSnapshot]) -> Vec<String> {
    format_csl_bibliography(style, papers).iter().map(|h| html_or_csl_to_rtf_fragment(h)).collect()
}

/// 渲染带编号和期刊信息的旧书目条目。
fn format_single_bib_entry(style: &CslStyle, p: &PaperSnapshot, num: usize) -> String {
    let authors = format_bib_authors(style, p);
    let year = p.year.map_or_else(|| "n.d.".into(), |y| y.to_string());
    let venue = format_venue_html(style, &p.venue);
    let title = escape_text(&p.title);
    let pages = if p.pages.is_empty() { String::new() } else { format!(", {}", escape_text(&p.pages)) };
    let body = match style.format {
        CslCitationFormat::Numeric => {
            let v_part = if venue.is_empty() { String::new() } else { format!(" {venue}") };
            format!("{authors}. {title}.{v_part} ({year}){pages}.")
        }
        CslCitationFormat::AuthorDate => {
            let v_part = if venue.is_empty() { String::new() } else { format!(" {venue}.") };
            format!("{authors} ({year}). {title}.{v_part}{pages}")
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

/// 生成旧版著者出版年引文。
fn format_author_year_item(p: &PaperSnapshot) -> String {
    let lead = p.authors.first().map_or("Anon", |a| a.split(',').next().unwrap_or(a).trim());
    let author = if p.authors.len() > 2 {
        let et_al = if contains_cjk(&p.title) || contains_cjk(lead) { " 等" } else { " et al." };
        format!("{}{et_al}", escape_text(lead))
    } else if p.authors.len() == 2 {
        let second = p.authors[1].split(',').next().unwrap_or(&p.authors[1]).trim();
        format!("{} & {}", escape_text(lead), escape_text(second))
    } else {
        escape_text(lead)
    };
    let year = p.year.map_or_else(|| "n.d.".into(), |y| y.to_string());
    format!("{author}, {year}")
}

/// 按阈值缩略中英文作者列表。
fn format_bib_authors(style: &CslStyle, p: &PaperSnapshot) -> String {
    if p.authors.is_empty() { return "Anonymous".into(); }
    if p.authors.len() >= style.et_al_min {
        let kept = p.authors.iter().take(style.et_al_use_first).map(|name| escape_text(name)).collect::<Vec<_>>().join(", ");
        let is_cjk = contains_cjk(&p.title) || p.authors.iter().any(|a| contains_cjk(a));
        let suffix = if is_cjk { "等" } else if style.italic_et_al { "<i>et al.</i>" } else { "et al." };
        return format!("{kept}, {suffix}");
    }
    escape_text(&p.authors.join(", "))
}

/// 转义期刊名称并按样式添加斜体。
fn format_venue_html(style: &CslStyle, venue: &str) -> String {
    let v = escape_text(venue.trim());
    if style.italic_container && !v.is_empty() { format!("<i>{v}</i>") } else { v }
}

/// 判断字符串是否包含 CJK 汉字或假名字符。
fn contains_cjk(s: &str) -> bool {
    s.chars().any(crate::csl_item::cjk)
}

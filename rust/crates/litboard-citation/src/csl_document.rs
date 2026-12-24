//! 批量渲染有序引文簇与样式排序后的参考文献。

use crate::{csl_html, csl_item, csl_presets, csl_xml::CslStyle};
use hayagriva::citationberg::{IndependentStyle, Locale, json::Item, taxonomy::Locator};
use hayagriva::{BibliographyDriver, BibliographyRequest, CitationItem, CitationRequest, LocatorPayload, SpecificLocator};
use litboard_model::PaperSnapshot;
use std::collections::HashMap;

/// 文档中一条引文及其可选定位与附加文字。
#[derive(Debug, Clone, Copy)]
pub struct CslCite<'a> {
    /// 引用的文献快照。
    pub paper: &'a PaperSnapshot,
    /// 页码、章号或其他定位文字。
    pub locator: &'a str,
    /// CSL 定位符类型，空值默认页码。
    pub label: &'a str,
    /// 插在当前引文条目前的文字。
    pub prefix: &'a str,
    /// 插在当前引文条目后的文字。
    pub suffix: &'a str,
    /// 省略当前引文条目的作者。
    pub suppress_author: bool,
}

impl<'a> CslCite<'a> {
    /// 构造没有附加选项的文内引文。
    pub fn new(paper: &'a PaperSnapshot) -> Self {
        Self { paper, locator: "", label: "", prefix: "", suffix: "", suppress_author: false }
    }
}

/// 按输入顺序的引文及按样式排序的参考文献。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CslRendered {
    /// 每个输入簇对应一个富文本片段。
    pub citations: Vec<String>,
    /// 按 CSL 样式排序的书目富文本。
    pub bibliography: Vec<String>,
}

/// 使用统一编号及消歧上下文渲染整份文档。
pub fn render_csl_document(style: &CslStyle, clusters: &[Vec<CslCite<'_>>]) -> Result<CslRendered, String> {
    let style = style.rules()?;
    let locales = csl_presets::locales()?;
    let mut entries = HashMap::new();
    for cite in clusters.iter().flatten() {
        if let std::collections::hash_map::Entry::Vacant(entry) = entries.entry(cite.paper.id.as_str()) {
            entry.insert((csl_item::item(cite.paper)?, cite.paper));
        }
    }
    let edited = if style.citation.collapse.is_some() && clusters.iter().any(|cluster| has_annotations(cluster)) {
        let mut edited = style.clone();
        edited.citation.collapse = None;
        edited.citation.cite_group_delimiter = None;
        Some(edited)
    } else {
        None
    };
    render(style, edited.as_ref(), clusters, &entries, locales)
}

pub(super) type EntryMap<'a> = HashMap<&'a str, (Item, &'a PaperSnapshot)>;

/// 保留附加文字所在条目所需的独立位置。
fn has_annotations(cluster: &[CslCite<'_>]) -> bool {
    cluster.iter().any(|cite| !cite.prefix.is_empty() || !cite.suffix.is_empty() || cite.suppress_author)
}

/// 为定位符选择 CSL 类型，空类型默认页码。
fn citation_item<'a>(cite: &CslCite<'a>, entries: &'a EntryMap<'_>) -> Result<CitationItem<'a, Item>, String> {
    let (entry, _) = entries.get(cite.paper.id.as_str()).ok_or("CSL 引文缺少题录")?;
    let locator = if cite.locator.trim().is_empty() {
        None
    } else {
        let label = match cite.label.trim() {
            "" | "p" | "p." | "pp." => Locator::Page,
            label => label.to_ascii_lowercase().parse().map_err(|()| format!("不支持的 CSL 定位符类型：{label}"))?,
        };
        Some(SpecificLocator(label, LocatorPayload::Str(locator_text(cite.locator, label))))
    };
    Ok(CitationItem::with_locator(entry, locator))
}

/// 只去除传统数字页码前的英文页码标签。
fn locator_text(raw: &str, label: Locator) -> &str {
    let raw = raw.trim();
    if label != Locator::Page { return raw; }
    let Some((prefix, value)) = raw.split_once('.') else { return raw };
    if !prefix.eq_ignore_ascii_case("p") && !prefix.eq_ignore_ascii_case("pp") { return raw; }
    let value = value.trim_start();
    if value.split(['-', '–', '—', ',']).all(|part| {
        let part = part.trim();
        !part.is_empty() && part.bytes().all(|ch| ch.is_ascii_digit())
    }) { value } else { raw }
}

/// 向引擎按原始文档顺序提交所有簇。
fn render(style: &IndependentStyle, edited: Option<&IndependentStyle>, clusters: &[Vec<CslCite<'_>>], entries: &EntryMap<'_>, locales: &[Locale]) -> Result<CslRendered, String> {
    let mut driver = BibliographyDriver::new();
    for (index, cluster) in clusters.iter().enumerate() {
        let selected = if has_annotations(cluster) { edited.unwrap_or(style) } else { style };
        let items = cluster.iter().map(|cite| citation_item(cite, entries)).collect::<Result<_, _>>()?;
        driver.citation(CitationRequest::new(items, selected, None, locales, Some(index + 1)));
    }
    let mut rendered = driver.finish(BibliographyRequest::new(style, None, locales));
    if super::csl_suffix::needs_order(style) {
        super::csl_suffix::reorder(&mut rendered, clusters, entries);
    }
    if rendered.citations.len() != clusters.len() {
        return Err("CSL 引文输出数量与输入簇不符".into());
    }
    let gb = style.info.id.contains("/china-national-standard-gb-t-7714-2015-");
    let citations = rendered.citations.iter().zip(clusters).map(|(rendered, cluster)| {
        csl_html::citation(&rendered.citation, cluster, &style.citation.layout, gb)
    }).collect::<Result<_, _>>()?;
    let bibliography = render_bibliography(style, entries, rendered.bibliography, gb)?;
    Ok(CslRendered { citations, bibliography })
}

/// 按处理器返回的顺序转换书目片段。
fn render_bibliography(style: &IndependentStyle, entries: &EntryMap<'_>, bibliography: Option<hayagriva::RenderedBibliography>, gb: bool) -> Result<Vec<String>, String> {
    let Some(bibliography) = bibliography else { return Ok(Vec::new()) };
    let chicago = style.info.id.ends_with("/chicago-author-date");
    bibliography.items.iter().map(|item| {
        let (_, paper) = entries.get(item.key.as_str()).ok_or("CSL 书目缺少题录")?;
        csl_html::bibliography(item, gb && csl_html::latin_author(paper), chicago)
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 验证旧标签只作用于数字页码和页码区间。
    #[test]
    fn legacy_page_labels_preserve_locator_content() {
        assert_eq!(locator_text("p. 012", Locator::Page), "012");
        assert_eq!(locator_text("PP. 12–14, 19", Locator::Page), "12–14, 19");
        assert_eq!(locator_text("ix–xii", Locator::Page), "ix–xii");
        assert_eq!(locator_text("p. iv", Locator::Page), "p. iv");
        assert_eq!(locator_text("p. appendix", Locator::Page), "p. appendix");
        assert_eq!(locator_text("p. 12", Locator::Chapter), "p. 12");
    }
}

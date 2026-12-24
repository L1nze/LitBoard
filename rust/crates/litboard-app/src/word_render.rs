//! 按 Word 域顺序渲染完整引文和参考文献。

use litboard_citation::csl_xml::CslBibliographyLayout;
use litboard_citation::{CslCite, CslStyle, html_or_csl_to_rtf, html_or_csl_to_rtf_fragment, render_csl_document};
use litboard_integrations::{CitationFieldPayload, CitationItemPayload, DocumentFieldSnapshot, parse_citation_field_code};
use litboard_model::{PaperSnapshot, WorkspaceSnapshot};
use std::collections::HashMap;

pub(super) struct RefreshPayload {
    pub(super) results: Vec<String>,
    pub(super) codes: Vec<String>,
    pub(super) bibliography: Vec<String>,
    pub(super) format_spec: String,
    pub(super) updated: usize,
}

/// 更新可解析域并保留部分缺失域的原结果。
pub(super) fn render_document(fields: &[DocumentFieldSnapshot], ws: &WorkspaceSnapshot, style: &CslStyle) -> Result<RefreshPayload, String> {
    let mut library: HashMap<_, _> = ws.papers.iter().filter(|paper| paper.deleted_at.is_none())
        .map(|paper| (paper.id.as_str(), paper)).collect();
    let payloads: Vec<_> = fields.iter().map(|field| parse_citation_field_code(&field.code).ok()).collect();
    let fallback = document_papers(&payloads, &library);
    library.extend(fallback.iter().map(|(id, paper)| (*id, paper)));
    let mut results = vec![String::new(); fields.len()];
    let (clusters, targets) = citation_clusters(&payloads, &library);
    let rendered = render_csl_document(style, &clusters)?;
    let layout = style.bibliography_layout(&rendered.bibliography)?;
    let mut updated = 0;
    for (text, index) in rendered.citations.iter().zip(targets) {
        if let Some(index) = index {
            results[index] = html_or_csl_to_rtf(text);
            updated += 1;
        }
    }
    let bibliography = rendered.bibliography.iter().map(|entry| html_or_csl_to_rtf_fragment(entry)).collect();
    Ok(RefreshPayload {
        results, codes: vec![String::new(); fields.len()], bibliography,
        format_spec: format_spec(layout), updated,
    })
}

/// 按文档顺序补齐库中缺少的题录，绝不入库。
fn document_papers<'a>(
    payloads: &'a [Option<CitationFieldPayload>], library: &HashMap<&str, &PaperSnapshot>,
) -> HashMap<&'a str, PaperSnapshot> {
    let mut fallback = HashMap::new();
    for item in payloads.iter().flatten().flat_map(|cluster| &cluster.items) {
        let id = item.paper_id.as_str();
        if library.contains_key(id) || fallback.contains_key(id) { continue; }
        if let Some(data) = &item.csl_item && let Some(paper) = litboard_citation::csl::embedded_paper(data, id) {
            fallback.insert(id, paper);
        }
    }
    fallback
}

/// 缺失簇中已匹配的文献仍参与编号和书目。
fn citation_clusters<'a>(payloads: &'a [Option<CitationFieldPayload>], library: &HashMap<&str, &'a PaperSnapshot>) -> (Vec<Vec<CslCite<'a>>>, Vec<Option<usize>>) {
    let mut clusters = Vec::new();
    let mut targets = Vec::new();
    for (index, payload) in payloads.iter().enumerate() {
        let cluster: Vec<_> = payload.as_ref().into_iter().flat_map(|payload| &payload.items).filter_map(|item| {
            library.get(item.paper_id.as_str()).map(|paper| citation(paper, item))
        }).collect();
        let complete = payload.as_ref().is_some_and(|payload| cluster.len() == payload.items.len());
        targets.push((!cluster.is_empty() && complete).then_some(index));
        clusters.push(cluster);
    }
    (clusters, targets)
}

/// 将域参数完整传给 CSL 引擎。
fn citation<'a>(paper: &'a PaperSnapshot, item: &'a CitationItemPayload) -> CslCite<'a> {
    CslCite {
        paper, locator: &item.locator, label: &item.label, prefix: &item.prefix,
        suffix: &item.suffix, suppress_author: item.suppress_author,
    }
}

/// 编码书目段落参数，保留零位制表符。
fn format_spec(layout: CslBibliographyLayout) -> String {
    let line_spacing = f64::from(layout.line_twips) / 240.0;
    let tab = layout.tab_twips.map_or_else(String::new, |value| value.to_string());
    format!("rtf,{},{},{},{line_spacing},{tab}", layout.left_twips, layout.first_line_twips, layout.after_twips)
}

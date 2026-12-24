//! 多源候选去重合并逻辑，从 `discovery.rs` 拆出以保持单文件与函数精简。

use crate::discovery::{DiscoverySource, MergedCandidate};
use crate::models::ResearchWork;
use crate::normalize::{generate_local_id, normalize_doi, openalex_work_id};
use crate::db_ops::is_native_identity;

/// 按 DOI 或可信来源编号归并，不串接同名题录。
pub fn merge_discovery_results(items: Vec<(DiscoverySource, ResearchWork)>) -> Vec<MergedCandidate> {
    let mut merged: Vec<MergedCandidate> = Vec::new();
    for (source, mut work) in items {
        if work.title.trim().is_empty() && work.doi.trim().is_empty() {
            continue;
        }
        work.doi = normalize_doi(&work.doi);
        if let Some(idx) = find_matching_index(&merged, &work) {
            merge_into(&mut merged[idx].work, work);
            if !merged[idx].found_in.contains(&source) {
                merged[idx].found_in.push(source);
            }
        } else {
            if work.id.trim().is_empty() {
                work.id = generate_local_id();
            }
            merged.push(MergedCandidate { work, found_in: vec![source] });
        }
    }
    merged
}

/// 先查规范 DOI，再查兼容的已知身份。
fn find_matching_index(list: &[MergedCandidate], incoming: &ResearchWork) -> Option<usize> {
    if !incoming.doi.is_empty() && let Some(index) = list.iter().position(|item| item.work.doi == incoming.doi) {
        return Some(index);
    }
    list.iter().position(|item| {
        let cur = &item.work;
        let doi_compatible = incoming.doi.is_empty() || cur.doi.is_empty() || incoming.doi == cur.doi;
        doi_compatible && ((!incoming.id.is_empty() && incoming.id == cur.id) || shares_native_ext(cur, incoming))
    })
}

/// 判断两篇记录是否共享非 URL/DOI 的原生外部编号。
fn shares_native_ext(a: &ResearchWork, b: &ResearchWork) -> bool {
    a.extra_ids
        .iter()
        .any(|ea| is_native_identity(&ea.kind) && !ea.value.is_empty() && b.extra_ids.iter().any(|eb| eb == ea))
}

/// 将后到的来源元数据按「保留更长摘要、保留 `W...` 身份、保留更高被引与学位细分」并入主记录。
fn merge_into(dst: &mut ResearchWork, mut src: ResearchWork) {
    if dst.id.starts_with("local:") && !openalex_work_id(&src.id).is_empty() {
        dst.id = openalex_work_id(&src.id);
    }
    if dst.doi.is_empty() {
        dst.doi = std::mem::take(&mut src.doi);
    }
    if src.abstract_text.trim().chars().count() > dst.abstract_text.trim().chars().count() {
        dst.abstract_text = std::mem::take(&mut src.abstract_text);
        dst.evidence_providers.abstract_provider = src.evidence_providers.abstract_provider.take();
    }
    if dst.snippet.is_empty() && !src.snippet.is_empty() {
        dst.snippet = std::mem::take(&mut src.snippet);
        dst.evidence_providers.snippet_provider = src.evidence_providers.snippet_provider.take();
    }
    merge_secondary_fields(dst, src);
}

/// 合并出版源、年份、OA 直链、类型、被引与外部标识。
fn merge_secondary_fields(dst: &mut ResearchWork, src: ResearchWork) {
    if dst.source_name.is_empty() {
        dst.source_name.clone_from(&src.source_name);
    }
    if dst.source_id.is_empty() { dst.source_id = src.source_id; }
    if dst.page_url.is_empty() { dst.page_url = src.page_url; }
    if dst.authors.is_empty() { dst.authors = src.authors; }
    if dst.refs.is_empty() { dst.refs = src.refs; }
    if dst.issns.is_empty() || dst.source_name.eq_ignore_ascii_case(&src.source_name) {
        for issn in src.issns { if !dst.issns.contains(&issn) { dst.issns.push(issn); } }
    }
    if dst.year.is_none() { dst.year = src.year; }
    if dst.pubdate.is_empty() { dst.pubdate = src.pubdate; }
    if dst.lang.is_empty() { dst.lang = src.lang; }
    if dst.oa_url.is_empty() && !src.oa_url.is_empty() {
        dst.oa_url = src.oa_url;
    }
    dst.is_oa |= src.is_oa;
    if matches!(src.work_type.as_str(), "master-thesis" | "doctoral-thesis") || dst.work_type.is_empty() {
        dst.work_type = src.work_type;
    }
    dst.cited_by = dst.cited_by.max(src.cited_by);
    for ext in src.extra_ids {
        if !dst.extra_ids.contains(&ext) {
            dst.extra_ids.push(ext);
        }
    }
}

//! 多源候选去重合并逻辑，从 `discovery.rs` 拆出以保持单文件与函数精简。

use crate::discovery::{DiscoverySource, MergedCandidate};
use crate::models::ResearchWork;
use crate::normalize::{generate_local_id, normalize_doi, normalize_title_key, openalex_work_id};

/// 跨多源去重合并：优先归并同 DOI -> 同原生外部 ID -> 同规范化标题（排除 DOI 冲突），保留 `W...` 身份。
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

/// 在已合并列表中寻找匹配项（DOI -> 原生别名 -> 标题且 DOI 不冲突）。
fn find_matching_index(list: &[MergedCandidate], incoming: &ResearchWork) -> Option<usize> {
    let in_title = normalize_title_key(&incoming.title);
    for (idx, item) in list.iter().enumerate() {
        let cur = &item.work;
        if !incoming.doi.is_empty() && cur.doi == incoming.doi {
            return Some(idx);
        }
        if shares_native_ext(cur, incoming) {
            return Some(idx);
        }
        let doi_conflict = !incoming.doi.is_empty() && !cur.doi.is_empty() && incoming.doi != cur.doi;
        if !doi_conflict && in_title.chars().count() >= 8 && normalize_title_key(&cur.title) == in_title {
            return Some(idx);
        }
    }
    None
}

/// 判断两篇记录是否共享非 URL/DOI 的原生外部编号。
fn shares_native_ext(a: &ResearchWork, b: &ResearchWork) -> bool {
    a.extra_ids
        .iter()
        .any(|ea| ea.kind != "url" && ea.kind != "doi" && b.extra_ids.iter().any(|eb| eb == ea))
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
        dst.source_name = src.source_name;
    }
    if dst.year.is_none() {
        dst.year = src.year;
    }
    if dst.oa_url.is_empty() && !src.oa_url.is_empty() {
        dst.oa_url = src.oa_url;
        dst.is_oa = true;
    }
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

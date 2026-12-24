//! 调研题录到正式库字段及可信外部标识的映射。

use litboard_model::PaperSnapshot;
use litboard_research::{ResearchWork, normalize::normalize_ext_value, openalex_work_id};
use serde_json::{Value, json};

const NATIVE_FIELDS: &[(&str, &str)] = &[
    ("cnki", "cnkiId"), ("wanfang", "wanfangId"), ("cqvip", "cqvipId"),
    ("pubscholar", "pubscholarId"), ("pmid", "pmid"), ("pmcid", "pmcid"),
    ("scopus", "scopusId"), ("ppr", "europePmcId"),
];

/// 仅把受支持的来源编号当作可靠收藏身份。
pub(super) fn external_key(kind: &str, value: &str) -> Option<String> {
    if !matches!(kind, "openalex" | "s2" | "arxiv" | "pmid" | "pmcid")
        && !NATIVE_FIELDS.iter().any(|(name, _)| name == &kind)
    { return None; }
    let value = normalize_ext_value(kind, value);
    if kind == "pmid" && !value.bytes().all(|b| b.is_ascii_digit()) { return None; }
    (!value.is_empty() && value.len() <= 500 && !value.chars().any(char::is_control))
        .then(|| format!("{kind}:{value}"))
}

/// 兼容旧主库来源元数据和新持久化关联键。
pub(super) fn matches_external(paper: &PaperSnapshot, work_keys: &[String]) -> bool {
    paper.research_ids.iter().map(|key| key.split_once(':').unwrap_or(("openalex", key)))
        .chain(NATIVE_FIELDS.iter().filter_map(|(kind, field)| {
            Some((*kind, paper.source_meta.get(*field)?.as_str()?))
        }))
        .filter_map(|(kind, value)| external_key(kind, value))
        .any(|key| work_keys.contains(&key))
}

/// 汇总可信外部键，普通落地地址只用作元数据。
pub(super) fn external_keys(work: &ResearchWork) -> Vec<String> {
    work.extra_ids.iter().filter_map(|id| external_key(&id.kind, &id.value)).collect()
}

/// 写入来源编号、条目类型及原始调研身份。
pub(super) fn map_source(paper: &mut PaperSnapshot, work: &ResearchWork, requested: &str) {
    paper.entry_type = entry_type(work).into();
    paper.original_type.clone_from(&work.work_type);
    paper.research_ids.push(work.id.clone());
    if requested != work.id { paper.research_ids.push(requested.to_owned()); }
    for key in external_keys(work) {
        let (kind, value) = key.split_once(':').expect("external key includes namespace");
        if let Some((_, field)) = NATIVE_FIELDS.iter().find(|(name, _)| name == &kind) {
            paper.source_meta.entry((*field).into()).or_insert_with(|| json!(value));
        }
        if kind == "openalex" && value == work.id { continue; }
        if !paper.research_ids.contains(&key) { paper.research_ids.push(key); }
    }
    if !work.source_id.is_empty() { paper.source_meta.insert("sourceId".into(), json!(work.source_id)); }
    let oa = std::iter::once(work.id.as_str()).chain(work.extra_ids.iter()
        .filter(|id| id.kind == "openalex").map(|id| id.value.as_str()))
        .map(openalex_work_id).find(|id| !id.is_empty());
    if let Some(oa) = oa { paper.openalex_id = format!("https://openalex.org/{oa}"); }
}

/// 沿用旧版 BibTeX 类型并保留上游原始类型。
fn entry_type(work: &ResearchWork) -> &'static str {
    match work.work_type.as_str() {
        "article" | "journal-article" | "review" => "article",
        "preprint" | "posted-content" => "preprint",
        "book" | "monograph" | "edited-book" => "book",
        "book-chapter" | "incollection" => "incollection",
        "proceedings-article" | "conference-paper" | "inproceedings" => "inproceedings",
        "master-thesis" | "mastersthesis" => "mastersthesis",
        "doctoral-thesis" | "phdthesis" => "phdthesis",
        "report" => "report",
        "patent" => "patent",
        "dataset" | "dissertation" => "misc",
        _ if work.extra_ids.iter().any(|id| matches!(id.kind.as_str(), "cnki" | "wanfang" | "cqvip" | "pubscholar")) => "misc",
        _ => "article",
    }
}

/// 保留人工元数据，仅补来源编号及旧条目的学位类型。
pub(super) fn merge_source(base: &mut PaperSnapshot, incoming: PaperSnapshot) {
    let previously_collected = base.research_ids.iter().any(|id| incoming.research_ids.contains(id));
    let degree = matches!(incoming.original_type.as_str(), "master-thesis" | "doctoral-thesis" | "dissertation");
    if degree && (base.original_type.is_empty() || base.original_type == "dissertation")
        && (base.entry_type == "misc" || (!previously_collected && base.entry_type == "article"))
        && base.source_type.is_empty() && !base.key_pinned
    {
        base.entry_type = incoming.entry_type;
        base.original_type = incoming.original_type;
    }
    if let Some(id) = incoming.research_ids.first()
        && *id == openalex_work_id(&base.openalex_id)
    {
        let duplicate = format!("openalex:{id}");
        if !incoming.research_ids.contains(&duplicate) {
            base.research_ids.retain(|key| key != &duplicate);
        }
    }
    for id in incoming.research_ids {
        if !base.research_ids.contains(&id) { base.research_ids.push(id); }
    }
    for (name, value) in incoming.source_meta {
        let slot = base.source_meta.entry(name).or_insert(Value::Null);
        if slot.is_null() || slot.as_str().is_some_and(str::is_empty) { *slot = value; }
    }
    if base.title.is_empty() { base.title = incoming.title; }
}

#[cfg(test)]
mod tests {
    use super::*;
    use litboard_research::ExtId;

    /// 仅合并当前作品号的重复来源键。
    #[test]
    fn openalex_identity_preserves_redirects_and_distinct_keys() {
        let work = ResearchWork {
            id: "W123456".into(),
            extra_ids: vec![ExtId { kind: "openalex".into(), value: "https://openalex.org/w123456/".into() }],
            ..Default::default()
        };
        let mut base: PaperSnapshot = serde_json::from_value(json!({
            "id":"p1", "researchIds":["W123456", "openalex:W123456", "openalex:W123457", "s2:W123456"]
        })).unwrap();
        assert!(matches_external(&base, &external_keys(&work)));
        let mut incoming = base.clone();
        incoming.research_ids.clear();
        map_source(&mut incoming, &work, "local:old");
        assert_eq!(incoming.openalex_id, "https://openalex.org/W123456");
        assert_eq!(incoming.research_ids, ["W123456", "local:old"]);
        base.openalex_id.clone_from(&incoming.openalex_id);
        merge_source(&mut base, incoming);
        assert_eq!(base.research_ids, ["W123456", "openalex:W123457", "s2:W123456", "local:old"]);
    }

    /// 本地身份与旧版短号双向匹配。
    #[test]
    fn openalex_identity_matches_legacy_and_local_work() {
        let mut work = ResearchWork {
            id: "local:current".into(),
            extra_ids: vec![ExtId { kind: "openalex".into(), value: "W123456".into() }],
            ..Default::default()
        };
        let mut paper: PaperSnapshot = serde_json::from_value(json!({"id":"p1"})).unwrap();
        map_source(&mut paper, &work, "local:old");
        assert_eq!(paper.research_ids, ["local:current", "local:old", "openalex:W123456"]);
        work.id = "W123456".into();
        assert!(matches_external(&paper, &external_keys(&work)));
        paper.research_ids = vec!["W123456".into()];
        paper.openalex_id.clear();
        assert!(matches_external(&paper, &external_keys(&work)));
        paper.research_ids = vec!["s2:W123456".into()];
        assert!(!matches_external(&paper, &external_keys(&work)));
    }
}

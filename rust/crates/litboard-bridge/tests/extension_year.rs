//! 校验旧扩展的年份类型、空白字段和额外元数据。
#![forbid(unsafe_code)]

use litboard_bridge::{BridgeBackend, BridgeSaveRequest, MemoryBridgeBackend};
use serde_json::json;

/// 日期中只识别独立的四位年份。
#[test]
fn extension_dates_are_optional_and_bounded() {
    for (year, expected) in [
        (json!(2025), Some(2025)), (json!("2025"), Some(2025)),
        (json!(" 2025 "), Some(2025)), (json!("2025-03-01"), Some(2025)),
        (json!(1000), Some(1000)), (json!("2999"), Some(2999)),
        (json!(999), None), (json!(3000), None), (json!("12025"), None),
        (json!(""), None), (json!("  "), None), (json!("in press"), None),
        (json!(null), None), (json!(2025.5), None),
    ] {
        let request: BridgeSaveRequest = serde_json::from_value(json!({"year": year})).unwrap();
        assert_eq!(request.year, expected, "year = {year}");
    }
}

/// 可空字段沿用默认值，采集来源留给入库层核对。
#[test]
fn sparse_extension_metadata_keeps_defaults() {
    let item = json!({
        "title": "Paper", "authors": null, "tags": null, "folderId": null,
        "url": null, "venue": null, "abstract": null, "doi": null,
        "pdfUrl": "https://example.org/a.pdf", "sourceMeta": {"abstractPreview": "sample"}
    });
    let req: BridgeSaveRequest = serde_json::from_value(item).unwrap();
    assert_eq!(req, BridgeSaveRequest {
        title: "Paper".into(),
        pdf_url: "https://example.org/a.pdf".into(),
        source_meta: json!({"abstractPreview": "sample"}),
        ..Default::default()
    });
}

/// DOI 精确去重，补缺与摘要溯源一并保存。
#[test]
fn repeat_save_merges_exact_doi_and_keeps_distinct_dois() {
    let backend = MemoryBridgeBackend::new();
    let preview = json!({"doi":"10.1000/a","title":"Same title","abstract":"Preview",
        "sourceMeta":{"abstractPreview":"Preview"},"translatorError":"no-meta","venue":"某学刊第"});
    let first = backend.save_paper(&serde_json::from_value(preview).unwrap()).unwrap();
    assert_eq!(backend.papers()[0].source_meta["abstractPreview"], "Preview");
    let patch = json!({"doi":"doi.org/10.1000/A","title":"Conflicting title","year":"2024",
        "venue":"某学刊","sourceType":"translator:cnki","abstract":"Complete abstract.",
        "abstractFromArticle":true,"oaUrl":"https://example.invalid/oa"});
    let repeated = backend.save_paper(&serde_json::from_value(patch).unwrap()).unwrap();
    assert_eq!(repeated.id, first.id);
    assert!(repeated.duplicated);
    let other = json!({"doi":"10.1000/b","title":"Same title"});
    let saved = backend.save_paper(&serde_json::from_value(other).unwrap()).unwrap();
    assert_ne!(saved.id, first.id);
    let papers = backend.papers();
    assert_eq!(papers.len(), 2);
    let merged = &papers[0];
    assert_eq!(merged.title, "Same title");
    assert_eq!(merged.year, Some(2024));
    assert_eq!(merged.venue, "某学刊");
    assert_eq!(merged.abstract_text, "Complete abstract.");
    assert!(!merged.source_meta.contains_key("abstractPreview"));
    assert_eq!(merged.bibtex_extra["translatorError"], "no-meta");
    assert_eq!(merged.oa_url, "https://example.invalid/oa");
}

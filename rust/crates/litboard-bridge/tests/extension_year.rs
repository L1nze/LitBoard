//! 校验旧扩展的年份类型、空白字段和额外元数据。
#![forbid(unsafe_code)]

use litboard_bridge::BridgeSaveRequest;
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

/// 可空字段和未知扩展信息不影响收藏。
#[test]
fn sparse_extension_metadata_keeps_defaults() {
    let item = json!({
        "title": "Paper", "authors": null, "tags": null, "folderId": null,
        "url": null, "venue": null, "abstract": null, "doi": null,
        "pdfUrl": "https://example.org/a.pdf", "sourceMeta": {"abstractPreview": "sample"}
    });
    let req: BridgeSaveRequest = serde_json::from_value(item).unwrap();
    assert_eq!(req, BridgeSaveRequest { title: "Paper".into(), ..Default::default() });
}

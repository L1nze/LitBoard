//! 自动导入附件合并和批注重映射回归。

use litboard_core::{dedupe_import_attachments, merge_import_into_base};
use litboard_model::{AnnotationSnapshot, PaperSnapshot};
use serde_json::json;

/// 构造指定附件上的合成高亮批注。
fn annotation(id: &str, attachment: &str, text: &str) -> AnnotationSnapshot {
    serde_json::from_value(json!({
        "id":id, "type":"highlight", "color":"#ffff00", "attachmentId":attachment,
        "text":text, "position":{"pageIndex":0,"rects":[[0.1,0.2,0.3,0.4]]},
        "createdAt":1000,"updatedAt":1000
    }))
    .unwrap()
}

/// 验证两方附件去重后批注归属正确且可重复导入。
#[test]
fn existing_and_incoming_attachment_aliases_remap_both_sources() {
    let fp = "a".repeat(64);
    let (mut base, mut incoming) = alias_papers(&fp);
    merge_import_into_base(&mut base, &incoming);
    assert_eq!(base.attachments.len(), 2);
    // 路径别名只在合并批次内存在；再次导入时由真实文件指纹确认副本。
    incoming.attachments[0].fingerprint = fp;
    merge_import_into_base(&mut base, &incoming);
    assert_eq!(base.attachments.len(), 2);
    assert_eq!(base.attachments[0].id.as_str(), "primary");
    assert_eq!(base.pdf_path, "C:/Lib/Main.pdf");
    let new_id = base.attachments[1].id.as_str();
    assert_ne!(new_id, "primary");
    assert_eq!(base.pdf_annotations.len(), 3);
    assert_eq!(base.pdf_annotations[0].attachment_id, "primary");
    assert_eq!(base.pdf_annotations[1].attachment_id, "primary");
    assert_eq!(base.pdf_annotations[2].attachment_id, new_id);
    assert_ne!(base.pdf_annotations[0].id, base.pdf_annotations[2].id);
}

/// 构造带路径别名和标识冲突的文献及批注。
fn alias_papers(fp: &str) -> (PaperSnapshot, PaperSnapshot) {
    let mut base: PaperSnapshot = serde_json::from_value(json!({
        "id":"base", "doi":"10.1234/x", "attachments":[
            {"id":"primary", "kind":"pdf", "path":"C:/Lib/Main.pdf", "fingerprint":fp},
            {"id":"duplicate", "kind":"pdf", "path":"D:/Copy.pdf", "fingerprint":fp}
        ]
    }))
    .unwrap();
    base.pdf_annotations = vec![annotation("a1", "duplicate", "existing highlight")];
    let mut incoming: PaperSnapshot = serde_json::from_value(json!({
        "id":"incoming", "doi":"10.1234/x", "attachments":[
            {"id":"same_path", "kind":"pdf", "path":"d:/copy.pdf"},
            {"id":"duplicate", "kind":"pdf", "path":"D:/New.pdf", "fingerprint":"b".repeat(64)}
        ]
    }))
    .unwrap();
    incoming.pdf_annotations = vec![
        annotation("a2", "same_path", "incoming copy"),
        annotation("a1", "duplicate", "existing highlight"),
    ];
    (base, incoming)
}

/// 验证新文献自身附件去重并修正原批注归属。
#[test]
fn new_import_deduplicates_own_files_and_rewrites_existing_annotation() {
    let mut base: PaperSnapshot = serde_json::from_str(
        r#"{"id":"base","attachments":[
        {"id":"a","kind":"pdf","path":"C:/Lib/Main.pdf"},
        {"id":"b","kind":"pdf","path":"c:/lib/main.pdf"}
    ]}"#,
    )
    .unwrap();
    base.pdf_annotations
        .push(annotation("a1", "b", "highlight"));
    dedupe_import_attachments(&mut base);
    assert_eq!(base.attachments.len(), 1);
    assert_eq!(base.pdf_annotations[0].attachment_id, "a");
    assert_eq!(base.pdf_path, "C:/Lib/Main.pdf");
}

/// 验证指纹冲突及非法标识的附件均被保留并重编号。
#[test]
fn conflicting_hashes_and_invalid_ids_do_not_lose_real_files() {
    let (mut base, incoming) = colliding_files();
    for _ in 0..2 {
        merge_import_into_base(&mut base, &incoming);
    }
    assert_eq!(base.attachments.len(), 4);
    assert_eq!(base.attachments[0].id.as_str(), "same");
    assert_eq!(base.attachments[0].fingerprint, "a".repeat(64));
    assert_eq!(base.attachments[2].fingerprint, "b".repeat(64));
    assert!(
        base.attachments
            .iter()
            .all(|a| litboard_model::valid_id(a.id.as_str()))
    );
    let ids: std::collections::HashSet<_> =
        base.attachments.iter().map(|att| att.id.as_str()).collect();
    assert_eq!(ids.len(), 4);
}

/// 构造同路径异指纹及非法标识冲突的附件样本。
fn colliding_files() -> (PaperSnapshot, PaperSnapshot) {
    let base: PaperSnapshot = serde_json::from_value(json!({
        "id":"base", "attachments":[
            {"id":"same", "kind":"pdf", "path":"C:/lib/same.pdf", "fingerprint":"a".repeat(64)},
            {"id":"bad id", "kind":"pdf", "path":"C:/lib/other.pdf"}
        ]
    }))
    .unwrap();
    let incoming: PaperSnapshot = serde_json::from_value(json!({
        "id":"incoming", "attachments":[
            {"id":"same", "kind":"pdf", "path":"C:/lib/same.pdf", "fingerprint":"b".repeat(64)},
            {"id":"bad id", "kind":"pdf", "path":"D:/other.pdf"}
        ]
    }))
    .unwrap();
    (base, incoming)
}

/// 验证自动合并保留手工字段且仅填补缺失元数据。
#[test]
fn automatic_merge_preserves_manual_fields_and_fills_only_empty_metadata() {
    let mut base: PaperSnapshot = serde_json::from_str(
        r#"{
        "id":"base", "title":"Manually edited title", "doi":"10.1234/a", "key":"manualKey",
        "authors":["Manual, Jane"], "year":2024, "date":"2024", "venue":"Manual journal",
        "abstract":"Manual abstract", "rating":1, "status":"unread", "bibtexExtra":{"note":"manual"}
    }"#,
    )
    .unwrap();
    let incoming: PaperSnapshot = serde_json::from_str(r#"{
        "id":"incoming", "title":"Other title", "doi":"10.1234/a", "key":"otherKey",
        "authors":["Other, Bob","Other, Alice"], "year":2024, "date":"2024-03-01", "venue":"Other journal",
        "abstract":"Other abstract", "rating":5, "status":"reading", "citations":10,
        "oaUrl":"https://example.invalid/oa", "openalexId":"W123", "issn":"1234-5678",
        "bibtexExtra":{"note":"other","eprint":"1234"}
    }"#).unwrap();
    merge_import_into_base(&mut base, &incoming);
    assert_manual_metadata(&base);
}

/// 核验手工编辑、评分和状态保留及元数据补缺。
fn assert_manual_metadata(base: &PaperSnapshot) {
    assert_eq!(base.title, "Manually edited title");
    assert_eq!(base.key, "manualKey");
    assert_eq!(base.authors, ["Manual, Jane"]);
    assert_eq!(base.date, "2024");
    assert_eq!(base.venue, "Manual journal");
    assert_eq!(base.abstract_text, "Manual abstract");
    assert_eq!(base.rating, 1);
    assert_eq!(base.status, "unread");
    assert_eq!(base.citations, Some(10));
    assert_eq!(base.oa_url, "https://example.invalid/oa");
    assert_eq!(base.openalex_id, "W123");
    assert_eq!(base.issn, "1234-5678");
    assert_eq!(base.bibtex_extra["note"], "manual");
    assert_eq!(base.bibtex_extra["eprint"], "1234");
}

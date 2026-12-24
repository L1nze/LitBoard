//! 手工合并附件、批注及主附件保留回归。

use litboard_core::merge_into_base;
use litboard_model::PaperSnapshot;
use serde_json::json;

/// 构造同指纹附件及不同附件相同批注标识。
fn paper(id: &str, main: &str, time: i64) -> PaperSnapshot {
    let annotations = [main, "other"].map(|att| json!({
        "id": "ann", "attachmentId": att, "type": "highlight", "color": "#ffff00",
        "comment": format!("{id}-{att}-{time}"), "position": {"pageIndex": 0},
        "createdAt": 1, "updatedAt": time
    }));
    serde_json::from_value(json!({"id":id, "title":"Shared title", "doi":"10.1000/common",
        "attachments":[{"id":main,"kind":"pdf","fingerprint":"a".repeat(64),"path":format!("{id}.pdf")},
            {"id":"other","kind":"pdf","fingerprint":if id=="A" {"b".repeat(64)} else {"c".repeat(64)}}],
        "pdfAnnotations":annotations})).unwrap()
}

/// 同一附件同批注取较新版本，其他附件批注独立。
#[test]
fn newest_shared_annotation_and_distinct_attachments_are_preserved() {
    let mut base = paper("A", "keep", 10);
    let dup = paper("B", "copy", 20);
    merge_into_base(&mut base, &dup);
    assert_eq!(base.attachments.len(), 3);
    assert_eq!(base.attachments[0].id.as_str(), "keep");
    assert_eq!(base.pdf_path, "A.pdf");
    assert_eq!(base.pdf_annotations.len(), 3);
    let shared = base.pdf_annotations.iter().find(|ann| ann.attachment_id == "keep").unwrap();
    assert_eq!(shared.updated_at, 20);
    assert_eq!(shared.comment, "B-copy-20");
    let ids: std::collections::HashSet<_> = base.pdf_annotations.iter().map(|ann| &ann.id).collect();
    assert_eq!(ids.len(), 3);
    merge_into_base(&mut base, &paper("B", "copy", 30));
    assert_eq!(base.pdf_annotations.len(), 3);
    assert_eq!(base.pdf_annotations.iter().filter(|ann| ann.updated_at == 30).count(), 2);
}

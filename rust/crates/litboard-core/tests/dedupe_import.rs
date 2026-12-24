//! 去重补缺与附件、目录、标签保留回归测试。

use litboard_core::{DedupeIndex, merge_import_into_base, merge_into_base, normalize_title_key};
use litboard_model::PaperSnapshot;

/// 验证去重匹配和附件标识与旧版测试基准一致。
#[test]
fn matches_and_attachment_ids_follow_electron_fixture() {
    let fixture: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/import_match.json")).unwrap();
    for case in fixture["matches"].as_array().unwrap() {
        let target: PaperSnapshot = serde_json::from_value(case["target"].clone()).unwrap();
        let incoming: PaperSnapshot = serde_json::from_value(case["candidate"].clone()).unwrap();
        assert_eq!(
            DedupeIndex::build(&[target])
                .find_match(&incoming)
                .is_some(),
            case["matched"].as_bool().unwrap(),
            "{case}"
        );
    }
    for case in fixture["attachments"].as_array().unwrap() {
        let mut target: PaperSnapshot = serde_json::from_value(case["target"].clone()).unwrap();
        let incoming: PaperSnapshot = serde_json::from_value(case["candidate"].clone()).unwrap();
        merge_import_into_base(&mut target, &incoming);
        let ids: Vec<_> = target
            .attachments
            .iter()
            .map(|att| att.id.as_str())
            .collect();
        let expected: Vec<String> = serde_json::from_value(case["ids"].clone()).unwrap();
        assert_eq!(ids, expected, "{case}");
    }
}

/// 验证重复导入补缺并合并集合且保留手工作者。
#[test]
fn merges_missing_metadata_and_collections_without_replacing_manual_author() {
    let mut base: PaperSnapshot = serde_json::from_str(
        r#"{
        "id":"base", "title":"Same Synthetic Title", "authors":["Jane Manual"],
        "doi":"10.1234/a", "tags":["A"], "folderIds":["f_a"],
        "attachments":[{"id":"att", "kind":"pdf", "path":"/tmp/a.pdf"}]
    }"#,
    )
    .unwrap();
    let incoming: PaperSnapshot = serde_json::from_str(
        r#"{
        "id":"incoming", "title":"Same Synthetic Title", "doi":"DOI: 10.1234/A",
        "authors":["Alice Other","Bob Other"], "tags":["B"], "folderIds":["f_b"],
        "attachments":[{"id":"att", "kind":"pdf", "path":"/tmp/b.pdf"}], "language":"en"
    }"#,
    )
    .unwrap();
    assert_eq!(
        DedupeIndex::build(std::slice::from_ref(&base)).find_match(&incoming),
        Some(0)
    );
    merge_import_into_base(&mut base, &incoming);
    merge_import_into_base(&mut base, &incoming);
    assert_merged_collections(&base);
}

/// 核验作者保留、目录标签合并及主附件稳定。
fn assert_merged_collections(base: &PaperSnapshot) {
    assert_eq!(base.authors, ["Jane Manual"]);
    assert_eq!(base.tags, ["A", "B"]);
    assert_eq!(base.folder_ids, ["f_a", "f_b"]);
    assert_eq!(base.language, "en");
    assert_eq!(base.attachments.len(), 2);
    assert_ne!(base.attachments[0].id, base.attachments[1].id);
    assert_eq!(base.pdf_path, "/tmp/a.pdf");
}

/// 验证仅标题和路径不匹配，同DOI可补缺作者。
#[test]
fn same_title_and_path_do_not_match_but_doi_merges_missing_author() {
    let first: PaperSnapshot = serde_json::from_str(
        r#"{"id":"a","title":"Same Synthetic Title","doi":"10.1234/a","pdfPath":"/tmp/a.pdf"}"#,
    )
    .unwrap();
    let second: PaperSnapshot = serde_json::from_str(
        r#"{"id":"b","title":"Same Synthetic Title","doi":"10.1234/b","pdfPath":"/tmp/b.pdf"}"#,
    )
    .unwrap();
    let mut incoming: PaperSnapshot = serde_json::from_str(r#"{
        "id":"incoming","title":"Same Synthetic Title","pdfPath":"/tmp/b.pdf","authors":["New Author"]
    }"#).unwrap();
    let ambiguous: PaperSnapshot =
        serde_json::from_str(r#"{"id":"unknown","title":"Same Synthetic Title"}"#).unwrap();
    let index = DedupeIndex::build(&[first, second.clone()]);
    assert_eq!(index.find_match(&incoming), None);
    assert_eq!(index.find_match(&ambiguous), None);
    incoming.doi = "10.1234/b".into();
    assert_eq!(index.find_match(&incoming), Some(1));
    let mut second = second;
    merge_import_into_base(&mut second, &incoming);
    assert_eq!(second.authors, ["New Author"]);
    assert_eq!(second.attachments.len(), 1);
    assert_eq!(second.pdf_path, "/tmp/b.pdf");
}

/// 验证同标题不自动去重，手工合并作者并更新评分状态。
#[test]
fn manual_merge_keeps_its_author_rating_and_title_rules() {
    let mut base: PaperSnapshot = serde_json::from_str(
        r#"{"id":"a","title":"Attention Is All You Need","authors":["One"],"rating":1}"#,
    )
    .unwrap();
    let incoming: PaperSnapshot = serde_json::from_str(r#"{
        "id":"b","title":"attention is ALL you need!","authors":["One","Two"],"rating":5,"status":"reading"
    }"#).unwrap();
    assert_eq!(
        normalize_title_key(&base.title),
        normalize_title_key(&incoming.title)
    );
    assert_eq!(
        DedupeIndex::build(std::slice::from_ref(&base)).find_match(&incoming),
        None
    );
    merge_into_base(&mut base, &incoming);
    assert_eq!(base.authors, ["One", "Two"]);
    assert_eq!(base.rating, 5);
    assert_eq!(base.status, "reading");
}

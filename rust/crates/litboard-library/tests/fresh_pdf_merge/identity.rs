//! 校验 DOI、来源关联和本地文件变化。
use super::*;

/// 验证规范化DOI重复或来源被关联时拒绝归并。
#[test]
fn duplicate_normalized_doi_and_source_reference_are_not_merged() {
    let fixture = Fixture::new();
    let mut svc = fixture.open();
    let source = fixture.import(&mut svc);
    let mut other = find(&svc, "other");
    other.doi = "https://doi.org/10.1234/ORIGINAL".into();
    svc.upsert_paper(other);
    save(&mut svc);
    let merged = proposed(&svc, &source);
    assert!(svc.merge_fresh_pdf(&source, merged.clone()).unwrap_err().to_string().contains("多条相同 DOI"));
    assert_both(&svc, &source);
    let mut other = find(&svc, "other");
    other.doi.clear();
    other.related_ids.push(source.id.as_str().to_owned());
    svc.upsert_paper(other);
    save(&mut svc);
    assert!(svc.merge_fresh_pdf(&source, merged).is_err());
    assert_both(&fixture.open(), &source);
}

/// 验证来源PDF文件内容变化后禁止自动归并。
#[test]
fn changed_source_file_prevents_automatic_merge() {
    let fixture = Fixture::new();
    let mut svc = fixture.open();
    let source = fixture.import(&mut svc);
    let merged = proposed(&svc, &source);
    fs::write(&source.attachments[0].path, b"changed PDF").unwrap();
    assert!(svc.merge_fresh_pdf(&source, merged).is_err());
    assert_both(&fixture.open(), &source);
}

//! 临时 SQLite 中的 BibTeX 导入、重复合并及重开回归测试。

use litboard_library::WorkspaceService;
use litboard_model::WorkspaceSnapshot;
use std::fs;
use std::time::{SystemTime, UNIX_EPOCH};

/// 验证BibTeX归并的目录、元数据及附件重启后保留。
#[test]
fn bibtex_folder_metadata_and_attachment_union_persist_after_restart() {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("litboard-bib-parity-{stamp}"));
    let config = root.join("cfg");
    let library = root.join("library");
    let mut svc = WorkspaceService::open(&config, &library).unwrap();
    seed_bibtex(&mut svc);
    svc.save_incremental().unwrap().into_result().unwrap();
    drop(svc);
    let reopened = WorkspaceService::open(&config, &library).unwrap();
    assert_reopened(&reopened);
    drop(reopened);
    fs::remove_dir_all(root).unwrap();
}

/// 准备同DOI重复导入、不同DOI及人工编辑场景。
fn seed_bibtex(svc: &mut WorkspaceService) {
    let ws: WorkspaceSnapshot =
        serde_json::from_str(r#"{"folders":[{"id":"a","name":"A"},{"id":"b","name":"B"}]}"#)
            .unwrap();
    svc.replace_all(ws).unwrap();
    let first = r#"@article{a,title={A Synthetic Same Title},author={Manual, Jane},
        doi={10.1234/a},file={C:/synthetic/first.pdf}}"#;
    let enriched = r#"@article(a,title={A Synthetic Same Title},
        author={Different, Alice and More, Bob},editor={Lin, Kai},doi={https://doi.org/10.1234/A},
        date={2025-03-04},journaltitle={Synthetic Journal},language={zh},isbn={123},issn={456},
        note={Synthetic extra},file={C:/synthetic/second.pdf})"#;
    let other = r#"@article{b,title={A Synthetic Same Title},doi={10.1234/b},author={Other, Bob}}"#;
    assert_eq!(svc.import_bibtex_into_folder(first, Some("a")).added, 1);
    let mut first_paper = svc.workspace().papers[0].clone();
    first_paper.tags.push("Manual tag".into());
    svc.upsert_paper(first_paper);
    assert_eq!(svc.import_bibtex_into_folder(enriched, Some("b")).merged, 1);
    assert_eq!(svc.import_bibtex_into_folder(enriched, Some("b")).merged, 1);
    assert_eq!(svc.import_bibtex_into_folder(other, Some("b")).added, 1);
}

/// 重开库核对归并题录、作者、目录、标签及附件。
fn assert_reopened(reopened: &WorkspaceService) {
    assert_eq!(reopened.workspace().papers.len(), 2);
    let p = reopened
        .workspace()
        .papers
        .iter()
        .find(|p| p.doi == "10.1234/a")
        .unwrap();
    assert_eq!(p.authors, ["Manual, Jane"]);
    assert_eq!(p.creators.len(), 2);
    assert_eq!(p.creators[1].creator_type, "editor");
    assert_eq!(p.folder_ids, ["a", "b"]);
    assert_eq!(p.tags, ["Manual tag"]);
    assert_metadata(p);
    assert_eq!(p.attachments.len(), 2);
    assert_eq!(p.pdf_path, "C:/synthetic/first.pdf");
    assert!(
        p.attachments
            .iter()
            .any(|a| a.path == "C:/synthetic/second.pdf")
    );
}

/// 断言补齐的出版字段、日期及扩展元数据正确。
fn assert_metadata(p: &litboard_model::PaperSnapshot) {
    assert_eq!(p.date, "2025-03-04");
    assert_eq!(p.year, Some(2025));
    assert_eq!(p.venue, "Synthetic Journal");
    assert_eq!(p.language, "zh");
    assert_eq!(p.isbn, "123");
    assert_eq!(p.issn, "456");
    assert_eq!(
        p.bibtex_extra.get("note").map(String::as_str),
        Some("Synthetic extra")
    );
}

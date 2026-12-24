//! 导入过程中冲突身份与合并保留的回归测试。

use litboard_import::{add_papers_deduped, import_bibtex};
use litboard_model::{PaperSnapshot, WorkspaceSnapshot};

/// 验证同题异DOI及同名异指纹文件独立导入。
#[test]
fn conflicting_dois_and_distinct_same_named_files_are_separate() {
    let mut ws: WorkspaceSnapshot = serde_json::from_str("{}").unwrap();
    let first = r#"@article{a,title={The Same Synthetic Title},doi={10.1234/a},
        author={Manual, Alice},file={C:/test/a.pdf}}"#;
    let second = r#"@article{b,title={The Same Synthetic Title},doi={10.1234/b},
        author={Other, Bob and Other, Carol},file={C:/test/b.pdf}}"#;
    assert_eq!(import_bibtex(&mut ws, first).added, 1);
    assert_eq!(import_bibtex(&mut ws, second).added, 1);
    assert_eq!(ws.papers.len(), 2);
    let same = r#"@article{a,title={The Same Synthetic Title},doi={https://doi.org/10.1234/A},
        author={Replacement, Bob and Replacement, Carol},file={C:/test/c.pdf}}"#;
    assert_eq!(import_bibtex(&mut ws, same).merged, 1);
    assert_eq!(import_bibtex(&mut ws, same).merged, 1);
    assert_eq!(ws.papers[0].authors, ["Manual, Alice"]);
    assert_eq!(ws.papers[0].attachments.len(), 2);
    assert_ne!(
        ws.papers[0].attachments[0].id,
        ws.papers[0].attachments[1].id
    );
    assert_eq!(ws.papers[1].doi, "10.1234/b");
    assert_same_named_files(&mut ws);
}

/// 同名实际合成文件复用附件 ID 时按内容指纹区分。
fn assert_same_named_files(ws: &mut WorkspaceSnapshot) {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("litboard-import-identity-{stamp}"));
    let file = |id: &str, bytes: &[u8]| -> PaperSnapshot {
        let dir = root.join(id);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("same.pdf");
        std::fs::write(&path, bytes).unwrap();
        let (fingerprint, _) = litboard_assets::sha256_file(&path).unwrap();
        serde_json::from_value(serde_json::json!({
            "id": id, "title": "Same Filename", "pdfFingerprint": fingerprint,
            "attachments": [{"id":"attachment", "kind":"pdf", "path":path.to_string_lossy(), "fingerprint":fingerprint}]
        })).unwrap()
    };
    let a = file("p_a", b"%PDF-1.4 synthetic A");
    let b = file("p_b", b"%PDF-1.4 synthetic B");
    let stats = add_papers_deduped(ws, vec![a.clone(), b.clone(), a, b]);
    assert_eq!((stats.added, stats.merged), (2, 2));
    std::fs::remove_dir_all(root).unwrap();
}

/// 验证同批指纹匹配补入DOI后索引及时更新。
#[test]
fn fingerprint_index_observes_doi_filled_by_previous_match() {
    let mut ws: WorkspaceSnapshot = serde_json::from_str("{}").unwrap();
    let fingerprint = "a".repeat(64);
    let paper = |id: &str, doi: &str, fp: &str| -> PaperSnapshot {
        serde_json::from_value(serde_json::json!({
            "id":id, "title":"A Shared Synthetic Title", "doi":doi, "pdfFingerprint":fp
        }))
        .unwrap()
    };
    let incoming = vec![
        paper("a", "", &fingerprint),
        paper("b", "10.1234/a", &fingerprint),
        paper("c", "10.1234/b", ""),
    ];
    let stats = add_papers_deduped(&mut ws, incoming);
    assert_eq!((stats.added, stats.merged), (2, 1));
    assert_eq!(ws.papers[0].doi, "10.1234/a");
    assert_eq!(ws.papers[1].doi, "10.1234/b");
    assert_eq!(
        add_papers_deduped(&mut ws, vec![paper("d", "10.1234/a", "")]).merged,
        1
    );
}

/// 验证仅标题和年份相同的引文仍分别新增。
#[test]
fn bibtex_title_and_year_only_are_not_automatic_identity() {
    let mut ws: WorkspaceSnapshot = serde_json::from_str("{}").unwrap();
    let first = "@article{a,title={Attention Is All You Need},year={2017}}";
    let same = "@article{b,title={attention is ALL you need!},year={2017}}";
    for bib in [first, same, first] {
        let stats = import_bibtex(&mut ws, bib);
        assert_eq!((stats.added, stats.merged), (1, 0));
    }
    assert_eq!(ws.papers.len(), 3);
    assert_ne!(ws.papers[0].id, ws.papers[2].id);
}

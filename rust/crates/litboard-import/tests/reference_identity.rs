//! 题录导入分配持久化身份的回归。

use litboard_import::{add_papers_deduped, import_bibtex, import_json, import_references_into_folder, import_ris};
use litboard_model::WorkspaceSnapshot;

/// 各格式独立库的首条不同文献不能共享主键。
#[test]
fn independent_reference_imports_have_distinct_ids() {
    for format in ["bib", "ris", "json"] {
        let mut local = workspace();
        let mut remote = workspace();
        let alpha = reference(format, "alpha");
        let beta = reference(format, "beta");
        import_references_into_folder(&mut local, format, &alpha, None).unwrap();
        import_references_into_folder(&mut remote, format, &beta, None).unwrap();
        let original = local.papers[0].id.clone();
        assert_ne!(original, remote.papers[0].id, "{format}");
        let stats = import_references_into_folder(&mut local, format, &alpha, None).unwrap();
        assert_eq!((stats.added, stats.merged), (0, 1));
        assert_eq!(local.papers[0].id, original);
    }
}

/// 可信快照及旧主键匹配后保持原身份。
#[test]
fn trusted_ids_and_legacy_matches_are_preserved() {
    let mut local = workspace();
    let legacy = serde_json::from_value(serde_json::json!({
        "id":"p_bib_1", "title":"alpha", "doi":"10.1000/alpha"
    })).unwrap();
    add_papers_deduped(&mut local, vec![legacy]);
    for format in ["bib", "ris", "json"] {
        let stats = import_references_into_folder(&mut local, format, &reference(format, "alpha"), None).unwrap();
        assert_eq!(stats.merged, 1);
        assert_eq!(local.papers[0].id.as_str(), "p_bib_1");
    }
}

/// 旧独立导入入口与文件入口使用相同持久身份策略。
#[test]
fn direct_import_and_backup_keep_their_identity_contracts() {
    let mut ws = workspace();
    import_bibtex(&mut ws, &reference("bib", "alpha"));
    import_ris(&mut ws, &reference("ris", "beta"));
    import_json(&mut ws, &reference("json", "gamma")).unwrap();
    assert_eq!(ws.papers.len(), 3);
    assert!(ws.papers.iter().all(|p| p.id.as_str().starts_with("p_ref_")));
    let backup = r#"{"papers":[{"id":"p_csl_1","title":"Old paper"}]}"#;
    assert!(import_json(&mut ws, backup).unwrap().replaced_workspace);
    assert_eq!(ws.papers[0].id.as_str(), "p_csl_1");
}

/// 初始化空的合成工作区。
fn workspace() -> WorkspaceSnapshot {
    serde_json::from_str("{}").unwrap()
}

/// 构造三种格式的独立题录。
fn reference(format: &str, name: &str) -> String {
    match format {
        "bib" => format!("@article{{{name},title={{{name}}},doi={{10.1000/{name}}}}}"),
        "ris" => format!("TY  - JOUR\nTI  - {name}\nDO  - 10.1000/{name}\nER  - \n"),
        _ => serde_json::json!([{"id":name,"title":name,"DOI":format!("10.1000/{name}")}]).to_string(),
    }
}

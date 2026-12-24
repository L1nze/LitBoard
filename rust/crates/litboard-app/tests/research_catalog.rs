//! 验证桌面调研库不再打开向量索引，已有文件保留原样。

use litboard_research::{ResearchDb, ResearchWork, SharedResearchDb};

/// 空库建条、重开及更新都只需要调研题录库。
#[test]
fn desktop_research_ignores_legacy_vector_files() {
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("vec.db");
    let mut db = ResearchDb::open(root.path()).unwrap();
    let mut work = ResearchWork {
        id: "W1".into(), title: "Example study".into(), ..ResearchWork::default()
    };
    db.upsert_works(&[work.clone()]).unwrap();
    assert_eq!(db.stats().unwrap().total, 1);
    assert!(!file.exists());
    drop(db);
    std::fs::write(&file, b"untouched").unwrap();
    let mut db = ResearchDb::open(root.path()).unwrap();
    work.abstract_text = "Updated abstract".into();
    db.upsert_works(&[work]).unwrap();
    assert_eq!(db.stats().unwrap().total, 1);
    drop(db);
    SharedResearchDb::open(root.path()).unwrap();
    assert_eq!(std::fs::read(file).unwrap(), b"untouched");
}

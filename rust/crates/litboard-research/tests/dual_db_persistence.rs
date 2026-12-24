//! 核对调研库重开后的题录、全文持久化和收藏缓存失效。

#![forbid(unsafe_code)]

use litboard_library::WorkspaceService;
use litboard_model::PaperSnapshot;
use litboard_research::{
    FavoriteIndexCache, FavoritePaperRef, ResearchDb, ResearchWork, WorkQuery, WorkTextPatch,
};
use serde_json::json;
use std::path::Path;

/// 构造调研文献测试样本。
fn sample_work(id: &str, doi: &str, title: &str, abs: &str, year: i32) -> ResearchWork {
    ResearchWork {
        id: id.to_owned(), doi: doi.to_owned(), title: title.to_owned(),
        abstract_text: abs.to_owned(), year: Some(year), cited_by: 40, ..ResearchWork::default()
    }
}

/// 将 `WorkspaceService` 的文献投影为 `FavoritePaperRef` 列表。
fn project_favorites(svc: &WorkspaceService) -> Vec<FavoritePaperRef> {
    svc.workspace().papers.iter().map(|p| FavoritePaperRef {
        research_ids: p.research_ids.clone(), doi: p.doi.clone(), deleted: p.deleted_at.is_some(),
    }).collect()
}

/// 准备带正文的调研条目。
fn seed_catalog(research_dir: &Path, w1: &ResearchWork, w2: &ResearchWork) {
    let mut rdb = ResearchDb::open(research_dir).expect("open catalog");
    assert_eq!(rdb.upsert_works(&[w1.clone(), w2.clone()]).expect("upsert").fts_rebuilt_ids.len(), 2);
    rdb.upsert_fulltext("W_P1", "导波检测长正文 FulltextKeepToken99").expect("fulltext");
}

/// 验证调研库重开后保留全文且原题录不重建索引。
#[test]
fn research_db_reopen_preserves_data_and_skips_unchanged_index() {
    let dir = tempfile::tempdir().expect("tempdir");
    let research_dir = dir.path().join("research");
    let w1 = sample_work("W_P1", "10.1000/rp1", "Solid State Battery", "Initial solid electrolyte study", 2024);
    let w2 = sample_work("W_P2", "10.1000/rp2", "Thermal Runaway", "Cell safety modeling", 2023);
    seed_catalog(&research_dir, &w1, &w2);

    // 内容不变时不重建全文，保留中文短词检索能力。
    {
        let mut rdb = ResearchDb::open(&research_dir).expect("reopen");
        let st = rdb.stats().expect("stats");
        assert_eq!(st.total, 2);
        let noop = rdb.upsert_works(&[w1]).expect("noop");
        assert!(noop.fts_rebuilt_ids.is_empty());
        assert_eq!(rdb.query_works(&WorkQuery { q: "导波".into(), limit: 10, ..Default::default() }).unwrap().works.len(), 1);
        assert!(rdb.update_work_text("W_P1", &WorkTextPatch { title: None, abstract_text: Some("Revised kinetics".into()) }, "manual").unwrap());
    }

    // 更新摘要后保留原始全文。
    let rdb2 = ResearchDb::open(&research_dir).expect("reopen 2");
    assert_eq!(rdb2.query_works(&WorkQuery { q: "FulltextKeepToken99".into(), limit: 5, ..Default::default() }).unwrap().works.len(), 1);
}

#[test]
fn favorite_cache_invalidates_with_main_library_commit_revision_and_instance() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut svc = WorkspaceService::open(&dir.path().join("cfg"), &dir.path().join("lib")).expect("open lib");
    let mut cache = FavoriteIndexCache::new(60_000);
    let rev0 = svc.commit_revision().expect("rev0");
    cache.get_or_refresh("lib-primary", rev0, 1000, || project_favorites(&svc));
    cache.get_or_refresh("lib-primary", rev0, 2000, || panic!("same revision must hit cache"));
    assert_eq!(cache.rebuild_count(), 1);

    let p: PaperSnapshot = serde_json::from_value(json!({
        "id": "p_fav", "key": "fav2025", "title": "Favorited Work",
        "doi": "10.1000/fav1", "researchIds": ["W_FAV_1"], "addedAt": 100, "updatedAt": 100
    })).expect("paper");
    svc.upsert_paper(p);
    svc.save_incremental().expect("save");
    let rev1 = svc.commit_revision().expect("rev1");
    assert!(rev1 > rev0);
    cache.get_or_refresh("lib-primary", rev1, 3000, || project_favorites(&svc));
    assert_eq!(cache.rebuild_count(), 2);
    assert!(cache.contains_work("W_FAV_1", "") && cache.contains_work("", "https://doi.org/10.1000/FAV1"));

    assert!(svc.soft_delete_paper("p_fav", 4000));
    svc.save_incremental().expect("save del");
    let rev2 = svc.commit_revision().expect("rev2");
    cache.get_or_refresh("lib-primary", rev2, 4500, || project_favorites(&svc));
    assert_eq!((cache.rebuild_count(), cache.contains_work("W_FAV_1", "10.1000/fav1")), (3, false));

    cache.get_or_refresh("lib-secondary", rev2, 4600, || vec![FavoritePaperRef { research_ids: vec!["W_OTHER".into()], doi: String::new(), deleted: false }]);
    assert_eq!((cache.rebuild_count(), cache.contains_work("W_OTHER", "")), (4, true));
}

/// 默认入口不创建退休的数据库，旧文件不影响题录与全文。
#[test]
fn catalog_opens_without_a_vector_cache() {
    let root = tempfile::tempdir().unwrap();
    let legacy = root.path().join("vec.db");
    let db = ResearchDb::open(root.path()).unwrap();
    assert!(!legacy.exists());
    drop(db);
    std::fs::write(&legacy, b"existing file from an older version").unwrap();
    let mut db = ResearchDb::open(root.path()).unwrap();
    db.upsert_works(&[sample_work("W10", "10.1234/test", "Paper", "Local", 2025)]).unwrap();
    db.upsert_fulltext("W10", "LocalSearchNeedle").unwrap();
    let hits = db.query_works(&WorkQuery { q: "LocalSearchNeedle".into(), limit: 5, ..Default::default() }).unwrap();
    assert_eq!(hits.works.len(), 1);
    drop(db);
    assert_eq!(std::fs::read(legacy).unwrap(), b"existing file from an older version");
}

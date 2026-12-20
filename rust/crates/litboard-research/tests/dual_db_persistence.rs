//! 维度 6（调研双库持久化）：`research.db` + `vec.db` 重开持久化、FTS 不重建、旧向量失效与收藏缓存随主库版本失效。

#![forbid(unsafe_code)]

use litboard_library::WorkspaceService;
use litboard_model::PaperSnapshot;
use litboard_research::{
    EMBED_RECIPE, FavoriteIndexCache, FavoritePaperRef, ResearchDb, ResearchWork, VecEntry,
    VectorReadiness, WorkQuery, WorkTextPatch, embedding_hash,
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

/// 首次初始化调研双库并写入全文与向量。
fn seed_dual_db(research_dir: &Path, w1: &ResearchWork, w2: &ResearchWork) {
    let mut rdb = ResearchDb::open(research_dir).expect("open dual db");
    assert_eq!(rdb.upsert_works(&[w1.clone(), w2.clone()]).expect("upsert").fts_rebuilt_ids.len(), 2);
    rdb.upsert_fulltext("W_P1", "导波检测长正文 FulltextKeepToken99").expect("fulltext");
    rdb.vec_put(&[
        VecEntry { work_id: "W_P1".into(), model: "emb-1".into(), recipe: EMBED_RECIPE, content_hash: embedding_hash(w1), vector: vec![1.0, 0.0] },
        VecEntry { work_id: "W_P2".into(), model: "emb-1".into(), recipe: EMBED_RECIPE, content_hash: embedding_hash(w2), vector: vec![0.0, 1.0] },
    ]).expect("vec put");
}

#[test]
fn research_dual_db_reopen_preserves_data_skips_noop_fts_and_invalidates_vectors() {
    let dir = tempfile::tempdir().expect("tempdir");
    let research_dir = dir.path().join("research");
    let w1 = sample_work("W_P1", "10.1000/rp1", "Solid State Battery", "Initial solid electrolyte study", 2024);
    let w2 = sample_work("W_P2", "10.1000/rp2", "Thermal Runaway", "Cell safety modeling", 2023);
    seed_dual_db(&research_dir, &w1, &w2);

    // 重开双库：内容未变不重建 FTS、2 字中文命中 fulltext、改摘要使旧向量失效
    {
        let mut rdb = ResearchDb::open(&research_dir).expect("reopen");
        let st = rdb.stats().expect("stats");
        assert_eq!((st.total, st.vectors), (2, 2));
        assert_eq!(rdb.vector_readiness(true, "emb-1", EMBED_RECIPE).unwrap(), VectorReadiness::Ready);
        let noop = rdb.upsert_works(&[w1]).expect("noop");
        assert!(noop.fts_rebuilt_ids.is_empty() && noop.invalidated_vec_ids.is_empty());
        assert_eq!(rdb.query_works(&WorkQuery { q: "导波".into(), limit: 10, ..Default::default() }).unwrap().works.len(), 1);
        assert!(rdb.update_work_text("W_P1", &WorkTextPatch { title: None, abstract_text: Some("Revised kinetics".into()) }, "manual").unwrap());
    }

    // 再次重开验证旧向量已持久失效、W_P1 重新排队且 fulltext 仍在 FTS 中
    let rdb2 = ResearchDb::open(&research_dir).expect("reopen 2");
    assert_eq!(rdb2.vec_coverage("emb-1", EMBED_RECIPE).unwrap().matched, 1);
    assert_eq!(rdb2.cosine_search(&[1.0, 0.0], "emb-1", EMBED_RECIPE, None, None, 5).unwrap()[0].work_id, "W_P2");
    assert_eq!(rdb2.pending_embeddings("emb-1", EMBED_RECIPE, 10).unwrap()[0].work_id, "W_P1");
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

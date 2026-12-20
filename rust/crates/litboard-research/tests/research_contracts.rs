//! litboard-research 契约测试：双库 FTS/全文保留、向量空间隔离、收藏索引失效、多源合并、网页抓取与引文图。

use litboard_net::HostWhitelist;
use litboard_research::{
    DiscoverySource, EMBED_RECIPE, FavoriteIndexCache, FavoritePaperRef, GraphBuildOptions,
    ResearchDb, ResearchWork, VecEntry, VectorReadiness, WorkQuery, WorkTextPatch,
    build_citation_graph, embedding_hash, merge_discovery_results, normalize_chinese_work,
    normalize_crossref_work, normalize_openalex_work, parse_web_fetch_response,
};
use serde_json::json;
use std::collections::HashMap;

/// 构造最简调研文献。
fn sample_work(id: &str, title: &str, abs: &str, year: i32, cited_by: i64) -> ResearchWork {
    ResearchWork {
        id: id.to_string(),
        title: title.to_string(),
        abstract_text: abs.to_string(),
        year: Some(year),
        cited_by,
        ..ResearchWork::default()
    }
}

#[test]
fn fts_is_not_rebuilt_when_unchanged_and_preserves_fulltext_on_update() {
    let mut db = ResearchDb::open_in_memory().expect("open mem db");
    let work = sample_work("W1001", "Battery Ultrasonic Sensing", "Initial abstract text", 2024, 50);
    let first = db.upsert_works(std::slice::from_ref(&work)).expect("insert");
    assert_eq!(first.fts_rebuilt_ids, vec!["W1001"]);

    db.upsert_fulltext("W1001", "UniqueFulltextMarkerXYZ ultrasonic guided wave experiments").expect("fulltext");
    let repeat = db.upsert_works(&[work]).expect("identical upsert");
    assert!(repeat.fts_rebuilt_ids.is_empty(), "内容不变不得重建 works_fts");

    let changed = db
        .update_work_text(
            "W1001",
            &WorkTextPatch { title: None, abstract_text: Some("Updated abstract content".to_string()) },
            "crossref",
        )
        .expect("update text");
    assert!(changed);

    let unchanged = db
        .update_work_text(
            "W1001",
            &WorkTextPatch { title: None, abstract_text: Some("Updated abstract content".to_string()) },
            "crossref",
        )
        .expect("noop update");
    assert!(!unchanged);

    let hits = db
        .query_works(&WorkQuery { q: "UniqueFulltextMarkerXYZ".to_string(), limit: 10, ..Default::default() })
        .expect("fts query");
    assert_eq!(hits.works.len(), 1, "重建 works_fts 后必须保留 fulltext 可检索");
    assert!(!hits.total_is_lower_bound);
    let win = db.get_fulltext_window("W1001", 0, 200).expect("window").expect("has fulltext");
    assert!(win.text.contains("UniqueFulltextMarkerXYZ"));
}

#[test]
fn query_works_reports_lower_bound_without_full_count() {
    let mut db = ResearchDb::open_in_memory().expect("open mem db");
    let rows = vec![
        sample_work("W1", "Rust Research Alpha", "alpha study", 2024, 100),
        sample_work("W2", "Rust Research Beta", "beta study", 2023, 80),
        sample_work("W3", "Rust Research Gamma", "gamma study", 2022, 60),
    ];
    db.upsert_works(&rows).expect("seed");
    let page = db.query_works(&WorkQuery { q: "Rust".to_string(), limit: 2, offset: 0, ..Default::default() }).expect("page1");
    assert_eq!(page.works.len(), 2);
    assert_eq!(page.total, 2);
    assert!(page.total_is_lower_bound);

    let last = db.query_works(&WorkQuery { q: "Rust".to_string(), limit: 2, offset: 2, ..Default::default() }).expect("page2");
    assert_eq!(last.works.len(), 1);
    assert_eq!(last.total, 3);
    assert!(!last.total_is_lower_bound);
}

#[test]
fn vec_store_invalidates_on_text_change_and_isolates_models() {
    let mut db = ResearchDb::open_in_memory().expect("open mem db");
    let w1 = sample_work("W10", "Lithium Ion Battery", "Electrochemical impedance", 2024, 30);
    let w2 = sample_work("W20", "Quantum Computing", "Qubit error correction", 2021, 120);
    db.upsert_works(&[w1.clone(), w2.clone()]).expect("upsert");

    let pending = db.pending_embeddings("embed-v1", EMBED_RECIPE, 10).expect("pending");
    assert_eq!(pending.len(), 2);
    db.vec_put(&[
        VecEntry { work_id: "W10".to_string(), model: "embed-v1".to_string(), recipe: EMBED_RECIPE, content_hash: embedding_hash(&w1), vector: vec![1.0, 0.0] },
        VecEntry { work_id: "W20".to_string(), model: "embed-v1".to_string(), recipe: EMBED_RECIPE, content_hash: embedding_hash(&w2), vector: vec![0.0, 1.0] },
    ]).expect("vec put");

    assert_eq!(db.vector_readiness(true, "embed-v1", EMBED_RECIPE).unwrap(), VectorReadiness::Ready);
    assert_eq!(db.vector_readiness(true, "embed-v2", EMBED_RECIPE).unwrap(), VectorReadiness::StaleModel);

    let hits = db.cosine_search(&[0.9, 0.1], "embed-v1", EMBED_RECIPE, Some(2023), None, 5).expect("cosine");
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].work_id, "W10");

    db.update_work_text("W10", &WorkTextPatch { title: None, abstract_text: Some("Modified abstract".to_string()) }, "manual").expect("update");
    assert_eq!(db.vec_coverage("embed-v1", EMBED_RECIPE).unwrap().matched, 1, "改摘要必使旧向量失效");
}

#[test]
fn favorite_index_invalidates_on_instance_or_revision_change() {
    let mut cache = FavoriteIndexCache::new(30_000);
    cache.get_or_refresh("db-A", 1, 1_000, || vec![FavoritePaperRef { research_ids: vec!["W1".to_string()], doi: "10.1000/abc".to_string(), deleted: false }]);
    assert!(cache.contains_work("W1", ""));
    assert!(cache.contains_work("", "https://doi.org/10.1000/ABC"));
    assert_eq!(cache.rebuild_count(), 1);

    cache.get_or_refresh("db-A", 1, 2_000, Vec::new);
    assert_eq!(cache.rebuild_count(), 1, "同实例同版本命中缓存");

    cache.get_or_refresh("db-A", 2, 2_500, Vec::new);
    assert_eq!(cache.rebuild_count(), 2, "提交版本递增立即失效重建");
    assert!(!cache.contains_work("W1", ""));

    cache.get_or_refresh("db-B", 2, 2_600, || vec![FavoritePaperRef { research_ids: vec!["W2".to_string()], doi: String::new(), deleted: false }]);
    assert_eq!(cache.rebuild_count(), 3, "主库实例切换立即失效重建");
    assert!(cache.contains_work("W2", ""));
}

#[test]
fn multi_source_discovery_dedupes_and_preserves_openalex_and_chinese_ids() {
    let oa = normalize_openalex_work(&json!({
        "id": "https://openalex.org/W42",
        "doi": "https://doi.org/10.1000/test.1",
        "title": "Guided Wave Inspection",
        "publication_year": 2024,
        "cited_by_count": 25,
        "abstract_inverted_index": { "Guided": [0], "waves": [1] }
    }));
    let cr = normalize_crossref_work(&json!({
        "DOI": "10.1000/TEST.1",
        "title": ["Guided Wave Inspection"],
        "abstract": "<jats:p>Guided waves detect defects reliably in aerospace structures.</jats:p>",
        "issued": { "date-parts": [[2024]] }
    }));
    let cnki = normalize_chinese_work(
        DiscoverySource::Cnki,
        "CJFD.LB202401",
        sample_work("", "基于导波的锂电池检测", "中文摘要", 2024, 5),
    );
    assert!(cnki.id.starts_with("local:"));
    let merged = merge_discovery_results(vec![
        (DiscoverySource::Crossref, cr),
        (DiscoverySource::OpenAlex, oa),
        (DiscoverySource::Cnki, cnki),
    ]);
    assert_eq!(merged.len(), 2);
    assert_eq!(merged[0].work.id, "W42");
    assert_eq!(merged[0].found_in.len(), 2);
    assert!(merged[0].work.abstract_text.contains("aerospace"));
}

#[test]
fn webfetch_blocks_off_domain_redirects_and_detects_truncation() {
    let wl = HostWhitelist::academic_defaults();
    let escaped = json!({
        "results": [{
            "url": "https://arxiv.org/abs/2401.00001",
            "final_url": "https://evil.example.com/phish",
            "text": "malicious body"
        }]
    });
    assert!(parse_web_fetch_response(&escaped, "https://arxiv.org/abs/2401.00001", &wl).is_err());

    let ok_payload = json!({
        "results": [{
            "url": "https://arxiv.org/abs/2401.00001",
            "final_url": "https://arxiv.org/abs/2401.00001",
            "title": "Test Paper",
            "description": "This abstract is cut off...",
            "text": "See [PDF](https://arxiv.org/pdf/2401.00001.pdf) and [bad](javascript:alert(1))."
        }]
    });
    let parsed = parse_web_fetch_response(&ok_payload, "https://arxiv.org/abs/2401.00001", &wl).expect("valid fetch");
    assert!(parsed.truncation.truncated);
    assert_eq!(parsed.safe_links, vec!["https://arxiv.org/pdf/2401.00001.pdf"]);
}

#[test]
fn citation_graph_identifies_communities_and_bridge_node() {
    let mut works = HashMap::new();
    let specs = [
        ("W1", vec!["W2", "W3"]),
        ("W2", vec!["W3"]),
        ("W3", vec!["W4"]),
        ("W4", vec!["W5"]),
        ("W5", vec!["W6", "W7"]),
        ("W6", vec!["W7"]),
        ("W7", vec![]),
    ];
    for (id, refs) in specs {
        let mut w = sample_work(id, &format!("Paper {id}"), "", 2023, 10);
        w.refs = refs.into_iter().map(String::from).collect();
        works.insert(id.to_string(), w);
    }
    let graph = build_citation_graph(
        &["W1".to_string(), "W5".to_string(), "W_MISSING".to_string()],
        &works,
        GraphBuildOptions { depth: 3, max_nodes: 20 },
    );
    assert_eq!(graph.missing_seeds, vec!["W_MISSING"]);
    assert_eq!(graph.nodes.len(), 7);
    assert!(graph.meta.community_count >= 2);
    assert_eq!(graph.meta.key_bridge_nodes.first().map(String::as_str), Some("W4"));
}

#[test]
fn provenance_tracks_kept_abstract_not_discarded_shorter_update() {
    let mut db = ResearchDb::open_in_memory().expect("mem db");
    let mut w_long = sample_work("W_PROV", "Provenance Test Paper", "10.1000/prov", 2024, 5);
    w_long.abstract_text = "A very detailed and comprehensive abstract from CrossRef that should be kept.".to_string();
    w_long.evidence_providers.abstract_provider = Some("crossref".to_string());
    db.upsert_works(&[w_long]).expect("upsert long");

    let mut w_short = sample_work("W_PROV", "Provenance Test Paper", "10.1000/prov", 2024, 5);
    w_short.abstract_text = "Short abstract.".to_string();
    w_short.evidence_providers.abstract_provider = Some("openalex".to_string());
    db.upsert_works(&[w_short]).expect("upsert short");

    let loaded = db.get_works(&["W_PROV".to_string()]).expect("get");
    assert_eq!(loaded[0].evidence_providers.abstract_provider.as_deref(), Some("crossref"));
}

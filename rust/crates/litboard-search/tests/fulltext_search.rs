//! 全文检索集成测试：验证西文断词、CJK 短词、多附件隔离、覆盖率、续读分页与 v8 SQLite 样本对拍。

use litboard_ocr::{OcrAttachmentIdentity, OcrIndexWriteback};
use litboard_search::{
    FulltextEntry, FulltextRangeOptions, FulltextSearchOptions, FulltextStore, MatchMode,
    MetadataCandidate, SharedFulltextStore, search_metadata,
};
use litboard_types::{AttachmentId, PaperId};
use rusqlite::Connection;

/// 向内存测试库插入文献与附件记录。
fn seed_paper(conn: &Connection, id: &str, deleted: bool, att_id: &str, kind: &str) {
    let del: Option<i64> = if deleted { Some(1700000000) } else { None };
    conn.execute(
        "INSERT OR REPLACE INTO papers(id, title, deleted_at, hash, data) VALUES(?1, ?1, ?2, 'h', '{}')",
        rusqlite::params![id, del],
    )
    .unwrap();
    conn.execute(
        "INSERT OR REPLACE INTO attachments(paper_id, id, kind, path) VALUES(?1, ?2, ?3, 'attachments/f.pdf')",
        rusqlite::params![id, att_id, kind],
    )
    .unwrap();
}

#[test]
fn fulltext_supports_hyphenation_cjk_short_words_isolation_coverage_and_range_resume() {
    let store = FulltextStore::open_in_memory().unwrap();
    seed_paper(store.connection(), "p1", false, "a1", "pdf");
    seed_paper(store.connection(), "p1", false, "a2", "epub");
    seed_paper(store.connection(), "p_del", true, "a_del", "pdf");

    store
        .put(&FulltextEntry {
            paper_id: "p1".into(),
            attachment_id: "a1".into(),
            fingerprint: "fp1".into(),
            method: "mupdf".into(),
            pages: vec![
                "Local-first archi-\ntecture enables offline speed.".into(),
                "第二页讨论中文 检索与图谱架构。".into(),
            ],
            updated_at: 1,
        })
        .unwrap();
    store
        .put(&FulltextEntry {
            paper_id: "p1".into(),
            attachment_id: "a2".into(),
            fingerprint: "fp2".into(),
            method: "snapshot".into(),
            pages: vec!["Supplementary appendix architecture only".into()],
            updated_at: 2,
        })
        .unwrap();
    store
        .put(&FulltextEntry {
            paper_id: "p_del".into(),
            attachment_id: "a_del".into(),
            fingerprint: "fp3".into(),
            method: "mupdf".into(),
            pages: vec!["architecture deleted".into()],
            updated_at: 3,
        })
        .unwrap();

    let hyp = store
        .search("architecture", FulltextSearchOptions::default())
        .unwrap();
    assert_eq!(hyp.hits.len(), 3);
    let p1_a1 = hyp
        .hits
        .iter()
        .find(|h| h.paper_id == "p1" && h.attachment_id == "a1")
        .unwrap();
    assert_eq!(p1_a1.pages, vec![0]);
    assert!(p1_a1.snippets[0].text.contains("⟪architecture⟫"));

    let cjk2 = store
        .search("检索", FulltextSearchOptions::default())
        .unwrap();
    assert_eq!(cjk2.hits.len(), 1);
    assert_eq!(cjk2.hits[0].pages, vec![1]);

    let word_miss = store
        .search(
            "arch",
            FulltextSearchOptions {
                match_mode: MatchMode::Word,
                ..Default::default()
            },
        )
        .unwrap();
    assert!(word_miss.hits.is_empty());

    // 全词匹配高亮片段不得吞掉两侧空格或标点
    let word_hit = store
        .search(
            "offline",
            FulltextSearchOptions {
                match_mode: MatchMode::Word,
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(word_hit.hits.len(), 1);
    assert!(word_hit.hits[0].snippets[0].text.contains("enables ⟪offline⟫ speed."));

    let isolated = store
        .search(
            "architecture",
            FulltextSearchOptions {
                attachment_id: Some("a2".into()),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(isolated.hits.len(), 1);
    assert_eq!(isolated.hits[0].attachment_id, "a2");

    let cov = store.coverage().unwrap();
    assert_eq!(cov.indexed, 1);
    assert_eq!(cov.attachments, 2);

    let long_page: String = (0..500)
        .map(|i| if i % 2 == 0 { '甲' } else { 'A' })
        .collect();
    store
        .put(&FulltextEntry {
            paper_id: "p1".into(),
            attachment_id: "a1".into(),
            fingerprint: "fp1b".into(),
            method: "mupdf".into(),
            pages: vec![long_page.clone(), "Second page".into()],
            updated_at: 4,
        })
        .unwrap();
    let part1 = store
        .get_range(
            "p1",
            "a1",
            FulltextRangeOptions {
                from: 1,
                to: 2,
                cap_chars: 220,
                from_char: 0,
                legacy_fallback: false,
            },
        )
        .unwrap()
        .unwrap();
    assert_eq!(part1.pages[0].char_offset, 0);
    assert_eq!(part1.pages[0].char_total, 500);
    assert!(part1.pages[0].text.ends_with("…[截断]"));
    assert_eq!(part1.pages[0].next_from_char, Some(220));
    assert_eq!(part1.pages[1].char_offset, 0);

    let part2 = store
        .get_range(
            "p1",
            "a1",
            FulltextRangeOptions {
                from: 1,
                to: 1,
                cap_chars: 300,
                from_char: 220,
                legacy_fallback: false,
            },
        )
        .unwrap()
        .unwrap();
    assert_eq!(part2.pages[0].char_offset, 220);
    assert_eq!(
        part2.pages[0].text,
        long_page.chars().skip(220).collect::<String>()
    );
    assert!(!part2.pages[0].truncated);
}

#[test]
fn reads_real_stage0_sqlite_v8_seed_fixture_and_ocr_writeback() {
    let seed = include_str!("../../../../docs/rust-migration/fixtures/sqlite-v8-seed.sql");
    let conn = Connection::open_in_memory().unwrap();
    conn.execute_batch(seed).unwrap();
    let store = FulltextStore::from_connection(conn, false);

    let res = store
        .search("中文", FulltextSearchOptions::default())
        .unwrap();
    assert_eq!(res.hits.len(), 1);
    assert_eq!(res.hits[0].paper_id, "p_active_1");
    assert_eq!(res.hits[0].attachment_id, "att_pdf_1");
    assert_eq!(res.hits[0].pages, vec![1]);

    let shared = SharedFulltextStore::new(store);
    let ocr_payload = litboard_ocr::OcrFulltextPayload::new(
        OcrAttachmentIdentity::new(
            PaperId::new("p_active_1").unwrap(),
            AttachmentId::new("att_ocr").unwrap(),
            "fp_ocr",
        ),
        vec!["扫描页一 OCR 文本".into()],
    );
    shared.write_ocr_fulltext(&ocr_payload).unwrap();
    shared.with_store(|s| {
        let hit = s
            .search("扫描", FulltextSearchOptions::default())
            .unwrap();
        assert_eq!(hit.hits.len(), 1);
        assert_eq!(hit.hits[0].attachment_id, "att_ocr");
    });

    let meta_hits = search_metadata(
        &[MetadataCandidate {
            paper_id: "p_active_1".into(),
            title: "Local-First Rust Architecture".into(),
            authors: vec!["张三".into()],
            venue: "JSC".into(),
            doi: "10.1000/test".into(),
            tags: vec!["Rust".into()],
            abstract_text: "Offline workspace".into(),
        }],
        "Rust 张三",
        10,
    );
    assert_eq!(meta_hits.len(), 1);
    assert!(meta_hits[0].score >= 80);
}

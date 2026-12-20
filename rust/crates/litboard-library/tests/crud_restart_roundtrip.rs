//! 维度 2：全实体 CRUD（文献、独立笔记、嵌套与环路目录、智能检索、标签色、多附件、PDF/EPUB 批注、关联与研究 ID）重启零漂移往返。

#![forbid(unsafe_code)]

use litboard_library::WorkspaceService;
use litboard_model::{
    FolderSnapshot, NoteSnapshot, PaperSnapshot, SavedSearchSnapshot, TagColorRecordSnapshot,
};
use serde_json::json;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static SEQ: AtomicU64 = AtomicU64::new(1);

/// 创建隔离临时测试根目录。
fn iso_root(tag: &str) -> (PathBuf, PathBuf, PathBuf) {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).expect("time").as_nanos();
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let root = std::env::temp_dir().join(format!("litboard-lib-crud-{tag}-{nanos}-{seq}"));
    let (cfg, lib) = (root.join("cfg"), root.join("lib"));
    fs::create_dir_all(&cfg).expect("cfg");
    fs::create_dir_all(&lib).expect("lib");
    (root, cfg, lib)
}

/// 构造多附件与 PDF/EPUB 批注 JSON 片段。
fn rich_media_json(id: &str) -> (serde_json::Value, serde_json::Value) {
    let atts = json!([
        {"id": format!("att_pdf_{id}"), "kind": "pdf", "fileName": "main.pdf", "path": "/data/main.pdf", "fingerprint": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", "addedAt": 1001},
        {"id": format!("att_epub_{id}"), "kind": "epub", "fileName": "main.epub", "path": "/data/main.epub", "fingerprint": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb", "addedAt": 1002}
    ]);
    let anns = json!([
        {"id": "ann_hl", "type": "highlight", "color": "#ffd400", "attachmentId": format!("att_pdf_{id}"), "tags": ["重点"], "text": "Key finding", "comment": "Checked", "position": {"pageIndex": 0, "rects": [[10.5, 20.0, 200.0, 34.5]]}, "createdAt": 1100, "updatedAt": 1101},
        {"id": "ann_ink", "type": "ink", "color": "#ab47bc", "attachmentId": format!("att_pdf_{id}"), "tags": [], "text": "", "comment": "Ink mark", "position": {"pageIndex": 1, "rects": [], "points": [[1.0, 2.0], [9.5, 8.5]]}, "createdAt": 1102, "updatedAt": 1102},
        {"id": "ann_cfi", "type": "highlight", "color": "#42a5f5", "attachmentId": format!("att_epub_{id}"), "tags": ["EPUB"], "text": "Reflow", "comment": "CFI", "position": {"pageIndex": null, "rects": [], "cfi": "epubcfi(/6/2!/4/2)", "textAnchor": {"exact": "Reflow", "prefix": "A ", "suffix": " B"}}, "createdAt": 1103, "updatedAt": 1104}
    ]);
    (atts, anns)
}

/// 构造含多附件、PDF/EPUB 批注、关联文献与研究 ID 的全字段文献。
fn rich_paper(id: &str, key: &str, folder_id: &str, related: &[&str]) -> PaperSnapshot {
    let (atts, anns) = rich_media_json(id);
    let mut obj = json!({
        "id": id, "key": key, "keyPinned": true, "entryType": "article",
        "title": format!("Full-Field Paper {id}"),
        "creators": [{"creatorType": "author", "family": "张三", "given": "", "name": ""}, {"creatorType": "author", "family": "Doe", "given": "Jane", "name": ""}],
        "date": "2025-08-12", "year": 2025, "venue": "SysCraft Journal",
        "volume": "7", "issue": "2", "pages": "101-125", "publisher": "CraftPress",
        "doi": format!("10.1000/{id}"), "abstract": "Full roundtrip verification.",
        "citations": 19, "rating": 5, "status": "reading",
        "bibtexExtra": {"grant": "NSFC-888"}, "sourceMeta": {"verified": true, "score": 99},
        "folderIds": [folder_id], "relatedIds": related, "researchIds": ["W998877", "local:cnki_01"], "tags": ["Rust", "SQLite"],
        "journalRank": {"abbr": "SCJ", "jcr": "Q1", "cas": "1区", "imf": 8.5, "jci": 2.1, "updatedAt": 1200},
        "journalRankCheckedAt": 1200, "addedAt": 1000, "updatedAt": 1300
    });
    obj.as_object_mut().expect("obj").insert("attachments".into(), atts);
    obj.as_object_mut().expect("obj").insert("pdfAnnotations".into(), anns);
    serde_json::from_value(obj).expect("rich paper")
}

/// 构造独立笔记（`paper_id` 为空串表示主题笔记）。
fn make_note(id: &str, paper_id: &str, title: &str, content: &str) -> NoteSnapshot {
    serde_json::from_value(json!({
        "id": id, "paperId": paper_id, "title": title, "content": content,
        "format": "markdown", "sourceMeta": {"origin": "test"},
        "assets": [{"fileName": "fig.png", "path": "/data/note-assets/fig.png", "cloudName": "fig.png", "cloudHash": "cc", "cloudSize": 512, "addedAt": 1400}],
        "createdAt": 1400, "updatedAt": 1500, "deletedAt": null
    }))
    .expect("note")
}

/// 灌入全实体（三级目录 + 三节点环路 + 文献 + 笔记 + 检索 + 标签色）。
fn seed_all_entities(svc: &mut WorkspaceService) {
    for (id, name, parent, idx) in [
        ("f_root", "根研究", "", 0), ("f_mid", "存储引擎", "f_root", 1), ("f_leaf", "SQLite 持久化", "f_mid", 2),
        ("cyc_a", "环A", "cyc_c", 3), ("cyc_b", "环B", "cyc_a", 4), ("cyc_c", "环C", "cyc_b", 5),
    ] {
        svc.upsert_folder(FolderSnapshot {
            id: id.into(), name: name.into(), parent_id: parent.into(), sort_index: idx, updated_at: 1600, deleted_at: None,
        });
    }
    svc.upsert_paper(rich_paper("p_1", "zhang2025full", "f_leaf", &["p_1", "p_other"]));
    svc.upsert_paper(rich_paper("p_other", "other2025", "f_root", &["p_1"]));
    svc.upsert_note(make_note("n_linked", "p_1", "精读", "文献关联笔记正文"));
    svc.upsert_note(make_note("n_topic", "", "主题综述", "独立主题笔记正文"));
    svc.upsert_saved_search(SavedSearchSnapshot {
        id: "ss_1".into(), name: "Rust 高分".into(), query: "tag:Rust".into(),
        ast: r#"{"version":1,"type":"field","field":"tag","value":"Rust"}"#.into(),
        sort_index: 0, updated_at: 1700, deleted_at: None,
    });
    svc.set_tag_color(TagColorRecordSnapshot {
        tag: "Rust".into(), color: "#E65100".into(), updated_at: 1700, deleted_at: None,
    });
}

#[test]
fn full_entity_crud_and_cycle_breaking_roundtrip_without_field_drift() {
    let (root, cfg, lib) = iso_root("full-roundtrip");
    let mut svc = WorkspaceService::open(&cfg, &lib).expect("open");
    seed_all_entities(&mut svc);
    let cyc_parents: Vec<&str> = ["cyc_a", "cyc_b", "cyc_c"]
        .iter()
        .map(|id| svc.workspace().folders.iter().find(|f| f.id == *id).unwrap().parent_id.as_str())
        .collect();
    assert!(cyc_parents.contains(&""), "三节点环路必须破环: {cyc_parents:?}");
    assert!(svc.save_incremental().expect("save all").conflicts.is_empty());
    let expected = svc.workspace().clone();
    drop(svc);

    let reopened = WorkspaceService::open(&cfg, &lib).expect("reopen");
    let actual = reopened.workspace();
    assert_eq!((&actual.folders, &actual.notes), (&expected.folders, &expected.notes));
    assert_eq!((&actual.saved_searches, &actual.tag_colors), (&expected.saved_searches, &expected.tag_colors));
    let p1 = actual.papers.iter().find(|p| p.id.as_str() == "p_1").expect("p_1");
    let e1 = expected.papers.iter().find(|p| p.id.as_str() == "p_1").expect("e_1");
    assert_eq!(p1, e1, "文献全字段重启往返不得漂移");
    assert_eq!((&p1.related_ids, &p1.research_ids), (&vec!["p_other".to_owned()], &vec!["W998877".to_owned(), "local:cnki_01".to_owned()]));
    assert_eq!((p1.attachments.len(), p1.pdf_annotations.len(), p1.notes.as_str()), (2, 3, "文献关联笔记正文"));
    drop(reopened);
    let _ = fs::remove_dir_all(&root);
}

/// 灌入含下划线 ID 的两篇文献与阅读位置供级联删除验证。
fn seed_wildcard_pair(svc: &mut WorkspaceService) {
    svc.upsert_folder(FolderSnapshot { id: "f_1".into(), name: "目录1".into(), parent_id: String::new(), sort_index: 0, updated_at: 1000, deleted_at: None });
    svc.upsert_paper(rich_paper("p_1", "k1", "f_1", &[]));
    svc.upsert_paper(rich_paper("pX1", "k2", "f_1", &[]));
    svc.upsert_note(make_note("n_p1", "p_1", "附属笔记", "将随硬删清除"));
    svc.upsert_note(make_note("n_free", "", "主题笔记", "不可误删"));
    svc.save_incremental().expect("initial save");
    svc.set_read_position("readpos:p_1:att_pdf_p_1", &json!({"page": 2})).expect("rp p_1");
    svc.set_read_position("readpos:pX1:att_pdf_pX1", &json!({"page": 9})).expect("rp pX1");
    svc.set_read_position("readpos:epub:pX1:att_epub_pX1", &json!({"cfi": "c"})).expect("rp epub");
}

#[test]
fn soft_delete_trash_restore_and_permanent_delete_respect_wildcard_ids() {
    let (root, cfg, lib) = iso_root("trash-cascade");
    let mut svc = WorkspaceService::open(&cfg, &lib).expect("open");
    seed_wildcard_pair(&mut svc);
    assert!(svc.soft_delete_paper("p_1", 2000));
    svc.save_incremental().expect("save soft delete");
    drop(svc);

    let mut svc = WorkspaceService::open(&cfg, &lib).expect("reopen trash");
    assert_eq!(svc.search("Full-Field").len(), 1);
    let mut restored = svc.workspace().papers.iter().find(|p| p.id.as_str() == "p_1").unwrap().clone();
    assert_eq!(restored.deleted_at, Some(2000));
    (restored.deleted_at, restored.updated_at) = (None, 2100);
    svc.upsert_paper(restored);
    svc.save_incremental().expect("save restore");
    drop(svc);

    let mut svc = WorkspaceService::open(&cfg, &lib).expect("reopen restored");
    assert_eq!(svc.search("Full-Field").len(), 2);
    svc.permanent_delete_paper("p_1").expect("hard delete p_1");
    drop(svc);

    let fin = WorkspaceService::open(&cfg, &lib).expect("reopen final");
    assert_eq!((fin.workspace().papers.len(), fin.workspace().notes.len(), fin.workspace().notes[0].id.as_str()), (1, 1, "n_free"));
    assert!(fin.get_read_position("readpos:p_1:att_pdf_p_1").expect("rp1").is_none());
    assert_eq!(fin.get_read_position("readpos:pX1:att_pdf_pX1").expect("rpx"), Some(json!({"page": 9})));
    assert_eq!(fin.get_read_position("readpos:epub:pX1:att_epub_pX1").expect("rpe"), Some(json!({"cfi": "c"})));
    drop(fin);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn partial_conflict_advances_non_conflicting_baseline_without_self_conflict() {
    let (root, cfg, lib) = iso_root("partial-base");
    let mut svc_a = WorkspaceService::open(&cfg, &lib).expect("open a");
    svc_a.upsert_paper(rich_paper("p1", "k1", "", &[]));
    svc_a.upsert_paper(rich_paper("p2", "k2", "", &[]));
    svc_a.save_incremental().expect("seed");
    let mut svc_b = WorkspaceService::open(&cfg, &lib).expect("open b");

    let mut b_p1 = svc_b.workspace().papers[0].clone();
    b_p1.title = "B Title".into();
    svc_b.upsert_paper(b_p1);
    svc_b.save_incremental().expect("save b");

    let (mut a_p1, mut a_p2) = (svc_a.workspace().papers[0].clone(), svc_a.workspace().papers[1].clone());
    (a_p1.title, a_p2.title) = ("A Conflict".into(), "A P2 First".into());
    svc_a.upsert_paper(a_p1);
    svc_a.upsert_paper(a_p2.clone());
    let rcpt1 = svc_a.save_incremental().expect("partial conflict");
    assert_eq!((rcpt1.error_code(), rcpt1.papers_written), (Some("LITBOARD_CONFLICT"), 1));

    a_p2.title = "A P2 Second".into();
    svc_a.upsert_paper(a_p2);
    let rcpt2 = svc_a.save_incremental().expect("second save");
    assert_eq!((rcpt2.papers_written, rcpt2.conflicts.len()), (1, 1));
    drop((svc_a, svc_b));
    let _ = fs::remove_dir_all(&root);
}

//! 文献库服务集成测试：50k 增量保存重启、Windows 安全快照恢复、重复导入防 ID 碰撞与旧 JSON 兼容。

use litboard_library::WorkspaceService;
use litboard_model::{PaperSnapshot, WorkspaceSnapshot};
use litboard_types::PaperId;
use std::collections::BTreeMap;
use std::fs;
use std::time::{SystemTime, UNIX_EPOCH};

#[test]
fn incremental_save_conflict_detection_undo_and_50k_restart_cycle() {
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).expect("time").as_nanos();
    let root = std::env::temp_dir().join(format!("litboard-lib-50k-{stamp}"));
    let cfg = root.join("cfg");
    let lib_dir = root.join("lib");

    let mut papers = Vec::with_capacity(50_000);
    for i in 0..50_000_usize {
        let id = PaperId::new(format!("p_{i:05}")).expect("id");
        let mut p: PaperSnapshot = serde_json::from_value(serde_json::json!({
            "id": id.as_str(), "key": format!("k{i:05}"), "title": format!("Paper {i:05}"),
            "year": 2020 + (i % 6) as i64, "tags": [if i == 42000 { "Target50k" } else { "Bulk" }],
            "addedAt": 1700000000000_i64 + i as i64, "updatedAt": 1700000000000_i64 + i as i64
        }))
        .expect("paper");
        p.status = "unread".into();
        papers.push(p);
    }
    let mut svc = WorkspaceService::open(&cfg, &lib_dir).expect("open");
    svc.replace_all(WorkspaceSnapshot {
        papers, notes: vec![], folders: vec![], saved_searches: vec![],
        tag_colors: BTreeMap::new(), tag_color_records: vec![],
    })
    .expect("seed 50k");
    drop(svc);

    let mut svc = WorkspaceService::open(&cfg, &lib_dir).expect("reopen 50k");
    assert_eq!(svc.workspace().papers.len(), 50_000);
    let hits = svc.search("tag:Target50k");
    assert_eq!(hits.len(), 1);
    let mut edited = hits[0].clone();
    edited.title = "Edited Target 42000".into();
    svc.upsert_paper(edited);
    assert!(svc.undo());
    assert!(svc.redo());
    let rcpt = svc.save_incremental().expect("incremental save");
    assert_eq!(rcpt.papers_written, 1);
    assert!(rcpt.conflicts.is_empty());
    svc.set_read_position("readpos:p_42000:att1", &serde_json::json!({"page": 7}))
        .expect("readpos");
    drop(svc);

    let reopened = WorkspaceService::open(&cfg, &lib_dir).expect("verify restart");
    assert_eq!(reopened.search("tag:Target50k")[0].title, "Edited Target 42000");
    assert_eq!(
        reopened.get_read_position("readpos:p_42000:att1").expect("rp"),
        Some(serde_json::json!({"page": 7}))
    );
    drop(reopened);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn repeated_imports_legacy_json_and_live_backup_restore_work_cleanly() {
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).expect("time").as_nanos();
    let root = std::env::temp_dir().join(format!("litboard-lib-reg-{stamp}"));
    let cfg = root.join("cfg");
    let lib_dir = root.join("lib");
    let bak = root.join("backups");

    let mut svc = WorkspaceService::open(&cfg, &lib_dir).expect("open");
    // 1. 连续两次 BibTeX 导入不得发生 PaperId 碰撞
    let s1 = svc.import_bibtex_text(r#"@article{a2024, title={First Unique Paper}, year={2024}}"#);
    let s2 = svc.import_bibtex_text(r#"@article{b2025, title={Second Unique Paper}, year={2025}}"#);
    assert_eq!((s1.added, s2.added), (1, 1));
    assert_eq!(svc.workspace().papers.len(), 2);
    assert_ne!(svc.workspace().papers[0].id, svc.workspace().papers[1].id);
    svc.save_incremental().expect("save both");

    // 2. 活跃连接下创建快照 -> 修改 -> 恢复快照（验证 Windows 文件锁释放与 WAL 保留）
    let manifest = svc.create_backup(&bak, 5).expect("backup");
    let mut modified = svc.workspace().papers[0].clone();
    modified.title = "Mutated After Backup".into();
    svc.upsert_paper(modified);
    svc.save_incremental().expect("save mutated");
    svc.restore_backup(&bak, &manifest.snapshot_id).expect("live restore");
    assert_eq!(svc.workspace().papers[0].title, "First Unique Paper");

    // 3. 缺少新字段的旧版 JSON 备份可解析且保留 legacy tagColors
    let legacy = r##"{"papers":[{"id":"p_old","title":"Legacy Backup Paper"}],"tagColors":{"ML":"#ff0000"}}"##;
    let res = svc.import_json_text(legacy).expect("legacy json");
    assert!(res.replaced_workspace);
    assert_eq!(svc.workspace().tag_colors.get("ML").map(String::as_str), Some("#ff0000"));
    assert_eq!(svc.workspace().tag_color_records.len(), 1);

    drop(svc);
    let _ = fs::remove_dir_all(&root);
}

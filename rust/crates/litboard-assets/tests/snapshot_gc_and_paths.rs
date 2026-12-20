//! 维度 4（低层资产层）：热库 WAL/SHM `.corrupt-*` 归档恢复、内容寻址去重、同名资产防覆盖与孤儿对象 GC。

#![forbid(unsafe_code)]

use litboard_assets::{
    MANAGED_CONFIG_DIRS, create_snapshot, is_managed_config_path, list_snapshots,
    move_managed_dirs, rebase_workspace_paths, restore_snapshot, sha256_file, verify_snapshot,
};
use litboard_db::LibraryDb;
use litboard_model::{PaperSnapshot, WorkspaceSnapshot};
use serde_json::json;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static SEQ: AtomicU64 = AtomicU64::new(1);

/// 创建隔离临时测试目录。
fn iso_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).expect("time").as_nanos();
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("litboard-assets-deep-{tag}-{nanos}-{seq}"));
    fs::create_dir_all(&dir).expect("mkdir");
    dir
}

/// 统计对象仓 `objects/` 下的全部文件数量。
fn count_objects(backup_root: &Path) -> usize {
    let mut n = 0;
    if let Ok(buckets) = fs::read_dir(backup_root.join("objects")) {
        for b in buckets.flatten() {
            if let Ok(files) = fs::read_dir(b.path()) {
                n += files.flatten().filter(|f| f.path().is_file()).count();
            }
        }
    }
    n
}

/// 构造含单个 PDF 附件的文献。
fn paper_with_pdf(id: &str, att_id: &str, name: &str, path: &Path) -> PaperSnapshot {
    serde_json::from_value(json!({
        "id": id, "title": format!("Paper {id}"), "pdfPath": path.to_string_lossy(),
        "attachments": [{"id": att_id, "kind": "pdf", "fileName": name, "path": path.to_string_lossy(), "addedAt": 1000}]
    }))
    .expect("paper")
}

/// 写入包含去重与同名冲突样本的 4 份附件文件。
fn write_sample_pdfs(cfg: &Path) -> (PathBuf, PathBuf, PathBuf, PathBuf) {
    let att = cfg.join("attachments");
    fs::create_dir_all(&att).expect("mkdir");
    let (d1, d2, c1, c2) = (att.join("dup1.pdf"), att.join("dup2.pdf"), att.join("s_a.pdf"), att.join("s_b.pdf"));
    fs::write(&d1, b"%PDF-identical-payload").expect("w1");
    fs::write(&d2, b"%PDF-identical-payload").expect("w2");
    fs::write(&c1, b"%PDF-collision-ONE").expect("w3");
    fs::write(&c2, b"%PDF-collision-TWO").expect("w4");
    (d1, d2, c1, c2)
}

/// 校验恢复目标目录同步归档了主库、`-wal` 与 `-shm` 为 `.corrupt-*`。
fn assert_corrupt_trio_archived(target_lib: &Path) {
    let names: Vec<String> = fs::read_dir(target_lib).expect("rd").flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    assert!(names.iter().any(|n| n.starts_with("litboard.sqlite.corrupt-") && !n.ends_with("-wal") && !n.ends_with("-shm")));
    assert!(names.iter().any(|n| n.starts_with("litboard.sqlite.corrupt-") && n.ends_with("-wal")));
    assert!(names.iter().any(|n| n.starts_with("litboard.sqlite.corrupt-") && n.ends_with("-shm")));
}

/// 验证恢复含同名异哈希资产与 WAL/SHM 归档的快照完整性。
fn verify_restore_and_collision_assets(bak: &Path, snap_id: &str, root: &Path, h1: &str, h2: &str) {
    let (t_lib, t_cfg) = (root.join("target-lib"), root.join("target-cfg"));
    fs::create_dir_all(&t_lib).expect("mkdir");
    for s in ["", "-wal", "-shm"] {
        fs::write(t_lib.join(format!("litboard.sqlite{s}")), b"old").expect("old");
    }
    restore_snapshot(bak, snap_id, &t_lib, &t_cfg).expect("restore");
    assert_corrupt_trio_archived(&t_lib);
    let hashes: Vec<String> = fs::read_dir(t_cfg.join("restored-assets").join(snap_id))
        .expect("rd").flatten().map(|e| sha256_file(&e.path()).unwrap().0).collect();
    assert_eq!(hashes.len(), 2);
    assert!(hashes.contains(&h1.to_owned()) && hashes.contains(&h2.to_owned()));
}

#[test]
fn content_dedupe_rapid_snapshots_orphan_gc_and_wal_archive_restore() {
    let root = iso_dir("dedupe-gc");
    let (cfg, lib_dir, bak) = (root.join("cfg"), root.join("lib"), root.join("backups"));
    let (d1, d2, c1, c2) = write_sample_pdfs(&cfg);
    let (h_dup, h1, h2) = (sha256_file(&d1).unwrap().0, sha256_file(&c1).unwrap().0, sha256_file(&c2).unwrap().0);

    let mut db = LibraryDb::open(&lib_dir).expect("open");
    db.replace_state(WorkspaceSnapshot {
        papers: vec![paper_with_pdf("p1", "a1", "dup1.pdf", &d1), paper_with_pdf("p2", "a2", "dup2.pdf", &d2), paper_with_pdf("p3", "a3", "shared.pdf", &c1), paper_with_pdf("p4", "a4", "shared.pdf", &c2)],
        notes: vec![], folders: vec![], saved_searches: vec![], tag_colors: BTreeMap::new(), tag_color_records: vec![],
    }).expect("seed");
    let (s1, s2) = (create_snapshot(&db, &bak, 5).expect("s1"), create_snapshot(&db, &bak, 5).expect("s2"));
    assert_ne!(s1.snapshot_id, s2.snapshot_id);
    assert_eq!(count_objects(&bak), 3, "同内容附件应去重为 3 个对象");
    verify_snapshot(&bak, &s1.snapshot_id).expect("verify");

    db.replace_state(WorkspaceSnapshot {
        papers: vec![paper_with_pdf("p3", "a3", "shared.pdf", &c1), paper_with_pdf("p4", "a4", "shared.pdf", &c2)],
        notes: vec![], folders: vec![], saved_searches: vec![], tag_colors: BTreeMap::new(), tag_color_records: vec![],
    }).expect("shrink");
    let (_s3, s4) = (create_snapshot(&db, &bak, 2).expect("s3"), create_snapshot(&db, &bak, 2).expect("s4"));
    assert_eq!((list_snapshots(&bak).unwrap().len(), count_objects(&bak)), (2, 2));
    assert!(!bak.join("objects").join(&h_dup[..2]).join(&h_dup).exists());

    verify_restore_and_collision_assets(&bak, &s4.snapshot_id, &root, &h1, &h2);
    drop(db);
    let _ = fs::remove_dir_all(&root);
}

/// 构造含 4 类受管路径与 1 条外部路径的工作区快照。
fn sample_managed_ws(from_cfg: &Path, external: &Path) -> WorkspaceSnapshot {
    let att = from_cfg.join("attachments").join("probe.txt");
    let img = from_cfg.join("annotation-images").join("probe.txt");
    let nimg = from_cfg.join("note-assets").join("probe.txt");
    serde_json::from_value(json!({
        "papers": [{
            "id": "p1", "title": "Move", "pdfPath": att.to_string_lossy(),
            "attachments": [
                {"id": "a1", "kind": "pdf", "fileName": "probe.txt", "path": att.to_string_lossy(), "addedAt": 1},
                {"id": "a2", "kind": "pdf", "fileName": "ext.pdf", "path": external.to_string_lossy(), "addedAt": 2}
            ],
            "pdfAnnotations": [{"id": "ann1", "type": "snapshot", "color": "#fff", "attachmentId": "a1", "position": {"pageIndex": 0, "rects": []}, "imagePath": img.to_string_lossy(), "createdAt": 1, "updatedAt": 1}]
        }],
        "notes": [{"id": "n1", "paperId": "p1", "title": "N", "content": "c", "assets": [{"fileName": "probe.txt", "path": nimg.to_string_lossy(), "addedAt": 1}], "createdAt": 1, "updatedAt": 1}]
    })).expect("ws")
}

#[test]
fn managed_config_dirs_move_rebase_and_reject_self_overlap() {
    let root = iso_dir("move-dirs");
    let (from_cfg, to_cfg, external) = (root.join("from-cfg"), root.join("to-cfg"), root.join("ext.pdf"));
    for d in MANAGED_CONFIG_DIRS {
        let dir = from_cfg.join(d);
        fs::create_dir_all(&dir).expect("mkdir");
        fs::write(dir.join("probe.txt"), d.as_bytes()).expect("probe");
    }
    assert!(is_managed_config_path(&from_cfg.join("attachments/probe.txt").to_string_lossy(), &from_cfg));
    assert!(!is_managed_config_path(&external.to_string_lossy(), &from_cfg));
    assert!(move_managed_dirs(&from_cfg, &from_cfg.join("attachments/nested")).is_err());

    let mut ws = sample_managed_ws(&from_cfg, &external);
    assert_eq!(move_managed_dirs(&from_cfg, &to_cfg).expect("move").len(), MANAGED_CONFIG_DIRS.len());
    for d in MANAGED_CONFIG_DIRS {
        assert!(!from_cfg.join(d).exists() && fs::read(to_cfg.join(d).join("probe.txt")).unwrap() == d.as_bytes());
    }
    assert_eq!(rebase_workspace_paths(&mut ws, &from_cfg, &to_cfg), 4);
    assert_eq!(ws.papers[0].attachments[1].path, external.to_string_lossy());
    let _ = fs::remove_dir_all(&root);
}

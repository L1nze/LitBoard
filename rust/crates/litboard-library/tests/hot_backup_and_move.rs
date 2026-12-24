//! 维度 4（高层工作区服务）：Windows 热库快照备份、破坏性篡改后热恢复、受损快照拒恢保活与受管配置目录搬移重启持久化。

#![forbid(unsafe_code)]

use litboard_assets::sha256_file;
use litboard_library::WorkspaceService;
use litboard_model::PaperSnapshot;
use serde_json::json;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static SEQ: AtomicU64 = AtomicU64::new(1);

/// 创建隔离临时测试目录。
fn iso_root(tag: &str) -> (PathBuf, PathBuf, PathBuf, PathBuf) {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).expect("time").as_nanos();
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let root = std::env::temp_dir().join(format!("litboard-lib-hotbak-{tag}-{nanos}-{seq}"));
    let (cfg, lib, bak) = (root.join("cfg"), root.join("lib"), root.join("backups"));
    fs::create_dir_all(cfg.join("attachments")).expect("cfg");
    fs::create_dir_all(&lib).expect("lib");
    (root, cfg, lib, bak)
}

/// 构造含附件的文献。
fn paper_with_file(id: &str, title: &str, path: &Path) -> PaperSnapshot {
    serde_json::from_value(json!({
        "id": id, "key": id, "title": title, "year": 2025,
        "pdfPath": path.to_string_lossy(),
        "attachments": [{
            "id": format!("att_{id}"), "kind": "pdf",
            "fileName": path.file_name().unwrap().to_string_lossy(),
            "path": path.to_string_lossy(), "addedAt": 1000
        }],
        "addedAt": 1000, "updatedAt": 1000
    }))
    .expect("paper")
}

/// 制造破坏性修改与永久删除，模拟误操作场景。
fn apply_destructive_mutations(svc: &mut WorkspaceService) {
    let mut mut_p1 = svc.workspace().papers[0].clone();
    mut_p1.title = "CORRUPTED BY ACCIDENT".into();
    svc.upsert_paper(mut_p1);
    svc.save_incremental().expect("save corrupted");
    svc.permanent_delete_paper("p2").expect("hard delete p2");
    assert_eq!(svc.workspace().papers.len(), 1);
}

#[test]
fn windows_live_backup_destructive_edit_restore_and_tampered_snapshot_guard() {
    let (root, cfg, lib, bak) = iso_root("live-restore");
    let (pdf1, pdf2) = (cfg.join("attachments").join("alpha.pdf"), cfg.join("attachments").join("beta.pdf"));
    fs::write(&pdf1, b"%PDF-1.7 alpha-checksum-body").expect("w1");
    fs::write(&pdf2, b"%PDF-1.7 beta-checksum-body").expect("w2");
    let (sha1, sha2) = (sha256_file(&pdf1).expect("s1").0, sha256_file(&pdf2).expect("s2").0);

    let mut svc = WorkspaceService::open(&cfg, &lib).expect("open live");
    svc.upsert_paper(paper_with_file("p1", "Original Alpha", &pdf1));
    svc.upsert_paper(paper_with_file("p2", "Original Beta", &pdf2));
    svc.save_incremental().expect("save");

    let snap = svc.create_backup(&bak, 5).expect("live create_backup");
    apply_destructive_mutations(&mut svc);
    svc.restore_backup(&bak, &snap.snapshot_id).expect("live restore_backup");

    assert_eq!(svc.workspace().papers.len(), 2);
    assert_eq!(svc.workspace().papers.iter().find(|p| p.id.as_str() == "p1").unwrap().title, "Original Alpha");
    let archived = fs::read_dir(&lib).expect("rd").flatten()
        .any(|e| e.file_name().to_string_lossy().starts_with("litboard.sqlite.corrupt-"));
    assert!(archived, "原热库应归档为 .corrupt-*");
    let restored_dir = cfg.join("restored-assets").join(&snap.snapshot_id);
    assert_eq!((sha256_file(&restored_dir.join("alpha.pdf")).expect("r1").0, sha256_file(&restored_dir.join("beta.pdf")).expect("r2").0), (sha1, sha2));

    // 篡改快照后恢复必须拒绝且原服务句柄保持可用
    fs::write(bak.join("snapshots").join(&snap.snapshot_id).join("library.sqlite.gz"), b"tampered").expect("tamper");
    assert!(svc.restore_backup(&bak, &snap.snapshot_id).expect_err("tampered").contains("sha256 mismatch"));
    assert_eq!(svc.workspace().papers.len(), 2);
    drop(svc);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn move_config_dir_persists_rebased_paths_across_restart() {
    let (root, cfg, lib, _bak) = iso_root("move-persist");
    let pdf = cfg.join("attachments").join("moved.pdf");
    fs::write(&pdf, b"%PDF-1.7 move-persist").expect("w");

    let mut svc = WorkspaceService::open(&cfg, &lib).expect("open");
    svc.upsert_paper(paper_with_file("p_mv", "Movable Paper", &pdf));
    svc.save_incremental().expect("save");

    let next_cfg = root.join("next-cfg");
    assert!(svc.move_config_dir(&next_cfg).expect("move config dir") >= 2);
    drop(svc);

    let reopened = WorkspaceService::open(&next_cfg, &lib).expect("reopen after move");
    let expected = next_cfg.join("attachments").join("moved.pdf").to_string_lossy().into_owned();
    assert_eq!(reopened.workspace().papers[0].pdf_path, expected);
    assert_eq!(reopened.workspace().papers[0].attachments[0].path, expected);
    assert!(Path::new(&expected).is_file() && !pdf.exists());
    drop(reopened);
    let _ = fs::remove_dir_all(&root);
}

/// 搬移配置时停用旧索引，既不打开它也不带走或删除它。
#[test]
fn catalog_move_leaves_retired_cache_at_the_source() {
    for mode in 0..3 {
        let (root, cfg, lib, _) = iso_root("no-vector");
        let src = cfg.join("research");
        let target = root.join("target");
        fs::create_dir_all(&src).unwrap();
        let names = ["vec.db", "vec.db-wal", "vec.db-shm", "vec.db-journal"];
        for name in names { fs::write(src.join(name), name).unwrap(); }
        fs::write(src.join("sample.json"), b"research data").unwrap();
        match mode {
            0 => { WorkspaceService::open(&cfg, &lib).unwrap().move_config_dir(&target).unwrap(); }
            1 => { WorkspaceService::move_unbound_config(&cfg, &target, &lib).unwrap(); }
            _ => { litboard_assets::move_managed_dirs(&cfg, &target).unwrap(); }
        }
        for name in names {
            assert_eq!(fs::read_to_string(src.join(name)).unwrap(), name);
            assert!(!target.join("research").join(name).exists());
        }
        assert_eq!(fs::read(target.join("research/sample.json")).unwrap(), b"research data");
        fs::remove_dir_all(root).unwrap();
    }
}

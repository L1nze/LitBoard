use super::*;
use litboard_library::WorkspaceService;
use litboard_model::PaperSnapshot;
use serde_json::json;

/// 构造受管附件，并将路径登记至测试文献。
fn add_file(
    svc: &mut WorkspaceService,
    root: &Path,
    relative: &str,
    body: &[u8],
    id: &str,
) -> PathBuf {
    let path = root.join(relative);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, body).unwrap();
    let paper: PaperSnapshot = serde_json::from_value(json!({
        "id":id,"key":id,"title":id,"pdfPath":path,
        "attachments":[{"id":format!("att_{id}"),"kind":"pdf","path":path,"addedAt":1}],
        "addedAt":1,"updatedAt":1
    }))
    .unwrap();
    svc.upsert_paper(paper);
    path
}

/// 验证同目录合并时源库保留，热调研库与受管附件均完成搬移。
#[test]
fn merge_split_roots_keeps_sources_and_moves_live_research_and_managed_attachments() {
    let (temp, cfg, lib) = roots();
    drop(old_db(&cfg.join("research"), "legacy"));
    prepare(&cfg, &lib).unwrap();
    let writer = old_db(&lib, "wal");
    assert!(lib.join("research.db-wal").is_file());
    let mut svc = WorkspaceService::open(&cfg, &lib).unwrap();
    let paths = [
        (&cfg, "attachments/shared.pdf", "cfg"),
        (&lib, "attachments/shared.pdf", "lib"),
        (&lib, "bridge_pdfs/bridge.pdf", "bridge"),
        (&lib, "pdfs/sub/download.pdf", "pdf"),
        (&cfg, "open-access-pdf/local.pdf", "oa"),
    ];
    for (root, rel, id) in paths {
        add_file(&mut svc, root, rel, b"same fixture", id);
    }
    let cache = cfg.join("research/.AI-CACHE");
    fs::create_dir(&cache).unwrap();
    fs::write(cache.join("research.db"), b"cache").unwrap();
    fs::write(cfg.join("research/vec.db"), b"vector").unwrap();
    fs::write(lib.join("vec.db"), b"root vector").unwrap();
    let next = temp.path().join("unified");
    svc.move_data_dirs_with(&next, &next, || Ok(())).unwrap();
    assert_merged(&svc, &next, &paths);
    assert_research_merged(&cfg, &lib, &next, &cache);
    prepare(&next, &next).unwrap();
    prepare(&cfg, &next).unwrap();
    drop(writer);
}

/// 校验新旧调研库内容、归属记录及排除的缓存文件。
fn assert_research_merged(cfg: &Path, lib: &Path, next: &Path, cache: &Path) {
    assert_eq!(ids(next), ["legacy", "wal"]);
    assert_eq!(ids(lib), ["legacy", "wal"]);
    assert_eq!(ids(&cfg.join("research")), ["legacy"]);
    assert!(next.join(RESEARCH_MIGRATION_RECORD).is_file());
    assert!(!next.join("research/research.db").exists());
    assert!(!next.join("research/vec.db").exists());
    assert!(!next.join("research/.AI-CACHE").exists());
    assert!(!next.join("vec.db").exists());
    assert_eq!(fs::read(cache.join("research.db")).unwrap(), b"cache");
}

/// 校验重写后的附件路径及新旧文件内容。
fn assert_merged(svc: &WorkspaceService, next: &Path, paths: &[(&PathBuf, &str, &str)]) {
    for (root, rel, id) in paths {
        let paper = svc
            .workspace()
            .papers
            .iter()
            .find(|p| p.id.as_str() == *id)
            .unwrap();
        let target = next.join(rel);
        assert_eq!(Path::new(&paper.pdf_path), target);
        assert_eq!(Path::new(&paper.attachments[0].path), target);
        assert_eq!(fs::read(&target).unwrap(), b"same fixture");
        assert_eq!(fs::read(root.join(rel)).unwrap(), b"same fixture");
    }
}

/// 验证同名冲突、取消及非空目标均不损坏来源。
#[test]
fn combined_move_rolls_back_collision_and_cancel_without_touching_originals() {
    let (temp, cfg, lib) = roots();
    let _writer = old_db(&lib, "live");
    let mut svc = WorkspaceService::open(&cfg, &lib).unwrap();
    let left = add_file(&mut svc, &cfg, "attachments/conflict.pdf", b"left", "left");
    let right = add_file(
        &mut svc,
        &lib,
        "attachments/conflict.pdf",
        b"right",
        "right",
    );
    let next = temp.path().join("unified");
    let err = svc
        .move_data_dirs_with(&next, &next, || panic!("冲突后不应提交定位文件"))
        .unwrap_err();
    assert!(err.contains("冲突"));
    assert_eq!(fs::read(&left).unwrap(), b"left");
    assert_eq!(fs::read(&right).unwrap(), b"right");
    assert_eq!(fs::read_dir(&next).unwrap().count(), 0);
    assert_cancelled_move(&mut svc, &lib, &next, &left, &right);
    fs::write(next.join("research.db"), b"foreign").unwrap();
    assert!(svc.move_data_dirs_with(&next, &next, || Ok(())).is_err());
    assert_eq!(fs::read(next.join("research.db")).unwrap(), b"foreign");
}

/// 同名内容一致后模拟取消，校验目录和文献路径回滚。
fn assert_cancelled_move(
    svc: &mut WorkspaceService,
    lib: &Path,
    next: &Path,
    left: &Path,
    right: &Path,
) {
    fs::write(right, b"left").unwrap();
    let err = svc
        .move_data_dirs_with(next, next, || Err("取消".into()))
        .unwrap_err();
    assert_eq!(err, "取消");
    assert_eq!(fs::read_dir(next).unwrap().count(), 0);
    assert_eq!(ids(lib), ["live"]);
    let paper = svc
        .workspace()
        .papers
        .iter()
        .find(|p| p.id.as_str() == "left")
        .unwrap();
    assert_eq!(Path::new(&paper.pdf_path), left);
}

/// 迁移归属冲突未处理前禁止搬移文献库。
#[test]
fn move_requires_legacy_conflict_to_be_resolved_first() {
    let (temp, cfg, lib) = roots();
    drop(old_db(&cfg.join("research"), "legacy"));
    drop(old_db(&lib, "different"));
    let mut svc = WorkspaceService::open(&cfg, &lib).unwrap();
    let next = temp.path().join("unified");
    let err = svc
        .move_data_dirs_with(&next, &next, || Ok(()))
        .unwrap_err();
    assert!(err.contains("冲突"));
    assert!(!next.exists());
    assert_eq!(ids(&cfg.join("research")), ["legacy"]);
    assert_eq!(ids(&lib), ["different"]);
}

/// 单独搬移配置时，根库与文献库专有附件仍留在原位置。
#[test]
fn config_only_move_does_not_move_root_catalog_or_library_only_assets() {
    let (temp, cfg, lib) = roots();
    drop(old_db(&cfg.join("research"), "legacy"));
    prepare(&cfg, &lib).unwrap();
    let _writer = old_db(&lib, "current");
    let mut svc = WorkspaceService::open(&cfg, &lib).unwrap();
    let pdf = add_file(&mut svc, &lib, "pdfs/local.pdf", b"pdf", "pdf");
    let cfg_asset = add_file(&mut svc, &cfg, "attachments/local.pdf", b"cfg", "cfg");
    let next = temp.path().join("config-only");
    svc.move_data_dirs_with(&next, &lib, || Ok(())).unwrap();
    assert_eq!(ids(&lib), ["current", "legacy"]);
    assert!(!next.join("research.db").exists());
    assert!(!next.join(RESEARCH_MIGRATION_RECORD).exists());
    assert!(!next.join("research/research.db").exists());
    assert!(!next.join("pdfs").exists());
    assert!(pdf.exists() && cfg_asset.exists());
    assert!(next.join("attachments/local.pdf").is_file());
    prepare(&next, &lib).unwrap();
}

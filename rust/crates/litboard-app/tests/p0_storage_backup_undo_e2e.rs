//! 仅使用独立临时目录验证存储、恢复、搬移与撤销。

#![forbid(unsafe_code)]

use litboard_app::AppState;
use litboard_app::data_bootstrap::{open_bootstrapped_library, resolve_startup_data_paths};
use litboard_app::settings_ops::validate_and_move_data_dirs;
use litboard_assets::{SnapshotManifest, list_snapshots};
use litboard_library::WorkspaceService;
use litboard_model::PaperSnapshot;
use litboard_ui::{SettingsAction, UiAction};
use rusqlite::Connection;
use serde_json::json;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

struct Temp(PathBuf);
impl Temp {
    /// 为每个测试建立独占目录。
    fn new() -> Self {
        static SEQ: AtomicUsize = AtomicUsize::new(0);
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let root = std::env::temp_dir().join(format!("lb-p0-{stamp}-{}", SEQ.fetch_add(1, Ordering::Relaxed)));
        fs::create_dir(&root).unwrap();
        Self(root)
    }

    /// 返回三个相互独立的测试目录。
    fn paths(&self) -> (PathBuf, PathBuf, PathBuf) {
        (self.0.join("cfg"), self.0.join("lib"), self.0.join("bak"))
    }
}
impl Drop for Temp {
    /// 关闭连接后移除临时数据。
    fn drop(&mut self) { fs::remove_dir_all(&self.0).unwrap(); }
}

/// 同时创建文献、附件、截图与笔记图片。
fn seed(cfg: &Path, lib: &Path) -> WorkspaceService {
    let mut svc = WorkspaceService::open(cfg, lib).unwrap();
    let dir = lib.join("attachments");
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("x.pdf");
    fs::write(&path, b"pdf").unwrap();
    let ws = json!({"papers":[{"id":"p1","title":"seed", "key":"key",
        "attachments":[{"id":"a1","kind":"pdf","fileName":"x.pdf","path":path,"addedAt":1}],
        "pdfAnnotations":[{"id":"a2","type":"snapshot","color":"#fff","attachmentId":"a1",
            "position":{"pageIndex":0,"rects":[]},"imagePath":path,"createdAt":1,"updatedAt":1}]}],
        "notes":[{"id":"n1","paperId":"p1","content":"hello","createdAt":1,"updatedAt":1,
            "assets":[{"fileName":"x.pdf","path":path,"addedAt":1}]}]});
    svc.replace_all(serde_json::from_value(ws).unwrap()).unwrap();
    svc.set_read_position("readpos:p1:a1", &json!(7)).unwrap();
    svc
}

/// 重开库并核对主表、附件表及各类路径。
fn check_assets(cfg: &Path, lib: &Path, root: &Path) {
    let svc = WorkspaceService::open(cfg, lib).unwrap();
    let p = &svc.workspace().papers[0];
    let image = &svc.workspace().notes[0].assets.as_ref().unwrap()[0].path;
    for path in [&p.pdf_path, &p.attachments[0].path, p.pdf_annotations[0].image_path.as_ref().unwrap(), image] {
        assert!(Path::new(path).starts_with(root), "{path}");
        assert_eq!(fs::read(path).unwrap(), b"pdf");
    }
    let db = Connection::open(lib.join("litboard.sqlite")).unwrap();
    let path: String = db.query_row("SELECT path FROM attachments WHERE id='a1'", [], |r| r.get(0)).unwrap();
    assert_eq!(p.pdf_path, path);
    assert_eq!(svc.get_read_position("readpos:p1:a1").unwrap(), Some(json!(7)));
}

/// 兼容时间格式及对象仓和归档路径不同的旧版清单，并通过启动恢复。
#[test]
fn iso_restore_and_rebind() {
    let tmp = Temp::new();
    let (cfg, lib, bak) = tmp.paths();
    let svc = seed(&cfg, &lib);
    let m = svc.create_backup(&bak, 2).unwrap();
    let path = bak.join("snapshots").join(&m.snapshot_id).join("manifest.json");
    let mut value = serde_json::to_value(&m).unwrap();
    assert_eq!(value["createdAt"], json!(m.created_at));
    value["createdAt"] = json!("2024-01-01T00:00:00.123Z");
    for item in value["assets"].as_array_mut().unwrap() { item["archivePath"] = json!("assets/p1/a1-demo.pdf"); }
    fs::write(path, value.to_string()).unwrap();
    assert_eq!(list_snapshots(&bak).unwrap()[0].created_at, 1_704_067_200_123);
    value["createdAt"] = json!("2024-01-01T08:00:00.123+08:00");
    assert_eq!(serde_json::from_value::<SnapshotManifest>(value).unwrap().created_at, 1_704_067_200_123);
    drop(svc);
    fs::remove_dir_all(lib.join("attachments")).unwrap();
    fs::write(lib.join("litboard.sqlite"), b"broken sqlite").unwrap();
    fs::write(tmp.0.join("data-paths.json"), json!({
        "configDir": cfg, "libraryDir": lib, "backupDir": bak, "backupKeep": 2
    }).to_string()).unwrap();
    drop(open_bootstrapped_library(&cfg, &lib, Some(&tmp.0)).unwrap());
    check_assets(&cfg, &lib, &cfg.join("restored-assets"));
}

/// 旧版清单损坏时禁止轮换，正常启动也不会清理历史快照。
#[test]
fn corrupt_manifest_preserves_legacy_objects_at_startup() {
    let tmp = Temp::new();
    let (cfg, lib, bak) = tmp.paths();
    let svc = seed(&cfg, &lib);
    let m = svc.create_backup(&bak, 1).unwrap();
    let file = bak.join("snapshots").join(&m.snapshot_id).join("manifest.json");
    let object = bak.join(&m.assets[0].archive_path);
    fs::write(lib.join("attachments/x.pdf"), b"new").unwrap();
    for bytes in ["{", "{}"] {
        fs::write(&file, bytes).unwrap();
        assert!(svc.create_backup(&bak, 1).unwrap_err().contains("manifest.json"));
        assert_eq!(fs::read(&object).unwrap(), b"pdf");
    }
    drop(svc);
    fs::remove_file(file).unwrap();
    fs::write(tmp.0.join("data-paths.json"), json!({
        "configDir": cfg, "libraryDir": lib, "backupDir": bak, "backupKeep": 1
    }).to_string()).unwrap();
    let app = AppState::open_library_with_bootstrap(&cfg, &lib, Some(&tmp.0)).unwrap();
    assert_eq!(app.view.visible_papers.len(), 1);
    assert_eq!(fs::read_dir(bak.join("snapshots")).unwrap().count(), 1);
    assert_eq!(fs::read(object).unwrap(), b"pdf");
}

/// 搬移后校验热连接切换与重启后的数据。
#[test]
fn library_move_checks_destination_and_reopens() {
    let tmp = Temp::new();
    let (cfg, lib, _) = tmp.paths();
    let mut svc = seed(&cfg, &lib);
    let next = tmp.0.join("new");
    fs::create_dir(&next).unwrap();
    fs::write(next.join("existing"), b"preserve").unwrap();
    assert!(validate_and_move_data_dirs(&cfg, &lib, &cfg, &next, Some(&mut svc)).is_err());
    assert_eq!(fs::read(next.join("existing")).unwrap(), b"preserve");
    fs::remove_file(next.join("existing")).unwrap();
    fs::create_dir_all(cfg.join("attachments")).unwrap(); fs::write(cfg.join("attachments/y"), b"y").unwrap();
    validate_and_move_data_dirs(&cfg, &lib, &cfg, &next, Some(&mut svc)).unwrap();
    assert_eq!(fs::read(next.join("attachments/y")).unwrap(), b"y");
    check_assets(&cfg, &next, &next);
    svc.set_read_position("new", &json!(42)).unwrap();
    drop(svc);
    assert_eq!(WorkspaceService::open(&cfg, &next).unwrap().get_read_position("new").unwrap(), Some(json!(42)));
    assert_eq!(WorkspaceService::open(&cfg, &lib).unwrap().get_read_position("new").unwrap(), None);
}

/// 定位文件不可写时不切换库或覆盖来源。
#[test]
fn locator_error_keeps_original_connection() {
    let tmp = Temp::new();
    let (cfg, lib, next) = tmp.paths();
    drop(seed(&cfg, &lib));
    let loc = tmp.0.join("data-paths.json");
    fs::write(&loc, b"invalid").unwrap();
    let mut app = AppState::open_library_with_bootstrap(&cfg, &lib, Some(&tmp.0)).unwrap();
    app.view.settings.library_dir = next.to_string_lossy().into();
    let fx = app.dispatch(UiAction::Settings(SettingsAction::ApplyDataDirs));
    assert!(fx.toast.unwrap().contains("失败"));
    assert_eq!(fs::read(&loc).unwrap(), b"invalid");
    assert!(!next.join("litboard.sqlite").exists());
    check_assets(&cfg, &lib, &lib);
    fs::remove_file(loc).unwrap();
    app.dispatch(UiAction::Settings(SettingsAction::ApplyDataDirs));
    assert_eq!(resolve_startup_data_paths(&tmp.0).library_dir, next);
    check_assets(&cfg, &next, &next);
}

/// 验证每类实体撤销落盘及再次重做。
#[test]
fn undo_creations_delete_rows_and_children() {
    let tmp = Temp::new();
    let (cfg, lib, _) = tmp.paths();
    let mut svc = WorkspaceService::open(&cfg, &lib).unwrap();
    let mut p: PaperSnapshot = serde_json::from_value(json!({"id":"p","key":"k","updatedAt":1})).unwrap();
    svc.upsert_paper(p.clone());
    p.pdf_annotations = serde_json::from_value(json!([{"id":"a","type":"highlight","color":"#fff",
        "position":{"pageIndex":0,"rects":[]},"createdAt":1,"updatedAt":1}])).unwrap();
    svc.upsert_paper(p);
    svc.upsert_note(serde_json::from_value(json!({"id":"n","paperId":"p","content":"x","createdAt":1,"updatedAt":1})).unwrap());
    svc.upsert_folder(serde_json::from_value(json!({"id":"f","name":"folder","updatedAt":1})).unwrap());
    svc.upsert_saved_search(serde_json::from_value(json!({"id":"s","name":"search","query":"q"})).unwrap());
    svc.set_tag_color(serde_json::from_value(json!({"tag":"rust","color":"#ff0000"})).unwrap());
    svc.save_incremental().unwrap().into_result().unwrap();
    let original = svc.workspace().clone();
    for _ in 0..6 {
        assert!(svc.undo());
        svc.save_incremental().unwrap().into_result().unwrap();
        assert_eq!(WorkspaceService::open(&cfg, &lib).unwrap().workspace(), svc.workspace());
    }
    assert!(!svc.undo());
    for _ in 0..6 { assert!(svc.redo()); }
    assert_eq!(&original, svc.workspace());
    svc.save_incremental().unwrap().into_result().unwrap();
    assert_eq!(WorkspaceService::open(&cfg, &lib).unwrap().workspace(), &original);
}

/// 撤销新建时拒绝删除另一连接修改过的行。
#[test]
fn undo_conflicts_with_a_remote_edit() {
    let tmp = Temp::new();
    let (cfg, lib, _) = tmp.paths();
    let mut local = WorkspaceService::open(&cfg, &lib).unwrap();
    local.upsert_paper(serde_json::from_value(json!({"id":"p","title":"new"})).unwrap());
    local.save_incremental().unwrap().into_result().unwrap();
    let mut remote = WorkspaceService::open(&cfg, &lib).unwrap();
    assert!(remote.soft_delete_paper("p", 15));
    remote.save_incremental().unwrap().into_result().unwrap();
    assert!(local.undo());
    assert!(local.save_incremental().unwrap_err().to_string().contains("LITBOARD_CONFLICT"));
    assert_eq!(WorkspaceService::open(&cfg, &lib).unwrap().workspace().papers[0].deleted_at, Some(15));
}

/// 验证有界历史及编辑分支的重做失效。
#[test]
fn compact_history_retains_capacity() {
    let tmp = Temp::new();
    let (cfg, lib, _) = tmp.paths();
    let mut svc = seed(&cfg, &lib);
    for i in 1..=55 {
        let mut p = svc.workspace().papers[0].clone();
        p.title = format!("edit{i}");
        svc.upsert_paper(p);
    }
    for _ in 0..50 { assert!(svc.undo()); }
    assert_eq!(svc.workspace().papers[0].title, "edit5");
    assert!(!svc.undo());
    assert!(svc.redo());
    assert!(svc.soft_delete_paper("p1", 10));
    assert!(!svc.redo());
    assert!(svc.undo());
    assert_eq!(svc.workspace().papers[0].title, "edit6");
}

/// 注入事务错误和跨连接冲突，禁止误报成功。
#[test]
fn failed_saves_and_conflicts_remain_dirty() {
    let tmp = Temp::new();
    let (cfg, lib, _) = tmp.paths();
    drop(seed(&cfg, &lib));
    let mut app = AppState::open_library(&cfg, &lib).unwrap();
    let id = app.view.visible_papers[0].id.clone();
    let db = Connection::open(lib.join("litboard.sqlite")).unwrap();
    db.execute_batch("CREATE TRIGGER fail BEFORE UPDATE ON papers BEGIN SELECT RAISE(ABORT,'injected'); END").unwrap();
    let fx = app.dispatch(UiAction::SetPaperRating(id.clone(), 3));
    assert!(fx.toast.unwrap().contains("保存失败"));
    assert!(app.lifecycle.dirty && app.view.dirty && app.has_unsaved_library_changes());
    db.execute_batch("DROP TRIGGER fail").unwrap();
    app.retry_library_save().unwrap();
    assert!(!app.lifecycle.dirty);
    let mut other = WorkspaceService::open(&cfg, &lib).unwrap();
    let mut p = other.workspace().papers[0].clone();
    p.title = "remote".into();
    other.upsert_paper(p);
    other.save_incremental().unwrap().into_result().unwrap();
    let fx = app.dispatch(UiAction::SetPaperRating(id, 5));
    assert!(fx.toast.unwrap().contains("LITBOARD_CONFLICT"));
    assert!(app.retry_library_save().is_err() && app.lifecycle.dirty);
    assert_eq!(WorkspaceService::open(&cfg, &lib).unwrap().workspace().papers[0].title, "remote");
}

/// 验证旧版导入、损坏隔离与副本恢复。
#[test]
fn bootstrap_import_and_corruption_recovery() {
    let tmp = Temp::new();
    let (cfg, lib, _) = tmp.paths();
    fs::create_dir(&cfg).unwrap();
    fs::write(cfg.join("library.v1.json"), "{").unwrap();
    fs::write(cfg.join("library.v1.json.bak"), r#"[{"id":"p","title":"legacy"}]"#).unwrap();
    let svc = open_bootstrapped_library(&cfg, &lib, None).unwrap();
    assert_eq!(svc.workspace().papers[0].title, "legacy");
    drop(svc);
    let db = lib.join("litboard.sqlite");
    fs::copy(&db, lib.join("litboard.sqlite.bak")).unwrap();
    fs::write(&db, b"broken sqlite").unwrap();
    fs::remove_file(cfg.join("library.v1.json.bak")).unwrap();
    let svc = open_bootstrapped_library(&cfg, &lib, None).unwrap();
    assert_eq!(svc.workspace().papers[0].title, "legacy");
    assert!(fs::read_dir(lib).unwrap().flatten().any(|f| f.file_name().to_string_lossy().starts_with("litboard.sqlite.corrupt-")
        && fs::read(f.path()).unwrap() == b"broken sqlite"));
}

/// 验证系统加密往返和失败后重试。
#[cfg(windows)]
#[test]
fn dpapi_v2_and_retryable_migration() {
    use litboard_app::cred_vault::{ProtectedFileCredentialStore as Vault, CRED_WEBDAV_PASS};
    use litboard_app::legacy_electron_cfg::migrate_electron_config_if_needed as migrate;
    use litboard_platform::CredentialStore;
    let tmp = Temp::new();
    let (cfg, lib, _) = tmp.paths();
    let vault = Vault::open(&cfg);
    vault.set("test", "秘密").unwrap();
    let file = cfg.join(".litboard-credentials.vault");
    let env: serde_json::Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    assert_eq!(env["version"], 2);
    assert_eq!(Vault::open(&cfg).get("test").unwrap().unwrap(), "秘密");
    fs::write(cfg.join("integrations.json"), json!({"nutstorePassword":env["cipher_b64"]}).to_string()).unwrap();
    fs::remove_file(&file).unwrap();
    fs::create_dir(&file).unwrap();
    assert!(migrate(&cfg, &lib, None, &vault).is_err());
    assert!(!cfg.join("settings.json").exists());
    assert_eq!(vault.get(CRED_WEBDAV_PASS).unwrap(), None);
    fs::remove_dir(&file).unwrap();
    assert!(migrate(&cfg, &lib, None, &vault).unwrap());
    assert!(Vault::open(&cfg).get(CRED_WEBDAV_PASS).unwrap().unwrap().contains("秘密"));
    assert!(!migrate(&cfg, &lib, None, &vault).unwrap());
}

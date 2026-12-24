//! 单目录搬移的外部缓存、重叠来源、会话与同步台账边界。
use litboard_agent::SessionStore;
use litboard_app::{AppState, data_bootstrap::{resolve_startup_data_paths, write_locator_file}};
use litboard_library::WorkspaceService;
use litboard_research::{ResearchDb, ResearchWork};
use litboard_sync::{AssetLedgerStore, PinMap, SyncPin, load_asset_ledger, load_sync_base, load_sync_pins, record_ledger_object};
use litboard_ui::{SettingsAction, UiAction};
use serde_json::json;
use std::{fs, path::{Path, PathBuf}};

struct Fixture {
    root: tempfile::TempDir,
    config: PathBuf,
    library: PathBuf,
    target: PathBuf,
}

impl Fixture {
    /// 创建独立测试库，允许指定旧库在配置目录内的相对位置。
    fn new(library_location: &str) -> Self {
        let root = tempfile::tempdir().unwrap();
        let config = root.path().join("config");
        let library = root.path().join(library_location);
        let target = root.path().join("merged");
        fs::create_dir_all(&config).unwrap();
        fs::create_dir_all(&library).unwrap();
        write_locator_file(root.path(), &config, &library).unwrap();
        Self { root, config, library, target }
    }

    /// 仅以临时定位文件和临时数据库启动应用。
    fn open(&self) -> AppState {
        let paths = resolve_startup_data_paths(self.root.path());
        AppState::open_library_with_bootstrap(&paths.config_dir, &paths.library_dir, Some(self.root.path())).unwrap()
    }

    /// 派发实际设置动作并重读发布结果。
    fn merge(&self, app: &mut AppState) -> bool {
        app.apply_picked_settings_path("data", &self.target);
        app.dispatch(UiAction::Settings(SettingsAction::ApplyDataDirs));
        resolve_startup_data_paths(self.root.path()).library_dir == self.target
    }
}

/// 写入仅由本测试创建的文件及其父目录。
fn put(path: &Path, bytes: &[u8]) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}

/// 受管会话、同步历史和恢复备份的递归复制也应排除 LitMCP 缓存。
#[test]
fn nested_external_caches_are_never_copied() {
    let f = Fixture::new("library");
    let mut app = f.open();
    let caches = [
        (&f.config, "会话记录/.ai_cache/research.db"),
        (&f.config, "sync-history/.AI-CACHE/vec.db"),
        (&f.library, "restore-backups/.AI-CACHE/research.db"),
    ];
    for (root, rel) in caches { put(&root.join(rel), b"external synthetic cache"); }
    assert!(f.merge(&mut app), "{}", app.view.settings.data_path_status);
    for (root, rel) in caches {
        assert_eq!(fs::read(root.join(rel)).unwrap(), b"external synthetic cache");
        assert!(!f.target.join(rel).exists(), "copied external cache {rel}");
    }
}

/// 选用受保护缓存作为会话根时，不得在缓存内部创建默认会话。
#[test]
fn session_root_cannot_write_into_external_cache() {
    let f = Fixture::new("library");
    let mut app = f.open();
    let cache = f.root.path().join(".AI-CACHE");
    put(&cache.join("marker"), b"external synthetic cache");
    let selected = cache.join("sessions");
    app.apply_picked_settings_path("agent", &selected);
    assert!(!selected.exists());
    assert_eq!(fs::read(cache.join("marker")).unwrap(), b"external synthetic cache");
}

/// 旧文献库嵌入配置的受管附件树时，安全拒绝或者正确合并且不复制第二份主库。
#[test]
fn overlapping_sources_do_not_duplicate_the_database() {
    let f = Fixture::new("config/attachments/library");
    let pdf = f.library.join("pdfs/edge.pdf");
    put(&pdf, b"synthetic attachment");
    let mut svc = WorkspaceService::open(&f.config, &f.library).unwrap();
    svc.upsert_paper(serde_json::from_value(json!({"id":"P1", "title":"Nested library", "pdfPath":pdf})).unwrap());
    svc.save_incremental().unwrap().into_result().unwrap();
    drop(svc);
    let mut app = f.open();
    if f.merge(&mut app) {
        assert!(!f.target.join("attachments/library/litboard.sqlite").exists());
        assert!(!f.target.join("attachments/library/research.db").exists());
        let reopened = WorkspaceService::open(&f.target, &f.target).unwrap();
        assert_eq!(Path::new(&reopened.workspace().papers[0].pdf_path), f.target.join("pdfs/edge.pdf"));
    } else {
        assert_eq!(resolve_startup_data_paths(f.root.path()).config_dir, f.config);
        assert!(!f.target.exists() || fs::read_dir(&f.target).unwrap().next().is_none());
    }
    assert!(f.library.join("litboard.sqlite").is_file());
    assert_eq!(fs::read(&pdf).unwrap(), b"synthetic attachment");
}

/// 不同 Windows 路径表示形式指向同一受管附件时，必须重写至新的根。
#[cfg(windows)]
#[test]
fn canonical_attachment_paths_are_rebased() {
    let f = Fixture::new("library");
    let pdf = f.library.join("pdfs/sample.pdf");
    put(&pdf, b"synthetic attachment");
    let canonical_pdf = pdf.canonicalize().unwrap();
    let mut svc = WorkspaceService::open(&f.config, &f.library).unwrap();
    svc.upsert_paper(serde_json::from_value(json!({"id":"P1", "title":"Canonical path", "pdfPath":canonical_pdf})).unwrap());
    svc.save_incremental().unwrap().into_result().unwrap();
    drop(svc);
    let mut app = f.open();
    assert!(f.merge(&mut app), "{}", app.view.settings.data_path_status);
    let next = WorkspaceService::open(&f.target, &f.target).unwrap();
    let moved = Path::new(&next.workspace().papers[0].pdf_path);
    assert_eq!(moved.canonicalize().unwrap(), f.target.join("pdfs/sample.pdf").canonicalize().unwrap());
}

/// 旧调研库启动后发生外部写入，搬移必须保留冲突提示与原路径。
#[test]
fn modified_legacy_research_blocks_hot_move() {
    let f = Fixture::new("library");
    let old = f.config.join("research");
    let mut catalog = ResearchDb::open(&old).unwrap();
    catalog.upsert_works(&[ResearchWork { id: "W1".into(), title: "Original".into(), ..Default::default() }]).unwrap();
    drop(catalog);
    let mut app = f.open();
    assert_eq!(app.research_db.as_ref().unwrap().with_db(|db| db.stats().unwrap().total), 1);
    let mut catalog = ResearchDb::open(&old).unwrap();
    catalog.upsert_works(&[ResearchWork { id: "W2".into(), title: "External change".into(), ..Default::default() }]).unwrap();
    drop(catalog);
    assert!(!f.merge(&mut app), "{}", app.view.settings.data_path_status);
    assert_eq!(resolve_startup_data_paths(f.root.path()).library_dir, f.library);
    assert_eq!(ResearchDb::open(&old).unwrap().stats().unwrap().total, 2);
    assert!(!f.target.exists() || fs::read_dir(&f.target).unwrap().next().is_none());
}

/// 按备份回退路径加载台账，移动后仍应保留真实对象登记。
fn seed_ledger_backups(config: &Path) -> (AssetLedgerStore, PinMap, litboard_model::WorkspaceSnapshot) {
    let mut ledger = AssetLedgerStore::default();
    record_ledger_object(&mut ledger, "https://offline.invalid/dav", "sample.pdf", "abc123", 5, 42);
    let mut pins = PinMap::new();
    pins.insert("papers:P1".into(), SyncPin { saved_at: 42, local: Some(json!({"title":"local"})), remote: Some(json!({"title":"remote"})) });
    let base: litboard_model::WorkspaceSnapshot = serde_json::from_value(json!({"papers":[{"id":"P1","title":"base"}]})).unwrap();
    for (name, bytes) in [
        ("sync-base.json", serde_json::to_vec(&base).unwrap()),
        ("sync-pins.json", serde_json::to_vec(&pins).unwrap()),
        ("sync-asset-ledger.json", serde_json::to_vec(&ledger).unwrap()),
    ] {
        put(&config.join(name), b"invalid json");
        put(&config.join(format!("{name}.bak")), &bytes);
    }
    (ledger, pins, base)
}

/// 默认会话附件和 WebDAV 台账备份迁移到新根后仍可独立读取。
#[test]
fn moved_session_attachments_and_ledger_fallback_survive_restart() {
    let f = Fixture::new("library");
    let (ledger, pins, base) = seed_ledger_backups(&f.config);
    let store = SessionStore::at_workspace_root(&f.config);
    let (session, _) = store.create("offline", "synthetic").unwrap();
    let attachment = store.save_attachment(&session.id, "evidence.txt", b"evidence", "text/plain", "evidence").unwrap();
    let mut app = f.open();
    assert!(f.merge(&mut app), "{}", app.view.settings.data_path_status);
    drop(app);
    let app = f.open();
    assert!(app.view.agent.sessions.iter().any(|entry| entry.id == session.id));
    let next_store = SessionStore::at_workspace_root(&f.target);
    let (_, path) = next_store.registered_attachment(&session.id, &attachment.rel_path).unwrap();
    assert!(path.starts_with(f.target.canonicalize().unwrap()) || path.starts_with(&f.target));
    assert_eq!(fs::read(path).unwrap(), b"evidence");
    assert_eq!(load_asset_ledger(&f.target), ledger);
    assert_eq!(load_sync_pins(&f.target), pins);
    assert_eq!(load_sync_base(&f.target), Some(base));
}

/// 内置 MCP 启动应遵循与桌面一致的单目录参数，显式 --db 仍然可用。
#[cfg(windows)]
#[test]
fn mcp_respects_explicit_data_directory() {
    use std::process::{Command, Stdio};
    let f = Fixture::new("library");
    drop(WorkspaceService::open(&f.library, &f.library).unwrap());
    let isolated_appdata = f.root.path().join("empty-appdata");
    fs::create_dir(&isolated_appdata).unwrap();
    let run = |flag: &str, value: &Path| {
        Command::new(env!("CARGO_BIN_EXE_litboard-app"))
            .env("APPDATA", &isolated_appdata)
            .arg("--mcp").arg(flag).arg(value)
            .stdin(Stdio::null()).output().unwrap()
    };
    assert!(run("--db", &f.library.join("litboard.sqlite")).status.success());
    let result = run("--data-dir", &f.library);
    assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
    assert!(!isolated_appdata.join("litboard/litboard.sqlite").exists());
}

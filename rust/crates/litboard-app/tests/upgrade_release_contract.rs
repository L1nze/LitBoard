//! 在回环网络与临时目录验证 Electron 1.1.0 升级到 Rust 2.0.0。
#![forbid(unsafe_code)]

use litboard_app::AppState;
use litboard_app::cred_vault::ProtectedFileCredentialStore;
use litboard_app::data_bootstrap::{ensure_pre_rust_backup, resolve_startup_data_paths};
use litboard_app::legacy_electron_cfg::migrate_electron_config_if_needed;
use litboard_app::live_update::{ReleaseAsset, download_verified_update};
use litboard_net::{CancelToken, UrlPolicy};
use rusqlite::Connection;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::Path;
use std::thread;

const ROOT: &str = "https://github.com/L1nze/LitBoard/releases/download/v2.0.0";
const SETUP: &str = "LitBoard-Setup-2.0.0-x64.exe";
const LEGACY: &str = "LitBoard-Rust-Setup.exe";
const PORTABLE: &str = "LitBoard-Portable-2.0.0-x64.exe";
const SUMS: &str = "SHA256SUMS.txt";
const PAYLOAD: &str = "mock LitBoard installer";

/// 构造不带独立摘要的正式发布附件。
fn select(names: &[&str]) -> ReleaseAsset {
    let assets: Vec<_> = names.iter().map(|name| json!({
        "name": name, "state": "uploaded", "browser_download_url": format!("{ROOT}/{name}")
    })).collect();
    ReleaseAsset::from_release(&json!({
        "tag_name": "v2.0.0", "draft": false, "prerelease": false, "assets": assets
    })).unwrap()
}

/// 复现发布脚本的 UTF-8 校验文件。
fn sums(hash: &str) -> String {
    format!("# LitBoard 2.0.0 — SHA-256 校验和\n\
        # 生成时间: 2026-12-23T00:00:00Z\n\
        # 构建环境: Windows x64 · Rust native single-file · NSIS\n\
        # 核对方式（PowerShell）: Get-FileHash <文件> -Algorithm SHA256\n\
        # 核对方式（Linux/macOS）: sha256sum -c SHA256SUMS.txt\n\n\
        {hash}  {SETUP}\n")
}

/// 依次提供正确和篡改的清单，安装包字节保持不变。
fn serve() -> (String, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let server = thread::spawn(move || {
        let correct = hex::encode(Sha256::digest(PAYLOAD));
        for hash in [correct, "0".repeat(64)] {
            for (name, body) in [(SUMS, sums(&hash)), (SETUP, PAYLOAD.to_owned())] {
                let (mut stream, _) = listener.accept().unwrap();
                let mut lines = BufReader::new(&stream).lines();
                assert!(lines.next().unwrap().unwrap().starts_with(&format!("GET /{name} ")));
                for line in lines {
                    if line.unwrap().is_empty() { break; }
                }
                write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
            }
        }
    });
    (base, server)
}

/// 验证发布附件优先级、旧名回退和错误摘要拦截。
#[test]
fn release_asset_prefers_canonical_setup_and_verifies_sha256sums_txt() {
    let mut asset = select(&[SETUP, SUMS]);
    assert_eq!(asset.url, format!("{ROOT}/{SETUP}"));
    assert_eq!(asset.sums_url, format!("{ROOT}/{SUMS}"));
    let mixed = select(&[PORTABLE, LEGACY, "SHA256SUMS", SETUP, SUMS]);
    assert_eq!(mixed.name, SETUP);
    assert_eq!(mixed.sums_url, asset.sums_url);
    let legacy = select(&[PORTABLE, LEGACY, "SHA256SUMS"]);
    assert_eq!(legacy.name, LEGACY);
    assert_eq!(legacy.sums_url, format!("{ROOT}/SHA256SUMS"));
    assert_eq!(select(&[PORTABLE]).name, PORTABLE);

    let dir = tempfile::tempdir().unwrap();
    let (base, server) = serve();
    asset.url = asset.url.replace(ROOT, &base);
    asset.sums_url = asset.sums_url.replace(ROOT, &base);
    let download = || download_verified_update(&asset, dir.path(), UrlPolicy::HttpsOrLocalhost, &CancelToken::new());
    let ready = download().unwrap();
    assert_eq!(ready.file_name().unwrap(), SETUP);
    assert_eq!(fs::read_to_string(&ready).unwrap(), PAYLOAD);
    assert!(download().unwrap_err().contains("SHA-256 校验失败"));
    assert_eq!(fs::read_to_string(ready).unwrap(), PAYLOAD);
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    server.join().unwrap();
}

/// 写入兼容 Electron 的论文库、偏好及分离目录。
fn seed_electron(bootstrap: &Path, config: &Path, library: &Path) {
    for dir in [bootstrap, config, library] { fs::create_dir(dir).unwrap(); }
    let db = Connection::open(library.join("litboard.sqlite")).unwrap();
    let schema = include_str!("fixtures/electron_v1_schema.sql");
    db.execute_batch(schema).unwrap();
    db.execute_batch(r#"PRAGMA user_version=1;
        INSERT INTO papers(id, title, hash, data) VALUES ('old', 'Electron Paper', 'legacy',
            '{"id":"old","title":"Electron Paper","year":2025,"authors":["Lin, Ze"]}');
        INSERT INTO settings(key, value) VALUES ('theme', '"dark-nord"'), ('uiLang', '"en"')"#).unwrap();
    fs::write(bootstrap.join("data-paths.json"), json!({
        "version": 1, "configDir": config, "libraryDir": library
    }).to_string()).unwrap();
    fs::write(config.join("integrations.json"), json!({
        "nutstoreUrl": "https://dav.example.org/dav/", "nutstoreUser": "reader",
        "openalexEmail": "reader@example.org",
        "agentProviders": [{"id": "lab", "name": "Lab", "baseUrl": "https://ai.example.org/v1",
            "dialect": "chat", "models": ["lab-model"], "activeModel": "lab-model"}]
    }).to_string()).unwrap();
}

/// 检查原库未改动，备份可读取且不会重复创建。
fn check_backup(library: &Path) {
    let original = library.join("litboard.sqlite");
    let before = fs::read(&original).unwrap();
    let backup = ensure_pre_rust_backup(library).unwrap().unwrap();
    assert_eq!(backup, library.join("litboard.sqlite.pre-rust.bak"));
    assert!(ensure_pre_rust_backup(library).unwrap().is_none());
    assert_eq!(fs::read(original).unwrap(), before);
    let db = Connection::open(backup).unwrap();
    let title: String = db.query_row("SELECT title FROM papers", [], |row| row.get(0)).unwrap();
    assert_eq!(title, "Electron Paper");
}

/// 验证首次启动能读取旧库、迁移配置并应用新默认值。
#[test]
fn electron_1x_to_rust_2x_bootstrap_and_config_migration() {
    let root = tempfile::tempdir().unwrap();
    let [bootstrap, config, library] = ["bootstrap", "config", "library"].map(|s| root.path().join(s));
    seed_electron(&bootstrap, &config, &library);
    let paths = resolve_startup_data_paths(&bootstrap);
    assert_eq!(paths.bootstrap_dir, bootstrap);
    assert_eq!(paths.config_dir, config);
    assert_eq!(paths.library_dir, library);
    check_backup(&paths.library_dir);
    let vault = ProtectedFileCredentialStore::open(&config);
    assert!(migrate_electron_config_if_needed(&config, &library, Some(&bootstrap), &vault).unwrap());
    assert!(!migrate_electron_config_if_needed(&config, &library, Some(&bootstrap), &vault).unwrap());
    let state = AppState::open_library_with_bootstrap(&config, &library, Some(&bootstrap)).unwrap();
    assert_eq!(state.view.visible_papers.len(), 1);
    assert_eq!(state.view.visible_papers[0].title, "Electron Paper");
    assert_eq!(state.view.app_version, concat!("v", env!("CARGO_PKG_VERSION")));
    assert_eq!(state.settings.theme_preset, "dark-nord");
    assert_eq!(state.settings.language, "en");
    assert_eq!(state.settings.font_scale_pct, 100);
    assert_eq!(state.settings.font_scale_baseline, 120);
    assert_eq!(state.settings.webdav_url, "https://dav.example.org/dav/");
    assert_eq!(state.settings.webdav_user, "reader");
    assert_eq!(state.settings.openalex_email, "reader@example.org");
    assert_eq!(state.settings.active_provider_id, "lab");
    assert_eq!(state.settings.active_model, "lab-model");
}

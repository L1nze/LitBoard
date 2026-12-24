//! 用合成旧库、独立配置目录和回环端口验证扩展配对升级。
#![forbid(unsafe_code)]

use litboard_app::AppState;
use rusqlite::Connection;
use serde_json::Value;
use std::{fs, net::TcpListener, path::Path};

/// 生成 Electron 旧库实际使用的 JSON 设置行。
fn legacy_pairing(library: &Path, enabled: Option<bool>) -> String {
    let conn = Connection::open(library.join("litboard.sqlite")).unwrap();
    conn.execute_batch("CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT)").unwrap();
    let token = "ab91".repeat(12);
    conn.execute("INSERT INTO settings VALUES ('bridgeToken', ?)", [serde_json::to_string(&token).unwrap()]).unwrap();
    if let Some(value) = enabled {
        conn.execute("INSERT INTO settings VALUES ('bridgeEnabled', ?)", [value.to_string()]).unwrap();
    }
    token
}

/// 验证令牌鉴权和 Origin 检查仍用于迁移后的连接。
fn folders(port: u16, token: &str, origin: &str) -> u16 {
    let reply = ureq::get(&format!("http://127.0.0.1:{port}/folders"))
        .timeout(std::time::Duration::from_secs(3))
        .set("Origin", origin).set("X-LitBoard-Token", token).call();
    match reply {
        Ok(response) | Err(ureq::Error::Status(_, response)) => response.status(),
        Err(error) => panic!("loopback: {error}"),
    }
}

/// 旧库明确关闭，新库重开仍保留开关与旧配对。
#[test]
fn disabled_electron_pairing_is_kept_on_reopen() {
    let root = tempfile::tempdir().unwrap();
    let config = root.path().join("config");
    let library = root.path().join("library");
    fs::create_dir(&library).unwrap();
    let token = legacy_pairing(&library, Some(false));
    let mut app = AppState::open_library(&config, &library).unwrap();
    assert!(!app.view.integrations.bridge.enabled && !app.view.integrations.bridge.running);
    assert!(app.bridge_manager_mut().token() == token);
    let port = app.bridge_manager_mut().start_on_port(0).unwrap();
    let origin = "chrome-extension://abcdefghijklmnop";
    assert_eq!(folders(port, &token, origin), 200);
    assert_eq!(folders(port, "wrong", origin), 401);
    assert_eq!(folders(port, &token, "https://web.invalid"), 403);
    app.bridge_manager_mut().set_enabled(false).unwrap();
    drop(app);
    let mut reopened = AppState::open_library(&config, &library).unwrap();
    assert!(!reopened.view.integrations.bridge.enabled && !reopened.view.integrations.bridge.running);
    assert!(reopened.bridge_manager_mut().token() == token);
    let json = fs::read_to_string(config.join("bridge_config.json")).unwrap();
    let parsed: Value = serde_json::from_str(&json).unwrap();
    assert_eq!(parsed["enabled"], false);
    assert!(parsed.get("token").is_none());
    assert!(!json.contains(&token));
    let settings = fs::read_to_string(config.join("settings.json")).unwrap();
    let vault = fs::read(config.join(".bridge-credentials/.litboard-credentials.vault")).unwrap();
    assert!(!settings.contains(&token) && !String::from_utf8_lossy(&vault).contains(&token));
}

/// 旧配对没有开关键时按旧版默认启用。
#[test]
fn paired_electron_library_defaults_to_enabled() {
    let root = tempfile::tempdir().unwrap();
    let token = legacy_pairing(root.path(), None);
    let mut app = AppState::open_library(root.path(), root.path()).unwrap();
    let bridge = app.bridge_manager_mut();
    assert!(bridge.to_view_state().enabled);
    assert!(bridge.token() == token);
    bridge.set_enabled(false).unwrap();
}

/// 旧 Rust 平面配置优先于旧库并去掉明文令牌。
#[test]
fn rust_pairing_takes_precedence_and_moves_to_vault() {
    let root = tempfile::tempdir().unwrap();
    let old_token = legacy_pairing(root.path(), Some(true));
    let token = "b7c0".repeat(12);
    let bridge_file = root.path().join("bridge_config.json");
    let legacy = serde_json::json!({"enabled": false, "port": 28000, "token": token});
    fs::write(&bridge_file, legacy.to_string()).unwrap();
    let mut app = AppState::open_library(root.path(), root.path()).unwrap();
    let bridge = app.bridge_manager_mut();
    assert!(!bridge.to_view_state().enabled && !bridge.to_view_state().running);
    assert_eq!(bridge.port(), 28000);
    assert!(bridge.token() == token && bridge.token() != old_token);
    assert!(!fs::read_to_string(bridge_file).unwrap().contains(&token));
}

/// 回环端口占用后顺延，并保留实际端口与配对。
#[test]
fn bridge_falls_back_from_an_occupied_loopback_port() {
    let root = tempfile::tempdir().unwrap();
    let mut app = AppState::open_library(root.path(), root.path()).unwrap();
    let occupied = occupy_bridge_ports(1);
    let requested = occupied[0].local_addr().unwrap().port();
    let bridge = app.bridge_manager_mut();
    let token = bridge.token().to_owned();
    let actual = bridge.start_on_port(requested).unwrap();
    assert!((1..=7).contains(&(actual - requested)));
    assert_eq!(folders(actual, &token, "chrome-extension://abcdefghijklmnop"), 200);
    drop(app);
    let mut reopened = AppState::open_library(root.path(), root.path()).unwrap();
    let bridge = reopened.bridge_manager_mut();
    assert_eq!(bridge.port(), actual);
    assert!(bridge.to_view_state().running);
    assert!(bridge.token() == token);
    bridge.set_enabled(false).unwrap();
}

/// 候选端口用尽时保留启用意愿，并在重开后恢复。
#[test]
fn bridge_retries_on_reopen_after_all_ports_are_occupied() {
    let root = tempfile::tempdir().unwrap();
    let occupied = occupy_bridge_ports(8);
    let requested = occupied[0].local_addr().unwrap().port();
    let mut app = AppState::open_library(root.path(), root.path()).unwrap();
    let bridge = app.bridge_manager_mut();
    let token = bridge.token().to_owned();
    assert!(bridge.start_on_port(requested).is_err());
    assert!(bridge.to_view_state().enabled && !bridge.to_view_state().running);
    drop(app);
    drop(occupied);
    let mut reopened = AppState::open_library(root.path(), root.path()).unwrap();
    let bridge = reopened.bridge_manager_mut();
    assert!(bridge.to_view_state().enabled && bridge.to_view_state().running);
    assert_eq!(bridge.port(), requested);
    assert!(bridge.token() == token);
    assert_eq!(folders(requested, &token, "chrome-extension://abcdefghijklmnop"), 200);
    bridge.set_enabled(false).unwrap();
}

/// 搬动配置目录后重开仍使用原配对。
#[test]
fn moving_config_preserves_the_protected_pairing() {
    let root = tempfile::tempdir().unwrap();
    let (old, library, new) = (root.path().join("old"), root.path().join("books"), root.path().join("new"));
    let mut app = AppState::open_library(&old, &library).unwrap();
    let bridge = app.bridge_manager_mut();
    let token = bridge.token().to_owned();
    let port = bridge.start_on_port(0).unwrap();
    app.view.settings.config_dir = new.to_string_lossy().into_owned();
    app.dispatch(litboard_ui::UiAction::Settings(litboard_ui::SettingsAction::ApplyDataDirs));
    assert!(new.join("bridge_config.json").is_file());
    assert_eq!(folders(port, &token, "chrome-extension://abcdefghijklmnop"), 200);
    drop(app);
    let mut reopened = AppState::open_library(&new, &library).unwrap();
    assert!(reopened.bridge_manager_mut().token() == token);
    reopened.bridge_manager_mut().set_enabled(false).unwrap();
}

/// 仅占用系统分配的相邻回环端口。
fn occupy_bridge_ports(count: usize) -> Vec<TcpListener> {
    for _ in 0..32 {
        let first = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = first.local_addr().unwrap().port();
        let Some(end) = port.checked_add(8) else { continue; };
        if let Ok(extra) = (port + 1..end).map(|p| TcpListener::bind(("127.0.0.1", p)))
            .collect::<std::io::Result<Vec<_>>>() {
            return std::iter::once(first).chain(extra).take(count).collect();
        }
    }
    panic!("failed to find an isolated loopback port range")
}

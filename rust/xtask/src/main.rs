//! 阶段 0 Rust 迁移辅助任务：读取旧 SQLite 并与 JS 快照做字段级对拍。

#![forbid(unsafe_code)]

mod legacy_normalize;
mod parity;
mod release_check;
mod sqlite_reader;

use litboard_protocol::AnnotationSnapshot;
use parity::{diff_json, stabilize_v1_value};
use rusqlite::Connection;
use serde_json::Value;
use sqlite_reader::{read_sqlite_file, read_workspace_snapshot};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

/// 解析阶段 0 fixtures 所在目录。
fn fixtures_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../fixtures")
}

/// 用给定 SQL 种子初始化内存 SQLite 并读取工作区快照。
fn snapshot_from_sql_seed(sql_file: &Path) -> Result<Value, String> {
    let sql = fs::read_to_string(sql_file).map_err(|e| format!("read {}: {e}", sql_file.display()))?;
    let conn = Connection::open_in_memory().map_err(|e| format!("open memory db: {e}"))?;
    conn.execute_batch(&sql).map_err(|e| format!("exec {}: {e}", sql_file.display()))?;
    let snapshot = read_workspace_snapshot(&conn).map_err(|e| e.to_string())?;
    serde_json::to_value(&snapshot).map_err(|e| e.to_string())
}

/// 校验全部阶段 0 固化的 SQLite、批注、同步与 AI 会话样本。
fn verify_all_fixtures(dir: &Path) -> Result<(), String> {
    let v8_actual = snapshot_from_sql_seed(&dir.join("sqlite-v8-seed.sql"))?;
    let v8_expected: Value = read_json(&dir.join("workspace-snapshot-v8.json"))?;
    if let Some(diff) = diff_json(&v8_actual, &v8_expected, "v8") {
        return Err(format!("v8 parity mismatch: {diff}"));
    }
    let v1_actual = stabilize_v1_value(snapshot_from_sql_seed(&dir.join("sqlite-v1-seed.sql"))?);
    let v1_expected = read_json(&dir.join("workspace-snapshot-v1.json"))?["snapshot"].clone();
    if let Some(diff) = diff_json(&v1_actual, &v1_expected, "v1") {
        return Err(format!("v1 parity mismatch: {diff}"));
    }
    let anns_doc = read_json(&dir.join("annotations.json"))?;
    let anns: Vec<AnnotationSnapshot> = serde_json::from_value(anns_doc["annotations"].clone())
        .map_err(|e| format!("annotations DTO parse: {e}"))?;
    if anns.len() != 6 {
        return Err(format!("expected 6 annotation fixtures, got {}", anns.len()));
    }
    let sync_doc = read_json(&dir.join("sync-snapshot.json"))?;
    if sync_doc["syncVersion"].as_i64() != Some(6) {
        return Err("sync-snapshot.json syncVersion must be 6".into());
    }
    let session_doc = read_json(&dir.join("ai-session.json"))?;
    if session_doc["session"]["v"].as_i64() != Some(1) {
        return Err("ai-session.json session.v must be 1".into());
    }
    Ok(())
}

/// 读取并解析指定 JSON 文件。
fn read_json(path: &Path) -> Result<Value, String> {
    let text = fs::read_to_string(path).map_err(|e| format!("read {}: {e}", path.display()))?;
    serde_json::from_str(&text).map_err(|e| format!("parse {}: {e}", path.display()))
}

/// 执行命令行子任务并返回结果。
fn run_cli(args: &[String]) -> Result<(), String> {
    match args.first().map(String::as_str) {
        Some("read-sqlite") => {
            let file = args.get(1).ok_or("usage: xtask read-sqlite <sqlite-path>")?;
            let snap = read_sqlite_file(Path::new(file)).map_err(|e| e.to_string())?;
            let out = serde_json::to_string_pretty(&snap).map_err(|e| e.to_string())?;
            println!("{out}");
            Ok(())
        }
        Some("check-sqlite") => {
            let db_path = args.get(1).ok_or("usage: xtask check-sqlite <sqlite> <expected-json>")?;
            let expected_path = args.get(2).ok_or("usage: xtask check-sqlite <sqlite> <expected-json>")?;
            let actual = serde_json::to_value(read_sqlite_file(Path::new(db_path)).map_err(|e| e.to_string())?)
                .map_err(|e| e.to_string())?;
            let expected = read_json(Path::new(expected_path))?;
            if let Some(diff) = diff_json(&actual, &expected, "snapshot") {
                return Err(format!("snapshot mismatch: {diff}"));
            }
            Ok(())
        }
        Some("check-fixtures") => {
            verify_all_fixtures(&fixtures_dir())?;
            println!("Stage 0 Rust fixture parity OK");
            Ok(())
        }
        Some("check-release") => {
            let dir = args.get(1).ok_or("usage: xtask check-release <portable-dir>")?;
            release_check::verify_release_bundle(Path::new(dir))?;
            println!("Stage 6 release bundle verified OK");
            Ok(())
        }
        _ => Err("usage: xtask <read-sqlite|check-sqlite|check-fixtures|check-release>".into()),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    match run_cli(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("{err}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stage0_fixtures_match_js_load_state_exactly() {
        verify_all_fixtures(&fixtures_dir()).expect("all Stage 0 fixtures should match");
    }

    #[test]
    fn corrupt_papers_json_fails_closed() {
        let conn = Connection::open_in_memory().expect("memory db");
        conn.execute_batch(
            "CREATE TABLE papers(id TEXT PRIMARY KEY, data TEXT NOT NULL);
             CREATE TABLE folders(id TEXT PRIMARY KEY, name TEXT NOT NULL, parent_id TEXT, sort_index INTEGER, updated_at INTEGER, deleted_at INTEGER);
             CREATE TABLE saved_searches(id TEXT PRIMARY KEY, name TEXT NOT NULL, query TEXT NOT NULL, ast TEXT, sort_index INTEGER, updated_at INTEGER, deleted_at INTEGER);
             CREATE TABLE tag_colors(tag TEXT PRIMARY KEY, color TEXT NOT NULL, updated_at INTEGER, deleted_at INTEGER);
             INSERT INTO papers VALUES('p_bad', '{broken-json');",
        ).expect("seed");
        let err = read_workspace_snapshot(&conn).expect_err("must fail closed");
        assert!(err.to_string().contains("LITBOARD_DB_CORRUPT"));
        assert!(err.to_string().contains("p_bad"));
    }

    #[test]
    fn corrupt_notes_json_fails_closed() {
        let conn = Connection::open_in_memory().expect("memory db");
        conn.execute_batch(
            "CREATE TABLE papers(id TEXT PRIMARY KEY, data TEXT NOT NULL);
             CREATE TABLE notes(id TEXT PRIMARY KEY, data TEXT NOT NULL);
             CREATE TABLE folders(id TEXT PRIMARY KEY, name TEXT NOT NULL, parent_id TEXT, sort_index INTEGER, updated_at INTEGER, deleted_at INTEGER);
             CREATE TABLE saved_searches(id TEXT PRIMARY KEY, name TEXT NOT NULL, query TEXT NOT NULL, ast TEXT, sort_index INTEGER, updated_at INTEGER, deleted_at INTEGER);
             CREATE TABLE tag_colors(tag TEXT PRIMARY KEY, color TEXT NOT NULL, updated_at INTEGER, deleted_at INTEGER);
             INSERT INTO notes VALUES('n_bad', '{broken-note');",
        ).expect("seed");
        let err = read_workspace_snapshot(&conn).expect_err("must fail closed");
        assert!(err.to_string().contains("LITBOARD_DB_CORRUPT"));
        assert!(err.to_string().contains("n_bad"));
    }

    #[test]
    fn multi_node_folder_cycle_is_broken_like_js_model() {
        let conn = Connection::open_in_memory().expect("memory db");
        conn.execute_batch(
            "CREATE TABLE papers(id TEXT PRIMARY KEY, data TEXT NOT NULL);
             CREATE TABLE notes(id TEXT PRIMARY KEY, data TEXT NOT NULL);
             CREATE TABLE folders(id TEXT PRIMARY KEY, name TEXT NOT NULL, parent_id TEXT, sort_index INTEGER, updated_at INTEGER, deleted_at INTEGER);
             CREATE TABLE saved_searches(id TEXT PRIMARY KEY, name TEXT NOT NULL, query TEXT NOT NULL, ast TEXT, sort_index INTEGER, updated_at INTEGER, deleted_at INTEGER);
             CREATE TABLE tag_colors(tag TEXT PRIMARY KEY, color TEXT NOT NULL, updated_at INTEGER, deleted_at INTEGER);
             INSERT INTO folders VALUES('f_a', 'A', 'f_b', 0, 1000, NULL);
             INSERT INTO folders VALUES('f_b', 'B', 'f_a', 1, 1000, NULL);",
        ).expect("seed");
        let snap = read_workspace_snapshot(&conn).expect("snapshot");
        assert_eq!(snap.folders[0].parent_id, "");
        assert_eq!(snap.folders[1].parent_id, "f_a");
    }

    #[test]
    fn release_check_rejects_electron_or_preload_artifacts() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH).expect("time").as_nanos();
        let dir = std::env::temp_dir().join(format!("litboard-relchk-{nanos}"));
        fs::create_dir_all(&dir).expect("mkdir");
        for name in ["litboard-app.exe", "litboard-mcp.exe", "LICENSE", "THIRD-PARTY.md", "SHA256SUMS.txt", "release-manifest.json"] {
            fs::write(dir.join(name), b"ok").expect("write");
        }
        fs::write(dir.join("preload.js"), b"legacy").expect("preload");
        let err = release_check::verify_release_bundle(&dir).expect_err("must reject preload.js");
        assert!(err.contains("forbidden legacy runtime artifact"));
        let _ = fs::remove_dir_all(&dir);
    }
}

//! 隔离验证浏览器取值、表与日志的覆盖删除以及真实合成样本。

#[path = "migration_tests.rs"]
mod migration;

use super::*;
use rusty_leveldb::{DB, Options, in_memory};
use serde_json::json;
#[cfg(windows)]
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::PathBuf;

const KEY: &[u8] = b"_file://\0\x01litboard.hiddenPurged.v1";

/// 表与日志中的当前记录覆盖旧表。
#[test]
fn table_and_write_log_replay_updates_and_deletes() {
    let (mut db, options, root) = table_seed();
    let table = dump(&options, &root);
    assert!(table.keys().any(|name| name.ends_with(".ldb")));
    assert_eq!(ids(&table), [paper("table")].into());
    db.put(KEY, b"\x01[\"log\"]").unwrap();
    db.flush().unwrap();
    let mixed = dump(&options, &root);
    assert!(mixed.keys().any(|name| name.ends_with(".log")));
    assert_eq!(ids(&mixed), [paper("log")].into());
    db.delete(KEY).unwrap();
    db.flush().unwrap();
    assert!(ids(&dump(&options, &root)).is_empty());
    db.compact_range(b"", b"z").unwrap();
    assert!(ids(&dump(&options, &root)).is_empty());
}

/// 破坏最新日志不能回退为旧表中的值。
#[test]
fn truncated_or_corrupt_log_does_not_revive_table_value() {
    let (mut db, options, root) = table_seed();
    db.delete(KEY).unwrap();
    db.flush().unwrap();
    let staged = dump(&options, &root);
    let last = staged.keys().rev().find(|n| n.ends_with(".log")).unwrap();
    assert!(!staged[last].is_empty());
    let mut truncated = staged.clone();
    truncated.get_mut(last).unwrap().pop();
    assert!(snapshot::open(&truncated).is_err());
    let mut corrupt = staged;
    let current = corrupt.values_mut().find(|bytes| bytes.ends_with(KEY)).unwrap();
    current[0] ^= 1;
    assert!(snapshot::open(&corrupt).is_err());
}

/// 接受合法空写入批次，仍拒绝倒退、零序号或带尾随字节的空批次。
#[test]
fn empty_write_batches_replay_and_reject_malformed_variants() {
    let (mut db, options, root) = memory_db();
    db.put(KEY, b"\x01[\"before\"]").unwrap();
    db.flush().unwrap();
    let mut files = dump(&options, &root);
    let log_name = files.keys().rev().find(|name| name.ends_with(".log")).unwrap().clone();
    let log = files.get_mut(&log_name).unwrap();
    append_log_record(log, &empty_batch(3));
    append_log_record(log, &empty_batch(3));
    append_log_record(log, &put_batch(3, KEY, b"\x01[\"after\"]"));
    append_log_record(log, &empty_batch(4));
    assert_eq!(ids(&files), [paper("after")].into());
    let mut stale = files.clone();
    append_log_record(stale.get_mut(&log_name).unwrap(), &empty_batch(3));
    assert!(snapshot::open(&stale).is_err());
    let mut trailing = files.clone();
    let mut dirty = empty_batch(4);
    dirty.push(0);
    append_log_record(trailing.get_mut(&log_name).unwrap(), &dirty);
    assert!(snapshot::open(&trailing).is_err());
    let mut zero_seq = files;
    let zero_log = zero_seq.get_mut(&log_name).unwrap();
    zero_log.clear();
    append_log_record(zero_log, &empty_batch(0));
    assert!(snapshot::open(&zero_seq).is_err());
}

/// 缺少当前表或损坏数据块时停止迁移。
#[test]
fn corrupted_or_missing_table_is_rejected() {
    let (_db, options, root) = table_seed();
    let mut files = dump(&options, &root);
    let name = files.keys().find(|name| name.ends_with(".ldb")).unwrap().clone();
    files.get_mut(&name).unwrap()[0] ^= 1;
    assert!(snapshot::open(&files).is_err());
    files.remove(&name);
    assert!(snapshot::open(&files).is_err());
}

/// 只读取版本及来源都正确的现行键。
#[test]
fn ignores_other_origins_and_older_key_names() {
    let (mut db, _, _) = memory_db();
    db.put(b"_https://example.invalid\0\x01litboard.hiddenPurged.v1", b"\x01[\"foreign\"]").unwrap();
    db.put(b"_file://\0\x01litboard.hiddenPurged.v0", b"\x01[\"old\"]").unwrap();
    db.put(b"_file://\0\x00l\0i\0t\0", b"\x01[\"wrong-encoding\"]").unwrap();
    assert!(browser_ids(&mut db).unwrap().is_empty());
    db.put(KEY, b"\x01{\"yes\":false}").unwrap();
    assert_eq!(browser_ids(&mut db).unwrap(), [paper("yes")].into());
    db.put(KEY, b"\0\x5b").unwrap();
    assert!(browser_ids(&mut db).is_err());
    db.put(b"VERSION", b"2").unwrap();
    assert!(prefs::validate_version(&mut db).is_err());
}

/// 白名单只返回字段值与已知列名。
#[test]
fn preferences_are_bounded_and_whitelisted() {
    let (mut db, _, _) = memory_db();
    let key = |name: &str| format!("_file://\0\u{1}{name}");
    for (name, value) in [
        ("litboard.theme", "dark-nord"), ("litboard.fontScale", "1.2"),
        ("litboard.paneSizes", r#"{"left":12,"right":900}"#),
        ("litboard.shortcuts.v1", r#"{"pdfOnly":"ctrl+shift+p","bibkey":"arbitrary credential"}"#),
        ("litboard.leftSidebarCollapsed.v1", "1"), ("litboard.rightSidebarCollapsed.v1", "0"),
        ("litboard.tableColumns", r#"{"title":{"visible":false,"width":270},"year":{"visible":false},"unknown":{"visible":true}}"#),
        ("litboard.pdfSearchCase", "1"), ("litboard.pdfSearchWord", "invalid"),
        ("litboard.permissionMode", "allow-all"),
    ] { db.put(key(name).as_bytes(), format!("\u{1}{value}").as_bytes()).unwrap(); }
    let value = prefs::preferences(&mut db).unwrap();
    assert_eq!(value.theme.as_deref(), Some("dark-nord"));
    assert_eq!(value.font_scale_pct, Some(120));
    assert_eq!((value.left_pane_width, value.right_pane_width), (Some(160), Some(800)));
    assert_eq!(value.pdf_only_shortcut.as_deref(), Some("ctrl+shift+p"));
    assert_eq!(value.bibkey_shortcut, None);
    assert_eq!((value.pdf_find_case_sensitive, value.pdf_find_whole_word), (Some(true), None));
    assert_eq!((value.left_sidebar_collapsed, value.right_sidebar_collapsed), (Some(true), Some(false)));
    assert_eq!(value.table_columns.len(), 2);
    assert_eq!(value.table_columns["title"], LegacyTableColumn { visible: Some(true), width: Some(270) });
}

/// 读取三个 Electron 独立重启的合成样本。
#[cfg(windows)]
#[test]
#[ignore = "requires LITBOARD_LEGACY_STORAGE_FIXTURES"]
fn electron_44_local_storage_replays_real_synthetic_fixtures() {
    let fixtures = PathBuf::from(std::env::var_os("LITBOARD_LEGACY_STORAGE_FIXTURES").unwrap());
    for name in ["map", "array", "removed"] { check_fixture(&fixtures.join(name)); }
}

/// 读取 Electron 独立重启后的查找开关。
#[cfg(windows)]
#[test]
#[ignore = "requires LITBOARD_LEGACY_STORAGE_FIXTURES containing prefs"]
fn electron_44_pdf_find_replays_real_synthetic_fixture() {
    let fixtures = PathBuf::from(std::env::var_os("LITBOARD_LEGACY_STORAGE_FIXTURES").unwrap());
    let source = fixtures.join("prefs");
    let tmp = tempfile::tempdir().unwrap();
    let config = tmp.path().canonicalize().unwrap();
    let dest = copy_fixture(&source, &config);
    let before = hashes(&dest);
    let mut db = snapshot::open(&snapshot::capture(&config).unwrap()).unwrap();
    prefs::validate_version(&mut db).unwrap();
    let actual = prefs::preferences(&mut db).unwrap();
    let expected: Value = serde_json::from_slice(&std::fs::read(source.join("expected.json")).unwrap()).unwrap();
    assert_eq!(actual.pdf_find_case_sensitive, expected["prefs"]["pdfSearchCase"].as_str().map(|s| s == "1"));
    assert_eq!(actual.pdf_find_whole_word, expected["prefs"]["pdfSearchWord"].as_str().map(|s| s == "1"));
    assert_eq!(hashes(&dest), before);
}

/// 校验读入结果和临时源目录的文件哈希。
#[cfg(windows)]
fn check_fixture(source: &Path) {
    let tmp = tempfile::tempdir().unwrap();
    let config = tmp.path().canonicalize().unwrap();
    let dest = copy_fixture(source, &config);
    let before = hashes(&dest);
    let files = snapshot::capture(&config).unwrap();
    let mut db = snapshot::open(&files).unwrap();
    prefs::validate_version(&mut db).unwrap();
    let actual = browser_ids(&mut db).unwrap();
    let expected: Value = serde_json::from_slice(&std::fs::read(source.join("expected.json")).unwrap()).unwrap();
    let expected = if expected["data"].is_null() { BTreeSet::new() } else { hidden_ids(expected["data"].clone()).unwrap() };
    assert_eq!(actual, expected);
    assert!(!actual.contains(&paper("p_deleted_2")));
    assert_eq!(prefs::preferences(&mut db).unwrap().theme.as_deref(), Some("dark-nord"));
    assert_eq!(hashes(&dest), before);
}

/// 用临时副本打开离线浏览器样本。
#[cfg(windows)]
fn copy_fixture(source: &Path, config: &Path) -> PathBuf {
    let dest = config.join("Local Storage").join("leveldb");
    std::fs::create_dir_all(&dest).unwrap();
    for file in std::fs::read_dir(source.join("Local Storage").join("leveldb")).unwrap() {
        let file = file.unwrap();
        std::fs::copy(file.path(), dest.join(file.file_name())).unwrap();
    }
    dest
}

/// 创建启用 Snappy 的合成 LevelDB。
fn memory_db() -> (DB, Options, PathBuf) {
    let mut options = in_memory();
    options.compressor = 1;
    let root = PathBuf::from("test-legacy-db");
    let mut db = DB::open(&root, options.clone()).unwrap();
    db.put(b"VERSION", b"1").unwrap();
    (db, options, root)
}

/// 创建经历真实压缩的表和最新写日志。
fn table_seed() -> (DB, Options, PathBuf) {
    let (mut db, options, root) = memory_db();
    db.put(KEY, b"\x01[\"table\"]").unwrap();
    db.put(b"sample-padding", &[b'x'; 8_000]).unwrap();
    db.compact_range(b"", b"z").unwrap();
    db.flush().unwrap();
    (db, options, root)
}

/// 提取合成内存库的已落盘字节。
fn dump(options: &Options, root: &Path) -> snapshot::Files {
    options.env.children(root).unwrap().into_iter().map(|name| {
        let mut data = Vec::new();
        options.env.open_sequential_file(&root.join(&name)).unwrap().read_to_end(&mut data).unwrap();
        (name.to_str().unwrap().to_owned(), data)
    }).collect()
}

/// 将合成浏览器存储写到隔离目录。
#[cfg(windows)]
fn seed_browser(config: &Path, content: &str) -> PathBuf {
    let (mut db, options, root) = memory_db();
    let stored = [vec![0], content.encode_utf16().flat_map(u16::to_le_bytes).collect()].concat();
    db.put(KEY, &stored).unwrap();
    db.put(b"_file://\0\x01litboard.theme", b"\x01dark-nord").unwrap();
    db.put(b"_file://\0\x01litboard.pdfSearchCase", b"\x011").unwrap();
    db.put(b"_file://\0\x01litboard.pdfSearchWord", b"\x010").unwrap();
    db.flush().unwrap();
    let dest = config.join("Local Storage").join("leveldb");
    std::fs::create_dir_all(&dest).unwrap();
    for (name, bytes) in dump(&options, &root) { std::fs::write(dest.join(name), bytes).unwrap(); }
    std::fs::write(dest.join("LOCK"), []).unwrap();
    dest
}

/// 重新打开并读取测试用隐藏标记。
fn ids(files: &snapshot::Files) -> BTreeSet<PaperId> {
    let mut db = snapshot::open(files).unwrap();
    prefs::validate_version(&mut db).unwrap();
    browser_ids(&mut db).unwrap()
}

/// 构造空 LevelDB 写入批次字节。
fn empty_batch(start: u64) -> Vec<u8> {
    [start.to_le_bytes().as_slice(), &0_u32.to_le_bytes()].concat()
}

/// 构造单条写入的 LevelDB 批次字节。
fn put_batch(start: u64, key: &[u8], val: &[u8]) -> Vec<u8> {
    let mut out = [start.to_le_bytes().as_slice(), &1_u32.to_le_bytes(), &[1]].concat();
    for part in [key, val] {
        let mut n = part.len();
        while n >= 128 { out.push((n as u8 & 127) | 128); n >>= 7; }
        out.push(n as u8);
        out.extend_from_slice(part);
    }
    out
}

/// 向日志缓冲区追加完整 LevelDB 记录帧。
fn append_log_record(log: &mut Vec<u8>, payload: &[u8]) {
    let mut body = Vec::with_capacity(1 + payload.len());
    body.push(1);
    body.extend_from_slice(payload);
    log.extend_from_slice(&framing::masked_crc(&body));
    log.extend_from_slice(&(payload.len() as u16).to_le_bytes());
    log.extend_from_slice(&body);
}

/// 生成合成文献 ID。
fn paper(text: &str) -> PaperId { PaperId::new(text).unwrap() }

/// 为隔离库的源文件记录 SHA-256。
#[cfg(windows)]
fn hashes(path: &Path) -> std::collections::BTreeMap<String, String> {
    std::fs::read_dir(path).unwrap().map(|file| {
        let file = file.unwrap();
        let digest = Sha256::digest(std::fs::read(file.path()).unwrap());
        (file.file_name().into_string().unwrap(), hex::encode(digest))
    }).collect()
}

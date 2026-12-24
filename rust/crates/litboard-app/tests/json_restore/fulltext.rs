//! 恢复后全文索引保留、失效与事务回滚。

use super::support::{TestLibrary, assert_original};
use litboard_app::AppState;
use litboard_search::{FulltextEntry, FulltextSearchOptions, FulltextStore};
use litboard_ui::UiAction;
use rusqlite::Connection;
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};

/// 验证恢复清除失效全文索引并保留可验证正文及阅读位置。
#[test]
fn restore_prunes_stale_fulltext_and_keeps_verified_content() {
    let tmp = TestLibrary::new();
    let path = prepare_indexed_restore(&tmp);
    let store = tmp.fulltext();
    let mut app = tmp.open();
    app.dispatch(UiAction::ToggleFulltextSearch);
    app.dispatch(UiAction::SearchChanged("OldBodyNeedle".into()));
    assert_eq!(app.view.visible_papers.len(), 1);
    app.import_local_files(&[path]);
    let msg = app.dispatch(UiAction::ConfirmJsonRestore).toast.unwrap();
    assert!(msg.contains("已从 JSON 备份恢复"), "{msg}");
    assert_stale_indexes_removed(&store);
    assert_restored_search(&mut app);
    drop(app);
    drop(store);
    let store = tmp.fulltext();
    assert_one_hit(&store, "StableBodyNeedle");
    assert_eq!(store.stats().unwrap().entries, 1);
    assert_eq!(tmp.reopen_service().get_read_position("test-setting").unwrap(), Some(json!(3)));
}

/// 构造含指定路径及指纹附件的文献快照。
fn attachment_paper(id: &str, path: &Path, fingerprint: &str) -> Value {
    json!({
        "id": id,
        "title": id,
        "attachments": [{
            "id": format!("att_{id}"), "kind": "pdf", "path": path, "fingerprint": fingerprint
        }]
    })
}

/// 准备区分内容修改、删除、移动及未变附件的恢复备份。
fn prepare_indexed_restore(tmp: &TestLibrary) -> PathBuf {
    let old = tmp.pdf("old.pdf", "OldBodyNeedle");
    let new = tmp.pdf("new.pdf", "NewBodyNeedle");
    let stable = tmp.pdf("stable.pdf", "StableBodyNeedle");
    let stale_file = tmp.0.join("stale.pdf");
    fs::copy(&old, &stale_file).unwrap();
    let old_hash = litboard_assets::sha256_file(&old).unwrap().0;
    let new_hash = litboard_assets::sha256_file(&new).unwrap().0;
    let stable_hash = litboard_assets::sha256_file(&stable).unwrap().0;
    let original = json!({"papers": [
        attachment_paper("changed", &old, &old_hash),
        attachment_paper("removed", &old, &old_hash),
        attachment_paper("stale_hash", &stale_file, &old_hash),
        attachment_paper("stable", &stable, &stable_hash),
        attachment_paper("moved", &stable, &stable_hash)
    ]});
    seed_fulltext(tmp, original, &old_hash, &stable_hash);
    let renamed = tmp.0.join("moved.pdf");
    fs::copy(&stable, &renamed).unwrap();
    fs::copy(&new, &stale_file).unwrap();
    let next = json!({"papers": [
        attachment_paper("changed", &new, &new_hash),
        attachment_paper("stale_hash", &stale_file, &old_hash),
        attachment_paper("stable", &stable, &stable_hash),
        attachment_paper("moved", &renamed, &stable_hash)
    ]});
    tmp.snapshot_file("restore.json", &next)
}

/// 写入恢复前快照、阅读位置及对应附件全文索引。
fn seed_fulltext(tmp: &TestLibrary, original: Value, old_hash: &str, stable_hash: &str) {
    let mut svc = tmp.reopen_service();
    svc.replace_all(serde_json::from_value(original).unwrap()).unwrap();
    svc.set_read_position("test-setting", &json!(3)).unwrap();
    drop(svc);
    let store = tmp.fulltext();
    for (id, fp, text) in [
        ("changed", old_hash, "OldBodyNeedle"),
        ("removed", old_hash, "RemovedBodyNeedle"),
        ("stale_hash", old_hash, "StaleBodyNeedle"),
        ("stable", stable_hash, "StableBodyNeedle"),
        ("moved", stable_hash, "MovedBodyNeedle"),
    ] {
        store.put(&FulltextEntry {
            paper_id: id.into(),
            attachment_id: format!("att_{id}"),
            fingerprint: fp.into(),
            method: "extract".into(),
            pages: vec![text.into(), format!("旧正文{text}")],
            updated_at: 1,
        }).unwrap();
    }
}

/// 核对失效附件全文记录及搜索命中均已清除。
fn assert_stale_indexes_removed(store: &FulltextStore) {
    for id in ["changed", "removed", "stale_hash", "moved"] {
        assert!(store.get(id, &format!("att_{id}"), false).unwrap().is_none(), "stale pdf_text for {id}");
    }
    for needle in [
        "OldBodyNeedle", "RemovedBodyNeedle", "StaleBodyNeedle", "MovedBodyNeedle", "旧正文OldBodyNeedle"
    ] {
        let hits = store.search(needle, FulltextSearchOptions::default()).unwrap().hits;
        assert!(hits.is_empty(), "stale query {needle}");
    }
    assert_eq!(store.stats().unwrap().entries, 1);
}

/// 核对恢复后旧正文不可检索且有效正文可命中。
fn assert_restored_search(app: &mut AppState) {
    app.dispatch(UiAction::ToggleFulltextSearch);
    app.dispatch(UiAction::SearchChanged("OldBodyNeedle".into()));
    assert!(app.view.visible_papers.is_empty());
    app.dispatch(UiAction::SearchChanged("StableBodyNeedle".into()));
    assert_eq!(app.view.visible_papers.len(), 1);
    assert_eq!(app.view.visible_papers[0].id.as_str(), "stable");
}

/// 核对指定全文查询仅有一个命中。
fn assert_one_hit(store: &FulltextStore, needle: &str) {
    assert_eq!(store.search(needle, FulltextSearchOptions::default()).unwrap().hits.len(), 1);
}

/// 验证恢复事务回滚或索引并发写入时保留原库。
#[test]
fn restore_fulltext_rollback_and_external_write_preserve_original() {
    let tmp = TestLibrary::new();
    tmp.seed();
    let store = tmp.fulltext();
    let mut entry = FulltextEntry {
        paper_id: "original".into(),
        attachment_id: "old_attachment".into(),
        fingerprint: String::new(),
        method: "extract".into(),
        pages: vec!["OldIndexNeedle".into()],
        updated_at: 1,
    };
    store.put(&entry).unwrap();
    let db = Connection::open(tmp.0.join("lib/litboard.sqlite")).unwrap();
    install_rollback_trigger(&db);
    let mut app = tmp.open();
    assert_rollback(&mut app, &tmp, &store);
    db.execute_batch("DROP TRIGGER fail_restore_index").unwrap();
    assert_concurrent_index_write(&mut app, &tmp, &store, &mut entry);
    drop(app);
    drop(store);
    assert_fulltext_reopen(&tmp);
}

/// 安装使恢复插入事务失败的数据库触发器。
fn install_rollback_trigger(db: &Connection) {
    db.execute_batch(
        "CREATE TRIGGER fail_restore_index BEFORE INSERT ON papers WHEN NEW.id = 'restored'
         BEGIN SELECT RAISE(ABORT,'rollback injected'); END"
    ).unwrap();
}

/// 核对注入故障导致恢复回滚并保留旧库和索引。
fn assert_rollback(app: &mut AppState, tmp: &TestLibrary, store: &FulltextStore) {
    app.import_local_files(&[tmp.backup()]);
    let msg = app.dispatch(UiAction::ConfirmJsonRestore).toast.unwrap();
    assert!(msg.contains("rollback injected"), "{msg}");
    assert_original(app);
    assert_one_hit(store, "OldIndexNeedle");
    assert_eq!(store.stats().unwrap().entries, 1);
}

/// 模拟预览后外部索引写入并核对恢复被拒绝。
fn assert_concurrent_index_write(app: &mut AppState, tmp: &TestLibrary, store: &FulltextStore, entry: &mut FulltextEntry) {
    app.import_local_files(&[tmp.backup()]);
    entry.pages = vec!["ConcurrentIndexNeedle".into()];
    store.put(entry).unwrap();
    let msg = app.dispatch(UiAction::ConfirmJsonRestore).toast.unwrap();
    assert!(msg.contains("已变化"), "{msg}");
    assert_original(app);
}

/// 重开核对并发更新的索引保留及普通替换的索引契约。
fn assert_fulltext_reopen(tmp: &TestLibrary) {
    assert_original(&tmp.open());
    let store = tmp.fulltext();
    assert_one_hit(&store, "ConcurrentIndexNeedle");
    assert_eq!(store.stats().unwrap().entries, 1);
    // 普通整库替换继续由原调用方管理全文表。
    tmp.reopen_service().replace_all(serde_json::from_value(json!({"papers":[]})).unwrap()).unwrap();
    assert_eq!(store.stats().unwrap().entries, 1);
}

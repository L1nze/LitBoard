//! 使用隔离目录和内存 WebDAV 验证空库决议。

#[path = "../../litboard-sync/tests/common/mod.rs"]
mod common;

use common::MockWebDav;
use litboard_app::settings_webdav::{
    WebDavSyncEnv, apply_resolved_sync_plan, build_sync_plan_from_remote,
};
use litboard_model::WorkspaceSnapshot;
use litboard_sync::{
    ConflictChoice, SyncMode, SyncPlan, create_sync_envelope, envelope::workspace_content_hash,
    ledger_store::{SyncState, remote_key}, parse_sync_envelope,
};
use serde_json::json;
use std::{collections::BTreeMap, path::Path};

const LIBRARY: &str = "/dav/LitBoard/litboard-library.json";
const RESET: &str = "__litboard_local_empty_reset__";

/// 生成共享标识的五类记录。
fn rows(id: &str, text: &str) -> WorkspaceSnapshot {
    serde_json::from_value(json!({
        "papers": [{"id":id,"title":text}],
        "notes": [{"id":id,"title":text,"createdAt":1,"updatedAt":1}],
        "folders": [{"id":id,"name":text}],
        "savedSearches": [{"id":id,"name":text,"query":"paper"}],
        "tagColorRecords": [{"tag":id,"color":"#123456"}]
    })).unwrap()
}

/// 合并合成库的各类记录。
fn combine(mut left: WorkspaceSnapshot, right: WorkspaceSnapshot) -> WorkspaceSnapshot {
    left.papers.extend(right.papers);
    left.notes.extend(right.notes);
    left.folders.extend(right.folders);
    left.saved_searches.extend(right.saved_searches);
    left.tag_color_records.extend(right.tag_color_records);
    left
}

/// 创建仅用于内存传输的同步配置。
fn env(dir: &Path) -> WebDavSyncEnv {
    WebDavSyncEnv {
        opts: MockWebDav::default_options(), base_url: "https://dav.example.test/dav".into(),
        relative_folder: "LitBoard".into(), config_dir: dir.to_owned(),
        password: "fixture".into(), portable_local: Default::default(), sleep_enabled: false,
    }
}

/// 建立绑定到模拟目标的原始基线。
fn state(env: &WebDavSyncEnv, workspace: WorkspaceSnapshot) -> SyncState {
    SyncState { remote_key: remote_key(&env.opts), workspace, pins: Default::default(), restored: false }
}

/// 写入模拟云端快照。
fn cloud(workspace: &WorkspaceSnapshot) -> MockWebDav {
    let mut cloud = MockWebDav::default();
    cloud.seed_file(LIBRARY, serde_json::to_vec(&create_sync_envelope(workspace)).unwrap());
    cloud
}

/// 生成真实同步入口的对照计划。
fn preview(env: &WebDavSyncEnv, base: SyncState, local: WorkspaceSnapshot, remote: &WorkspaceSnapshot) -> SyncPlan {
    build_sync_plan_from_remote(cloud(remote), env, Some(base), local, SyncMode::Sync, 2).unwrap()
}

/// 生成独立的空库确认选择。
fn decision(choice: ConflictChoice) -> BTreeMap<String, ConflictChoice> {
    BTreeMap::from([(RESET.into(), choice)])
}

/// 比较各类记录的完整云端内容。
fn assert_catalog(actual: &WorkspaceSnapshot, expected: &WorkspaceSnapshot) {
    assert_eq!(workspace_content_hash(actual), workspace_content_hash(expected), "{actual:?}");
}

/// 确认本机清空后旧记录保持删除。
#[test]
fn confirmed_reset_does_not_restore_unchanged_rows() {
    let dir = tempfile::tempdir().unwrap();
    let env = env(dir.path());
    let base = rows("old", "原记录");
    let empty: WorkspaceSnapshot = serde_json::from_value(json!({})).unwrap();
    let mut previous = state(&env, base.clone());
    previous.restored = true;
    let plan = preview(&env, previous, empty.clone(), &base);
    assert!(plan.requires_resolution);
    let choices = decision(ConflictChoice::Local);
    assert!(apply_resolved_sync_plan(cloud(&base), &env, &plan, &choices, false).is_err());
    let commit = apply_resolved_sync_plan(cloud(&base), &env, &plan, &choices, true).unwrap();
    assert_eq!(commit.applied.local_workspace, empty);
    assert_eq!(commit.applied.cloud_workspace, empty);
    assert!(commit.backup_created);
    let backup = std::fs::read_dir(dir.path().join("sync-history")).unwrap()
        .filter_map(Result::ok).find(|entry| entry.file_name().to_string_lossy().starts_with("library-")).unwrap();
    let original = parse_sync_envelope(&std::fs::read_to_string(backup.path()).unwrap()).unwrap();
    assert_catalog(&original.to_workspace(), &base);
}

/// 清空选择保留两端新增及云端修改。
#[test]
fn reset_preserves_edits_additions_and_local_rows() {
    let dir = tempfile::tempdir().unwrap();
    let env = env(dir.path());
    let unchanged = rows("old", "原记录");
    let base = combine(unchanged.clone(), rows("edited", "原内容"));
    let mut edited = rows("edited", "云端已修改");
    edited.tag_color_records[0].color = "#654321".into();
    let additions = combine(edited, rows("new", "云端新增"));
    let remote = combine(unchanged, additions.clone());
    let mut local = rows("local", "本机仍有");
    local.papers.clear();
    let plan = preview(&env, state(&env, base), local.clone(), &remote);
    assert!(plan.conflicts.is_empty());
    let choices = decision(ConflictChoice::Local);
    let applied = apply_resolved_sync_plan(cloud(&remote), &env, &plan, &choices, true).unwrap().applied;
    let expected = combine(local, additions);
    assert_catalog(&applied.local_workspace, &expected);
    assert_catalog(&applied.cloud_workspace, &expected);
}

/// 清空选择不能代替逐条冲突决议。
#[test]
fn reset_still_requires_conflict_choice() {
    let dir = tempfile::tempdir().unwrap();
    let env = env(dir.path());
    let base = rows("old", "原内容");
    let mut remote = base.clone();
    remote.notes[0].title = "云端编辑".into();
    let mut local: WorkspaceSnapshot = serde_json::from_value(json!({})).unwrap();
    local.notes = rows("old", "本机编辑").notes;
    let plan = preview(&env, state(&env, base), local, &remote);
    let mut choices = decision(ConflictChoice::Local);
    assert!(apply_resolved_sync_plan(cloud(&remote), &env, &plan, &choices, true).unwrap_err().contains("冲突"));
    assert_eq!(plan.conflicts.len(), 1);
    choices.insert(plan.conflicts[0].conflict_id.clone(), ConflictChoice::Remote);
    let applied = apply_resolved_sync_plan(cloud(&remote), &env, &plan, &choices, true).unwrap().applied;
    assert_eq!(applied.cloud_workspace.notes, remote.notes);
    assert_eq!(applied.local_workspace.notes, remote.notes);
}

/// 核对恢复云端与双方为空的两种选择。
#[test]
fn reset_restore_recovers_all_collections() {
    let dir = tempfile::tempdir().unwrap();
    let env = env(dir.path());
    let base = rows("old", "原记录");
    let empty: WorkspaceSnapshot = serde_json::from_value(json!({})).unwrap();
    for (remote, choice, expected) in [
        (&base, ConflictChoice::Remote, &base),
        (&empty, ConflictChoice::Remote, &base),
        (&empty, ConflictChoice::Local, &empty),
    ] {
        let plan = preview(&env, state(&env, base.clone()), empty.clone(), remote);
        let choices = decision(choice);
        let applied = apply_resolved_sync_plan(cloud(remote), &env, &plan, &choices, true).unwrap().applied;
        assert_catalog(&applied.local_workspace, expected);
        assert_catalog(&applied.cloud_workspace, expected);
    }
}

/// 旧协议缺少基线集合时拒绝清空。
#[test]
fn reset_requires_review_if_collection_was_omitted() {
    let dir = tempfile::tempdir().unwrap();
    let env = env(dir.path());
    let base = rows("old", "原记录");
    let mut legacy = serde_json::to_value(create_sync_envelope(&base)).unwrap();
    legacy.as_object_mut().unwrap().remove("notes");
    let mut cloud = MockWebDav::default();
    cloud.seed_file(LIBRARY, serde_json::to_vec(&legacy).unwrap());
    let empty = serde_json::from_value(json!({})).unwrap();
    let plan = build_sync_plan_from_remote(cloud, &env, Some(state(&env, base)),
        empty, SyncMode::Sync, 2).unwrap();
    let choices = decision(ConflictChoice::Local);
    let error = apply_resolved_sync_plan(MockWebDav::default(), &env, &plan, &choices, true).unwrap_err();
    assert!(error.contains("集合缺失") && error.contains("重新同步"));
}

/// 远端版本变化后清空计划失效。
#[test]
fn reset_rejects_changed_cloud_version() {
    let dir = tempfile::tempdir().unwrap();
    let env = env(dir.path());
    let base = rows("old", "原记录");
    let empty = serde_json::from_value(json!({})).unwrap();
    let plan = preview(&env, state(&env, base.clone()), empty, &base);
    let mut changed = cloud(&base);
    let body = changed.files[LIBRARY].body.clone();
    changed.seed_file(LIBRARY, body);
    let choices = decision(ConflictChoice::Local);
    let error = apply_resolved_sync_plan(changed, &env, &plan, &choices, true).unwrap_err();
    assert!(error.contains("云端库已变化"));
    assert!(!dir.path().join("sync-history").exists());
}

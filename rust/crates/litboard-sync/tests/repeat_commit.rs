//! 隔离模拟器验证同步稳态请求、中断续传与远端竞争。

mod common;
#[path = "repeat_commit/pins.rs"]
mod pins;
use common::{MockWebDav, ws_with_papers};
use litboard_protocol::{PaperSnapshot, WorkspaceSnapshot};
use litboard_sync::{FullSyncCommitParams, FullSyncCommitResult, SyncError, SyncMode, SyncPlanInput,
    WebDavMethod, WebDavOptions, WebDavRequest, WebDavResponse, WebDavTransport, apply_sync_plan,
    commit_full_sync_to_webdav, create_sync_plan, read_remote_library};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

#[derive(Default)]
struct CountingDav {
    server: MockWebDav,
    requests: usize,
    library_puts: usize,
    asset_puts: usize,
    asset_bytes: usize,
    backups: usize,
    fail_library_put: bool,
}

impl WebDavTransport for &mut CountingDav {
    /// 统计模拟同步请求、上传及备份并可注入库写入故障。
    fn execute(&mut self, request: WebDavRequest) -> Result<WebDavResponse, SyncError> {
        self.requests += 1;
        if request.method == WebDavMethod::Put && request.url.ends_with("litboard-library.json") {
            self.library_puts += 1;
            if self.fail_library_put {
                return Err(SyncError::Transport("injected interruption before library write".into()));
            }
        }
        if request.method == WebDavMethod::Put && request.url.contains("/attachments/") {
            self.asset_puts += 1;
            self.asset_bytes += request.body.len();
        }
        if request.method == WebDavMethod::Copy || (request.method == WebDavMethod::Put && request.url.contains("/backups/")) {
            self.backups += 1;
        }
        self.server.execute(request)
    }
}

impl CountingDav {
    /// 返回模拟同步的请求、上传次数、字节及备份计数。
    fn counts(&self) -> (usize, usize, usize, usize, usize) {
        (self.requests, self.library_puts, self.asset_puts, self.asset_bytes, self.backups)
    }
}

/// 创建含本地合成PDF附件的同步测试工作区。
fn local_workspace(root: &Path) -> WorkspaceSnapshot {
    let path = root.join("sample.pdf");
    fs::write(&path, b"synthetic PDF content").unwrap();
    let paper: PaperSnapshot = serde_json::from_value(serde_json::json!({
        "id":"p1", "title":"Isolated sync sample", "updatedAt":1, "attachments":[{
            "id":"a1", "kind":"pdf", "fileName":"sample.pdf", "path":path, "addedAt":1
        }]
    })).unwrap();
    ws_with_papers(vec![paper])
}

/// 构造隔离WebDAV同步提交参数。
fn params<'a>(opts: &'a WebDavOptions, root: &'a Path, now: u64) -> FullSyncCommitParams<'a> {
    FullSyncCommitParams { opts, base_url: "https://dav.example.test/dav", relative_folder: "LitBoard",
        config_dir: root, password: "", portable_local: None, sleep_enabled: false, now_ms: now, skip_unchanged_assets: false }
}

/// 读取模拟远端库、生成并应用计划后执行同步提交。
fn commit(mut dav: &mut CountingDav, root: &Path, local: WorkspaceSnapshot, base: Option<WorkspaceSnapshot>, now: u64)
    -> Result<FullSyncCommitResult, SyncError> {
    let opts = MockWebDav::default_options();
    let remote = read_remote_library(&mut dav, &opts)?;
    let plan = create_sync_plan(&SyncPlanInput { base, local, remote: remote.envelope.to_workspace(),
        mode: SyncMode::Sync, now: now as i64, remote_etag: remote.etag.clone(), pins: BTreeMap::new() });
    let applied = apply_sync_plan(&plan, &BTreeMap::new(), false)?;
    commit_full_sync_to_webdav(&mut *dav, &params(&opts, root, now), applied, remote.etag.as_deref())
}

/// 计算两次同步请求及写入统计的增量。
fn delta(before: (usize, usize, usize, usize, usize), after: (usize, usize, usize, usize, usize))
    -> (usize, usize, usize, usize, usize) {
    (after.0-before.0, after.1-before.1, after.2-before.2, after.3-before.3, after.4-before.4)
}

/// 验证无变化同步不重写云端库、不上传附件及不备份。
#[test]
fn unchanged_sync_does_not_rewrite_library_or_backup() {
    let root = tempfile::tempdir().unwrap();
    let mut dav = CountingDav::default();
    let first = commit(&mut dav, root.path(), local_workspace(root.path()), None, 1).unwrap();
    let before = dav.counts();
    let original = first.applied.local_workspace;
    let repeated = commit(&mut dav, root.path(), original.clone(),
        Some(first.applied.cloud_workspace), 2).unwrap();
    let requests = delta(before, dav.counts());
    println!("repeat (requests, library_puts, asset_puts, bytes, backups)={requests:?}");
    assert_eq!((requests.1, requests.2, requests.3, requests.4), (0, 0, 0, 0));
    assert!(!repeated.backup_created);
    assert_eq!(repeated.applied.local_workspace, original);
    assert_eq!(repeated.assets.verified, 1);
}

/// 验证首次同步中断后重试复用已核验附件。
#[test]
fn interrupted_first_sync_reuses_verified_attachment() {
    let root = tempfile::tempdir().unwrap();
    let mut dav = CountingDav { fail_library_put: true, ..Default::default() };
    let local = local_workspace(root.path());
    assert!(commit(&mut dav, root.path(), local.clone(), None, 1).is_err());
    assert_eq!(dav.asset_puts, 1);
    dav.fail_library_put = false;
    let before = dav.counts();
    let finished = commit(&mut dav, root.path(), local, None, 2).unwrap();
    let requests = delta(before, dav.counts());
    println!("resume (requests, library_puts, asset_puts, bytes, backups)={requests:?}");
    assert_eq!((requests.2, requests.3), (0, 0));
    assert_eq!(finished.assets.verified, 1);
}

/// 验证附件更新中断时保留旧云对象，重试复用新对象。
#[test]
fn changed_attachment_interruption_keeps_old_cloud_object_and_reuses_new() {
    let root = tempfile::tempdir().unwrap();
    let mut dav = CountingDav::default();
    let first = commit(&mut dav, root.path(), local_workspace(root.path()), None, 1).unwrap();
    let old = first.applied.cloud_workspace.papers[0].attachments[0].cloud_name.clone();
    let old_path = format!("/dav/LitBoard/attachments/{old}");
    let old_bytes = dav.server.files[&old_path].body.clone();
    let mut local = first.applied.local_workspace;
    fs::write(&local.papers[0].attachments[0].path, b"updated synthetic PDF").unwrap();
    local.papers[0].updated_at = 2;
    dav.fail_library_put = true;
    assert!(commit(&mut dav, root.path(), local.clone(), Some(first.applied.cloud_workspace.clone()), 2).is_err());
    assert_eq!(dav.server.files[&old_path].body, old_bytes);
    dav.fail_library_put = false;
    let before = dav.counts();
    let finished = commit(&mut dav, root.path(), local, Some(first.applied.cloud_workspace), 3).unwrap();
    assert_eq!(delta(before, dav.counts()).2, 0);
    let name = &finished.applied.cloud_workspace.papers[0].attachments[0].cloud_name;
    assert_ne!(name, &old);
    assert_eq!(dav.server.files[&format!("/dav/LitBoard/attachments/{name}")].body, b"updated synthetic PDF");
    assert_eq!(dav.server.files[&old_path].body, old_bytes);
}

/// 验证过期远端计划拒绝库写入、附件上传及备份。
#[test]
fn stale_remote_plan_cannot_upload_objects() {
    let root = tempfile::tempdir().unwrap();
    let mut dav = CountingDav::default();
    let opts = MockWebDav::default_options();
    let first = commit(&mut dav, root.path(), local_workspace(root.path()), None, 1).unwrap();
    let mut local = first.applied.local_workspace;
    fs::write(&local.papers[0].attachments[0].path, b"new attachment version").unwrap();
    local.papers[0].updated_at = 2;
    let remote = read_remote_library(&mut &mut dav, &opts).unwrap();
    let plan = create_sync_plan(&SyncPlanInput { base: Some(first.applied.cloud_workspace), local,
        remote: remote.envelope.to_workspace(), mode: SyncMode::Sync, now: 2,
        remote_etag: None, pins: BTreeMap::new() });
    let applied = apply_sync_plan(&plan, &BTreeMap::new(), false).unwrap();
    let mut changed = remote.envelope;
    changed.papers[0].title = "Concurrent cloud edit".into();
    dav.server.seed_file(&opts.file_url, serde_json::to_vec(&changed).unwrap());
    let before = dav.counts();
    let error = commit_full_sync_to_webdav(&mut dav, &params(&opts, root.path(), 2), applied, None).unwrap_err();
    assert!(matches!(error, SyncError::RemoteChanged(_)));
    let observed = delta(before, dav.counts());
    assert_eq!((observed.1, observed.2, observed.4), (0, 0, 0));
}

/// 验证同名笔记资产可分别上传并跨设备恢复正确内容。
#[test]
fn note_assets_are_synced_and_restored_across_devices() {
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut dav = CountingDav::default();
    let mut ws = ws_with_papers(vec![]);
    let first_path = a.path().join("first.png");
    let second_path = a.path().join("second.png");
    fs::write(&first_path, b"first image").unwrap();
    fs::write(&second_path, b"second image").unwrap();
    ws.notes.push(serde_json::from_value(serde_json::json!({"id":"n1", "content":"note", "createdAt":1, "updatedAt":1,
        "assets":[{"fileName":"same.png","path":first_path,"addedAt":1},
        {"fileName":"same.png","path":second_path,"addedAt":1}]})).unwrap());
    let first = commit(&mut dav, a.path(), ws, None, 1).unwrap();
    assert_eq!(first.assets.uploaded, 2);
    let cloud = first.applied.cloud_workspace.notes[0].assets.as_ref().unwrap();
    assert!(cloud.iter().all(|asset| asset.path.is_empty() && !asset.cloud_hash.is_empty()));
    assert_ne!(cloud[0].cloud_name, cloud[1].cloud_name);
    let restored = commit(&mut dav, b.path(), ws_with_papers(vec![]), None, 2).unwrap();
    assert_eq!(restored.assets.downloaded, 2);
    let assets = restored.applied.local_workspace.notes[0].assets.as_ref().unwrap();
    assert_eq!(fs::read(&assets[0].path).unwrap(), b"first image");
    assert_eq!(fs::read(&assets[1].path).unwrap(), b"second image");
    assert_ne!(assets[0].path, assets[1].path);
}

/// 两端已对齐内容时轮流复核不回退时间或重写云库。
#[test]
fn alternating_devices_keep_cloud_update_time() {
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let opts = MockWebDav::default_options();
    let mut dav = CountingDav::default();
    let ws: WorkspaceSnapshot = serde_json::from_value(serde_json::json!({"papers":[{
        "id":"p1", "title":"Aligned", "updatedAt":200, "addedAt":10
    }]})).unwrap();
    let first = commit(&mut dav, a.path(), ws.clone(), None, 200).unwrap();
    let mut cloud = first.applied.envelope;
    let newer = 1798076545181_i64;
    cloud.papers[0].updated_at = newer;
    dav.server.seed_file(&opts.file_url, serde_json::to_vec(&cloud).unwrap());
    let (mut local_a, mut local_b) = (cloud.to_workspace(), ws);
    let (mut base_a, mut base_b) = (cloud.to_workspace(), first.applied.cloud_workspace);
    let before = dav.counts();
    for tick in 1..=3 {
        for (dir, local, base) in [(a.path(), &mut local_a, &mut base_a), (b.path(), &mut local_b, &mut base_b)] {
            let result = commit(&mut dav, dir, local.clone(), Some(base.clone()), newer as u64 + tick).unwrap();
            assert_eq!(result.applied.local_workspace.papers[0].updated_at, newer);
            assert_eq!(result.applied.envelope.papers[0].updated_at, newer);
            *local = result.applied.local_workspace;
            *base = result.applied.cloud_workspace;
        }
    }
    assert_eq!((delta(before, dav.counts()).1, delta(before, dav.counts()).4), (0, 0));
}

/// 同步分叉时非冲突附件也必须写入已核验登记。
#[test]
fn pinned_conflict_keeps_new_shared_attachment_registration() {
    let root = tempfile::tempdir().unwrap();
    let opts = MockWebDav::default_options();
    let mut dav = CountingDav::default();
    let mut local = local_workspace(root.path());
    let mut base = local.clone();
    base.papers[0].attachments.clear();
    base.papers[0].title = "Base".into();
    let first = commit(&mut dav, root.path(), base, None, 1).unwrap();
    let mut remote = first.applied.envelope;
    remote.papers[0].title = "Remote title".into();
    remote.papers[0].updated_at = 3;
    local.papers[0].title = "Local title".into();
    local.papers[0].updated_at = 2;
    let etag = dav.server.seed_file(&opts.file_url, serde_json::to_vec(&remote).unwrap());
    let plan = create_sync_plan(&SyncPlanInput { base: Some(first.applied.cloud_workspace), local,
        remote: remote.to_workspace(), mode: SyncMode::Sync, now: 4, remote_etag: Some(etag.clone()), pins: BTreeMap::new() });
    let decisions = plan.conflicts.iter().map(|c| (c.conflict_id.clone(), litboard_sync::ConflictChoice::Local)).collect();
    let applied = apply_sync_plan(&plan, &decisions, false).unwrap();
    let result = commit_full_sync_to_webdav(&mut dav, &params(&opts, root.path(), 4), applied, Some(&etag)).unwrap();
    assert_eq!(result.applied.local_workspace.papers[0].title, "Local title");
    let paper = &result.applied.envelope.papers[0];
    assert_eq!(paper.title, "Remote title");
    assert!(!paper.attachments[0].cloud_name.is_empty());
    assert!(paper.attachments[0].cloud_hash.is_some());
    let next = create_sync_plan(&SyncPlanInput { base: Some(result.applied.cloud_workspace.clone()), local: result.applied.local_workspace,
        remote: result.applied.cloud_workspace, mode: SyncMode::Sync, now: 5, remote_etag: None, pins: result.applied.pins });
    assert!(next.active_pins.contains_key("papers:p1"));
}

/// 重复保存不能把上一份有效历史挤掉。
#[test]
fn unchanged_baseline_preserves_last_distinct_backup() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("sync-base.json");
    let backup = root.path().join("sync-base.json.bak");
    let old = vec![1u8; 65_537];
    let mut next = old.clone();
    next[65_536] = 2;
    litboard_sync::atomic_write_with_bak(&path, &old).unwrap();
    litboard_sync::atomic_write_with_bak(&path, &next).unwrap();
    litboard_sync::atomic_write_with_bak(&path, &next).unwrap();
    assert_eq!(fs::read(backup).unwrap(), old);
    assert_eq!(fs::read(path).unwrap(), next);
}

/// 验证增量台账落盘与实时进度回调正常触发。
#[test]
fn incremental_ledger_and_sync_progress_callback_work() {
    let root = tempfile::tempdir().unwrap();
    let mut dav = CountingDav::default();
    let opts = MockWebDav::default_options();
    let local = local_workspace(root.path());
    let remote = read_remote_library(&mut &mut dav, &opts).unwrap();
    let plan = create_sync_plan(&SyncPlanInput { base: None, local, remote: remote.envelope.to_workspace(),
        mode: SyncMode::Sync, now: 10, remote_etag: remote.etag.clone(), pins: BTreeMap::new() });
    let applied = apply_sync_plan(&plan, &BTreeMap::new(), false).unwrap();
    let messages = std::sync::Mutex::new(Vec::new());
    let cb = |msg: String| { messages.lock().unwrap().push(msg); };
    let res = litboard_sync::commit_full_sync_to_webdav_with_progress(
        &mut dav, &params(&opts, root.path(), 10), applied, remote.etag.as_deref(), Some(&cb),
    ).unwrap();
    assert_eq!(res.assets.uploaded, 1);
    assert!(!messages.lock().unwrap().is_empty());
}

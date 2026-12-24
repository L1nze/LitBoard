//! 隔离 WebDAV 核验附件分叉、共同登记与提交中断。

use super::*;
use litboard_sync::{AppliedSyncPlan, ConflictChoice, save_sync_base, save_sync_pins};

/// 创建两设备相同基线，再分别修改同一附件。
fn conflicting_assets(dav: &mut CountingDav, a: &Path, b: &Path) -> (AppliedSyncPlan, String, WorkspaceSnapshot) {
    let opts = MockWebDav::default_options();
    let first = commit(dav, a, local_workspace(a), None, 1).unwrap();
    let other = commit(dav, b, ws_with_papers(vec![]), None, 2).unwrap();
    let base = first.applied.cloud_workspace;
    let mut local = first.applied.local_workspace;
    let mut remote_edit = other.applied.local_workspace;
    edit_attachment(&mut remote_edit, "remote.pdf", b"remote version", 3);
    let remote = commit(dav, b, remote_edit, Some(base.clone()), 3).unwrap();
    edit_attachment(&mut local, "local.pdf", b"local version", 4);
    add_shared_attachment(a, &mut local);
    let observed = read_remote_library(&mut &mut *dav, &opts).unwrap();
    let plan = create_sync_plan(&SyncPlanInput { base: Some(base), local,
        remote: remote.applied.cloud_workspace, mode: SyncMode::Sync, now: 4,
        remote_etag: observed.etag.clone(), pins: BTreeMap::new() });
    assert_eq!(plan.conflicts.len(), 1);
    assert_eq!(plan.conflicts[0].field.as_deref(), Some("attachments#a1"));
    let decisions = BTreeMap::from([(plan.conflicts[0].conflict_id.clone(), ConflictChoice::Local)]);
    (apply_sync_plan(&plan, &decisions, false).unwrap(), observed.etag.unwrap(), remote.applied.local_workspace)
}

/// 修改本机文件与对应附件题录。
fn edit_attachment(ws: &mut WorkspaceSnapshot, name: &str, bytes: &[u8], time: i64) {
    let paper = &mut ws.papers[0];
    let att = &mut paper.attachments[0];
    fs::write(&att.path, bytes).unwrap();
    att.file_name = name.into();
    paper.updated_at = time;
}

/// 在本机新增两端应共享的附件。
fn add_shared_attachment(root: &Path, ws: &mut WorkspaceSnapshot) {
    let path = root.join("shared.pdf");
    fs::write(&path, b"shared bytes").unwrap();
    ws.papers[0].attachments.push(serde_json::from_value(serde_json::json!({
        "id":"a2","kind":"pdf","fileName":"shared.pdf","path":path,"addedAt":4
    })).unwrap());
}

/// 同一附件的冲突两侧保持各自已核验版本。
fn assert_versions(dav: &CountingDav, result: &FullSyncCommitResult) {
    let local = &result.applied.local_workspace.papers[0].attachments;
    let cloud = &result.applied.envelope.papers[0].attachments;
    assert_eq!((&local[0].file_name[..], &cloud[0].file_name[..]), ("local.pdf", "remote.pdf"));
    assert_ne!(local[0].cloud_name, cloud[0].cloud_name);
    assert_ne!(local[0].cloud_hash, cloud[0].cloud_hash);
    for (attachment, bytes) in [(&local[0], &b"local version"[..]), (&cloud[0], &b"remote version"[..]), (&cloud[1], &b"shared bytes"[..])] {
        let object = &dav.server.files[&format!("/dav/LitBoard/attachments/{}", attachment.cloud_name)];
        assert_eq!(object.body, bytes);
    }
    assert_eq!(local[1].cloud_name, cloud[1].cloud_name);
    assert_eq!(local[1].cloud_hash, cloud[1].cloud_hash);
    assert!(cloud.iter().all(|a| a.path.is_empty()));
}

/// 成功提交后重复同步保留分叉并避免重写。
#[test]
fn pinned_attachment_versions_and_shared_file_stay_stable() {
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut dav = CountingDav::default();
    let opts = MockWebDav::default_options();
    let (applied, etag, other) = conflicting_assets(&mut dav, a.path(), b.path());
    let result = commit_full_sync_to_webdav(&mut dav, &params(&opts, a.path(), 4), applied, Some(&etag)).unwrap();
    assert_versions(&dav, &result);
    verify_other_device(&mut dav, b.path(), other);
    let before = dav.counts();
    let remote = read_remote_library(&mut &mut dav, &opts).unwrap();
    let plan = create_sync_plan(&SyncPlanInput { base: Some(result.applied.cloud_workspace), local: result.applied.local_workspace,
        remote: remote.envelope.to_workspace(), mode: SyncMode::Sync, now: 5,
        remote_etag: remote.etag.clone(), pins: result.applied.pins });
    assert!(plan.active_pins.contains_key("papers:p1"));
    let applied = apply_sync_plan(&plan, &BTreeMap::new(), false).unwrap();
    let repeat = commit_full_sync_to_webdav(&mut dav, &params(&opts, a.path(), 5), applied, remote.etag.as_deref()).unwrap();
    assert_versions(&dav, &repeat);
    let changes = delta(before, dav.counts());
    assert_eq!((changes.1, changes.2, changes.4), (0, 0, 0));
    let c = tempfile::tempdir().unwrap();
    let restore = commit(&mut dav, c.path(), ws_with_papers(vec![]), None, 6).unwrap();
    let attachments = &restore.applied.local_workspace.papers[0].attachments;
    assert_eq!(fs::read(&attachments[0].path).unwrap(), b"remote version");
    assert_eq!(fs::read(&attachments[1].path).unwrap(), b"shared bytes");
}

/// 已对齐设备收到新附件后不覆盖冲突云端版本。
fn verify_other_device(dav: &mut CountingDav, root: &Path, local: WorkspaceSnapshot) {
    let before = dav.counts();
    let result = commit(dav, root, local.clone(), Some(local), 5).unwrap();
    let attachments = &result.applied.local_workspace.papers[0].attachments;
    assert_eq!(attachments[0].file_name, "remote.pdf");
    assert_eq!(fs::read(&attachments[0].path).unwrap(), b"remote version");
    assert_eq!(fs::read(&attachments[1].path).unwrap(), b"shared bytes");
    let changes = delta(before, dav.counts());
    assert_eq!((changes.1, changes.2, changes.4), (0, 0, 0));
}

/// 库写入失败后云端旧库和本机登记均不推进。
#[test]
fn pinned_attachment_interruption_preserves_persisted_state() {
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut dav = CountingDav::default();
    let opts = MockWebDav::default_options();
    let (applied, etag, _) = conflicting_assets(&mut dav, a.path(), b.path());
    let old_remote = read_remote_library(&mut &mut dav, &opts).unwrap();
    save_sync_base(a.path(), &old_remote.envelope.to_workspace()).unwrap();
    save_sync_pins(a.path(), &applied.pins).unwrap();
    let old_base = fs::read(a.path().join("sync-base.json")).unwrap();
    let old_pins = fs::read(a.path().join("sync-pins.json")).unwrap();
    let old_cloud = dav.server.files["/dav/LitBoard/litboard-library.json"].body.clone();
    dav.fail_library_put = true;
    assert!(commit_full_sync_to_webdav(&mut dav, &params(&opts, a.path(), 4), applied.clone(), Some(&etag)).is_err());
    assert_eq!(dav.server.files["/dav/LitBoard/litboard-library.json"].body, old_cloud);
    assert_eq!(fs::read(a.path().join("sync-base.json")).unwrap(), old_base);
    assert_eq!(fs::read(a.path().join("sync-pins.json")).unwrap(), old_pins);
    dav.fail_library_put = false;
    let before = dav.counts();
    let result = commit_full_sync_to_webdav(&mut dav, &params(&opts, a.path(), 5), applied, Some(&etag)).unwrap();
    assert_versions(&dav, &result);
    assert_eq!(delta(before, dav.counts()).2, 0);
}

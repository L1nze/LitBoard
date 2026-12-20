//! `litboard-sync` WebDAV 传输、PROPFIND 逐层列举、HEAD 回退、备份裁剪与云端整理测试。

mod common;

use common::{MockWebDav, sample_paper, ws_with_papers};
use litboard_sync::{
    CleanupManifest, MirrorApplyOptions, SyncError, apply_mirror_plan, backup_cloud_library,
    conditional_put, create_mirror_plan, create_sync_envelope, probe_or_list_assets,
    read_remote_library, restore_from_manifest, walk_remote_assets,
};
use std::collections::BTreeSet;

#[test]
fn webdav_propfind_head_fallback_backup_and_mirror_cleanup_work() {
    let mut dav = MockWebDav::default();
    let opts = MockWebDav::default_options();
    let ws = ws_with_papers(vec![sample_paper("p1", "Local", 200)]);
    let env_bytes = serde_json::to_vec(&create_sync_envelope(&ws)).expect("json");
    let lib_etag = dav.seed_file("/dav/LitBoard/litboard-library.json", env_bytes);
    dav.seed_file("/dav/LitBoard/attachments/p1/a.pdf", b"%PDF-1.7".to_vec());
    dav.seed_file("/dav/LitBoard/attachments/snaps/snap1.png", b"png".to_vec());
    dav.seed_file("/dav/LitBoard/attachments/orphan/old.pdf", b"old".to_vec());

    let walked = walk_remote_assets(&mut dav, &opts, true, None).expect("walk").expect("some");
    assert!(walked.contains_key("p1/a.pdf"));
    assert!(walked.contains_key("orphan/old.pdf"));

    dav.head_override_status = Some(405);
    let probed = probe_or_list_assets(&mut dav, &opts, &BTreeSet::from(["p1/a.pdf".into()]))
        .expect("probe")
        .expect("set");
    assert!(probed.contains("p1/a.pdf"));
    dav.head_override_status = None;

    assert!(matches!(
        conditional_put(&mut dav, &opts.file_url, b"{}".to_vec(), &opts.headers, Some("\"wrong\""), false),
        Err(SyncError::RemoteChanged(_))
    ));

    dav.copy_unsupported = true;
    for i in 1..=9 {
        dav.seed_file(&format!("/dav/LitBoard/backups/library-2026-01-0{i}T00-00-00Z.json"), b"{}".to_vec());
    }
    let baseline = read_remote_library(&mut dav, &opts).expect("read");
    assert_eq!(baseline.etag.as_deref(), Some(lib_etag.as_str()));
    let hist = tempfile::tempdir().expect("tempdir");
    let backup = backup_cloud_library(&mut dav, &opts, &baseline, hist.path(), "2026-01-10T00-00-00Z").expect("backup");
    assert!(backup.local_archived && backup.remote_backup_name.is_some());
    assert_eq!(backup.pruned_count, 5);

    let mirror_plan = create_mirror_plan(&mut dav, &opts, &ws, "plan01").expect("mirror plan");
    assert_eq!(mirror_plan.extras.len(), 1);
    assert_eq!(mirror_plan.extras[0].name, "orphan/old.pdf");
    let applied = apply_mirror_plan(
        &mut dav,
        &opts,
        &mirror_plan,
        &ws,
        MirrorApplyOptions { confirm_local_authoritative: true, archive_extras: true, now_ms: 999 },
    )
    .expect("apply mirror");
    assert!(applied.complete && applied.moved == 1);
    assert!(!dav.files.contains_key("/dav/LitBoard/attachments/orphan/old.pdf"));

    let manifest_bytes = dav
        .files
        .get("/dav/LitBoard/backups/cleanup-plan01/manifest.json")
        .expect("manifest")
        .body
        .clone();
    let manifest: CleanupManifest = serde_json::from_slice(&manifest_bytes).expect("parse manifest");
    assert_eq!(restore_from_manifest(&mut dav, &opts, &applied.archive_path, &manifest).expect("restore"), 1);
    assert!(dav.files.contains_key("/dav/LitBoard/attachments/orphan/old.pdf"));
}

#[test]
fn mirror_aborts_and_restores_on_concurrent_remote_change_during_move() {
    let mut dav = MockWebDav::default();
    let opts = MockWebDav::default_options();
    let ws = ws_with_papers(vec![sample_paper("p1", "Local", 200)]);
    let env_bytes = serde_json::to_vec(&create_sync_envelope(&ws)).expect("json");
    dav.seed_file("/dav/LitBoard/litboard-library.json", env_bytes);
    dav.seed_file("/dav/LitBoard/attachments/p1/a.pdf", b"%PDF-1.7".to_vec());
    dav.seed_file("/dav/LitBoard/attachments/snaps/snap1.png", b"png".to_vec());
    dav.seed_file("/dav/LitBoard/attachments/orphan/race.pdf", b"race".to_vec());

    let plan = create_mirror_plan(&mut dav, &opts, &ws, "race01").expect("plan");
    dav.mutate_library_after_first_move = true;
    let res = apply_mirror_plan(
        &mut dav,
        &opts,
        &plan,
        &ws,
        MirrorApplyOptions { confirm_local_authoritative: true, archive_extras: true, now_ms: 1000 },
    );
    assert!(matches!(res, Err(SyncError::RemoteChanged(_))));
    assert!(dav.files.contains_key("/dav/LitBoard/attachments/orphan/race.pdf"));
}

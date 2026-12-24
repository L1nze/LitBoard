//! `litboard-sync` WebDAV 传输、PROPFIND 逐层列举、HEAD 回退、备份裁剪与云端整理测试。

mod common;

use common::{MockWebDav, sample_paper, ws_with_papers};
use litboard_sync::{
    CleanupManifest, MirrorApplyOptions, SyncError, apply_mirror_plan, backup_cloud_library,
    conditional_put, create_mirror_plan, create_sync_envelope, probe_or_list_assets,
    WebDavMethod, WebDavRequest, WebDavResponse, WebDavTransport,
    read_remote_library, restore_from_manifest, walk_remote_assets,
};
use std::collections::BTreeSet;
use litboard_sync::sha256_hex;

/// 为镜像测试生成真实文件摘要与长度。
fn mirror_workspace(pdf: &[u8], title: &str) -> litboard_protocol::WorkspaceSnapshot {
    let mut paper = sample_paper("p1", title, 200);
    let att = &mut paper.attachments[0];
    att.path.clear();
    att.cloud_hash = Some(sha256_hex(pdf));
    att.cloud_size = Some(Some(pdf.len() as i64));
    let ann = &mut paper.pdf_annotations[0];
    ann.image_path = None;
    ann.cloud_hash = Some(sha256_hex(b"png"));
    ann.cloud_size = Some(Some(3));
    ws_with_papers(vec![paper])
}

/// 核验列举、备份与归档恢复全流程。
#[test]
fn webdav_propfind_head_fallback_backup_and_mirror_cleanup_work() {
    let mut dav = MockWebDav::default();
    let opts = MockWebDav::default_options();
    let ws = mirror_workspace(b"%PDF-1.7", "Local");
    let env_bytes = serde_json::to_vec(&create_sync_envelope(&ws)).expect("json");
    let lib_etag = dav.seed_file("/dav/LitBoard/litboard-library.json", env_bytes);
    dav.seed_file("/dav/LitBoard/attachments/p1/a.pdf", b"%PDF-1.7".to_vec());
    dav.seed_file("/dav/LitBoard/attachments/snaps/snap1.png", b"png".to_vec());
    dav.seed_file("/dav/LitBoard/attachments/orphan/old.pdf", b"old".to_vec());

    assert_transport_guards(&mut dav, &opts);
    let hist = tempfile::tempdir().expect("tempdir");
    assert_backup(&mut dav, &opts, &lib_etag, hist.path());
    assert_cleanup(&mut dav, &opts, &ws, hist.path());
}

/// 验证逐层清单、HEAD 回退与条件写。
fn assert_transport_guards(dav: &mut MockWebDav, opts: &litboard_sync::WebDavOptions) {
    let walked = walk_remote_assets(dav, opts, true, None).expect("walk").expect("some");
    assert!(walked.contains_key("p1/a.pdf"));
    assert!(walked.contains_key("orphan/old.pdf"));
    dav.head_override_status = Some(405);
    let probed = probe_or_list_assets(dav, opts, &BTreeSet::from(["p1/a.pdf".into()])).expect("probe").expect("set");
    assert!(probed.contains("p1/a.pdf"));
    dav.head_override_status = None;
    assert!(matches!(conditional_put(dav, &opts.file_url, b"{}".to_vec(), &opts.headers, Some("\"wrong\""), false), Err(SyncError::RemoteChanged(_))));
}

/// 验证原有备份与裁剪规则。
fn assert_backup(dav: &mut MockWebDav, opts: &litboard_sync::WebDavOptions, lib_etag: &str, hist: &std::path::Path) {
    dav.copy_unsupported = true;
    let baseline = read_remote_library(dav, opts).expect("read");
    assert_eq!(baseline.etag.as_deref(), Some(lib_etag));
    let archive = serde_json::to_vec(&baseline.envelope).expect("backup JSON");
    for i in 1..=9 {
        dav.seed_file(&format!("/dav/LitBoard/backups/library-2026-01-0{i}T00-00-00-000Z.json"), archive.clone());
    }
    let backup = backup_cloud_library(dav, opts, &baseline, hist, "2026-01-10T00-00-00-000Z").expect("backup");
    assert!(backup.local_archived && backup.remote_backup_name.is_some());
    assert_eq!(backup.pruned_count, 5);
}

/// 验证归档清单与无覆盖恢复。
fn assert_cleanup(dav: &mut MockWebDav, opts: &litboard_sync::WebDavOptions, ws: &litboard_protocol::WorkspaceSnapshot, hist: &std::path::Path) {
    let mirror_plan = create_mirror_plan(dav, opts, ws, "plan01").expect("mirror plan");
    assert_eq!(mirror_plan.extras.len(), 1);
    assert_eq!(mirror_plan.extras[0].name, "orphan/old.pdf");
    let applied = apply_mirror_plan(dav, opts, &mirror_plan, ws,
        MirrorApplyOptions { confirm_local_authoritative: true, archive_extras: true, now_ms: 999 }, hist, &mut Default::default(),
    ).expect("apply mirror");
    assert!(applied.complete && applied.moved == 1);
    assert!(!dav.files.contains_key("/dav/LitBoard/attachments/orphan/old.pdf"));
    let manifest_bytes = &dav.files.get("/dav/LitBoard/backups/cleanup-plan01/manifest.json").expect("manifest").body;
    let manifest: CleanupManifest = serde_json::from_slice(manifest_bytes).expect("parse manifest");
    assert_eq!(restore_from_manifest(dav, opts, &applied.archive_path, &manifest).expect("restore"), 1);
    assert!(dav.files.contains_key("/dav/LitBoard/attachments/orphan/old.pdf"));
}

/// 并发库版本变化后恢复归档原件。
#[test]
fn mirror_aborts_and_restores_on_concurrent_remote_change_during_move() {
    let mut dav = MockWebDav::default();
    let opts = MockWebDav::default_options();
    let ws = mirror_workspace(b"%PDF-1.7", "Local");
    let mut old = ws.clone();
    old.papers[0].title = "Old cloud".into();
    let env_bytes = serde_json::to_vec(&create_sync_envelope(&old)).expect("json");
    dav.seed_file("/dav/LitBoard/litboard-library.json", env_bytes);
    dav.seed_file("/dav/LitBoard/attachments/p1/a.pdf", b"%PDF-1.7".to_vec());
    dav.seed_file("/dav/LitBoard/attachments/snaps/snap1.png", b"png".to_vec());
    dav.seed_file("/dav/LitBoard/attachments/orphan/race.pdf", b"race".to_vec());

    let plan = create_mirror_plan(&mut dav, &opts, &ws, "race01").expect("plan");
    dav.mutate_library_after_first_move = true;
    let tmp = tempfile::tempdir().unwrap();
    let result = apply_mirror_plan(
        &mut dav, &opts, &plan, &ws,
        MirrorApplyOptions { confirm_local_authoritative: true, archive_extras: true, now_ms: 1000 },
        tmp.path(), &mut Default::default(),
    ).unwrap();
    assert!(!result.complete);
    assert_eq!(result.moved, 0);
    assert!(matches!(result.archive_error, Some(SyncError::RemoteChanged(_))));
    assert_eq!(dav.files["/dav/LitBoard/attachments/orphan/race.pdf"].body, b"race");
    assert_ne!(result.new_remote_etag.as_deref(), Some(dav.files["/dav/LitBoard/litboard-library.json"].etag.as_str()));
}

struct ConcurrentWrite {
    dav: MockWebDav,
    changed_library: Vec<u8>,
}

impl WebDavTransport for ConcurrentWrite {
    /// 模拟写库后另一客户端立即覆盖的竞争。
    fn execute(&mut self, request: WebDavRequest) -> Result<WebDavResponse, SyncError> {
        let replace = request.method == WebDavMethod::Put && request.url.ends_with("/litboard-library.json");
        let response = self.dav.execute(request)?;
        if replace && response.is_success() {
            self.dav.seed_file("/dav/LitBoard/litboard-library.json", self.changed_library.clone());
        }
        Ok(response)
    }
}

/// 确认归档前再次核验云端版本。
#[test]
fn mirror_stops_before_archive_if_library_changes_after_put() {
    let opts = MockWebDav::default_options();
    let ws = mirror_workspace(b"pdf", "Local");
    let changed = ws_with_papers(vec![sample_paper("p1", "Concurrent edit", 300)]);
    let mut dav = ConcurrentWrite { dav: MockWebDav::default(), changed_library: serde_json::to_vec(&create_sync_envelope(&changed)).unwrap() };
    let mut old = ws.clone();
    old.papers[0].title = "Old cloud".into();
    dav.dav.seed_file("/dav/LitBoard/litboard-library.json", serde_json::to_vec(&create_sync_envelope(&old)).unwrap());
    dav.dav.seed_file("/dav/LitBoard/attachments/p1/a.pdf", b"pdf".to_vec());
    dav.dav.seed_file("/dav/LitBoard/attachments/snaps/snap1.png", b"png".to_vec());
    let orphan = "/dav/LitBoard/attachments/orphan/keep.pdf";
    dav.dav.seed_file(orphan, b"keep".to_vec());
    let plan = create_mirror_plan(&mut dav, &opts, &ws, "race-put").unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let result = apply_mirror_plan(&mut dav, &opts, &plan, &ws,
        MirrorApplyOptions { confirm_local_authoritative: true, archive_extras: true, now_ms: 1 },
        tmp.path(), &mut Default::default());
    assert!(result.is_err());
    assert!(dav.dav.files.contains_key(orphan));
    assert_eq!(dav.dav.files["/dav/LitBoard/litboard-library.json"].body, dav.changed_library);
}

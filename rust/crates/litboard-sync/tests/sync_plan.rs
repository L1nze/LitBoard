//! `litboard-sync` 信封、净化、三方合并计划、pins、批量删除保护与节流器测试。

mod common;

use common::{sample_paper, ws_with_papers};
use litboard_protocol::{NoteAssetSnapshot, NoteSnapshot};
use litboard_sync::{
    ConflictChoice, PacerState, PacingProfile, SYNC_VERSION, SyncError, SyncMode, SyncPlanInput,
    WebDavPacer, apply_sync_plan, create_sync_envelope, create_sync_plan,
    is_supported_sync_version, parse_sync_envelope, sanitize_cloud_assets,
};
use std::collections::{BTreeMap, BTreeSet};

#[test]
fn envelope_accepts_v3_to_v6_and_rejects_v7() {
    assert!(is_supported_sync_version(None));
    for v in 3..=6 {
        assert!(is_supported_sync_version(Some(v)));
    }
    assert!(!is_supported_sync_version(Some(2)));
    assert!(!is_supported_sync_version(Some(7)));

    let v3 = parse_sync_envelope(r#"{"papers":[],"folders":[]}"#).expect("v3 legacy");
    assert_eq!(v3.sync_version, None);
    let v7 = parse_sync_envelope(r#"{"syncVersion":7,"papers":[],"folders":[]}"#);
    assert_eq!(v7, Err(SyncError::UnsupportedVersion(7)));

    let env = create_sync_envelope(&ws_with_papers(vec![sample_paper("p1", "T", 100)]));
    assert_eq!(env.sync_version, Some(SYNC_VERSION));
    assert!(env.papers[0].pdf_path.is_empty());
    assert!(env.papers[0].attachments[0].path.is_empty());
    assert!(env.papers[0].pdf_annotations[0].image_path.is_none());
}

#[test]
fn sanitize_strips_local_paths_and_unverified_cloud_refs() {
    let mut ws = ws_with_papers(vec![sample_paper("p1", "T", 100)]);
    ws.notes.push(NoteSnapshot {
        id: "n1".into(),
        paper_id: "p1".into(),
        source_library_id: None,
        zotero_key: None,
        title: "Note".into(),
        content: "Body".into(),
        format: "markdown".into(),
        source_markdown: None,
        source_html: None,
        source_meta: None,
        assets: Some(vec![NoteAssetSnapshot {
            file_name: "fig.png".into(),
            path: "/local/fig.png".into(),
            cloud_name: "notes/n1/fig.png".into(),
            cloud_hash: "hn1".into(),
            cloud_size: Some(256),
            added_at: 100,
        }]),
        created_at: 100,
        updated_at: 100,
        deleted_at: None,
    });
    let known = BTreeSet::from(["p1/a.pdf".to_owned()]);
    let res = sanitize_cloud_assets(&ws, &BTreeSet::new(), Some(&known), None);
    assert_eq!(res.stripped, 2);
    assert_eq!(res.workspace.papers[0].attachments[0].cloud_name, "p1/a.pdf");
    assert!(res.workspace.papers[0].attachments[0].path.is_empty());
    assert!(res.workspace.papers[0].pdf_annotations[0].cloud_name.is_none());
    let note_asset = &res.workspace.notes[0].assets.as_ref().expect("assets")[0];
    assert!(note_asset.path.is_empty() && note_asset.cloud_name.is_empty());
}

#[test]
fn three_way_plan_handles_conflict_pins_tombstone_and_bulk_delete_guard() {
    let base = ws_with_papers(vec![sample_paper("p1", "Base", 100)]);
    let local = ws_with_papers(vec![sample_paper("p1", "Local Title", 200)]);
    let remote = ws_with_papers(vec![sample_paper("p1", "Remote Title", 300)]);
    let plan = create_sync_plan(&SyncPlanInput {
        base: Some(base),
        local,
        remote: remote.clone(),
        mode: SyncMode::Sync,
        now: 400,
        remote_etag: Some("\"e1\"".into()),
        pins: BTreeMap::new(),
    });
    assert_eq!(plan.conflicts.len(), 1);
    let cid = plan.conflicts[0].conflict_id.clone();
    let choices = BTreeMap::from([(cid, ConflictChoice::Local)]);
    let applied = apply_sync_plan(&plan, &choices, false).expect("apply local choice");
    assert_eq!(applied.local_workspace.papers[0].title, "Local Title");
    assert_eq!(applied.cloud_workspace.papers[0].title, "Remote Title");
    assert!(applied.pins.contains_key("papers:p1"));

    let next = create_sync_plan(&SyncPlanInput {
        base: Some(applied.cloud_workspace.clone()),
        local: applied.local_workspace.clone(),
        remote,
        mode: SyncMode::Sync,
        now: 500,
        remote_etag: Some("\"e2\"".into()),
        pins: applied.pins,
    });
    assert!(next.conflicts.is_empty());
    assert!(next.active_pins.contains_key("papers:p1"));

    let r4 = ws_with_papers((1..=4).map(|i| sample_paper(&format!("p{i}"), "T", 100)).collect());
    let l1 = ws_with_papers(vec![sample_paper("p1", "T", 100)]);
    let guard_plan = create_sync_plan(&SyncPlanInput {
        base: Some(r4.clone()),
        local: l1,
        remote: r4,
        mode: SyncMode::Sync,
        now: 600,
        remote_etag: None,
        pins: BTreeMap::new(),
    });
    assert!(guard_plan.bulk_delete_guard.triggered);
    assert!(matches!(apply_sync_plan(&guard_plan, &BTreeMap::new(), false), Err(SyncError::GuardBlocked(_))));
    assert!(apply_sync_plan(&guard_plan, &BTreeMap::new(), true).is_ok());

    // 旧墓碑（t=1500）面对对侧较新编辑（t=2000）必须产出冲突，不得静默删除较新编辑
    let base_p = sample_paper("p_del_vs_edit", "Initial", 1000);
    let mut local_del = base_p.clone();
    local_del.deleted_at = Some(1500);
    local_del.updated_at = 1500;
    let mut remote_edit = base_p.clone();
    remote_edit.title = "Newer Important Edit".into();
    remote_edit.updated_at = 2000;
    let del_conflict_plan = create_sync_plan(&SyncPlanInput {
        base: Some(ws_with_papers(vec![base_p])),
        local: ws_with_papers(vec![local_del]),
        remote: ws_with_papers(vec![remote_edit]),
        mode: SyncMode::Sync,
        now: 2500,
        remote_etag: None,
        pins: BTreeMap::new(),
    });
    assert!(del_conflict_plan.conflicts.iter().any(|c| c.field.as_deref() == Some("deletedAt")));
}

#[test]
fn pacer_enforces_intervals_window_budget_and_retry_after() {
    let mut free = WebDavPacer::new(PacingProfile::Free, PacerState::default());
    assert_eq!(free.acquire(10_000).expect("first"), 0);
    assert_eq!(free.acquire(10_500).expect("second"), 2_600);
    let pause = free.note_rate_limited(20_000, Some(30), "服务端 429");
    assert_eq!(pause.resume_at, 52_000);
    assert!(free.acquire(30_000).is_err());

    let mut tiny = WebDavPacer::new(PacingProfile::Pro, PacerState::default()).with_limits(Some(26), 10);
    assert!(tiny.acquire(1_000).is_ok());
    assert!(tiny.acquire(1_100).is_ok());
    assert!(tiny.acquire(1_200).is_err());
}

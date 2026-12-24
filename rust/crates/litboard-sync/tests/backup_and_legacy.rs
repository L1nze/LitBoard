//! 用内存 WebDAV 重现旧备份轮换与旧同步信封兼容问题。

mod common;

use common::MockWebDav;
use litboard_sync::{
    SyncError, SyncMode, SyncPlanInput, WebDavMethod, WebDavRequest, WebDavResponse,
    WebDavTransport, apply_sync_plan, backup_cloud_library, create_sync_plan, parse_sync_envelope,
    read_remote_library,
};
use serde_json::json;

const LIBRARY: &str = "/dav/LitBoard/litboard-library.json";
const BACKUPS: &str = "/dav/LitBoard/backups";
const LATEST: &str = "0001798076545000";
const ARCHIVE: &[u8] = br#"{"syncVersion":6,"papers":[]}"#;

/// 混合命名超过阈值时按真实时间保留。
#[test]
fn mixed_backup_names_keep_the_newest_five() {
    let mut dav = seeded_backups(8);
    let opts = MockWebDav::default_options();
    let baseline = read_remote_library(&mut dav, &opts).unwrap();
    let history = tempfile::tempdir().unwrap();
    let result = backup_cloud_library(&mut dav, &opts, &baseline, history.path(), LATEST).unwrap();
    assert!(dav.files.contains_key(&format!("{BACKUPS}/library-{LATEST}.json")));
    assert_eq!(result.pruned_count, 4);
    for day in 1..=8 {
        assert_eq!(dav.files.contains_key(&old_path(day)), day >= 5);
    }
}

/// 合并时旧信封的颜色同时进入两端。
#[test]
fn legacy_tag_colors_survive_bidirectional_sync() {
    let raw = json!({"syncVersion": 3, "papers": [{"id": "p", "title": "Paper", "tags": ["review"]}],
        "tagColors": {"review": "#112233"}});
    let remote = parse_sync_envelope(&raw.to_string()).unwrap().to_workspace();
    assert_eq!(remote.tag_color_records[0].updated_at, 1);
    assert_eq!(remote.tag_color_records, parse_sync_envelope(&raw.to_string()).unwrap().tag_color_records);
    let plan = create_sync_plan(&SyncPlanInput {
        base: None,
        local: serde_json::from_value(json!({})).unwrap(),
        remote,
        mode: SyncMode::Sync,
        now: 50,
        remote_etag: None,
        pins: Default::default(),
    });
    let applied = apply_sync_plan(&plan, &Default::default(), false).unwrap();
    assert_eq!(applied.local_workspace.tag_colors.get("review").map(String::as_str), Some("#112233"));
    assert_eq!(applied.cloud_workspace.tag_colors, applied.local_workspace.tag_colors);
}

/// 墓碑和显式空表均覆盖旧颜色映射。
#[test]
fn current_tag_records_override_stale_legacy_colors() {
    for records in [json!([{"tag":"review","color":"#112233","updatedAt":40,"deletedAt":40}]), json!([])] {
        let raw = json!({"syncVersion": 6, "papers": [], "tagColors": {"review": "#112233"},
            "tagColorRecords": records});
        let local = parse_sync_envelope(&raw.to_string()).unwrap().to_workspace();
        assert!(local.tag_colors.is_empty());
        assert_eq!(serde_json::to_value(&local.tag_color_records).unwrap(), records);
    }
}

/// 混排时旧毫秒名也可新于某些数字名。
#[test]
fn backup_order_interleaves_formats_at_millisecond_precision() {
    let mut dav = seeded_backups(8);
    let just_before = format!("{BACKUPS}/library-0001736121599999.json");
    let just_after = format!("{BACKUPS}/library-0001736121600001.json");
    dav.seed_file(&just_before, ARCHIVE.to_vec());
    dav.seed_file(&just_after, ARCHIVE.to_vec());
    assert_eq!(run_backup(&mut dav).pruned_count, 6);
    assert!(!dav.files.contains_key(&just_before));
    assert!(dav.files.contains_key(&just_after));
    assert!((6..=8).all(|day| dav.files.contains_key(&old_path(day))));
}

/// 旧颜色再次同步时不能恢复已删除颜色。
#[test]
fn separate_local_tombstone_supersedes_legacy_colors() {
    let local = parse_sync_envelope(r##"{"tagColorRecords":[{"tag":"review","color":"#112233","updatedAt":40,"deletedAt":40}]}"##)
        .unwrap().to_workspace();
    let remote = parse_sync_envelope(r##"{"tagColors":{"review":"#112233"}}"##).unwrap().to_workspace();
    let plan = create_sync_plan(&SyncPlanInput {
        base: None, local, remote, mode: SyncMode::Sync, now: 50,
        remote_etag: None, pins: Default::default(),
    });
    let applied = apply_sync_plan(&plan, &Default::default(), false).unwrap();
    assert!(applied.local_workspace.tag_colors.is_empty());
    assert!(applied.cloud_workspace.tag_colors.is_empty());
    assert_eq!(applied.cloud_workspace.tag_color_records[0].deleted_at, Some(40));
}

/// 未知名称、非应用文件与目录均留存。
#[test]
fn only_verified_application_backups_count_toward_threshold() {
    let unrelated = [
        (format!("{BACKUPS}/library-unknown.json"), ARCHIVE),
        (format!("{BACKUPS}/library-2025-02-30T00-00-00-000Z.json"), ARCHIVE),
        (format!("{BACKUPS}/library-2024T01-01T00-00-00-000Z.json"), ARCHIVE),
        (format!("{BACKUPS}/library-2024-01-01T00-T0-00-000Z.json"), ARCHIVE),
        (format!("{BACKUPS}/library-0001700000000000.json"), b"{\"other\":true}"),
        (format!("{BACKUPS}/library-0001700000000001.json"), b"{malformed"),
    ];
    for count in 7..=8 {
        let mut dav = seeded_backups(count);
        for (path, data) in &unrelated {
            dav.seed_file(path, data.to_vec());
        }
        let directory = old_path(9);
        dav.dirs.insert(directory.clone());
        let expected = if count == 8 { 4 } else { 0 };
        assert_eq!(run_backup(&mut dav).pruned_count, expected);
        assert!(unrelated.iter().all(|(path, _)| dav.files.contains_key(path)));
        assert!(dav.dirs.contains(&directory));
    }
}

/// 同一毫秒的两种文件名使轮换暂停。
#[test]
fn conflicting_backup_timestamps_are_preserved() {
    let mut dav = seeded_backups(8);
    let same_time = format!("{BACKUPS}/library-0001735689600000.json");
    dav.seed_file(&same_time, ARCHIVE.to_vec());
    assert_eq!(run_backup(&mut dav).pruned_count, 0);
    assert_eq!(dav.files.len(), 11);
}

/// 解析失败、分页、传输中断或版本冲突时不删。
#[test]
fn unreliable_backup_listing_or_versions_are_preserved() {
    for fault in [Fault::Truncated, Fault::Partial, Fault::ListingOffline, Fault::ReadOffline,
        Fault::ChangedBeforeRead, Fault::ChangedBeforeDelete] {
        let mut dav = FaultyDav { inner: seeded_backups(8), fault, deletes: 0 };
        let outcome = run_backup(&mut dav);
        assert_eq!(outcome.pruned_count, 0);
        assert!(outcome.remote_backup_name.is_some());
        assert_eq!(dav.deletes, usize::from(matches!(fault, Fault::ChangedBeforeDelete)));
        assert_eq!(dav.inner.files.len(), 10);
    }
}

#[derive(Clone, Copy)]
enum Fault {
    Truncated,
    Partial,
    ListingOffline,
    ReadOffline,
    ChangedBeforeRead,
    ChangedBeforeDelete,
}

struct FaultyDav {
    inner: MockWebDav,
    fault: Fault,
    deletes: usize,
}

impl WebDavTransport for FaultyDav {
    /// 在清单、读档或条件删除时模拟异常。
    fn execute(&mut self, request: WebDavRequest) -> Result<WebDavResponse, SyncError> {
        let method = request.method;
        let reading_backup = method == WebDavMethod::Get && request.url.contains("/backups/");
        if method == WebDavMethod::Copy {
            assert_eq!(request.headers.get("Overwrite").map(String::as_str), Some("F"));
        }
        if matches!(self.fault, Fault::ListingOffline) && method == WebDavMethod::Propfind
            || matches!(self.fault, Fault::ReadOffline) && reading_backup {
            return Err(SyncError::Transport("离线桩请求失败".into()));
        }
        if method == WebDavMethod::Delete {
            self.deletes += 1;
            assert!(request.headers.contains_key("If-Match"));
            assert!(matches!(self.fault, Fault::ChangedBeforeDelete));
            return Ok(WebDavResponse { status: 412, headers: Default::default(), body: Vec::new() });
        }
        let mut response = self.inner.execute(request)?;
        if method == WebDavMethod::Propfind {
            match self.fault {
                Fault::Truncated => response.body.truncate(response.body.len() - 5),
                Fault::Partial => { response.headers.insert("Content-Range".into(), "rows 0-9/99".into()); }
                _ => {}
            }
        }
        if reading_backup && matches!(self.fault, Fault::ChangedBeforeRead) {
            response.headers.insert("etag".into(), "\"changed\"".into());
        }
        Ok(response)
    }
}

/// 备份名称冲突时条件写回退不覆盖。
#[test]
fn fallback_backup_does_not_overwrite_existing_file() {
    let mut dav = seeded_backups(8);
    dav.copy_unsupported = true;
    let latest = format!("{BACKUPS}/library-{LATEST}.json");
    dav.seed_file(&latest, b"another user's file".to_vec());
    let outcome = run_backup(&mut dav);
    assert!(outcome.remote_backup_name.is_none());
    assert_eq!(outcome.pruned_count, 0);
    assert_eq!(dav.files[&latest].body, b"another user's file");
}

/// 通过真实备份入口执行内存轮换。
fn run_backup(dav: &mut impl WebDavTransport) -> litboard_sync::BackupOutcome {
    let opts = MockWebDav::default_options();
    let baseline = read_remote_library(dav, &opts).unwrap();
    let history = tempfile::tempdir().unwrap();
    backup_cloud_library(dav, &opts, &baseline, history.path(), LATEST).unwrap()
}

/// 生成旧版真实格式的合成备份。
fn seeded_backups(count: usize) -> MockWebDav {
    let mut dav = MockWebDav::default();
    dav.seed_file(LIBRARY, ARCHIVE.to_vec());
    for day in 1..=count {
        dav.seed_file(&old_path(day), ARCHIVE.to_vec());
    }
    dav
}

/// 拼接旧 Electron 的备份路径。
fn old_path(day: usize) -> String {
    format!("{BACKUPS}/library-2025-01-{day:02}T00-00-00-000Z.json")
}

//! 用隔离目录验证本地同步历史的留档与轮换。

use litboard_sync::{
    BackupOutcome, PacingProfile, RemoteLibraryState, SyncError, WebDavOptions, WebDavRequest,
    WebDavResponse, WebDavTransport, backup_cloud_library, parse_sync_envelope,
};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Barrier;
use std::time::{Duration, UNIX_EPOCH};

#[path = "local_backup_history/safety.rs"]
mod safety;

struct OfflineDav;

impl WebDavTransport for OfflineDav {
    /// 本地归档不得访问服务端。
    fn execute(&mut self, request: WebDavRequest) -> Result<WebDavResponse, SyncError> {
        panic!("unexpected WebDAV request: {request:?}");
    }
}

/// 通过公开入口备份合成库。
fn archive(dir: &Path, version: usize) -> Result<BackupOutcome, SyncError> {
    let envelope = envelope(version);
    let baseline = RemoteLibraryState {
        omitted: Vec::new(),
        exists: true,
        path_conflict: false,
        envelope,
        etag: None,
        remote_hash: String::new(),
    };
    let opts = WebDavOptions {
        folder_url: "https://dav.example.test/dav".into(),
        file_url: "https://dav.example.test/dav/library.json".into(),
        attachments_url: "https://dav.example.test/dav/attachments".into(),
        headers: Default::default(),
        pacing: PacingProfile::Unlimited,
    };
    backup_cloud_library(&mut OfflineDav, &opts, &baseline, dir, "local-only-test")
}

/// 构造版本不同的合成库。
fn envelope(version: usize) -> litboard_sync::SyncEnvelope {
    parse_sync_envelope(&format!(
        r#"{{"syncVersion":6,"papers":[{{"id":"p","title":"Version {version}"}}]}}"#
    ))
    .unwrap()
}

/// 写入并定位指定版本的历史。
fn write_version(dir: &Path, version: usize) -> PathBuf {
    assert!(archive(dir, version).unwrap().local_archived);
    let bytes = serde_json::to_vec_pretty(&envelope(version)).unwrap();
    json_paths(dir)
        .into_iter()
        .find(|path| fs::read(path).is_ok_and(|data| data == bytes))
        .unwrap()
}

/// 准确设置轮换顺序，避免等待时钟。
fn set_age(path: &Path, second: u64) {
    fs::OpenOptions::new()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(UNIX_EPOCH + Duration::from_secs(1_700_000_000 + second))
        .unwrap();
}

/// 列出可恢复的 JSON 路径。
fn json_paths(dir: &Path) -> Vec<PathBuf> {
    fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
        .collect()
}

/// 校验名称相似的用户文件均保留。
#[test]
fn unrelated_json_survives() {
    let root = tempfile::tempdir().unwrap();
    let mut unknown = vec![root.path().join("library-my-reading-notes.json")];
    unknown.extend((1..=22).map(|i| root.path().join(format!("library-{i:016x}.json"))));
    for (i, path) in unknown.iter().enumerate() {
        fs::write(path, b"unrelated").unwrap();
        set_age(path, i as u64);
    }
    assert!(archive(root.path(), 0).unwrap().local_archived);
    let removed: Vec<_> = unknown.iter().filter(|path| !path.exists()).collect();
    assert!(removed.is_empty(), "unrelated files deleted: {removed:?}");
}

/// 同名损坏时成功须有可恢复副本。
#[test]
fn claimed_archival_requires_a_recoverable_file() {
    let root = tempfile::tempdir().unwrap();
    assert!(archive(root.path(), 0).unwrap().local_archived);
    let canonical = json_paths(root.path()).pop().unwrap();
    let expected = fs::read(&canonical).unwrap();
    fs::write(&canonical, b"incomplete").unwrap();
    let result = archive(root.path(), 0).unwrap();
    assert!(result.local_archived);
    assert_eq!(fs::read(&canonical).unwrap(), b"incomplete");
    assert!(
        json_paths(root.path())
            .iter()
            .any(|path| fs::read(path).unwrap() == expected),
        "success returned without a recoverable archive"
    );
}

/// 轮换时保留本次复用的最旧副本。
#[test]
fn keep_twenty_including_the_current_older_archive() {
    let root = tempfile::tempdir().unwrap();
    let paths: Vec<_> = (0..20)
        .map(|version| {
            let path = write_version(root.path(), version);
            set_age(&path, version as u64);
            path
        })
        .collect();
    let latest = write_version(root.path(), 20);
    assert!(!paths[0].exists());
    assert_eq!(json_paths(root.path()).len(), 20);

    // 将已验证的旧文件重新放回，模拟迁移或快照恢复后的目录。
    fs::write(&paths[0], serde_json::to_vec_pretty(&envelope(0)).unwrap()).unwrap();
    set_age(&paths[0], 0);
    assert_eq!(write_version(root.path(), 0), paths[0]);
    assert!(!paths[1].exists());
    assert!(paths[2..].iter().all(|path| path.exists()));
    assert!(latest.exists());
    assert_eq!(json_paths(root.path()).len(), 20);
    let mtime = paths[0].metadata().unwrap().modified().unwrap();
    assert_eq!(write_version(root.path(), 0), paths[0]);
    assert_eq!(paths[0].metadata().unwrap().modified().unwrap(), mtime);
    assert_eq!(json_paths(root.path()).len(), 20);
}

/// 损坏和错摘要文件不占有效名额。
#[test]
fn invalid_entries_are_kept_outside_the_twenty() {
    let root = tempfile::tempdir().unwrap();
    let originals: Vec<_> = (0..20)
        .map(|version| {
            let path = write_version(root.path(), version);
            set_age(&path, version as u64);
            path
        })
        .collect();
    let wrong = serde_json::to_vec_pretty(&envelope(0)).unwrap();
    fs::write(&originals[19], &wrong).unwrap();
    let truncated = root.path().join("library-0000000000000000.json");
    fs::write(&truncated, &wrong[..wrong.len() - 1]).unwrap();
    let deferred = root.path().join("deferred-another-task.json");
    fs::write(&deferred, b"untouched").unwrap();
    write_version(root.path(), 20);
    assert!(originals[0].exists());
    write_version(root.path(), 21);
    assert!(!originals[0].exists());
    assert!(originals[1..19].iter().all(|path| path.exists()));
    assert_eq!(fs::read(&originals[19]).unwrap(), wrong);
    assert_eq!(fs::read(truncated).unwrap(), wrong[..wrong.len() - 1]);
    assert_eq!(fs::read(deferred).unwrap(), b"untouched");
    assert_eq!(json_paths(root.path()).len(), 23);
}

/// 同长度有效 JSON 撞名时另存并复用。
#[test]
fn colliding_valid_json_is_never_overwritten() {
    let root = tempfile::tempdir().unwrap();
    let primary = write_version(root.path(), 0);
    let other = serde_json::to_vec_pretty(&envelope(1)).unwrap();
    assert_eq!(primary.metadata().unwrap().len(), other.len() as u64);
    fs::write(&primary, &other).unwrap();
    let recoverable = write_version(root.path(), 0);
    assert_ne!(recoverable, primary);
    assert!(
        recoverable
            .file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("library-recovery-")
    );
    assert_eq!(write_version(root.path(), 0), recoverable);
    assert_eq!(fs::read(primary).unwrap(), other);
    assert_eq!(json_paths(root.path()).len(), 2);
}

/// 双重冲突使备份失败并保留中断文件。
#[test]
fn blocked_recovery_and_interrupted_stage_do_not_claim_success() {
    let root = tempfile::tempdir().unwrap();
    let canonical = write_version(root.path(), 0);
    let expected = fs::read(&canonical).unwrap();
    fs::write(&canonical, &expected[..32]).unwrap();
    let alternate = root.path().join(format!(
        "library-recovery-{}.json",
        litboard_sync::sha256_hex(&expected)
    ));
    fs::create_dir(&alternate).unwrap();
    let stage = root.path().join(".litboard-history-interrupted.tmp");
    fs::write(&stage, &expected[..16]).unwrap();

    assert!(matches!(
        archive(root.path(), 0),
        Err(SyncError::Storage(_))
    ));
    assert_eq!(fs::read(&canonical).unwrap(), expected[..32]);
    assert_eq!(fs::read(&stage).unwrap(), expected[..16]);
    assert!(alternate.is_dir());
    assert_eq!(json_paths(root.path()).len(), 2);

    fs::remove_dir(&alternate).unwrap();
    assert_eq!(write_version(root.path(), 0), alternate);
    assert_eq!(fs::read(stage).unwrap(), expected[..16]);
}

/// 并发留档只能发布完整内容并复用重复版本。
#[test]
fn concurrent_archives_rotate_and_reuse() {
    let root = tempfile::tempdir().unwrap();
    let barrier = Barrier::new(24);
    std::thread::scope(|scope| {
        for index in 0..24 {
            let (dir, barrier) = (root.path(), &barrier);
            scope.spawn(move || {
                barrier.wait();
                assert!(archive(dir, index % 21).unwrap().local_archived);
            });
        }
    });
    let paths = json_paths(root.path());
    let mut contents: Vec<_> = paths
        .iter()
        .map(fs::read)
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(contents.len(), 20);
    contents.sort();
    contents.dedup();
    assert_eq!(contents.len(), 20);
    let expected: Vec<_> = (0..21)
        .map(|version| serde_json::to_vec_pretty(&envelope(version)).unwrap())
        .collect();
    assert!(contents.iter().all(|bytes| expected.contains(bytes)));
    assert_eq!(root.path().read_dir().unwrap().count(), 21);
}

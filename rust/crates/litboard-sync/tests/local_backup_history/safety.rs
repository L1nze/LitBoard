//! 验证目录链接和多进程留档边界。

use super::{Path, SyncError, archive, fs, json_paths, write_version};
use std::process::{Command, Stdio};

/// 生成不需要管理员权限的目录链接。
#[cfg(windows)]
fn link_directory(target: &Path, link: &Path) {
    let result = Command::new("cmd.exe")
        .args(["/C", "mklink", "/J"])
        .arg(link)
        .arg(target)
        .output()
        .unwrap();
    assert!(result.status.success(), "{result:?}");
}

/// 创建指向合成目录的符号链接。
#[cfg(unix)]
fn link_directory(target: &Path, link: &Path) {
    std::os::unix::fs::symlink(target, link).unwrap();
}

/// 目录链接既不参与轮换也不能承接留档。
#[cfg(any(windows, unix))]
#[test]
fn directory_links_are_preserved_and_not_followed() {
    let root = tempfile::tempdir().unwrap();
    let outside = root.path().join("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("keep"), b"external synthetic data").unwrap();
    let direct = root.path().join("redirected-history");
    link_directory(&outside, &direct);
    assert!(matches!(archive(&direct, 0), Err(SyncError::Storage(_))));
    assert_eq!(outside.read_dir().unwrap().count(), 1);

    let history = root.path().join("history");
    fs::create_dir(&history).unwrap();
    let linked_entry = history.join("library-0000000000000000.json");
    link_directory(&outside, &linked_entry);
    for version in 0..21 {
        write_version(&history, version);
    }
    assert!(linked_entry.symlink_metadata().is_ok());
    assert_eq!(
        fs::read(outside.join("keep")).unwrap(),
        b"external synthetic data"
    );
    assert_eq!(json_paths(&history).len(), 21);
}

/// 真摘要匹配的非信封文件也保留。
#[test]
fn matching_digest_alone_does_not_authorize_removal() {
    let root = tempfile::tempdir().unwrap();
    let data = br#"{"papers":[],"anotherApp":true}"#;
    let name = format!("library-recovery-{}.json", litboard_sync::sha256_hex(data));
    let impostor = root.path().join(name);
    fs::write(&impostor, data).unwrap();
    super::set_age(&impostor, 0);
    for version in 0..21 {
        write_version(root.path(), version);
    }
    assert_eq!(fs::read(impostor).unwrap(), data);
    assert_eq!(json_paths(root.path()).len(), 21);
}

/// 由父测试启动的第二个留档进程。
#[test]
#[ignore = "由跨进程用例在隔离目录启动"]
fn archive_in_child_process() {
    let root = std::env::var_os("LITBOARD_TEST_HISTORY_DIR").unwrap();
    for version in 0..24 {
        assert!(archive(Path::new(&root), version).unwrap().local_archived);
    }
}

/// 两个进程共用目录时保持有效留存。
#[test]
fn concurrent_processes_share_rotation_lock() {
    let root = tempfile::tempdir().unwrap();
    let exe = std::env::current_exe().unwrap();
    let children: Vec<_> = (0..2)
        .map(|_| {
            Command::new(&exe)
                .args(["--exact", "safety::archive_in_child_process", "--ignored"])
                .env("LITBOARD_TEST_HISTORY_DIR", root.path())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap()
        })
        .collect();
    for child in children {
        let output = child.wait_with_output().unwrap();
        assert!(
            output.status.success() && String::from_utf8_lossy(&output.stdout).contains("1 passed"),
            "{output:?}"
        );
    }
    assert_eq!(json_paths(root.path()).len(), 20);
    assert_eq!(root.path().read_dir().unwrap().count(), 21);
}

/// 内容和文件名均匹配的硬链接也保留。
#[cfg(any(windows, unix))]
#[test]
fn hard_link_with_a_matching_digest_is_preserved() {
    let root = tempfile::tempdir().unwrap();
    let history = root.path().join("history");
    let canonical = write_version(&history, 0);
    let bytes = fs::read(&canonical).unwrap();
    let linked = root.path().join("outside.json");
    fs::hard_link(&canonical, &linked).unwrap();
    super::set_age(&canonical, 0);

    for version in 1..21 {
        write_version(&history, version);
    }
    assert_eq!(fs::read(&canonical).unwrap(), bytes);
    assert_eq!(fs::read(&linked).unwrap(), bytes);
    assert_eq!(json_paths(&history).len(), 21);

    assert!(archive(&history, 0).unwrap().local_archived);
    let name = format!(
        "library-recovery-{}.json",
        litboard_sync::sha256_hex(&bytes)
    );
    assert_eq!(fs::read(history.join(name)).unwrap(), bytes);
    assert_eq!(fs::read(&canonical).unwrap(), bytes);
    assert_eq!(fs::read(&linked).unwrap(), bytes);
    assert_eq!(json_paths(&history).len(), 21);
}

/// 符号链接不能伪装为同名的有效档案。
#[cfg(unix)]
#[test]
fn linked_file_is_preserved_with_its_target() {
    let root = tempfile::tempdir().unwrap();
    let history = root.path().join("history");
    let path = write_version(&history, 0);
    let outside = root.path().join("external.json");
    fs::rename(&path, &outside).unwrap();
    let original = fs::read(&outside).unwrap();
    std::os::unix::fs::symlink(&outside, &path).unwrap();
    assert_ne!(write_version(&history, 0), path);
    for version in 1..22 {
        write_version(&history, version);
    }
    assert!(path.symlink_metadata().unwrap().is_symlink());
    assert_eq!(fs::read(outside).unwrap(), original);
}

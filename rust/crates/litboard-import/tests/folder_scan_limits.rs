//! 用临时目录核验扫描上限和隐藏项反馈。

use litboard_import::folder::scan_document_paths;
use std::{fs, path::PathBuf, sync::atomic::AtomicBool, time::{SystemTime, UNIX_EPOCH}};

struct TestDir(PathBuf);

impl TestDir {
    /// 隔离每次扫描测试的源目录。
    fn new() -> Self {
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("litboard-scan-{}-{stamp}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        Self(dir)
    }
}
impl Drop for TestDir {
    /// 测试结束清理本次生成的数据。
    fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); }
}

/// 超过48层应明确拒绝整批扫描。
#[test]
fn rejects_excessive_directory_depth() {
    let dir = TestDir::new();
    let root = dir.0.join("source");
    let mut deep = root.clone();
    for _ in 0..49 { deep.push("a"); }
    fs::create_dir_all(&deep).unwrap();
    fs::write(deep.join("valid.pdf"), b"synthetic").unwrap();
    let result = scan_document_paths(&[root], &AtomicBool::new(false)).unwrap_err();
    assert!(result.contains("48 层"), "{result}");
}

/// 隐藏子树及不支持格式不产生文献。
#[test]
fn counts_hidden_and_unsupported_items() {
    let dir = TestDir::new();
    let root = dir.0.join("source");
    fs::create_dir_all(root.join(".hidden")).unwrap();
    for path in ["visible.docx", "ignored.txt", ".hidden.pdf", ".hidden/ignored.pdf"] {
        fs::write(root.join(path), b"synthetic").unwrap();
    }
    let scan = scan_document_paths(&[root], &AtomicBool::new(false)).unwrap();
    assert_eq!(scan.documents.len(), 1);
    assert_eq!(scan.skipped_hidden, 2);
    assert_eq!(scan.skipped_unsupported, 1);
}

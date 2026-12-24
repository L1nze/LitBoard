//! 会话参考文件登记、续读与隔离回归。
use litboard_agent::{ApprovalLedger, PermissionMode, SessionStore, ToolExecutionContext, ToolOutcome, ToolRegistry, register_session_file_tools};
use litboard_net::CancelToken;
use litboard_pdf_sys::{SamplePageSpec, build_sample_pdf};
use serde_json::{Value, json};
use std::path::PathBuf;

struct Fixture {
    root: PathBuf,
    store: SessionStore,
    sid: String,
    directory: PathBuf,
    registry: ToolRegistry,
}

impl Fixture {
    /// 创建隔离会话并注册参考附件读取工具。
    fn open() -> Self {
        let root = std::env::temp_dir().join(format!("litboard-reference-{}", litboard_agent::session_types::generate_session_id()));
        let store = SessionStore::at_workspace_root(&root);
        let (entry, _) = store.create("reference test", "mock").unwrap();
        let directory = store.sessions_root().join(&entry.dir);
        let mut registry = ToolRegistry::default();
        register_session_file_tools(&mut registry, store.clone());
        Self { root, store, sid: entry.id, directory, registry }
    }

    /// 调用真实会话文件工具读取指定参考附件。
    fn read(&self, file: &str) -> Result<Value, litboard_agent::AgentError> {
        let mut approvals = ApprovalLedger::default();
        let cancel = CancelToken::new();
        let mut context = ToolExecutionContext {
            session_id: &self.sid, turn_id: "turn", call_id: "read", permission_mode: PermissionMode::Full,
            approvals: &mut approvals, cancel: &cancel,
        };
        match self.registry.execute("read_session_file", &json!({"file":file}), &mut context)? {
            ToolOutcome::ReadOnly(value) => Ok(value),
            _ => panic!("expected attachment read result"),
        }
    }
}

impl Drop for Fixture {
    /// 销毁测试环境时清理临时会话目录。
    fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.root); }
}

/// 未登记的附件不能通过猜测文件名访问。
#[test]
fn only_registered_references_are_readable() {
    let f = Fixture::open();
    let stored = f.store.save_attachment(&f.sid, "registered.txt", b"registered content", "text/plain", "reference").unwrap();
    std::fs::write(f.directory.join("附件/hidden.txt"), b"not registered").unwrap();
    assert!(f.read("hidden.txt").is_err());
    assert_eq!(f.read(&stored.id).unwrap()["text"], "registered content");
    assert_eq!(f.read(&stored.rel_path).unwrap()["text"], "registered content");
}

/// 会话附件目录替换为外部目录链接后拒绝读取原登记名。
#[test]
fn registered_reference_rejects_linked_directory() {
    let f = Fixture::open();
    let stored = f.store.save_attachment(&f.sid, "reference.txt", b"original", "text/plain", "ref").unwrap();
    let attachment_dir = f.directory.join("附件");
    std::fs::rename(&attachment_dir, f.directory.join("saved-attachments")).unwrap();
    let outside = f.root.join("outside");
    std::fs::create_dir(&outside).unwrap();
    std::fs::write(outside.join("reference.txt"), b"outside the session").unwrap();
    create_reference_link(&attachment_dir, &outside);
    assert!(f.read(&stored.id).is_err());
    #[cfg(windows)]
    std::fs::remove_dir(attachment_dir).unwrap();
    #[cfg(unix)]
    std::fs::remove_file(attachment_dir).unwrap();
}

/// 在 Windows 创建目录联接供附件隔离测试。
#[cfg(windows)]
fn create_reference_link(link: &std::path::Path, target: &std::path::Path) {
    let result = std::process::Command::new("cmd.exe").args(["/C", "mklink", "/J"])
        .arg(link).arg(target).output().unwrap();
    assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
}

/// 在 Unix 创建符号链接供附件隔离测试。
#[cfg(unix)]
fn create_reference_link(link: &std::path::Path, target: &std::path::Path) {
    std::os::unix::fs::symlink(target, link).unwrap();
}

/// 并发登记同名附件和会话不会丢失索引或覆盖正文。
#[test]
fn concurrent_session_and_attachment_registration_preserves_all_entries() {
    let f = Fixture::open();
    let mut workers = Vec::new();
    for n in 0..8 {
        let store = f.store.clone();
        let sid = f.sid.clone();
        workers.push(std::thread::spawn(move || {
            store.create("same title", "mock").unwrap();
            store.save_attachment(&sid, "same.txt", format!("{n}").as_bytes(), "text/plain", "ref").unwrap()
        }));
    }
    let attachments: Vec<_> = workers.into_iter().map(|w| w.join().unwrap()).collect();
    assert_eq!(f.store.list().unwrap().len(), 9);
    assert_eq!(f.store.read(&f.sid).unwrap().attachments.len(), 8);
    let contents: std::collections::HashSet<_> = attachments.iter()
        .map(|a| f.read(&a.id).unwrap()["text"].as_str().unwrap().to_owned()).collect();
    assert_eq!(contents.len(), 8);
}

/// 无法读取会话事实源时不留下孤立的附件副本。
#[test]
fn failed_registration_leaves_no_orphan_file() {
    let f = Fixture::open();
    std::fs::remove_file(f.directory.join("session.json")).unwrap();
    let _ = std::fs::remove_file(f.directory.join("session.json.bak"));
    assert!(f.store.save_attachment(&f.sid, "orphan.txt", b"orphan", "text/plain", "ref").is_err());
    assert!(!f.directory.join("附件/orphan.txt").exists());
}

/// 按登记附件读取 UTF-16 及真实 PDF 正文，二进制不当作有意义文本。
#[test]
fn reference_decodes_text_and_pdf_without_binary_garbage() {
    let f = Fixture::open();
    let mut utf16 = vec![0xff, 0xfe];
    utf16.extend("参考文献\r\n第二行".encode_utf16().flat_map(u16::to_le_bytes));
    let att = f.store.save_attachment(&f.sid, "utf16.txt", &utf16, "text/plain", "text").unwrap();
    assert_eq!(f.read(&att.rel_path).unwrap()["text"], "参考文献\n第二行");
    let page = SamplePageSpec::new(595.0, 842.0, &["ReferencePdfNeedle"]);
    let pdf = build_sample_pdf("reference", &[page], &[]);
    let att = f.store.save_attachment(&f.sid, "reference.pdf", &pdf, "application/pdf", "pdf").unwrap();
    assert!(f.read(&att.rel_path).unwrap()["text"].as_str().unwrap().contains("ReferencePdfNeedle"));
    let binary = f.store.save_attachment(&f.sid, "broken.txt", &[0x80, 0xff, 0x01], "text/plain", "text").unwrap();
    assert!(f.read(&binary.rel_path).is_err());
}

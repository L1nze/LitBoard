//! 使用隔离目录、回环 SSE 和离屏渲染验证助手文件工具与交互。

#![forbid(unsafe_code)]

#[path = "ai_file_tools_and_ux/bridge.rs"]
mod bridge;
#[path = "ai_file_tools_and_ux/summary.rs"]
mod summary;
#[path = "ai_file_tools_and_ux/visual.rs"]
mod visual;

use litboard_agent::file_tools::{FileToolRoots, register_file_tools};
use litboard_agent::{
    AgentError, ApprovalGrant, ApprovalLedger, ChatMessage, PermissionMode,
    SessionStore, ToolExecutionContext, ToolOutcome, ToolRegistry,
};
use litboard_net::CancelToken;
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

struct TempDir(PathBuf);

impl TempDir {
    /// 创建测试独占的临时目录。
    fn new(name: &str) -> Self {
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("litboard-ai-{name}-{}-{stamp}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for TempDir {
    /// 清理本次测试创建的文件。
    fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); }
}

struct Files {
    dir: TempDir,
    registry: ToolRegistry,
    session: String,
}

impl Files {
    /// 注册只访问隔离目录的文件工具。
    fn new(name: &str) -> Self {
        let dir = TempDir::new(name);
        let roots = FileToolRoots {
            documents: Some(dir.0.clone()), desktop: Some(dir.0.join("desktop")),
            protected: vec![dir.0.join("internal")],
        };
        fs::create_dir(dir.0.join("desktop")).unwrap();
        fs::create_dir(dir.0.join("internal")).unwrap();
        let store = SessionStore::at_workspace_root(&dir.0.join("internal"));
        let (entry, _) = store.create("测试会话", "mock").unwrap();
        let mut registry = ToolRegistry::default();
        let mut workspace = litboard_app::build_synthetic_workspace(1);
        let attachment = serde_json::from_value(json!({
            "id": "text_attachment", "kind": "txt", "path": dir.0.join("attachment.txt"),
        })).unwrap();
        workspace.papers[0].attachments.push(attachment);
        let transcript = Arc::new(Mutex::new(vec![ChatMessage {
            role: "assistant".into(), content: "上一次原文\n第二行".into(), ..Default::default()
        }]));
        register_file_tools(&mut registry, roots, Arc::new(workspace), store, transcript);
        Self { dir, registry, session: entry.id }
    }

    /// 以指定权限执行一次模型调用。
    fn call(&self, mode: PermissionMode, name: &str, args: Value, approved: bool) -> Result<Value, AgentError> {
        let mut approvals = ApprovalLedger::default();
        if approved {
            approvals.grant(ApprovalGrant {
                session_id: self.session.clone(), turn_id: "turn".into(), call_id: "call".into(), tool_name: name.into(),
            });
        }
        let mut ctx = ToolExecutionContext {
            session_id: &self.session, turn_id: "turn", call_id: "call", permission_mode: mode,
            approvals: &mut approvals, cancel: &CancelToken::new(),
        };
        let result = self.registry.execute(name, &args, &mut ctx)?;
        let ToolOutcome::ReadOnly(value) = result else { panic!("expected direct JSON result"); };
        Ok(value)
    }

    /// 以自动批准模式读取文件或目录。
    fn read(&self, path: &str, offset: usize) -> Value {
        self.call(PermissionMode::Auto, "read_file", json!({"path": path, "offset": offset}), false).unwrap()
    }
}

#[test]
/// 验证递归检索、正文偏移和目录分页。
fn searches_and_reads_with_unicode_offsets() {
    let files = Files::new("search");
    fs::create_dir(files.dir.0.join("reports")).unwrap();
    fs::create_dir(files.dir.0.join("target")).unwrap();
    fs::write(files.dir.0.join("reports/notes.txt"), "首行\r\n😀目标 needle\n").unwrap();
    fs::write(files.dir.0.join("target/hidden.txt"), "目标 NEEDLE").unwrap();
    fs::write(files.dir.0.join(".env"), "目标 NEEDLE").unwrap();
    let hits = files.call(PermissionMode::Auto, "search_files", json!({
        "glob": "**/*.{txt,md}", "pattern": "目标 [Nn]eedle", "ignoreCase": true,
    }), false).unwrap();
    let hits = hits["matches"].as_array().unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0]["path"], "reports/notes.txt");
    assert_eq!(hits[0]["line"], 2);
    assert_eq!(hits[0]["snippet"], "😀目标 needle");
    let offset = hits[0]["offset"].as_u64().unwrap() as usize;
    assert_eq!(files.read("文档/reports/notes.txt", offset)["text"], "目标 needle\n");
    fs::write(files.dir.0.join("long.txt"), "你好".repeat(2000)).unwrap();
    let first = files.read("long.txt", 0);
    let next = files.read("long.txt", first["nextOffset"].as_u64().unwrap() as usize);
    assert_eq!(first["text"].as_str().unwrap().chars().count(), 1800);
    assert_eq!(first["revision"], next["revision"]);
    for i in 0..34 { fs::write(files.dir.0.join(format!("entry{i:02}.txt")), "").unwrap(); }
    let dir = files.read("Documents", 0);
    assert_eq!(dir["entries"].as_array().unwrap().len(), 32);
    let page = files.read("Documents", dir["nextOffset"].as_u64().unwrap() as usize);
    assert!(page["nextOffset"].is_null());
    assert!(page["entries"].as_array().unwrap().iter().any(|e| e["name"] == "reports" && e["directory"] == true));
}

#[test]
/// 验证桌面中文文件创建及修订保护。
fn creates_utf8_and_requires_a_unique_current_revision() {
    use PermissionMode::{Auto, Full};
    let files = Files::new("edits");
    let path = "桌面/你好世界.txt";
    let created = files.call(Auto, "edit_file", json!({"path": path, "newText":"你好世界"}), false).unwrap();
    assert_eq!(created["created"], true);
    assert_eq!(created["ok"], true);
    assert!(created["link"].as_str().unwrap().starts_with("[你好世界.txt](file:"));
    assert_eq!(fs::read(files.dir.0.join("desktop/你好世界.txt")).unwrap(), "你好世界".as_bytes());
    let revision = files.read(path, 0)["revision"].clone();
    let edit = json!({"path": path, "revision": revision, "oldText":"世界", "newText":"文档"});
    assert!(matches!(files.call(Auto, "edit_file", edit.clone(), false), Err(AgentError::ApprovalRequired { .. })));
    let modified = files.call(Auto, "edit_file", edit.clone(), true).unwrap();
    assert_eq!(modified["created"], false);
    assert_ne!(modified["revision"], revision);
    assert_eq!(files.read(path, 0)["text"], "你好文档");
    assert!(matches!(files.call(Full, "edit_file", edit, false), Err(AgentError::InvalidInput(_))));
    fs::write(files.dir.0.join("overlap.txt"), "aaa").unwrap();
    let revision = files.read("overlap.txt", 0)["revision"].clone();
    assert!(matches!(files.call(Full, "edit_file",
        json!({"path":"overlap.txt","revision":revision,"oldText":"aa","newText":"b"}), false),
        Err(AgentError::InvalidInput(_))));
}

#[test]
/// 验证审批、敏感路径与设备名限制。
fn guards_sensitive_paths_and_ignores_model_claimed_approval() {
    use PermissionMode::{Ask, Auto, Full};
    let files = Files::new("permissions");
    let ask = json!({"path":"draft.md", "newText":"正文", "approved":true});
    assert!(matches!(files.call(Ask, "edit_file", ask.clone(), false), Err(AgentError::ApprovalRequired { .. })));
    assert!(!files.dir.0.join("draft.md").exists());
    assert!(files.call(Ask, "edit_file", ask, true).is_ok());
    for path in [".env", "credentials.json", "internal/data.txt"] {
        fs::write(files.dir.0.join(path), "sensitive").unwrap();
        for mode in [Ask, Auto] {
            assert!(matches!(files.call(mode, "read_file", json!({"path":path}), false), Err(AgentError::ApprovalRequired { .. })));
            assert!(matches!(files.call(mode, "search_files", json!({"path":path,"pattern":"sensitive"}), false),
                Err(AgentError::ApprovalRequired { .. })));
        }
        assert_eq!(files.call(Full, "read_file", json!({"path":path}), false).unwrap()["text"], "sensitive");
    }
    for path in [".env", "credentials-new.txt", "script.exe"] {
        assert!(matches!(files.call(Auto, "edit_file", json!({"path":path,"newText":"text"}), false),
            Err(AgentError::ApprovalRequired { .. })));
    }
    for path in ["CON.txt", "LPT¹.md", "a:b.txt", "file\u{202e}.txt", "desktop/../outside.txt"] {
        assert!(matches!(files.call(Full, "edit_file", json!({"path":path,"newText":"text"}), false),
            Err(AgentError::InvalidInput(_))));
    }
}

#[test]
/// 验证答复导出、保留文件和登记附件。
fn exports_previous_answer_and_reads_registered_attachment() {
    let files = Files::new("session");
    let saved = files.call(PermissionMode::Auto, "edit_file", json!({
        "useSessionFolder":true, "fileName":"议题.md", "contentFrom":"previous_answer"
    }), false).unwrap();
    let saved = PathBuf::from(saved["path"].as_str().unwrap());
    assert!(saved.starts_with(files.dir.0.join("internal")));
    assert_eq!(fs::read_to_string(saved).unwrap(), "上一次原文\n第二行");
    for name in ["session.json", "会话记录.md", "附件", ".hidden.txt"] {
        assert!(matches!(files.call(PermissionMode::Full, "edit_file",
            json!({"useSessionFolder":true,"fileName":name,"newText":"bad"}), false), Err(AgentError::InvalidInput(_))));
    }
    fs::write(files.dir.0.join("attachment.txt"), "附件正文").unwrap();
    let ws = litboard_app::build_synthetic_workspace(1);
    let value = files.call(PermissionMode::Auto, "read_file", json!({
        "paperId":ws.papers[0].id.as_str(),"attachmentId":"text_attachment",
    }), false).unwrap();
    assert_eq!(value["text"], "附件正文");
}

#[test]
/// 验证满权限也拒绝沿链接访问。
fn rejects_directory_link_traversal() {
    let files = Files::new("links");
    let target = files.dir.0.join("desktop");
    let link = files.dir.0.join("linked");
    fs::write(target.join("note.txt"), "原文").unwrap();
    create_directory_link(&target, &link);
    for name in ["read_file", "search_files", "edit_file"] {
        let args = json!({"path":"linked/note.txt","pattern":"原文","newText":"改写"});
        assert!(matches!(files.call(PermissionMode::Full, name, args, false), Err(AgentError::InvalidInput(_))));
    }
}

/// 创建隔离的 Windows 目录联接。
#[cfg(windows)]
fn create_directory_link(target: &Path, link: &Path) {
    let status = std::process::Command::new("powershell.exe")
        .env("LITBOARD_TEST_JUNCTION", link).env("LITBOARD_TEST_DESTINATION", target)
        .args(["-NoProfile", "-NonInteractive", "-Command",
            "$ErrorActionPreference='Stop'; New-Item -ItemType Junction -Path $env:LITBOARD_TEST_JUNCTION -Target $env:LITBOARD_TEST_DESTINATION | Out-Null"])
        .status().unwrap();
    assert!(status.success());
}

/// 创建隔离的 Unix 目录链接。
#[cfg(unix)]
fn create_directory_link(target: &Path, link: &Path) {
    std::os::unix::fs::symlink(target, link).unwrap();
}

/// 缺失保存位置必须先询问，禁止自行选择路径。
#[test]
fn edit_needs_destination() {
    let files = Files::new("missing-destination");
    for args in [json!({"newText":"内容"}), json!({"path":" ", "newText":"内容"})] {
        let err = files.call(PermissionMode::Full, "edit_file", args, false).unwrap_err();
        assert!(err.to_string().contains("保存文件夹"));
    }
}

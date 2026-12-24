//! 离屏测试历史附件与登记文件的授权边界。

use super::{seed, test_root};
use super::source_link_interaction::{click, surface};
use litboard_agent::{SessionIndexEntry, SessionStore};
use litboard_agent::file_tools::session_links::session_attachment_link;
use litboard_app::{AppState, LitBoardApp, attachment_ops::OsAttachmentLauncher};
use litboard_ui::{RightPanelTab, UiAction, ai_state::AgentAction};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

const OUTPUT: &str = "o0123456789abcdef0123456789abcdef";

#[derive(Default)]
struct Opens(Mutex<Vec<(bool, PathBuf)>>);

impl OsAttachmentLauncher for Opens {
    /// 记录打开并避免启动外部程序。
    fn open_path(&self, path: &Path) -> Result<(), String> {
        self.0.lock().unwrap().push((true, path.to_owned()));
        Ok(())
    }

    /// 记录定位并避免启动文件管理器。
    fn reveal_in_folder(&self, path: &Path) -> Result<(), String> {
        self.0.lock().unwrap().push((false, path.to_owned()));
        Ok(())
    }
}

/// 建立旧会话附件及文件输出登记。
fn history(root: &Path) -> SessionIndexEntry {
    let store = SessionStore::at_workspace_root(root);
    let (entry, _) = store.create("历史调研", "test").unwrap();
    store.save_attachment(&entry.id, "研究 (2026).txt", b"sample", "text/plain", "参考文档").unwrap();
    store.save_attachment(&entry.id, "script.cmd", b"echo sample", "application/octet-stream", "附件").unwrap();
    let dir = store.sessions_root().join(&entry.dir);
    std::fs::write(dir.join("附件/未登记.txt"), "test").unwrap();
    std::fs::write(dir.join("旧报告.md"), "# sample").unwrap();
    let file = dir.join("session.json");
    let mut doc: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    for att in doc["attachments"].as_array_mut().unwrap() {
        let fields = att.as_object_mut().unwrap();
        let path = fields.remove("relPath").unwrap();
        fields.insert("file".into(), path);
    }
    doc["fileOutputs"] = json!([{ "id":OUTPUT, "turnId":"old", "sessionFile":"旧报告.md" }]);
    std::fs::write(file, serde_json::to_vec(&doc).unwrap()).unwrap();
    entry
}

/// 打开后用鼠标点击历史会话已保存附件。
#[test]
fn historical_session_attachments_are_clickable() {
    let root = test_root();
    history(root.path());
    let mut app = LitBoardApp::open_library(root.path(), root.path()).unwrap();
    let opens = Arc::new(Opens::default());
    app.state.set_os_launcher(opens.clone());
    app.state.view.right_panel = RightPanelTab::AiAssistant;
    app.state.view.right_sidebar_collapsed = false;
    let (mut ctx, mut target) = surface();
    click(&mut ctx, &mut target, &mut app, "研究 (2026).txt");
    click(&mut ctx, &mut target, &mut app, "script.cmd");
    let calls = opens.0.lock().unwrap();
    assert_eq!(calls.len(), 2);
    assert!(calls[0].0 && calls[0].1.ends_with("研究 (2026).txt"));
    assert!(!calls[1].0 && calls[1].1.ends_with("script.cmd"));
}

/// 核对精确归属、失效文件与外部协议限制。
#[test]
fn allows_only_existing_registered_files_after_click() {
    let root = test_root();
    let entry = history(root.path());
    seed(root.path());
    let opens = Arc::new(Opens::default());
    let mut state = AppState::open_library(root.path(), root.path()).unwrap();
    state.set_os_launcher(opens.clone());
    let url = format!("litboard://open/output/{}/{OUTPUT}", entry.id);
    let target = litboard_platform::parse_litboard_url(&url).unwrap();
    state.apply_deep_link(&target);
    assert!(opens.0.lock().unwrap().is_empty());
    open(&mut state, url);
    open(&mut state, "litboard://open/item-file/source/extra".into());
    rejects(&mut state, &entry.id);
    let calls = opens.0.lock().unwrap();
    assert_eq!(calls.len(), 2);
    assert!(calls[0].0 && calls[0].1.ends_with("旧报告.md"));
    assert!(calls[1].0 && calls[1].1.ends_with("supplement.pdf"));
}

/// 派发授权和未授权链接的同一点击动作。
fn open(state: &mut AppState, url: String) {
    state.dispatch(UiAction::Agent(AgentAction::JumpToLitboardLink(url)));
}

/// 验证无主文件与路径变种不能启动。
fn rejects(state: &mut AppState, id: &str) {
    open(state, session_attachment_link(id, "附件/未登记.txt").unwrap());
    open(state, format!("litboard://open/session-file/{id}/%2E%2E%2Freport.md"));
    open(state, format!("litboard://open/session-file/other/{}", "script.cmd"));
    open(state, format!("litboard://open/output/{id}/o00000000000000000000000000000000"));
    open(state, "litboard://open/item-file/source/unknown".into());
    open(state, "file:///C:/fake/example.txt".into());
}

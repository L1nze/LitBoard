//! 网页归档、索引、撤销及登记身份的离线回归。
use super::*;
use litboard_library::WorkspaceService;
use litboard_protocol::{CommandEnvelope, JsonPayload};
use litboard_search::{FulltextSearchOptions, FulltextStore};
use litboard_types::RequestId;
use litboard_ui::UiAction;

/// 创建隔离主库和当前会话。
fn fixture() -> (tempfile::TempDir, AppState, String) {
    let dir = tempfile::tempdir().unwrap();
    let mut lib = WorkspaceService::open(dir.path(), dir.path()).unwrap();
    lib.replace_all(serde_json::from_value(json!({"papers":[{"id":"p1","title":"论文"}]})).unwrap()).unwrap();
    drop(lib);
    let app = AppState::open_library(dir.path(), dir.path()).unwrap();
    let (entry, _) = app.agent_store.create("测试", "离线").unwrap();
    (dir, app, entry.id)
}

/// 模拟审批后由宿主产生的归档命令。
fn command(app: &AppState, session: &str, paper: bool) -> CommandEnvelope {
    let mut args = json!({"url":"https://arxiv.org/abs/1234.5678","finalUrl":"https://arxiv.org/abs/1234.5678",
        "ok":true,"offset":0,"title":"<script>bad()</script>","body":"正文 SnapshotNeedle <img src=https://example.com>","partial":false});
    if paper {
        let row = app.agent_paper("p1").unwrap();
        args["paperId"] = json!("p1");
        args["paperTitle"] = json!(row.title);
        args["paperUpdatedAt"] = json!(row.updated_at);
    }
    let value = json!({"args":args,"tool":"fetch_page","sessionId":session});
    CommandEnvelope::new(RequestId::new("web").unwrap(), "library:save-web-snapshot", JsonPayload::new(value.to_string()))
}

/// 校验受管入口、指纹、全文命中与撤销。
#[test]
fn web_snapshot_paper_and_undo() {
    let (dir, mut app, session) = fixture();
    let cancel = CancelToken::new();
    let receipt = app.apply_agent_domain_command(command(&app, &session, true), &session, &cancel).unwrap();
    assert_eq!(receipt["indexed"], true);
    let att = &app.workspace_ref().papers[0].attachments[0];
    let path = Path::new(&att.path);
    assert_eq!(path, dir.path().join("synced-attachments/items/p1").join(format!("{}.snapshot",att.id)));
    let page = fs::read_to_string(path.join("page.md")).unwrap();
    assert_eq!(sha256_hex(page.as_bytes()), att.fingerprint);
    let html = fs::read_to_string(path.join("index.html")).unwrap();
    assert!(!html.contains("<script>") && !html.contains("<img ") && html.contains("default-src 'none'"));
    let store = FulltextStore::open_library(dir.path()).unwrap();
    assert_eq!(store.search("SnapshotNeedle", FulltextSearchOptions::default()).unwrap().hits.len(), 1);
    app.apply_agent_domain_command(command(&app, &session, true), &session, &cancel).unwrap();
    assert_eq!(app.workspace_ref().papers[0].attachments.len(), 1);
    app.dispatch(UiAction::Undo);
    assert!(app.workspace_ref().papers[0].attachments.is_empty());
    assert!(store.search("SnapshotNeedle", FulltextSearchOptions::default()).unwrap().hits.is_empty());
    app.dispatch(UiAction::Redo);
    assert_eq!(store.search("SnapshotNeedle", FulltextSearchOptions::default()).unwrap().hits.len(), 1);
}

/// 外部窗口修改后撤销不得覆盖文献或清理快照索引。
#[test]
fn web_snapshot_undo_conflict() {
    let (dir, mut app, session) = fixture();
    let cancel = CancelToken::new();
    app.apply_agent_domain_command(command(&app, &session, true), &session, &cancel).unwrap();
    let mut other = WorkspaceService::open(dir.path(), dir.path()).unwrap();
    let mut paper = other.workspace().papers[0].clone();
    paper.title = "窗口二修改".into();
    other.upsert_paper(paper);
    other.save_incremental().unwrap().into_result().unwrap();
    app.dispatch(UiAction::Undo);
    assert_eq!(app.workspace_ref().papers[0].attachments.len(), 1);
    assert_eq!(WorkspaceService::open(dir.path(), dir.path()).unwrap().workspace().papers[0].title, "窗口二修改");
    let store = FulltextStore::open_library(dir.path()).unwrap();
    assert_eq!(store.search("SnapshotNeedle", FulltextSearchOptions::default()).unwrap().hits.len(), 1);
}

/// 拒绝跨会话、目标变化和取消后的落盘。
#[test]
fn web_snapshot_session_and_conflicts() {
    let (dir, mut app, session) = fixture();
    let cancel = CancelToken::new();
    let cmd = command(&app, &session, true);
    assert!(app.apply_agent_domain_command(cmd.clone(), "other", &cancel).is_err());
    let mut paper = app.agent_paper("p1").unwrap();
    paper.title = "手工修改".into();
    app.persist_paper(paper).unwrap();
    assert!(app.apply_agent_domain_command(cmd, &session, &cancel).is_err());
    assert!(!dir.path().join("synced-attachments/items/p1").exists());
    let saved = app.apply_agent_domain_command(command(&app, &session, false), &session, &cancel).unwrap();
    let doc = app.agent_store.read(&session).unwrap();
    assert_eq!(doc.attachments.len(), 1);
    assert_eq!(saved["file"], doc.attachments[0].rel_path);
    let link = saved["link"].as_str().unwrap();
    app.click_registered_file(link, &mut Default::default());
    assert!(app.view.reader_workbench.snapshot_preview.as_ref().unwrap().1[0].contains("SnapshotNeedle"));
    cancel.cancel();
    assert!(app.apply_agent_domain_command(command(&app, &session, true), &session, &cancel).is_err());
    assert!(!dir.path().join("synced-attachments/items/p1").exists());
}

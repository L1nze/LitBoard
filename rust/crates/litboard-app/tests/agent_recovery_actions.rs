//! 桌面设置、真实气泡入口和会话索引回归。

#[path = "agent_recovery_actions/stub.rs"]
mod stub;
#[path = "agent_recovery_actions/plan_archive.rs"]
mod plan_archive;
#[path = "agent_recovery_actions/crash.rs"]
mod crash;

use litboard_agent::SessionStore;
use litboard_app::{AppState, LitBoardApp};
use litboard_ui::ai_state::AgentMessageAction;
use litboard_ui::{AgentAction, SettingsAction, UiAction};
use serde_json::{Value, json};
use stub::{click_label, configure, finish, has_label, key, loopback, message, workspace};

/// 合成模型正文增量。
fn reply(text: &str) -> Value { json!({"choices":[{"delta":{"content":text}}]}) }

/// 空会话开关与配置的输出上限同时生效。
#[test]
fn saved_suggestions_and_output_limit_reach_desktop_entry_points() {
    litboard_ui::install_translations();
    let root = workspace();
    let mut board = LitBoardApp::open_library(root.path(), root.path()).unwrap();
    let labels = ["总结当前文献的核心方法与公式", "Summarize methods and equations"];
    board.state.view.settings.show_suggestions = true;
    board.state.dispatch(UiAction::Settings(SettingsAction::SaveNow));
    assert!(has_label(&mut board, &labels));
    board.state.view.settings.show_suggestions = false;
    board.state.view.settings.context_tokens = "30000".into();
    board.state.view.settings.max_output_tokens = "2048".into();
    let (base, server) = loopback(vec![vec![reply("ok")]]);
    configure(&mut board.state, base, "auto");
    assert!(!has_label(&mut board, &labels));
    board.state.dispatch(UiAction::SendAgentPrompt("synthetic question".into()));
    finish(&mut board.state);
    let requests = server.join().unwrap();
    assert_eq!(requests[0]["max_tokens"], 2048);
    assert_eq!(board.state.view.agent.messages.last().unwrap().content, "ok");
}

/// 自动压缩开启时保存摘要和原文存档。
#[test]
fn auto_compaction_obeys_saved_toggle_and_context_limit() {
    for enabled in [false, true] {
        let root = workspace();
        let store = SessionStore::at_workspace_root(root.path());
        let (entry, mut doc) = store.create("old conversation", "mock").unwrap();
        doc.messages = vec![message("user", "old question"), message("assistant", &"old evidence ".repeat(9000)),
            message("user", "recent question"), message("assistant", "recent answer")];
        store.commit(&entry.id, doc).unwrap();
        let mut app = AppState::open_library(root.path(), root.path()).unwrap();
        app.dispatch(UiAction::SelectAgentSession(entry.id.clone()));
        app.view.settings.auto_compact = enabled;
        app.view.settings.context_tokens = "30000".into();
        app.view.settings.max_output_tokens = "2048".into();
        let (base, server) = loopback(vec![vec![reply("ok")]]);
        configure(&mut app, base, "auto");
        app.dispatch(UiAction::SendAgentPrompt("new question".into()));
        finish(&mut app);
        let body = server.join().unwrap().remove(0);
        assert!(!body.to_string().contains(&"old evidence ".repeat(50)));
        assert_eq!(store.list().unwrap().len(), if enabled { 2 } else { 1 });
        let saved = store.read(&entry.id).unwrap();
        assert_eq!(saved.messages[0].content.starts_with("### 上下文压缩摘要"), enabled);
        assert_eq!(saved.messages.last().unwrap().content, "ok");
    }
}

/// 从真实界面会话操作入口分发消息动作。
fn run_action(app: &mut AppState, action: AgentMessageAction) -> litboard_app::DispatchEffects {
    app.dispatch(UiAction::Agent(AgentAction::Message(action)))
}

/// 保存带原始附件和两轮消息的会话。
fn attached_history(app: &mut AppState, root: &std::path::Path) {
    let reference = root.join("owned.txt");
    std::fs::write(&reference, b"synthetic attachment").unwrap();
    let (base, server) = loopback(vec![vec![json!({"choices":[{"delta":{"tool_calls":[{
        "index":0,"id":"read-1","type":"function","function":{"name":"list_folders_and_tags","arguments":"{}"}
    }]}}]})], vec![reply("old answer")], vec![reply("second answer")]]);
    configure(app, base, "full");
    app.dispatch(UiAction::AttachAgentPaths(vec![reference.to_string_lossy().into_owned()]));
    app.dispatch(UiAction::SendAgentPrompt("old question".into()));
    finish(app);
    app.dispatch(UiAction::SendAgentPrompt("second question".into()));
    finish(app);
    assert_eq!(server.join().unwrap().len(), 3);
}

/// 真实下标重发、复制和重新生成保持附件归属。
#[test]
fn historical_bubbles_dispatch_to_real_messages_and_keep_attachments() {
    let root = workspace();
    let store = SessionStore::at_workspace_root(root.path());
    let mut board = LitBoardApp::open_library(root.path(), root.path()).unwrap();
    attached_history(&mut board.state, root.path());
    assert!(has_label(&mut board, &["编辑", "Edit"]));
    assert!(has_label(&mut board, &["复制", "Copy"]));
    assert!(has_label(&mut board, &["重新生成", "Regenerate"]));
    assert_eq!(key(&board.state, 1).index, 3);
    let copy = run_action(&mut board.state, AgentMessageAction::Copy("old answer".into()));
    assert!(format!("{:?}", copy.clipboard).contains("old answer"));
    let (base, server) = loopback(vec![vec![reply("regenerated")]]);
    configure(&mut board.state, base, "full");
    click_label(&mut board, &["重新生成", "Regenerate"]);
    finish(&mut board.state);
    assert!(server.join().unwrap()[0].to_string().contains("owned.txt"));
    assert_eq!(board.state.view.agent.messages.len(), 2);
    edit_and_check(&mut board, &store, root.path());
}

/// 编辑保存附件但不吞掉未发送附件。
fn edit_and_check(board: &mut LitBoardApp, store: &SessionStore, root: &std::path::Path) {
    click_label(board, &["编辑", "Edit"]);
    let app = &mut board.state;
    let draft = app.view.agent.message_actions.edit.as_mut().unwrap();
    assert_eq!(draft.text, "old question");
    draft.text = "edited question".into();
    let other = root.join("unsent.txt");
    std::fs::write(&other, b"another synthetic attachment").unwrap();
    app.dispatch(UiAction::AttachAgentPaths(vec![other.to_string_lossy().into_owned()]));
    let (base, server) = loopback(vec![vec![reply("edited answer")]]);
    configure(app, base, "full");
    click_label(board, &["重新发送", "Resend"]);
    let app = &mut board.state;
    finish(app);
    let body = server.join().unwrap()[0].to_string();
    assert!(body.contains("edited question") && body.contains("owned.txt"));
    assert!(!body.contains("unsent.txt"));
    assert_eq!(app.view.agent.pending_attachments[0].name, "unsent.txt");
    let doc = store.read(app.view.agent.active_session_id.as_deref().unwrap()).unwrap();
    assert_eq!(doc.attachments.len(), 1);
    assert_eq!(doc.edit_history.len(), 2);
    assert_eq!(doc.messages.last().unwrap().content, "edited answer");
}

/// 过期的行内编辑不会覆盖另一窗口的修改。
#[test]
fn concurrent_session_edit_is_preserved() {
    let root = workspace();
    let store = SessionStore::at_workspace_root(root.path());
    let (entry, mut doc) = store.create("shared", "mock").unwrap();
    doc.messages = vec![message("user", "original"), message("assistant", "old answer")];
    store.commit(&entry.id, doc.clone()).unwrap();
    let mut app = AppState::open_library(root.path(), root.path()).unwrap();
    app.dispatch(UiAction::SelectAgentSession(entry.id.clone()));
    app.configure_agent_provider("http://127.0.0.1:9", "synthetic", "mock", None);
    let input = key(&app, 0);
    run_action(&mut app, AgentMessageAction::BeginEdit(input.clone()));
    doc.messages[0].content = "external edit".into();
    store.commit(&entry.id, doc).unwrap();
    let effect = run_action(&mut app, AgentMessageAction::Resend(input, "stale edit".into()));
    assert!(effect.toast.unwrap().contains("会话已更改"));
    assert!(!app.view.agent.is_streaming);
    assert_eq!(store.read(&entry.id).unwrap().messages[0].content, "external edit");
}

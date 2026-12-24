//! 在临时文献库中验证关闭前保存、冲突保护及重试。

use super::*;
use cpui::App;
use litboard_types::PaperId;

/// 关闭标签和子窗保存表单、笔记和其余窗口。
#[test]
fn close_tabs_and_child_window_flush_real_library() {
    let root = tempfile::tempdir().unwrap();
    seed_library(root.path(), true);
    let mut app = LitBoardApp::open_library(root.path(), root.path()).unwrap();
    app.enable_workspace_session();
    stage_paper_form(&mut app, "Title from closing tab", "Note from closing tab");
    app.state.dispatch(UiAction::Workspace(WorkspaceAction::CloseFocused));
    assert!(app.state.view.workspace.active().is_none());
    let (child, native) = app.register_workspace_window(app.fresh_window_view());
    app.mount_workspace_window(child);
    stage_new_note(&mut app, "Note added in child", "Child note body");
    assert!(app.close_requested(native));
    assert!(!app.state.view.close_confirm_open);
    let file = std::fs::read(root.path().join("workspace-session.json")).unwrap();
    let session: serde_json::Value = serde_json::from_slice(&file).unwrap();
    assert_eq!(session["windows"].as_array().unwrap().len(), 1);
    drop(app);
    let store = WorkspaceService::open(root.path(), root.path()).unwrap();
    assert_eq!(store.workspace().papers[0].title, "Title from closing tab");
    assert!(store.workspace().notes.iter().any(|note| note.paper_id == "paper" && note.content == "Note from closing tab"));
    assert!(store.workspace().notes.iter().any(|note| note.paper_id == "paper"
        && note.title == "Note added in child" && note.content == "Child note body"));
}

/// 即使另一个窗口失败，也提交可保存窗口。
#[test]
fn quit_saves_healthy_windows_and_keeps_invalid_form() {
    let root = tempfile::tempdir().unwrap();
    seed_library(root.path(), true);
    let mut app = LitBoardApp::open_library(root.path(), root.path()).unwrap();
    app.enable_workspace_session();
    let (child, _) = app.register_workspace_window(app.fresh_window_view());
    app.mount_workspace_window(child);
    stage_paper_form(&mut app, "", "draft kept with invalid form");
    app.mount_workspace_window(0);
    app.state.dispatch(UiAction::Workspace(WorkspaceAction::OpenNote { paper_id: None, note_id: "note".into() }));
    app.state.view.workspace_notes.get_mut("note").unwrap().content = "Saved even when child fails".into();
    assert!(!app.request_workspace_quit().should_quit);
    let notice = app.state.view.close_notice.as_deref().unwrap();
    assert!(notice.contains("窗口 2") && notice.contains("managed") && notice.contains("标题不能为空"));
    assert_no_invalid_form_note(root.path());
    app.mount_workspace_window(child);
    assert_eq!(app.state.view.edit_draft.notes, "draft kept with invalid form");
    app.state.view.edit_draft.title = "Fixed before quitting".into();
    app.mount_workspace_window(0);
    assert!(app.request_workspace_quit().should_quit);
    drop(app);
    let store = WorkspaceService::open(root.path(), root.path()).unwrap();
    assert_eq!(store.workspace().papers[0].title, "Fixed before quitting");
    assert!(store.workspace().notes.iter().any(|note| note.content == "draft kept with invalid form"));
}

/// 检查失败表单未被局部写入且健康草稿已提交。
fn assert_no_invalid_form_note(root: &Path) {
    let store = WorkspaceService::open(root, root).unwrap();
    assert_eq!(store.workspace().papers[0].title, "managed");
    assert!(!store.workspace().notes.iter().any(|note| note.content == "draft kept with invalid form"));
    assert!(store.workspace().notes.iter().any(|note| note.content == "Saved even when child fails"));
}

/// 关窗遇到外部冲突保留草稿和磁盘原版。
#[test]
fn close_conflict_keeps_buffer_without_overwriting_disk() {
    let root = tempfile::tempdir().unwrap();
    seed_library(root.path(), true);
    let mut app = LitBoardApp::open_library(root.path(), root.path()).unwrap();
    stage_paper_form(&mut app, "Local title", "Local note");
    {
        let mut store = WorkspaceService::open(root.path(), root.path()).unwrap();
        let mut paper = store.workspace().papers[0].clone();
        paper.title = "External title".into();
        paper.updated_at += 1;
        store.upsert_paper(paper);
        store.save_incremental().unwrap().into_result().unwrap();
    }
    assert!(!app.close_requested(Window::MAIN));
    let notice = app.state.view.close_notice.as_deref().unwrap();
    assert!(notice.contains("managed") && notice.contains("冲突"), "{notice}");
    assert_eq!(app.state.view.edit_draft.title, "Local title");
    assert_eq!(app.state.view.edit_draft.notes, "Local note");
    let store = WorkspaceService::open(root.path(), root.path()).unwrap();
    assert_eq!(store.workspace().papers[0].title, "External title");
    assert!(!store.workspace().notes.iter().any(|note| note.content == "Local note"));
}

/// 会话保存失败后可明确放弃布局并退出。
#[test]
fn workspace_file_failure_can_be_explicitly_discarded() {
    let root = tempfile::tempdir().unwrap();
    seed_library(root.path(), true);
    let mut app = LitBoardApp::open_library(root.path(), root.path()).unwrap();
    app.enable_workspace_session();
    stage_new_note(&mut app, "Saved before failed workspace", "Saved before discard");
    std::fs::create_dir(root.path().join("workspace-session.json")).unwrap();
    assert!(!app.close_requested(Window::MAIN));
    assert!(app.state.view.close_notice.as_deref().unwrap().contains("工作区布局保存失败"));
    assert!(app.confirm_workspace_quit().should_quit);
    let store = WorkspaceService::open(root.path(), root.path()).unwrap();
    assert!(store.workspace().notes.iter().any(|note| note.content == "Saved before discard"));
}

/// 只拦截手工批注草稿，普通库不提示演示。
#[test]
fn close_protects_manual_annotations_without_demo_warning() {
    let root = tempfile::tempdir().unwrap();
    seed_library(root.path(), true);
    let mut app = LitBoardApp::open_library(root.path(), root.path()).unwrap();
    let reader = open_pdf(&mut app);
    let tab = app.state.view.reader_tabs.iter_mut().find(|tab| tab.id == reader).unwrap();
    tab.excerpt_comment = "Unconfirmed annotation".into();
    assert!(!app.close_requested(Window::MAIN));
    let notice = app.state.view.close_notice.as_deref().unwrap();
    assert!(notice.contains("未完成的批注") && !notice.contains("演示"));
    let tab = app.state.view.reader_tabs.iter_mut().find(|tab| tab.id == reader).unwrap();
    assert_eq!(tab.excerpt_comment, "Unconfirmed annotation");
    tab.excerpt_comment.clear();
    app.state.lifecycle.dirty = true;
    assert!(app.close_requested(Window::MAIN));
    assert!(app.state.view.close_notice.is_none());
}

/// 通过正常文献表单入口制造待提交编辑。
fn stage_paper_form(app: &mut LitBoardApp, title: &str, note: &str) {
    let id = PaperId::new("paper").unwrap();
    app.state.dispatch(UiAction::SelectPaper(Some(id)));
    app.state.view.begin_inline_edit();
    assert!(app.state.view.detail_editing);
    app.state.view.edit_draft.title = title.into();
    app.state.view.edit_draft.notes = note.into();
}

/// 模拟详情侧栏待保存的新关联笔记。
fn stage_new_note(app: &mut LitBoardApp, title: &str, content: &str) {
    app.state.view.new_note_paper_id = Some(PaperId::new("paper").unwrap());
    app.state.view.new_note_title = title.into();
    app.state.view.new_note_content = content.into();
}

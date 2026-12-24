//! 用隔离库验证正常退出后恢复和拒绝失效记录。

use super::*;
use litboard_library::WorkspaceService;
use litboard_pdf_sys::{SamplePageSpec, build_sample_pdf};
use litboard_ui::{UiAction, WorkspaceAction};
use serde_json::json;
use std::path::{Path, PathBuf};

#[path = "runner_workspace_close_tests.rs"]
mod close_tests;
#[path = "runner_detail_layout_tests.rs"]
mod detail_layout_tests;
#[path = "runner_workspace_restore_tests.rs"]
mod restore_tests;

/// 重启恢复原来分窗、固定标签、阅读位置及笔记。
#[test]
fn desktop_session_restores_groups_and_positions() {
    let root = tempfile::tempdir().unwrap();
    let pdf = seed_library(root.path(), true);
    let (reader, tabs) = save_two_workspace_windows(root.path());
    let raw = std::fs::read_to_string(root.path().join("workspace-session.json")).unwrap();
    assert!(!raw.contains("temporary-private-password"));
    assert!(!raw.contains(pdf.file_name().unwrap().to_str().unwrap()));
    assert!(!raw.contains("正文私有文本"));
    let mut reopened = LitBoardApp::open_library(root.path(), root.path()).unwrap();
    reopened.enable_workspace_session();
    assert_eq!(reopened.windows.entries.len(), 2);
    reopened.mount_workspace_window(1);
    assert_eq!(reopened.state.view.workspace.all_tabs(), tabs);
    assert!(reopened.state.view.workspace.is_pinned(&WorkspaceTab::Reader(reader.clone())));
    assert_eq!(reopened.state.view.search_query, "managed");
    assert_eq!(reopened.state.view.reader_tabs.iter().find(|tab| tab.id == reader).unwrap().page_index, 1);
    assert_eq!(reopened.state.view.workspace.active(), Some(&WorkspaceTab::Note { paper_id: None, note_id: "note".into() }));
}

/// 保存含当前页和活动笔记的独立工作区。
fn save_two_workspace_windows(root: &Path) -> (String, Vec<WorkspaceTab>) {
    let mut app = LitBoardApp::open_library(root, root).unwrap();
    app.enable_workspace_session();
    app.state.view.settings.webdav_password_draft = "temporary-private-password".into();
    let (other, _) = app.register_workspace_window(app.fresh_window_view());
    app.mount_workspace_window(other);
    app.state.dispatch(UiAction::SearchChanged("managed".into()));
    let reader = open_pdf(&mut app);
    let tab = WorkspaceTab::Reader(reader.clone());
    app.state.view.workspace.set_pinned(&tab, true);
    app.state.reader_jump_page(&reader, 2);
    app.state.save_tab_position(&reader);
    app.state.dispatch(UiAction::Workspace(WorkspaceAction::OpenNote { paper_id: None, note_id: "note".into() }));
    let tabs = app.state.view.workspace.all_tabs();
    app.windows.focused = other;
    assert!(app.request_workspace_quit().should_quit);
    (reader, tabs)
}

/// 丢弃外部路径或已变更文件的阅读恢复项。
#[test]
fn desktop_session_skips_replaced_and_external_attachments() {
    for managed in [true, false] {
        let root = tempfile::tempdir().unwrap();
        let pdf = seed_library(root.path(), managed);
        let mut app = LitBoardApp::open_library(root.path(), root.path()).unwrap();
        app.enable_workspace_session();
        open_pdf(&mut app);
        app.persist_workspace_session().unwrap();
        drop(app);
        if managed { std::fs::write(pdf, b"replaced retained path").unwrap(); }
        let mut reopened = LitBoardApp::open_library(root.path(), root.path()).unwrap();
        reopened.enable_workspace_session();
        assert!(reopened.state.view.reader_tabs.is_empty());
        assert!(matches!(reopened.state.view.workspace.active(), Some(WorkspaceTab::Library(_))));
    }
}

/// 坏记录、其他库的记录及普通构造入口安全回退。
#[test]
fn workspace_file_is_private_to_the_confirmed_library() {
    let first = tempfile::tempdir().unwrap();
    let second = tempfile::tempdir().unwrap();
    seed_library(first.path(), true);
    seed_library(second.path(), true);
    let mut app = LitBoardApp::open_library(first.path(), first.path()).unwrap();
    app.persist_workspace_session().unwrap();
    let file = first.path().join("workspace-session.json");
    assert!(!file.exists());
    app.enable_workspace_session();
    open_pdf(&mut app);
    app.persist_workspace_session().unwrap();
    drop(app);
    std::fs::copy(file, second.path().join("workspace-session.json")).unwrap();
    let mut other = LitBoardApp::open_library(second.path(), second.path()).unwrap();
    other.enable_workspace_session();
    assert!(other.state.view.reader_tabs.is_empty());
    std::fs::write(second.path().join("workspace-session.json"), b"{invalid").unwrap();
    other.enable_workspace_session();
    assert!(matches!(other.state.view.workspace.active(), Some(WorkspaceTab::Library(_))));
}

/// 统一退出能够发现未激活窗口的编辑。
#[test]
fn quit_checks_inactive_window_edits() {
    let mut app = LitBoardApp::with_synthetic_count(6);
    let (other, _) = app.register_workspace_window(app.fresh_window_view());
    app.mount_workspace_window(other);
    app.state.view.detail_editing = true;
    app.mount_workspace_window(0);
    assert!(!app.request_workspace_quit().should_quit);
    assert!(app.state.view.close_confirm_open);
    assert!(app.windows.session.quit_all);
}

/// 建立包含本机双页 PDF 和主题笔记的测试库。
fn seed_library(root: &Path, managed: bool) -> PathBuf {
    let dir = if managed { root.join("attachments") } else { root.join("external") };
    std::fs::create_dir_all(&dir).unwrap();
    let pdf = dir.join("local-fixture.pdf");
    let pages = ["Page one", "Page two"].map(|text| SamplePageSpec::new(480.0, 640.0, &[text]));
    std::fs::write(&pdf, build_sample_pdf("managed", &pages, &[])).unwrap();
    let mut store = WorkspaceService::open(root, root).unwrap();
    let (hash, _) = litboard_assets::sha256_file(&pdf).unwrap();
    store.upsert_paper(serde_json::from_value(json!({ "id": "paper", "title": "managed",
        "attachments": [{"id": "pdf", "kind": "pdf", "path": pdf, "fingerprint": hash}] })).unwrap());
    let at = crate::actions_library::now_millis();
    store.upsert_note(serde_json::from_value(json!({ "id": "note", "paperId": "", "title": "Topic",
        "content": "正文私有文本", "createdAt": at, "updatedAt": at })).unwrap());
    store.save_incremental().unwrap().into_result().unwrap();
    pdf
}

/// 在当前工作区打开测试文献并返回阅读标签。
fn open_pdf(app: &mut LitBoardApp) -> String {
    let paper = app.state.workspace_ref().papers[0].id.clone();
    app.state.dispatch(UiAction::Workspace(WorkspaceAction::OpenReader { paper_id: paper, file_id: "pdf".into() }));
    app.state.view.active_tab_id.clone().expect("测试附件应成功打开")
}

//! 笔记保存与草稿保护的隔离库回归。

use cpui::{App, Window};
use litboard_app::{AppState, LitBoardApp};
use litboard_library::WorkspaceService;
use litboard_model::NoteSnapshot;
use litboard_pdf_sys::{SamplePageSpec, build_sample_pdf};
use litboard_types::PaperId;
use litboard_ui::UiAction;
use std::path::Path;

#[path = "note_draft_regressions/offscreen.rs"]
mod offscreen;

/// 建立带两篇文献的隔离库。
fn seed(root: &Path) {
    let mut svc = WorkspaceService::open(root, root).unwrap();
    svc.replace_all(serde_json::from_value(serde_json::json!({"papers":[
        {"id":"a","title":"Alpha"},{"id":"b","title":"Beta"}
    ]})).unwrap()).unwrap();
}

/// 建立有附件、富文本旧笔记及多条笔记的隔离库。
fn seed_notes(root: &Path) {
    let mut svc = WorkspaceService::open(root, root).unwrap();
    let page = SamplePageSpec::new(500., 700., &["Example paper page"]);
    let pdf = root.join("paper.pdf");
    std::fs::write(&pdf, build_sample_pdf("Alpha", &[page], &[])).unwrap();
    svc.replace_all(serde_json::from_value(serde_json::json!({"papers":[
        {"id":"a","title":"Alpha","attachments":[{"id":"pdf","kind":"pdf","path":pdf}]},
        {"id":"b","title":"Beta"}],"notes":[
        {"id":"second","paperId":"a","title":"Second","content":"Other note","createdAt":2,"updatedAt":2},
        {"id":"first","paperId":"a","title":"First","content":"Original","format":"richtext",
         "sourceHtml":"<p>Original</p>","assets":[{"fileName":"sample.png","addedAt":1}],"createdAt":1,"updatedAt":1},
        {"id":"beta","paperId":"b","content":"Beta note","createdAt":1,"updatedAt":1}
    ]})).unwrap()).unwrap();
}

/// 选中文献。
fn select(app: &mut AppState, id: &str) {
    app.dispatch(UiAction::SelectPaper(Some(PaperId::new(id).unwrap())));
}

/// 编辑当前文献的兼容笔记字段。
fn save(app: &mut AppState, text: &str) {
    app.view.begin_inline_edit();
    let mut draft = app.view.edit_draft.clone();
    draft.notes = text.into();
    let fx = app.dispatch(UiAction::SavePaperEdits(draft));
    assert_eq!(fx.toast.as_deref(), Some("文献信息已保存"));
}

/// 重新打开数据库核对权威笔记。
fn stored(root: &Path, id: &str) -> NoteSnapshot {
    WorkspaceService::open(root, root).unwrap().workspace().notes.iter()
        .find(|n| n.id == id).unwrap().clone()
}

/// 连续编辑和清空都应更新同一个权威笔记。
#[test]
fn consecutive_full_edits_update_note() {
    let dir = tempfile::tempdir().unwrap();
    seed(dir.path());
    let mut app = AppState::open_library(dir.path(), dir.path()).unwrap();
    select(&mut app, "a");
    save(&mut app, "first");
    save(&mut app, "second");
    assert_eq!(app.view.selected_paper().unwrap().notes, "second");
    let svc = WorkspaceService::open(dir.path(), dir.path()).unwrap();
    assert_eq!(svc.workspace().notes[0].content, "second");
    let id = svc.workspace().notes[0].id.clone();
    drop(svc);
    save(&mut app, "");
    let svc = WorkspaceService::open(dir.path(), dir.path()).unwrap();
    assert_eq!(svc.workspace().notes.len(), 1);
    assert_eq!(svc.workspace().notes[0].id, id);
    assert_eq!(svc.workspace().notes[0].content, "");
    app.dispatch(UiAction::Undo);
    assert_eq!(stored(dir.path(), &id).content, "second");
    app.dispatch(UiAction::Redo);
    assert_eq!(stored(dir.path(), &id).content, "");
}

/// 保存详情草稿并修改标签时保留其他笔记和资产。
#[test]
fn detail_tag_and_switch_preserve_primary_note() {
    let dir = tempfile::tempdir().unwrap();
    seed_notes(dir.path());
    let mut app = AppState::open_library(dir.path(), dir.path()).unwrap();
    select(&mut app, "a");
    app.view.reader_workbench.detail_notes_draft = "Tag draft".into();
    app.dispatch(UiAction::SetPaperTags(PaperId::new("a").unwrap(), vec!["tag".into()]));
    assert_eq!(app.view.reader_workbench.detail_notes_draft, "Tag draft");
    app.view.reader_workbench.detail_notes_draft = "Switch draft".into();
    select(&mut app, "b");
    select(&mut app, "a");
    assert_eq!(app.view.reader_workbench.detail_notes_draft, "Switch draft");
    let note = stored(dir.path(), "first");
    assert_eq!(note.content, "Switch draft");
    assert_eq!(note.format, "richtext");
    assert_eq!(note.source_html.as_deref(), Some("<p>Original</p>"));
    assert_eq!(note.assets.unwrap()[0].file_name, "sample.png");
    assert_eq!(stored(dir.path(), "second").content, "Other note");
    assert_eq!(stored(dir.path(), "beta").content, "Beta note");
    let p = app.view.selected_paper().unwrap();
    assert_eq!(p.tags, ["tag"]);
    assert_eq!(p.attachments.len(), 1);
    assert_eq!(p.title, "Alpha");
}

/// 保存旧的未修改表单不会覆盖更新的权威笔记。
#[test]
fn stale_form_metadata_preserves_new_note() {
    let dir = tempfile::tempdir().unwrap();
    seed_notes(dir.path());
    let mut app = AppState::open_library(dir.path(), dir.path()).unwrap();
    select(&mut app, "a");
    app.view.begin_inline_edit();
    let mut stale = app.view.edit_draft.clone();
    app.dispatch(UiAction::UpdateNoteContent { note_id: "first".into(), content: "Newer".into() });
    stale.title = "Updated title".into();
    app.dispatch(UiAction::SavePaperEdits(stale));
    assert_eq!(stored(dir.path(), "first").content, "Newer");
    assert_eq!(app.view.selected_paper().unwrap().title, "Updated title");
    assert_eq!(app.view.reader_workbench.detail_notes_draft, "Newer");
}

/// 切换文献保存完整编辑中的笔记草稿。
#[test]
fn full_form_note_survives_switch() {
    let dir = tempfile::tempdir().unwrap();
    seed_notes(dir.path());
    let mut app = AppState::open_library(dir.path(), dir.path()).unwrap();
    select(&mut app, "a");
    app.view.begin_inline_edit();
    app.view.edit_draft.notes = "Form draft".into();
    select(&mut app, "b");
    select(&mut app, "a");
    assert_eq!(stored(dir.path(), "first").content, "Form draft");
    assert_eq!(app.view.reader_workbench.detail_notes_draft, "Form draft");
}

/// 完整表单修改题名和笔记合为一次撤销。
#[test]
fn full_edit_undo_restores_metadata_and_note() {
    let dir = tempfile::tempdir().unwrap();
    seed_notes(dir.path());
    let mut app = AppState::open_library(dir.path(), dir.path()).unwrap();
    select(&mut app, "a");
    app.view.begin_inline_edit();
    let mut draft = app.view.edit_draft.clone();
    draft.title = "Revised title".into();
    draft.notes = "Revised note".into();
    app.dispatch(UiAction::SavePaperEdits(draft));
    assert_eq!(stored(dir.path(), "first").content, "Revised note");
    app.dispatch(UiAction::Undo);
    assert_eq!(app.view.selected_paper().unwrap().title, "Alpha");
    assert_eq!(stored(dir.path(), "first").content, "Original");
    app.dispatch(UiAction::Redo);
    assert_eq!(app.view.selected_paper().unwrap().title, "Revised title");
    assert_eq!(stored(dir.path(), "first").content, "Revised note");
}

/// 打开真实附件并让阅读器处理后台加载。
fn open_pdf(app: &mut AppState) -> String {
    app.dispatch(UiAction::OpenAttachment { paper_id: PaperId::new("a").unwrap(), attachment_id: "pdf".into() });
    for _ in 0..50 {
        app.poll_reader_jobs();
        if let Some(id) = app.view.active_tab_id.clone()
            && app.view.reader_tabs.iter().any(|t| t.id == id && t.page_count > 0) { return id; }
        std::thread::sleep(std::time::Duration::from_millis(15));
    }
    panic!("PDF failed to open");
}

/// 阅读器切换笔记、关闭标签以及退出都保存草稿。
#[test]
fn reader_switch_close_and_reopen() {
    let dir = tempfile::tempdir().unwrap();
    seed_notes(dir.path());
    let mut app = LitBoardApp::open_library(dir.path(), dir.path()).unwrap();
    select(&mut app.state, "b");
    let id = open_pdf(&mut app.state);
    app.state.dispatch(UiAction::SelectWorkbenchNote("first".into()));
    assert_eq!(app.state.view.reader_workbench.note_draft_content, "Original");
    app.state.view.reader_workbench.note_draft_content = "First draft".into();
    app.state.dispatch(UiAction::SelectWorkbenchNote("second".into()));
    assert_eq!(stored(dir.path(), "first").content, "First draft");
    app.state.view.reader_workbench.note_draft_content = "Second draft".into();
    app.state.dispatch(UiAction::CloseReaderTab(id));
    assert!(app.state.view.reader_tabs.is_empty());
    assert_eq!(stored(dir.path(), "second").content, "Second draft");
    open_pdf(&mut app.state);
    app.state.dispatch(UiAction::SelectWorkbenchNote("first".into()));
    app.state.view.reader_workbench.note_draft_content = "Exit draft".into();
    assert!(app.close_requested(Window::named("main")));
    assert_eq!(stored(dir.path(), "first").content, "Exit draft");
}

/// SQLite 写入失败保留可重试正文，并阻止直接关闭。
#[test]
fn failed_detail_save_retains_draft_and_retries() {
    let dir = tempfile::tempdir().unwrap();
    seed_notes(dir.path());
    let mut app = LitBoardApp::open_library(dir.path(), dir.path()).unwrap();
    select(&mut app.state, "a");
    let db = rusqlite::Connection::open(dir.path().join("litboard.sqlite")).unwrap();
    db.execute_batch("CREATE TRIGGER note_failure BEFORE UPDATE ON notes BEGIN SELECT RAISE(ABORT,'injected failure'); END;").unwrap();
    app.state.view.reader_workbench.detail_notes_draft = "Retry me".into();
    let fx = app.state.dispatch(UiAction::SaveNoteDrafts);
    assert!(fx.toast.unwrap().contains("保存失败"));
    assert!(app.state.has_unsaved_library_changes());
    assert_eq!(stored(dir.path(), "first").content, "Original");
    assert!(!app.close_requested(Window::named("main")));
    assert_eq!(app.state.view.reader_workbench.detail_notes_draft, "Retry me");
    db.execute_batch("DROP TRIGGER note_failure;").unwrap();
    app.state.dispatch(UiAction::CancelQuit);
    let fx = app.state.dispatch(UiAction::SaveNoteDrafts);
    assert_eq!(fx.toast.as_deref(), Some("笔记内容已保存"));
    assert!(!app.state.has_unsaved_library_changes());
    assert_eq!(stored(dir.path(), "first").content, "Retry me");
    app.state.dispatch(UiAction::Undo);
    assert_eq!(stored(dir.path(), "first").content, "Original");
}

/// 并发连接修改笔记时明确报错并保留本地草稿。
#[test]
fn conflict_does_not_overwrite_authoritative_note() {
    let dir = tempfile::tempdir().unwrap();
    seed_notes(dir.path());
    let mut app = AppState::open_library(dir.path(), dir.path()).unwrap();
    select(&mut app, "a");
    let mut other = WorkspaceService::open(dir.path(), dir.path()).unwrap();
    let mut note = stored(dir.path(), "first");
    note.content = "External".into();
    other.upsert_note(note);
    other.save_incremental().unwrap().into_result().unwrap();
    app.view.reader_workbench.detail_notes_draft = "Local".into();
    app.view.selected_row = app.view.visible_papers.iter().position(|p| p.id.as_str() == "b");
    let fx = app.dispatch(UiAction::SelectPaper(Some(PaperId::new("b").unwrap())));
    assert!(fx.toast.unwrap().contains("冲突"));
    assert_eq!(app.view.selected_paper().unwrap().id.as_str(), "a");
    assert_eq!(app.view.reader_workbench.detail_notes_draft, "Local");
    assert_eq!(stored(dir.path(), "first").content, "External");
}

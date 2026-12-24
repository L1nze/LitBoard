//! 用隔离库验证题录自动保存、切换和冲突保护。

use cpui::{App, Context, Offscreen, Window};
use litboard_app::{AppState, LitBoardApp};
use litboard_library::WorkspaceService;
use litboard_model::PaperSnapshot;
use litboard_types::PaperId;
use litboard_ui::UiAction;
use std::path::Path;
use std::time::{Duration, Instant};

/// 建立两篇文献及首条关联笔记。
fn seed(dir: &Path) -> AppState {
    let data = serde_json::json!({"papers":[
        {"id":"a","title":"Alpha","venue":"Venue","updatedAt":11},
        {"id":"b","title":"Beta"}
    ],"notes":[{"id":"note","paperId":"a","content":"Before","createdAt":1,"updatedAt":1}]});
    WorkspaceService::open(dir, dir).unwrap()
        .replace_all(serde_json::from_value(data).unwrap()).unwrap();
    let mut state = AppState::open_library(dir, dir).unwrap();
    state.dispatch(select("a"));
    state.view.begin_inline_edit();
    state
}

/// 构造切换文献的界面动作。
fn select(id: &str) -> UiAction {
    UiAction::SelectPaper(Some(PaperId::new(id).unwrap()))
}

/// 文献切换一次提交题录与笔记。
#[test]
fn switching_saves_metadata_and_note_together() {
    let dir = tempfile::tempdir().unwrap();
    let mut state = seed(dir.path());
    state.view.edit_draft.title = "New Alpha".into();
    state.view.edit_draft.notes = "New note".into();
    state.dispatch(select("b"));
    assert_eq!(state.view.selected_paper().unwrap().title, "Beta");
    let db = WorkspaceService::open(dir.path(), dir.path()).unwrap();
    assert_eq!(db.workspace().papers.iter().find(|p| p.id.as_str() == "a").unwrap().title, "New Alpha");
    assert_eq!(db.workspace().notes[0].content, "New note");
    state.dispatch(UiAction::Undo);
    let db = WorkspaceService::open(dir.path(), dir.path()).unwrap();
    assert_eq!(db.workspace().papers.iter().find(|p| p.id.as_str() == "a").unwrap().title, "Alpha");
    assert_eq!(db.workspace().notes[0].content, "Before");
}

/// 另一连接更改后拦下切换并保留完整草稿。
#[test]
fn conflict_keeps_form_and_never_writes_its_note() {
    let dir = tempfile::tempdir().unwrap();
    let mut state = seed(dir.path());
    state.view.edit_draft.title = "Local Alpha".into();
    state.view.edit_draft.notes = "Local note".into();
    let mut other = WorkspaceService::open(dir.path(), dir.path()).unwrap();
    let mut paper = other.workspace().papers.iter().find(|p| p.id.as_str() == "a").unwrap().clone();
    paper.title = "Other Alpha".into();
    other.upsert_paper(paper);
    other.save_incremental().unwrap().into_result().unwrap();
    let fx = state.dispatch(select("b"));
    assert!(fx.toast.as_deref().is_some_and(|text| text.contains("Alpha") && text.contains("冲突")), "{:?}", fx.toast);
    assert_eq!(state.view.selected_paper().unwrap().id.as_str(), "a");
    assert!(state.view.detail_editing);
    assert_eq!(state.view.edit_draft.title, "Local Alpha");
    assert_eq!(state.view.edit_draft.notes, "Local note");
    assert!(!state.has_unsaved_library_changes());
    let db = WorkspaceService::open(dir.path(), dir.path()).unwrap();
    assert_eq!(db.workspace().papers.iter().find(|p| p.id.as_str() == "a").unwrap().title, "Other Alpha");
    assert_eq!(db.workspace().notes[0].content, "Before");
}

/// 从独立连接读取正文和时间戳。
fn stored_paper(dir: &Path) -> PaperSnapshot {
    WorkspaceService::open(dir, dir).unwrap().workspace().papers.iter()
        .find(|paper| paper.id.as_str() == "a").unwrap().clone()
}

/// 没有改动或取消草稿不触发写入。
#[test]
fn unchanged_and_cancelled_form_never_write() {
    let dir = tempfile::tempdir().unwrap();
    let mut state = seed(dir.path());
    let original = stored_paper(dir.path());
    state.view.edit_draft.more_expanded = true;
    state.dispatch(select("b"));
    assert_eq!(stored_paper(dir.path()), original);
    assert!(!state.view.can_undo);
    state.dispatch(select("a"));
    state.view.begin_inline_edit();
    state.view.edit_draft.title = "Do not save".into();
    state.view.cancel_inline_edit();
    state.dispatch(select("b"));
    assert_eq!(stored_paper(dir.path()), original);
    assert!(!state.view.can_undo);
}

/// 立即退出时保存仍在防抖中的题录。
#[test]
fn closing_flushes_metadata_while_the_editor_is_open() {
    let dir = tempfile::tempdir().unwrap();
    drop(seed(dir.path()));
    let mut app = LitBoardApp::open_library(dir.path(), dir.path()).unwrap();
    app.state.dispatch(select("a"));
    app.state.view.begin_inline_edit();
    app.state.view.edit_draft.title = "Saved on close".into();
    app.state.view.paper_edit_input_at = Some(Instant::now());
    assert!(app.close_requested(Window::MAIN));
    assert_eq!(stored_paper(dir.path()).title, "Saved on close");
}

/// 在不失焦的情况下完成两次离屏防抖保存。
#[test]
fn typing_autosaves_the_form_without_closing_its_editor() {
    let dir = tempfile::tempdir().unwrap();
    drop(seed(dir.path()));
    litboard_ui::install_translations();
    let mut app = LitBoardApp::open_library(dir.path(), dir.path()).unwrap();
    app.state.dispatch(select("a"));
    app.state.view.begin_inline_edit();
    let mut ctx = Context::new(litboard_ui::litboard_light_theme());
    let mut target = Offscreen::new(1600.0, 1000.0, 1.0).unwrap();
    ctx.frame(&mut target, &mut app);
    ctx.frame(&mut target, &mut app);
    focus_title(&mut ctx, &mut target, &mut app);
    for text in ["v1", "v2"] {
        ctx.input.text.push_str(text);
        ctx.frame(&mut target, &mut app);
        let draft = app.state.view.edit_draft.title.clone();
        assert!(draft.contains(text), "{draft}");
        assert_ne!(stored_paper(dir.path()).title, draft);
        assert!(app.state.view.paper_edit_input_at.is_some());
        app.state.view.paper_edit_input_at = Some(Instant::now() - Duration::from_secs(1));
        ctx.frame(&mut target, &mut app);
        assert_eq!(stored_paper(dir.path()).title, draft);
        assert!(app.state.view.detail_editing);
    }
}

/// 用离屏事件聚焦右侧题名输入框。
fn focus_title(ctx: &mut Context, target: &mut Offscreen, app: &mut LitBoardApp) {
    let rect = ctx.accessibility().nodes.iter()
        .filter(|(_, n)| n.value() == Some("Alpha"))
        .filter_map(|(_, n)| n.bounds()).find(|r| r.x0 > 1100.0).unwrap();
    ctx.input.pointer = Some(((rect.x0 + rect.x1) as f32 / 2.0, (rect.y0 + rect.y1) as f32 / 2.0));
    ctx.input.pressed = true;
    ctx.input.down = true;
    ctx.frame(target, app);
    ctx.input.down = false;
    ctx.input.released = true;
    ctx.frame(target, app);
}

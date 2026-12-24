//! 用隔离合成库验证独立笔记保存、归属与恢复。

use super::*;
use litboard_ui::{UiAction, WorkspaceAction};
use serde_json::json;

/// 建立同篇文献上的两条不同笔记。
fn fixture() -> (AppState, PaperId) {
    let mut app = AppState::with_synthetic_count(4);
    let id = app.memory_ws.papers[0].id.clone();
    for (note, content) in [("ws-one", "first text"), ("ws-two", "second text")] {
        app.memory_ws.notes.push(serde_json::from_value(json!({
            "id": note, "paperId": id, "title": note, "content": content, "format": "markdown",
            "createdAt": 1, "updatedAt": 1,
        })).unwrap());
    }
    (app, id)
}

/// 构造固定归属的笔记标签。
fn tab(paper: &PaperId, id: &str) -> WorkspaceTab {
    WorkspaceTab::Note { paper_id: Some(paper.clone()), note_id: id.into() }
}

/// 经由原生动作打开固定归属的笔记。
fn open(app: &mut AppState, paper: &PaperId, id: &str) {
    app.dispatch(UiAction::Workspace(WorkspaceAction::OpenNote { paper_id: Some(paper.clone()), note_id: id.into() }));
}

/// 两条同篇笔记分别保存，明确拖入生成引文。
#[test]
fn workspace_notes_save_by_note_id_and_generate_paper_links() {
    let (mut app, paper) = fixture();
    open(&mut app, &paper, "ws-one");
    app.view.workspace_notes.get_mut("ws-one").unwrap().content = "first changed".into();
    open(&mut app, &paper, "ws-two");
    let cited = app.memory_ws.papers[1].id.clone();
    app.dispatch(UiAction::Workspace(WorkspaceAction::DropPapersIntoNote {
        paper_id: Some(paper.clone()), note_id: "ws-two".into(), papers: vec![cited.clone(), cited.clone()],
    }));
    assert_eq!(app.workspace_note(Some(&paper), "ws-one").unwrap().content, "first changed");
    let body = &app.workspace_note(Some(&paper), "ws-two").unwrap().content;
    assert!(body.starts_with("second text\n\n"));
    let (_, link, _) = litboard_ui::markdown_link(body.lines().last().unwrap().strip_prefix("- ").unwrap()).unwrap();
    assert_eq!(crate::excerpt_sync::parse_litboard_link(link).unwrap().paper_id, cited.as_str());
    assert_eq!(body.matches("litboard://").count(), 1);
}

/// 跨窗移动保留身份与固定状态，随后可重开。
#[test]
fn workspace_note_moves_and_reopens_in_the_target_window() {
    let (mut app, paper) = fixture();
    open(&mut app, &paper, "ws-one");
    let tab = tab(&paper, "ws-one");
    app.view.workspace.set_pinned(&tab, true);
    app.view.workspace_notes.get_mut("ws-one").unwrap().content = "changed before move".into();
    let transfer = app.take_workspace_tab(&tab).unwrap();
    assert!(!app.view.workspace_notes.contains_key("ws-one"));
    let previous = std::mem::replace(&mut app.view, crate::state_init::default_view_state("memory"));
    app.receive_workspace_tab(transfer);
    assert_eq!(app.view.workspace.active(), Some(&tab));
    assert_eq!(app.view.workspace_notes["ws-one"].content, "changed before move");
    app.dispatch(UiAction::Workspace(WorkspaceAction::Close(tab.clone())));
    app.dispatch(UiAction::Workspace(WorkspaceAction::ReopenClosed));
    assert!(app.view.workspace.is_pinned(&tab));
    assert_eq!(app.view.workspace_notes["ws-one"].content, "changed before move");
    assert!(!previous.workspace.contains(&tab));
}

/// 已删除笔记的草稿可取回，禁止写到其他笔记。
#[test]
fn deleted_workspace_note_blocks_save_until_draft_is_discarded() {
    let (mut app, paper) = fixture();
    open(&mut app, &paper, "ws-one");
    let tab = tab(&paper, "ws-one");
    app.view.workspace_notes.get_mut("ws-one").unwrap().content = "unsaved".into();
    app.memory_ws.notes.iter_mut().find(|note| note.id == "ws-one").unwrap().deleted_at = Some(now_millis());
    app.dispatch(UiAction::Workspace(WorkspaceAction::Close(tab.clone())));
    assert!(app.view.workspace.contains(&tab));
    assert_eq!(app.view.workspace_notes["ws-one"].content, "unsaved");
    assert!(app.view.workspace_notes["ws-one"].problem.is_some());
    app.dispatch(UiAction::Workspace(WorkspaceAction::DiscardNoteDraft {
        paper_id: Some(paper.clone()), note_id: "ws-one".into(),
    }));
    app.dispatch(UiAction::Workspace(WorkspaceAction::Close(tab.clone())));
    app.dispatch(UiAction::Workspace(WorkspaceAction::ReopenClosed));
    assert!(!app.view.workspace.contains(&tab));
    assert_eq!(app.workspace_note(Some(&paper), "ws-two").unwrap().content, "second text");
}

/// 编辑正文时保存原始富文本来源。
#[test]
fn workspace_note_preserves_legacy_html_until_body_edit() {
    let (mut app, paper) = fixture();
    let original = "<p>Legacy <strong>paragraph</strong></p>";
    let stored = app.memory_ws.notes.iter_mut().find(|note| note.id == "ws-one").unwrap();
    stored.format = "html".into();
    stored.content = original.into();
    open(&mut app, &paper, "ws-one");
    let view = app.view.workspace_notes.get_mut("ws-one").unwrap();
    assert!(view.legacy_html);
    assert_eq!(view.content, "Legacy **paragraph**");
    view.title = "Renamed".into();
    let mut fx = DispatchEffects::default();
    assert!(app.save_workspace_note(Some(&paper), "ws-one", &mut fx));
    assert_eq!(app.workspace_note(Some(&paper), "ws-one").unwrap().content, original);
    app.view.workspace_notes.get_mut("ws-one").unwrap().content = "New Markdown".into();
    assert!(app.save_workspace_note(Some(&paper), "ws-one", &mut fx));
    let saved = app.workspace_note(Some(&paper), "ws-one").unwrap();
    assert_eq!(saved.content, "New Markdown");
    assert_eq!(saved.source_html.as_deref(), Some(original));
}

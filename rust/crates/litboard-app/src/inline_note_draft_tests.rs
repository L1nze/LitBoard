//! 用隔离合成库验证侧栏笔记的保存与归属。

use super::*;
use litboard_ui::AgentAction;

/// 已有侧栏笔记自动保存后继续编辑。
#[test]
fn inline_note_autosave_keeps_editor_open() {
    let (mut app, paper, id) = fixture();
    app.dispatch(UiAction::Agent(AgentAction::BeginInlineNoteEdit { paper_id: Some(paper), note_id: id.clone() }));
    let panel = &mut app.view.agent.notes_extra;
    panel.editing_title = "Revised experiment".into();
    panel.editing_content = "New body".into();
    let mut fx = DispatchEffects::default();
    assert!(app.flush_note_drafts(false, &mut fx));
    let saved = app.memory_ws.notes.iter().find(|note| note.id == id).unwrap().clone();
    assert_eq!(saved.title, "Revised experiment");
    assert_eq!(saved.content, "New body");
    assert_eq!(app.view.agent.notes_extra.editing_note_id.as_deref(), Some(id.as_str()));
    assert!(app.flush_note_drafts(false, &mut fx));
    assert_eq!(app.memory_ws.notes.iter().find(|note| note.id == id), Some(&saved));
}

/// 外部修改时保留原草稿和笔记名称。
#[test]
fn inline_note_conflict_keeps_draft_and_names_note() {
    let (mut app, paper, id) = fixture();
    let mut fx = DispatchEffects::default();
    assert!(app.begin_inline_note_edit(Some(&paper), &id, &mut fx));
    app.view.agent.notes_extra.editing_content = "Local draft".into();
    app.memory_ws.notes.iter_mut().find(|note| note.id == id).unwrap().content = "External update".into();
    assert!(!app.flush_inline_note_edit(&mut fx));
    assert_eq!(app.view.agent.notes_extra.editing_content, "Local draft");
    assert_eq!(app.memory_ws.notes.iter().find(|note| note.id == id).unwrap().content, "External update");
    assert!(fx.toast.unwrap().contains("Experiment"));
}

/// 离开原文献时只创建一篇关联笔记。
#[test]
fn new_note_autosaves_to_original_paper_when_opening_reader() {
    let (mut app, paper, _) = fixture();
    let other = app.memory_ws.papers[1].id.clone();
    let total = app.memory_ws.notes.len();
    app.view.new_note_title = "Draft note".into();
    app.view.new_note_content = "Body text".into();
    app.view.new_note_paper_id = Some(paper.clone());
    assert!(app.flush_note_drafts(false, &mut DispatchEffects::default()));
    assert_eq!(app.memory_ws.notes.len(), total);
    app.dispatch(UiAction::OpenPaperReader(other));
    app.dispatch(UiAction::Agent(AgentAction::SaveNewPaperNote));
    assert_eq!(app.memory_ws.notes.len(), total + 1);
    let note = app.memory_ws.notes.iter().find(|n| n.title == "Draft note").unwrap();
    assert_eq!(note.paper_id, paper.as_str());
    assert_eq!(note.content, "Body text");
}

/// 构造含一条既有笔记的合成库。
fn fixture() -> (AppState, PaperId, String) {
    let mut app = AppState::with_synthetic_count(4);
    let paper = app.memory_ws.papers[0].id.clone();
    app.handle_create_note(paper.clone(), "Experiment".into(), "Baseline".into(), &mut DispatchEffects::default());
    let id = app.memory_ws.notes.iter().find(|note| note.title == "Experiment").unwrap().id.clone();
    (app, paper, id)
}

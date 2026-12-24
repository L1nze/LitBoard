//! 电子书视口、定位、快捷键和笔记的隔离桌面回归。

mod epub_fixture;

use cpui::{Key, Shortcut};
use epub_fixture::{BROKEN, Desktop, Speech, action, book, fixture, open, paper_id};
use litboard_app::{AppState, excerpt_sync::parse_excerpts};
use litboard_library::WorkspaceService;
use litboard_search::{FulltextEntry, FulltextStore};
use litboard_ui::{ReaderAction, ResultViewMode, UiAction, ai_state::AgentAction, epub_reader::{EpubAction, EpubTheme}};
use serde_json::json;
use std::io::Read;
use std::sync::Arc;

/// 滚动位置可恢复且朗读从可见段开始。
#[test]
fn viewport_restores_across_switch_close_and_restart() {
    let root = fixture();
    let mut desktop = Desktop::new(root.path());
    let speech = Arc::new(Speech::default());
    desktop.app.state.set_epub_tts_backend(speech.clone());
    let id = open(&mut desktop.app.state, "main");
    action(&mut desktop.app.state, &id, EpubAction::JumpChapter(1));
    desktop.settle();
    desktop.scroll(850.);
    let view = book(&desktop.app.state, &id);
    let visible = view.visible_para;
    assert!((8..30).contains(&visible), "mid-chapter viewport: {visible}");
    let expected = format!("Chapter 2 passage {visible}.");
    action(&mut desktop.app.state, &id, EpubAction::SelectParagraph { para_idx: visible + 2, text: String::new() });
    action(&mut desktop.app.state, &id, EpubAction::TtsPlayPause);
    assert_eq!(speech.0.lock().unwrap().first(), Some(&expected));
    assert_restore_after_switch(&mut desktop, &id, visible);
    desktop.app.state.dispatch(UiAction::CloseReaderTab(id.clone()));
    drop(desktop);
    let mut restarted = Desktop::new(root.path());
    assert_eq!(open(&mut restarted.app.state, "main"), id);
    restarted.settle();
    let recovered = book(&restarted.app.state, &id);
    assert_eq!((recovered.chapter_index, recovered.visible_para), (1, visible));
}

/// 返回标签时恢复本书视口。
fn assert_restore_after_switch(desktop: &mut Desktop, id: &str, visible: usize) {
    let other = open(&mut desktop.app.state, "other");
    assert_eq!(book(&desktop.app.state, &other).visible_para, 0);
    desktop.settle();
    desktop.app.state.dispatch(UiAction::SelectTab(Some(id.into())));
    desktop.settle();
    assert_eq!(book(&desktop.app.state, id).visible_para, visible);
    assert!(!book(&desktop.app.state, id).popover_open);
}

/// 切书和回库各停止一次朗读。
#[test]
fn speech_stops_once_on_each_navigation() {
    let root = fixture();
    let mut state = AppState::open_library(root.path(), root.path()).unwrap();
    let speech = Arc::new(Speech::default());
    state.set_epub_tts_backend(speech.clone());
    let id = open(&mut state, "main");
    action(&mut state, &id, EpubAction::TtsPlayPause);
    let other = open(&mut state, "other");
    state.dispatch(UiAction::SelectTab(Some(other)));
    assert!(!book(&state, &id).tts_playing);
    assert_eq!(speech.0.lock().unwrap().iter().filter(|s| *s == "STOP").count(), 1);
    state.dispatch(UiAction::SelectTab(Some(id.clone())));
    action(&mut state, &id, EpubAction::TtsPlayPause);
    state.dispatch(UiAction::SelectTab(None));
    state.dispatch(UiAction::SelectTab(None));
    assert!(!book(&state, &id).tts_playing);
    assert_eq!(speech.0.lock().unwrap().iter().filter(|s| *s == "STOP").count(), 2);
}

/// 恢复失效进度并通过检索和回链定位。
#[test]
fn legacy_readpos_search_hit_and_backlink_use_text_anchor() {
    let root = fixture();
    let store = WorkspaceService::open(root.path(), root.path()).unwrap();
    store.set_read_position("readpos:epub:book:main", &json!({"cfi":BROKEN,"fontSize":22,"theme":"sepia",
        "textAnchor":{"exact":"Chapter 2 passage 19."}})).unwrap();
    let mut state = AppState::open_library(root.path(), root.path()).unwrap();
    let id = open(&mut state, "main");
    assert_eq!(book(&state, &id).pending_scroll_para, Some(19));
    assert_eq!((book(&state, &id).prefs.font_size, book(&state, &id).prefs.theme), (22, EpubTheme::Sepia));
    state.dispatch(UiAction::SelectTab(None));
    state.dispatch(UiAction::SetResultView(ResultViewMode::Annotations));
    let hit = state.view.entity_hits.iter().find(|hit| hit.entity_id == "legacy").unwrap().clone();
    state.dispatch(UiAction::OpenSearchHit(Box::new(hit)));
    assert_eq!(book(&state, &id).pending_scroll_para, Some(18));
    action(&mut state, &id, EpubAction::JumpChapter(0));
    let marker = format!("<!--lbex {} -->", json!({"paperId":"book","attachmentId":"main","annotationId":"legacy","epubcfi":BROKEN}));
    let fx = state.dispatch(UiAction::Agent(AgentAction::JumpToExcerpt(marker)));
    assert_eq!((book(&state, &id).chapter_index, book(&state, &id).pending_scroll_para), (1, Some(18)), "{:?}", fx.toast);
    let bad_url = "litboard://paper/book?att=main&epubcfi=epubcfi%28%2F6%2F2%21%2F4%2F9998%2F1%3A0%29";
    let fx = state.dispatch(UiAction::Agent(AgentAction::JumpToLitboardLink(bad_url.into())));
    assert!(fx.toast.unwrap().contains("位置无效"));
    assert_eq!((state.view.reader_tabs.len(), book(&state, &id).chapter_index), (1, 1));
}

/// 全文徽标传入查询及准确命中章节。
#[test]
fn indexed_hit_prefills_reader_and_highlights_passage() {
    let root = fixture();
    let index = FulltextStore::open_library(root.path()).unwrap();
    index.put(&FulltextEntry { paper_id: "book".into(), attachment_id: "other".into(), fingerprint: "fixture".into(),
        method: "epub".into(), pages: vec!["No match".into(), "Chapter 4 passage 21.".into()], updated_at: 1 }).unwrap();
    let mut state = AppState::open_library(root.path(), root.path()).unwrap();
    state.dispatch(UiAction::ToggleFulltextSearch);
    state.dispatch(UiAction::SearchChanged("Chapter 4 passage 21".into()));
    assert_eq!(state.view.visible_papers[0].fulltext_hit_pages, [2]);
    state.dispatch(UiAction::OpenPaperAtPage { paper_id: paper_id(), page_index: 1 });
    let id = state.view.active_tab_id.as_deref().unwrap();
    let view = book(&state, id);
    assert_eq!(state.view.reader_tabs[0].attachment_id, "other");
    assert_eq!((view.chapter_index, view.search_query.as_str(), view.search_match_para), (1, "Chapter 4 passage 21", Some(21)));
}

/// 阅读快捷键避开检索及笔记输入框。
#[test]
fn keyboard_shortcuts_respect_input_focus() {
    let root = fixture();
    let mut desktop = Desktop::new(root.path());
    let id = open(&mut desktop.app.state, "main");
    desktop.settle();
    desktop.ctx.input.keys.push(Key::PageDown);
    desktop.frame();
    assert_eq!(book(&desktop.app.state, &id).chapter_index, 1);
    desktop.ctx.input.push_shortcut(Shortcut::command('f'));
    desktop.frame();
    desktop.ctx.input.text.push_str("passage 18");
    desktop.ctx.input.keys.push(Key::PageUp);
    desktop.frame();
    assert_eq!(book(&desktop.app.state, &id).search_query, "passage 18");
    assert_eq!(book(&desktop.app.state, &id).chapter_index, 1);
    desktop.ctx.input.keys.push(Key::Escape);
    desktop.frame();
    assert!(desktop.app.state.view.active_tab_id.is_some());
    check_note_focus(&mut desktop, &id);
}

/// 笔记编辑时方向键留在输入框。
fn check_note_focus(desktop: &mut Desktop, id: &str) {
    desktop.click("FIRSTNOTEONLY");
    desktop.ctx.input.text.push_str("Note typed in EPUB");
    desktop.ctx.input.keys.push(Key::PageUp);
    desktop.frame();
    assert!(desktop.app.state.view.reader_workbench.note_draft_content.contains("Note typed in EPUB"));
    assert_eq!(book(&desktop.app.state, id).chapter_index, 1);
    desktop.click("保存笔记");
    desktop.ctx.input.keys.push(Key::Left);
    desktop.frame();
    assert_eq!(book(&desktop.app.state, id).chapter_index, 0);
    desktop.ctx.input.keys.push(Key::Escape);
    desktop.frame();
    assert!(desktop.app.state.view.active_tab_id.is_none());
}

/// 批注与摘录只影响指定电子书和笔记。
#[test]
fn workbench_manages_marks_and_exports_selected_note() {
    let root = fixture();
    let mut desktop = Desktop::new(root.path());
    let id = open(&mut desktop.app.state, "main");
    desktop.app.state.dispatch(UiAction::SelectWorkbenchNote("two".into()));
    action(&mut desktop.app.state, &id, EpubAction::SelectParagraph { para_idx: 10, text: String::new() });
    desktop.click("高亮");
    let view = book(&desktop.app.state, &id);
    let added = view.annotations.iter().find(|a| a.id != "legacy").unwrap().id.clone();
    manage_mark(&mut desktop.app.state, &id, &added);
    select_and_export(&mut desktop.app.state, root.path(), &id);
    desktop.app.state.dispatch(UiAction::DeletePaperAnnotation { paper_id: paper_id(), annotation_id: added });
    assert_eq!(book(&desktop.app.state, &id).annotations.len(), 1);
    drop(desktop);
    let store = WorkspaceService::open(root.path(), root.path()).unwrap();
    let notes = &store.workspace().notes;
    assert_eq!(notes.iter().find(|n| n.id == "one").unwrap().content, "FIRSTNOTEONLY");
    let extracts = parse_excerpts(&notes.iter().find(|n| n.id == "two").unwrap().content);
    assert_eq!(extracts.len(), 2);
    assert!(extracts.iter().all(|e| e.meta.attachment_id == "main" && e.meta.epubcfi.starts_with("epubcfi(")));
}

/// 修改批注后入笔记并保留两条摘录。
fn manage_mark(state: &mut AppState, id: &str, added: &str) {
    state.dispatch(UiAction::UpdateAnnotationComment { paper_id: paper_id(), annotation_id: added.into(), comment: "Modified comment".into() });
    state.dispatch(UiAction::AddAnnotationTag { paper_id: paper_id(), annotation_id: added.into(), tag: "tagged".into() });
    assert_eq!(state.view.annotation_tags[added], ["tagged"]);
    state.dispatch(UiAction::RemoveAnnotationTag { paper_id: paper_id(), annotation_id: added.into(), tag: "tagged".into() });
    assert!(!state.view.annotation_tags.contains_key(added));
    action(state, id, EpubAction::AnnotationsToNote(vec![added.into(), "other-mark".into()]));
    action(state, id, EpubAction::AnnotationsToNote(vec![added.into()]));
    action(state, id, EpubAction::SelectParagraph { para_idx: 11, text: String::new() });
    action(state, id, EpubAction::SelectionToNote);
    action(state, id, EpubAction::FocusAnnotation("legacy".into()));
    assert_eq!(book(state, id).pending_scroll_para, Some(18));
}

/// Word 导出只包含按钮按下时选中的笔记。
fn select_and_export(state: &mut AppState, root: &std::path::Path, id: &str) {
    let path = root.join("selected.docx");
    let request = action(state, id, EpubAction::RequestNoteExport("two".into()));
    assert_eq!(request.open_note_docx_tab_id.as_deref(), Some(id));
    state.dispatch(UiAction::SelectWorkbenchNote("one".into()));
    let fx = state.dispatch(UiAction::Reader(ReaderAction::ExportNoteDocxTo { tab_id: id.into(), path: path.to_string_lossy().into_owned() }));
    assert!(fx.toast.unwrap().contains("已导出所选笔记"));
    let mut zip = zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
    let mut xml = String::new();
    zip.by_name("word/document.xml").unwrap().read_to_string(&mut xml).unwrap();
    assert!(xml.contains("SECONDNCONLY") && xml.contains("Modified comment") && xml.contains("passage 11"));
    for excluded in ["FIRSTNOTEONLY", "OTHERATTACHMENT", "Chapter 2 passage 18."] { assert!(!xml.contains(excluded)); }
}

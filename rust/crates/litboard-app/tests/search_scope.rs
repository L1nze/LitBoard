//! 通过桌面动作验证跨文献检索范围、主题笔记、无效语法和多附件定位。

use litboard_app::AppState;
use litboard_library::WorkspaceService;
use litboard_pdf_sys::{SamplePageSpec, build_sample_pdf};
use litboard_ui::{GovAction, ResultViewMode, UiAction};

/// 两个文件夹各有一篇带批注、笔记和附件的文献。
fn catalog(root: &std::path::Path) -> AppState {
    let mut ws = serde_json::json!({"folders":[
        {"id":"x","name":"X"}, {"id":"y","name":"Y"}
    ],"papers":[],"notes":[{"id":"topic","paperId":"","title":"Cross topic","content":"topic needle","createdAt":1,"updatedAt":1}]});
    for (id, year) in [("x",2025),("y",2026)] {
        ws["papers"].as_array_mut().unwrap().push(serde_json::json!({
            "id":id, "title":format!("Paper {id}"), "folderIds":[id], "year":year, "tags":[format!("Label {id}")],
            "attachments":[{"id":format!("att{id}"), "kind":"pdf", "fileName":format!("file{id}.pdf")}],
            "pdfAnnotations":[{"id":format!("ann{id}"),"type":"highlight","color":"#ffd400",
                "text":format!("marked {id}"),"attachmentId":format!("att{id}"),
                "position":{"pageIndex":1},"createdAt":1,"updatedAt":1}]
        }));
        ws["notes"].as_array_mut().unwrap().push(serde_json::json!({
            "id":format!("n{id}"),"paperId":id,"title":format!("Linked {id}"),"content":"paper note","createdAt":1,"updatedAt":1
        }));
    }
    WorkspaceService::open(root, root).unwrap().replace_all(serde_json::from_value(ws).unwrap()).unwrap();
    AppState::open_library(root, root).unwrap()
}

/// 实体结果必须服从文件夹与年份的交集。
#[test]
fn selected_scope_restricts_entity_hits() {
    let temp = tempfile::tempdir().unwrap();
    let mut app = catalog(temp.path());
    app.dispatch(UiAction::SelectFolder(Some("x".into())));
    for mode in [ResultViewMode::Annotations, ResultViewMode::Attachments, ResultViewMode::Notes] {
        app.dispatch(UiAction::SetResultView(mode));
        let linked: Vec<_> = app.view.entity_hits.iter().filter(|h| h.paper_title.starts_with("Paper")).collect();
        assert_eq!(linked.len(), 1, "{mode:?}");
        assert_eq!(linked[0].paper_title, "Paper x");
        app.dispatch(UiAction::ToggleYearFilter(2026));
        assert!(app.view.entity_hits.iter().all(|h| !h.paper_title.starts_with("Paper")));
        app.dispatch(UiAction::ToggleYearFilter(2026));
    }
}

/// 主题笔记没有文献标识，仍可按标题和正文找到。
#[test]
fn topic_notes_support_structured_search() {
    let temp = tempfile::tempdir().unwrap();
    let mut app = catalog(temp.path());
    app.dispatch(UiAction::SetResultView(ResultViewMode::Notes));
    for query in ["needle", "note(title:Cross content:needle)", "title:Cross"] {
        app.dispatch(UiAction::SearchChanged(query.into()));
        assert_eq!(app.view.entity_hits.len(), 1, "{query}");
        assert_eq!(app.view.entity_hits[0].title, "Cross topic");
    }
}

/// 语法错误不应变成空 AST 的智能检索。
#[test]
fn malformed_search_is_not_saved() {
    let temp = tempfile::tempdir().unwrap();
    let mut app = catalog(temp.path());
    let query = "ann(text:alpha".to_owned();
    let action = GovAction::SaveCurrentSearch { name: "malformed".into(), query };
    let fx = app.dispatch(UiAction::Governance(action));
    assert!(fx.toast.unwrap_or_default().contains("语法"));
    drop(app);
    let reopened = AppState::open_library(temp.path(), temp.path()).unwrap();
    assert!(reopened.view.gov.saved_searches.is_empty());
}

/// 两个附件的页码不能混合，命中副件时必须打开副件。
#[test]
fn fulltext_opens_the_matching_attachment_and_page() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = AppState::open_library(dir.path(), dir.path()).unwrap();
    let main = dir.path().join("main.pdf");
    let extra = dir.path().join("extra.pdf");
    let first = SamplePageSpec::new(595.0, 842.0, &["Main page"]);
    let second = SamplePageSpec::new(595.0, 842.0, &["SupplementNeedle"]);
    std::fs::write(&main, build_sample_pdf("Main", std::slice::from_ref(&first), &[])).unwrap();
    std::fs::write(&extra, build_sample_pdf("Extra", &[first, second], &[])).unwrap();
    app.import_local_files(&[main]);
    let paper_id = app.view.visible_papers[0].id.clone();
    app.dispatch(UiAction::AttachFilesToPaper {
        paper_id: paper_id.clone(), paths: vec![extra.to_string_lossy().into_owned()],
    });
    let target = app.view.visible_papers[0].attachments[1].id.clone();
    app.dispatch(UiAction::ToggleFulltextSearch);
    app.dispatch(UiAction::SearchChanged("SupplementNeedle".into()));
    assert_eq!(app.view.visible_papers[0].fulltext_hit_pages, [2]);
    app.dispatch(UiAction::OpenPaperAtPage { paper_id, page_index: 1 });
    let tab = &app.view.reader_tabs[0];
    assert_eq!(tab.attachment_id, target);
    assert_eq!(tab.page_index, 1);
}

/// 点击笔记命中时选择原始记录，不丢弃另一篇的未保存草稿。
#[test]
fn note_hits_select_the_right_editor_without_discarding_drafts() {
    let root = tempfile::tempdir().unwrap();
    let mut app = catalog(root.path());
    app.dispatch(UiAction::SetResultView(ResultViewMode::Notes));
    let open = |app: &mut AppState, id: &str| {
        let hit = app.view.entity_hits.iter().find(|h| h.entity_id == id).unwrap().clone();
        app.dispatch(UiAction::OpenSearchHit(Box::new(hit)))
    };
    open(&mut app, "topic");
    let panel = &mut app.view.agent.notes_extra;
    assert_eq!(panel.active_tab, 1);
    assert_eq!(panel.selected_topic_id.as_deref(), Some("topic"));
    assert_eq!(panel.editing_content, "topic needle");
    panel.editing_content = "unsaved notes".into();
    assert!(open(&mut app, "ny").toast.is_some());
    assert_eq!(app.view.agent.notes_extra.editing_content, "unsaved notes");
    app.view.agent.notes_extra.editing_note_id = None;
    open(&mut app, "ny");
    assert_eq!(app.view.agent.notes_extra.editing_note_id.as_deref(), Some("ny"));
    assert_eq!(app.view.agent.notes_extra.active_tab, 0);
    assert_eq!(app.view.selected_paper().unwrap().id.as_str(), "y");
}

/// 非法语法反馈在用户修正输入后消失。
#[test]
fn invalid_expression_is_visible_and_recoverable() {
    let root = tempfile::tempdir().unwrap();
    let mut app = catalog(root.path());
    app.dispatch(UiAction::SearchChanged("note(title:".into()));
    assert!(app.view.search_error.is_some());
    assert!(app.view.visible_papers.is_empty());
    app.dispatch(UiAction::SearchChanged("title:Paper".into()));
    assert!(app.view.search_error.is_none());
    assert_eq!(app.view.visible_papers.len(), 2);
}

/// 按批注标识重新读取页码，定位到指定 PDF 的第二页。
#[test]
fn annotation_hit_opens_the_original_pdf_at_its_page() {
    let root = tempfile::tempdir().unwrap();
    let page = SamplePageSpec::new(595.0, 842.0, &["One"]);
    let next = SamplePageSpec::new(595.0, 842.0, &["Two"]);
    let file = root.path().join("paper.pdf");
    std::fs::write(&file, build_sample_pdf("Paper", &[page, next], &[])).unwrap();
    let ws = serde_json::json!({"papers":[{"id":"p","title":"Paper",
        "attachments":[{"id":"att","kind":"pdf","fileName":"paper.pdf","path":file}],
        "pdfAnnotations":[{"id":"q","type":"highlight","color":"#ffd400","text":"source",
        "attachmentId":"att","position":{"pageIndex":1},"createdAt":1,"updatedAt":1}]}]});
    WorkspaceService::open(root.path(), root.path()).unwrap().replace_all(serde_json::from_value(ws).unwrap()).unwrap();
    let mut app = AppState::open_library(root.path(), root.path()).unwrap();
    app.dispatch(UiAction::SetResultView(ResultViewMode::Annotations));
    let hit = app.view.entity_hits[0].clone();
    app.dispatch(UiAction::OpenSearchHit(Box::new(hit)));
    assert_eq!(app.view.reader_tabs[0].attachment_id, "att");
    assert_eq!(app.view.reader_tabs[0].page_index, 1);
}

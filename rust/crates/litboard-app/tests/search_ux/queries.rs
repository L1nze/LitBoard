//! 标准语法、错误回退、排序和全文覆盖的隔离回归。
use super::Desktop;
use litboard_ui::{GovAction, QueryCondRow, QueryField, QueryJoin, ResultViewMode, UiAction, build_query_expression};
use serde_json::json;

/// 在真实库复核旧版标准查询夹具。
#[test]
fn electron_fixture_through_desktop_projection() {
    let fixture: serde_json::Value = serde_json::from_str(include_str!(
        "../../../litboard-query/tests/fixtures/electron_query.json"
    )).unwrap();
    let mut board = Desktop::new(fixture["workspace"].clone());
    for (group, expected) in [("matching", 1), ("nonmatching", 0)] {
        for query in fixture[group].as_array().unwrap() {
            let q = query.as_str().unwrap();
            board.app.state.dispatch(UiAction::SearchChanged(q.into()));
            assert_eq!(board.ids().len(), expected, "{q}");
            assert!(board.app.state.view.search_error.is_none(), "{q}");
        }
    }
}

/// 语法错误保留字面命中且无法保存。
#[test]
fn literal_fallback_keeps_validation_for_saved_searches() {
    let mut board = Desktop::new(json!({"papers":[
        {"id":"a","title":"“Café note(title: and A/B testing"},
        {"id":"b","title":"Other note title"}
    ]}));
    for query in ["note(title:", "\"cafe", "A/B testing"] {
        board.app.state.dispatch(UiAction::SearchChanged(query.into()));
        assert_eq!(board.ids(), ["a"], "{query}");
        if query == "A/B testing" { continue; }
        assert!(board.app.state.view.search_error.is_some());
        let result = board.app.state.dispatch(UiAction::Governance(GovAction::SaveCurrentSearch {
            name: "Invalid".into(), query: query.into(),
        }));
        assert!(result.toast.unwrap().contains("语法"));
        assert!(board.app.state.view.gov.saved_searches.is_empty());
    }
    board.app.state.dispatch(UiAction::SearchChanged("cafe testing".into()));
    assert_eq!(board.ids(), ["a"]);
    assert!(board.app.state.view.search_error.is_none());
}

/// 仅对象命中的文献仍按当前表头排序。
#[test]
fn entity_hits_use_paper_order_and_object_scope() {
    let mut board = Desktop::new(json!({"papers":[
        {"id":"a","title":"Alpha","addedAt":10,"attachments":[{"id":"aa","kind":"supp","fileName":"marker-a"}]},
        {"id":"b","title":"Beta","addedAt":20,"attachments":[{"id":"bb","kind":"supp","fileName":"marker-b"}]}
    ]}));
    board.app.state.dispatch(UiAction::SearchChanged("marker".into()));
    board.app.state.dispatch(UiAction::SetResultView(ResultViewMode::Attachments));
    let hits = &board.app.state.view.entity_hits;
    assert_eq!(hits.iter().map(|h| h.entity_id.as_str()).collect::<Vec<_>>(), ["bb", "aa"]);
    board.app.state.dispatch(UiAction::SearchChanged("title:Alpha AND att(name:marker)".into()));
    assert_eq!(board.app.state.view.entity_hits.len(), 1);
    assert_eq!(board.app.state.view.entity_hits[0].entity_id, "aa");
}

/// 构建器预览拦截无效组，修正后可直接提交。
#[test]
fn builder_preview_validates_grouped_conditions() {
    let mut board = Desktop::sample();
    board.app.state.view.gov.query_builder_open = true;
    board.app.state.view.gov.query_rows = vec![QueryCondRow {
        field: QueryField::Annotation, value: "page:bad".into(), ..Default::default()
    }];
    board.render();
    board.button("应用到搜索框");
    assert!(board.app.state.view.gov.query_builder_open);
    assert!(board.app.state.view.search_query.is_empty());
    board.app.state.view.gov.query_rows[0].value = "text:量子 color:#ffd400 page>=2".into();
    board.render();
    board.button("应用到搜索框");
    assert_eq!(board.app.state.view.search_query, "ann(text:量子 color:#ffd400 page>=2)");
}

/// 八类条件均可生成并解析成标准语法。
#[test]
fn builder_supports_all_kinds_and_comparisons() {
    use QueryField::*;
    let rows = [
        (Title, ":", "Paper A"), (Flag, ":", "pdf"), (Missing, ":", "doi"),
        (Text, ":", "term"), (Annotation, ":", "page>=2"), (Note, ":", "title:Methods"),
        (Attachment, ":", "kind:supp"), (NoteCount, ">=", "2"), (LastRead, ">=", "2024-01-01"),
        (FolderId, ":", "root"), (Citations, ">", "50"), (Rating, "=", "4"), (Key, ":", "Alpha24"),
    ].map(|(field, op, value)| QueryCondRow { field, op: op.into(), value: value.into(), join: QueryJoin::And });
    let text = build_query_expression(&rows);
    assert!(text.contains("notes>=2") && text.contains("attachment(kind:supp)"));
    assert!(litboard_query::parse_query(&text).is_ok(), "{text}");
}

/// 真实异步索引回执不应恢复旧全文条件。
#[test]
fn late_index_completion_does_not_restore_search() {
    let root = Desktop::temp();
    let file = root.path().join("attachments/late.pdf");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    let pages = [litboard_pdf_sys::SamplePageSpec::new(595., 842., &["Late signal"])];
    std::fs::write(&file, litboard_pdf_sys::build_sample_pdf("Sample", &pages, &[])).unwrap();
    let mut board = Desktop::open(root, json!({"papers":[
        {"id":"a","title":"Alpha","year":2024,"attachments":[{"id":"pdf","kind":"pdf","path":file,"fileName":"late.pdf","addedAt":17}]},
        {"id":"b","title":"Beta","year":2024}
    ]}));
    let app = &mut board.app.state;
    app.dispatch(UiAction::ToggleFulltextSearch);
    app.dispatch(UiAction::SearchChanged("Late signal".into()));
    assert!(app.view.visible_papers.is_empty());
    app.dispatch(UiAction::SelectChartYear(2024));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while let Some(delay) = app.poll_library_maintenance() {
        assert!(std::time::Instant::now() < deadline);
        std::thread::sleep(delay.min(std::time::Duration::from_millis(15)));
    }
    let db = litboard_search::FulltextStore::open_library(board.root.path()).unwrap();
    assert!(db.get("a", "pdf", false).unwrap().is_some());
    assert!(!app.view.fulltext_enabled && app.view.fulltext_status.is_empty());
    assert_eq!(app.view.selected_year, Some(2024));
    assert_eq!(app.view.visible_papers.len(), 2);
}

/// 索引候选截断与未覆盖附件同时可见。
#[test]
fn fulltext_reports_truncated_and_unindexed() {
    let mut papers = Vec::new();
    for i in 0..7 {
        papers.push(json!({"id":format!("p{i}"),"title":format!("Paper {i}"),
            "attachments":[{"id":format!("a{i}"),"kind":"pdf","path":format!("paper{i}.pdf")}]}));
    }
    let mut board = Desktop::new(json!({"papers":papers}));
    let db = litboard_search::FulltextStore::open_library(board.root.path()).unwrap();
    for i in 0..6 {
        db.put(&litboard_search::FulltextEntry {
            paper_id: format!("p{i}"), attachment_id: format!("a{i}"), fingerprint: String::new(),
            method: "extract".into(), pages: vec!["signal".into(); 400], updated_at: 1,
        }).unwrap();
    }
    board.app.state.dispatch(UiAction::ToggleFulltextSearch);
    board.app.state.dispatch(UiAction::SearchChanged("signal".into()));
    let status = &board.app.state.view.fulltext_status;
    assert!(status.contains("截断") && status.contains("未索引"), "{status}");
}

//! 用合成 PDF 和临时 SQLite 验证阅读位置与查找偏好。

#[path = "pdf_preferences/offscreen.rs"]
mod offscreen;

use litboard_app::AppState;
use litboard_library::WorkspaceService;
use litboard_model::PaperSnapshot;
use litboard_pdf_sys::{SamplePageSpec, build_sample_pdf};
use litboard_types::PaperId;
use litboard_ui::{ReaderAction, UiAction};
use serde_json::json;
use std::path::Path;

/// 建立两页 PDF 和两个附件的临时库。
fn seed(root: &Path) {
    let pages = [SamplePageSpec::new(400., 600., &["rust Rusty"]), SamplePageSpec::new(500., 720., &["Rust Rustacean"])];
    let pdf = build_sample_pdf("Preferences", &pages, &[]);
    let mut paper: PaperSnapshot = serde_json::from_value(json!({"id":"p","title":"Preferences"})).unwrap();
    for id in ["main", "supp"] {
        let path = root.join(format!("{id}.pdf"));
        std::fs::write(&path, &pdf).unwrap();
        paper.attachments.push(serde_json::from_value(json!({"id":id,"kind":"pdf","path":path})).unwrap());
    }
    let mut service = WorkspaceService::open(root, root).unwrap();
    service.upsert_paper(paper);
    service.save_incremental().unwrap().into_result().unwrap();
}

/// 打开PDF附件并返回标签标识。
fn open(app: &mut AppState, attachment: &str) -> String {
    app.dispatch(UiAction::OpenAttachment { paper_id: PaperId::new("p").unwrap(), attachment_id: attachment.into() });
    app.view.active_tab_id.clone().unwrap()
}

/// 复现旧版双页和旋转设置丢失。
#[test]
fn restores_legacy_pdf_view_and_saves_layout_changes() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    seed(root);
    let service = WorkspaceService::open(root, root).unwrap();
    service.set_read_position("readpos:p:main", &json!({"page":2,"scale":1.25,"layout":"spread","rotation":90,"scrollTop":197.5})).unwrap();
    drop(service);
    let mut app = AppState::open_library(root, root).unwrap();
    let id = open(&mut app, "main");
    let tab = &app.view.reader_tabs[0];
    assert_eq!((tab.page_index, tab.zoom_pct, tab.spread_two_page, tab.rotation_deg), (1, 125, true, 90));
    assert!((tab.scroll_y - 248.67).abs() < 0.1, "offset was {}", tab.scroll_y);
    app.dispatch(UiAction::Reader(ReaderAction::RotateClockwise { tab_id: id.clone() }));
    app.dispatch(UiAction::Reader(ReaderAction::ToggleSpreadMode { tab_id: id }));
    drop(app);
    let mut app = AppState::open_library(root, root).unwrap();
    open(&mut app, "main");
    let tab = &app.view.reader_tabs[0];
    assert_eq!((tab.page_index, tab.zoom_pct, tab.spread_two_page, tab.rotation_deg), (1, 125, false, 180));
}

/// 复现查找开关重开丢失及命中过宽。
#[test]
fn find_options_reopen_without_restoring_query() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    seed(root);
    let mut app = AppState::open_library(root, root).unwrap();
    let id = open(&mut app, "main");
    app.view.reader_workbench.find_state.case_sensitive = true;
    app.view.reader_workbench.find_state.whole_word = true;
    app.dispatch(UiAction::Reader(ReaderAction::SearchInPage { tab_id: id, query: "Rust".into() }));
    assert_eq!(app.view.reader_tabs[0].search_pages, [1]);
    drop(app);
    let mut app = AppState::open_library(root, root).unwrap();
    let id = open(&mut app, "supp");
    let tab = &app.view.reader_tabs[0];
    assert!(tab.find.case_sensitive && tab.find.whole_word);
    assert!(tab.find.query.is_empty());
    app.dispatch(UiAction::Reader(ReaderAction::SearchInPage { tab_id: id, query: "Rust".into() }));
    assert_eq!(app.view.reader_tabs[0].search_pages, [1]);
}

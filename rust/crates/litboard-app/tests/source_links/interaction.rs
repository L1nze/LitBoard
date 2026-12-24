//! 用离屏鼠标点击验证笔记和阅读器入口。

use super::{seed, test_root};
use cpui::{Context, Offscreen};
use litboard_app::{AppState, LitBoardApp};
use litboard_library::WorkspaceService;
use litboard_reader_epub::{SampleEpubChapter, build_chapter_cfi, build_sample_epub};
use litboard_ui::{RightPanelTab, UiAction, ai_state::AgentAction};
use serde_json::json;
use std::path::Path;
use std::time::{Duration, Instant};

const LEGACY: &str = r#"<!--lbex {"v":1, "paperId":"source", "attachmentId":"extra", "annotationId":"ann_second", "pageIndex":0} -->
> 引自次附件
<!--/lbex-->"#;
const AFTER: &str = "[查看主附件](litboard://paper/source?att=main&ann=legacy)";

/// 找到离屏按钮并发出真实按下和释放。
pub(super) fn click(ctx: &mut Context, surface: &mut Offscreen, app: &mut LitBoardApp, name: &str) {
    for _ in 0..4 { ctx.frame(surface, app); }
    let tree = ctx.accessibility();
    let bounds = tree.nodes.iter().filter(|(_, n)| n.label() == Some(name)).filter_map(|(_, n)| n.bounds())
        .max_by(|a, b| ((a.x1-a.x0)*(a.y1-a.y0)).total_cmp(&((b.x1-b.x0)*(b.y1-b.y0))))
        .unwrap_or_else(|| panic!("找不到按钮 {name}，标签 {:?}", tree.nodes.iter().filter_map(|(_, n)| n.label()).collect::<Vec<_>>()));
    ctx.input.pointer = Some((((bounds.x0 + bounds.x1) / 2.) as f32, ((bounds.y0 + bounds.y1) / 2.) as f32));
    ctx.input.down = true;
    ctx.input.pressed = true;
    ctx.frame(surface, app);
    ctx.input.pressed = false;
    ctx.input.down = false;
    ctx.input.released = true;
    ctx.frame(surface, app);
    ctx.input.released = false;
}

/// 构造只包含定位内容的阅读笔记。
fn note(root: &Path) {
    let mut store = WorkspaceService::open(root, root).unwrap();
    store.upsert_note(serde_json::from_value(json!({
        "id":"note", "paperId":"source", "content":format!("{LEGACY}\n\n{AFTER}"),
        "title":"出处", "format":"markdown", "createdAt":1, "updatedAt":1
    })).unwrap());
    store.save_incremental().unwrap().into_result().unwrap();
}

/// 验证页面、批注归属和几何信息。
fn assert_focus(state: &AppState, attachment: &str, index: usize, annotation: &str, region: [f64; 4]) {
    let tab = state.view.reader_tabs.iter().find(|t| Some(&t.id) == state.view.active_tab_id.as_ref()).unwrap();
    assert_eq!((tab.attachment_id.as_str(), tab.page_index), (attachment, index));
    let focus = tab.source_focus.as_ref().unwrap();
    assert_eq!((focus.annotation_id.as_str(), focus.page_index), (annotation, index));
    assert_eq!(focus.rects, [region]);
}

/// 在详情和阅读器内嵌预览中点击原文。
#[test]
fn detail_and_workbench_preview_locate_exact_annotations() {
    let root = test_root();
    seed(root.path());
    note(root.path());
    let mut app = LitBoardApp::open_library(root.path(), root.path()).unwrap();
    let id = app.state.view.visible_papers[0].id.clone();
    app.state.dispatch(UiAction::SelectPaper(Some(id)));
    app.state.view.detail_drawer_open = false;
    app.state.view.notes_preview_mode = true;
    app.state.view.right_panel = RightPanelTab::Detail;
    app.state.view.right_sidebar_collapsed = false;
    let (mut ctx, mut surface) = surface();
    ctx.frame(&mut surface, &mut app);
    assert!(app.state.view.reader_workbench.detail_notes_draft.contains(LEGACY));
    assert!(app.state.view.notes_preview_mode);
    click(&mut ctx, &mut surface, &mut app, "↩ 定位原文");
    assert_focus(&app.state, "extra", 1, "ann_second", [72., 140., 240., 158.]);
    app.state.view.reader_workbench.note_preview_mode = true;
    click(&mut ctx, &mut surface, &mut app, "查看主附件");
    assert_focus(&app.state, "main", 0, "legacy", [70., 200., 120., 220.]);
}

/// 点击跨文献主题笔记中的回链。
#[test]
fn topic_preview_locates_the_source() {
    let root = test_root();
    seed(root.path());
    let mut app = LitBoardApp::open_library(root.path(), root.path()).unwrap();
    app.state.dispatch(UiAction::Agent(AgentAction::CreateTopicNote { title: "主题".into(), content: LEGACY.into() }));
    app.state.view.right_sidebar_collapsed = false;
    let (mut ctx, mut surface) = surface();
    click(&mut ctx, &mut surface, &mut app, "↩ 定位原文");
    assert_focus(&app.state, "extra", 1, "ann_second", [72., 140., 240., 158.]);
}

/// 验证后台加载后实际绘制第二页。
#[test]
fn asynchronous_protocol_dispatch_renders_second_page() {
    let root = test_root();
    seed(root.path());
    let mut app = LitBoardApp::open_library(root.path(), root.path()).unwrap();
    app.state.set_shared_waker(cpui::Waker::new(|| {}));
    app.apply_startup_links(&["litboard-app".into(), "litboard://open/paper/source?attachment=extra&page=2".into()]);
    let loading = &app.state.view.reader_tabs[0];
    assert_eq!(loading.page_count, 0);
    app.state.dispatch(UiAction::Reader(litboard_ui::ReaderAction::SyncViewport {
        tab_id: loading.id.clone(), viewport_w_px: 930, scale_x100: 100,
    }));
    let (mut ctx, mut surface) = surface();
    wait_for_scan_and_page(&mut ctx, &mut surface, &mut app);
    for _ in 0..5 { ctx.frame(&mut surface, &mut app); }
    let tab = &app.state.view.reader_tabs[0];
    assert_eq!((tab.page_index, tab.page_jump_input.as_str(), tab.attachment_id.as_str()), (1, "2", "extra"));
    assert_eq!(tab.page_bitmaps.get(&1), tab.page_bitmap.as_ref());
    assert!(tab.page_bitmap.is_some() && tab.page_text.contains("SupplementTwo"));
}

/// 等待扫描提示与第二页内容绘制。
fn wait_for_scan_and_page(ctx: &mut Context, surface: &mut Offscreen, app: &mut LitBoardApp) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        ctx.frame(surface, app);
        let tab = &app.state.view.reader_tabs[0];
        if tab.is_scanned_no_text && tab.page_text.contains("SupplementTwo") && tab.page_bitmap.is_some() && tab.pending_scroll_to_page.is_none() { break; }
        assert!(Instant::now() < deadline, "第二页未绘制，页码 {}，待滚动 {:?}，正文 {:?}，位图 {}，视口 {}×{}",
            tab.page_index + 1, tab.pending_scroll_to_page, tab.page_text, tab.page_bitmap.is_some(), tab.viewport_w_px, tab.viewport_h_px);
        std::thread::sleep(Duration::from_millis(4));
    }
}

/// 用旧注释和编码新链接定位 EPUB 同一范围。
#[test]
fn epub_cfi_resolves_on_secondary_chapter() {
    let root = test_root();
    let cfi = build_chapter_cfi(1, "second", 1, 5);
    seed_epub(root.path());
    let mut state = AppState::open_library(root.path(), root.path()).unwrap();
    let old = json!({"paperId":"book", "attachmentId":"ebook", "pageIndex":null, "epubcfi":cfi});
    let marker = format!("<!--lbex {old} -->");
    state.dispatch(UiAction::Agent(AgentAction::JumpToExcerpt(marker)));
    assert_epub_position(&state, &cfi);
    let meta = serde_json::from_value(old).unwrap();
    let url = litboard_app::excerpt_sync::build_excerpt_locate_url(&meta);
    assert!(url.ends_with("%29") && url.contains("epubcfi%28"));
    state.dispatch(UiAction::Agent(AgentAction::JumpToLitboardLink(url)));
    assert_epub_position(&state, &cfi);
}

/// 比较 EPUB 实际章节索引和锚点。
fn assert_epub_position(state: &AppState, cfi: &str) {
    let tab = &state.view.reader_tabs[0];
    let epub = &state.view.reader_workbench.epub_views[&tab.id];
    assert_eq!((tab.page_index, epub.chapter_index, epub.selected_cfi.as_str()), (1, 1, cfi));
    assert!(tab.page_text.contains("Second chapter"));
}

/// 登记一个两章合成 EPUB。
fn seed_epub(root: &Path) {
    let chapter = |id: &str, body: &str| SampleEpubChapter {
        id: id.into(), title: id.into(), body_html: format!("<p>{body}</p>"), css: String::new(),
    };
    let bytes = build_sample_epub("Book", &[chapter("first", "First chapter"), chapter("second", "Second chapter")]);
    let path = root.join("book.epub");
    std::fs::write(&path, bytes).unwrap();
    let mut store = WorkspaceService::open(root, root).unwrap();
    store.upsert_paper(serde_json::from_value(json!({"id":"book", "title":"Book", "attachments":[
        {"id":"ebook", "kind":"epub", "path":path, "fileName":"book.epub"}
    ]})).unwrap());
    store.save_incremental().unwrap().into_result().unwrap();
}

/// 创建独立的 CPUI 离屏画布。
pub(super) fn surface() -> (Context, Offscreen) {
    litboard_ui::install_translations();
    (Context::new(litboard_ui::litboard_light_theme()), Offscreen::new(1600., 1100., 1.).unwrap())
}

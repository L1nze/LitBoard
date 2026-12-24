//! 用临时库中的十四页合成 PDF 测量打开、独立跳页与连续跳页。
#![forbid(unsafe_code)]

use cpui::{Context, Offscreen};
use litboard_app::LitBoardApp;
use litboard_pdf_sys::{SamplePageSpec, build_sample_pdf};
use litboard_ui::{ReaderAction, UiAction, install_translations, litboard_light_theme};
use std::time::{Duration, Instant};

/// 生成每页都有唯一标题的密集正文。
fn sample() -> Vec<u8> {
    let pages: Vec<_> = (1..=14).map(|i| {
        let mut page = SamplePageSpec::new(595.0, 842.0, &[&format!("Chapter {i:02}")]);
        let line = "Scientific reading with many paragraphs and continuous scrolling.";
        page.lines.extend(std::iter::repeat_n(line.to_owned(), 29));
        page
    }).collect();
    build_sample_pdf("Reading", &pages, &[])
}

/// 发送页面缩略图使用的跳页动作。
fn jump(app: &mut LitBoardApp, page_1based: usize) {
    let tab_id = app.state.view.active_tab_id.clone().unwrap();
    app.state.dispatch(UiAction::Reader(ReaderAction::JumpToPage { tab_id, page_1based }));
}

/// 等待目标页实际绘制并核对缓存与正文。
fn paint(ctx: &mut Context, target: &mut Offscreen, app: &mut LitBoardApp, page: usize, start: Instant) {
    let click = start.elapsed();
    assert_eq!(app.state.view.reader_tabs[0].page_index, page - 1);
    loop {
        assert!(start.elapsed() < Duration::from_secs(10));
        ctx.frame(target, app);
        let tab = &app.state.view.reader_tabs[0];
        if tab.fit_width_applied && tab.page_bitmaps.contains_key(&(page - 1)) && tab.pending_scroll_to_page.is_none() { break; }
    }
    let first_paint = start.elapsed();
    ctx.frame(target, app);
    println!("page={page} response={click:.2?} paint={first_paint:.2?} settled={:.2?}", start.elapsed());
    while app.state.view.reader_tabs[0].page_text.is_empty() {
        assert!(start.elapsed() < Duration::from_secs(10));
        app.state.poll_reader_jobs();
        std::thread::sleep(Duration::from_millis(1));
    }
    let tab = &app.state.view.reader_tabs[0];
    assert_eq!(tab.page_index, page - 1);
    assert_eq!(tab.page_bitmap.as_ref(), tab.page_bitmaps.get(&(page - 1)));
    assert!(tab.page_text.contains(&format!("Chapter {page:02}")));
    assert!(tab.pdfium_notice.is_none());
    assert!(tab.page_bitmaps.len() <= 8);
    assert!(first_paint < Duration::from_millis(1500), "slow page {page}: {first_paint:?}");
}

/// 创建独立配置、附件和文献库。
fn fixture() -> (tempfile::TempDir, LitBoardApp) {
    install_translations();
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("reading.pdf");
    std::fs::write(&file, sample()).unwrap();
    let mut app = LitBoardApp::open_library(root.path(), root.path()).unwrap();
    app.state.import_local_files(&[file]);
    app.state.set_shared_waker(cpui::Waker::new(|| {}));
    (root, app)
}

/// 验证首页进入阅读器与快速翻页。
#[test]
fn open_and_jump_latency() {
    let (_root, mut app) = fixture();
    let id = app.state.view.visible_papers[0].id.clone();
    let mut target = Offscreen::new(1920.0, 1080.0, 1.5).unwrap();
    let mut ctx = Context::new(litboard_light_theme());
    ctx.frame(&mut target, &mut app);
    let start = Instant::now();
    app.state.dispatch(UiAction::OpenPaperReader(id));
    assert!(app.state.view.reader_tabs[0].page_bitmap.is_none());
    assert!(start.elapsed() < Duration::from_millis(100));
    paint(&mut ctx, &mut target, &mut app, 1, start);
    for pages in [&[10][..], &[6], &[10], &[11], &[3, 12, 8, 4, 9]] {
        let start = Instant::now();
        for &page in pages {
            let click = Instant::now();
            jump(&mut app, page);
            assert!(click.elapsed() < Duration::from_millis(100));
        }
        paint(&mut ctx, &mut target, &mut app, *pages.last().unwrap(), start);
    }
    verify_bitmap(&app);
    let outline = control_center(&ctx, "目录");
    click_at(&mut ctx, &mut target, &mut app, outline);
    ctx.frame(&mut target, &mut app);
    ctx.frame(&mut target, &mut app);
    for page in [10, 6, 10, 11] { click_thumb(&mut ctx, &mut target, &mut app, page); }
    verify_bitmap(&app);
}

/// 独立生成目标页位图，逐像素核对。
fn verify_bitmap(app: &LitBoardApp) {
    let tab = &app.state.view.reader_tabs[0];
    let pdf = litboard_reader_pdf::PdfDocument::open(&sample()).unwrap();
    let doc = litboard_app::tools_bridge::LoadedReaderDoc::Pdf(pdf, None);
    let expected = litboard_app::reader_services::render_doc_styled_bitmap_dpr(
        &doc, tab.page_index, tab.zoom_pct, tab.render_dpr_x100, tab.rotation_deg, tab.paper_theme,
    ).unwrap();
    assert_eq!(tab.page_bitmap.as_ref(), Some(&expected));
}

/// 用实际鼠标事件点击左侧页面缩略图。
fn click_thumb(ctx: &mut Context, target: &mut Offscreen, app: &mut LitBoardApp, page: usize) {
    let point = control_center(ctx, &format!("页码 {page}"));
    let start = click_at(ctx, target, app, point);
    println!("mouse page={page} release={:.2?}", start.elapsed());
    assert_eq!(app.state.view.reader_tabs[0].page_index, page - 1);
    paint(ctx, target, app, page, start);
}

/// 获取无障碍树中控件的坐标。
fn control_center(ctx: &Context, label: &str) -> (f32, f32) {
    let bounds = ctx.accessibility().nodes.iter().find_map(|(_, node)| {
        (node.label() == Some(label) || node.value() == Some(label)).then(|| node.bounds()).flatten()
    }).unwrap_or_else(|| panic!("找不到 {label}"));
    (((bounds.x0 + bounds.x1) / 2.0) as f32, ((bounds.y0 + bounds.y1) / 2.0) as f32)
}

/// 执行按下与松手并返回松手时间。
fn click_at(ctx: &mut Context, target: &mut Offscreen, app: &mut LitBoardApp, point: (f32, f32)) -> Instant {
    ctx.input.pointer = Some(point);
    ctx.input.down = true;
    ctx.input.pressed = true;
    ctx.frame(target, app);
    ctx.input.pressed = false;
    ctx.input.down = false;
    ctx.input.released = true;
    let start = Instant::now();
    ctx.frame(target, app);
    ctx.input.released = false;
    start
}

/// 校验后台打开期间关闭和重新定位。
#[test]
fn closing_during_open_ignores_old_results() {
    let (_root, mut app) = fixture();
    let id = app.state.view.visible_papers[0].id.clone();
    app.state.dispatch(UiAction::OpenPaperReader(id.clone()));
    let tab = app.state.view.active_tab_id.clone().unwrap();
    app.state.dispatch(UiAction::CloseReaderTab(tab));
    assert!(app.state.view.reader_tabs.is_empty());
    app.state.dispatch(UiAction::OpenPaperAtPage { paper_id: id, page_index: 10 });
    let start = Instant::now();
    while app.state.view.reader_tabs[0].page_count == 0 {
        assert!(start.elapsed() < Duration::from_secs(10));
        app.state.poll_reader_jobs();
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(app.state.view.reader_tabs.len(), 1);
    assert_eq!(app.state.view.reader_tabs[0].page_index, 10);
    assert_eq!(app.state.view.reader_tabs[0].pending_scroll_to_page, Some(10));
    let mut ctx = Context::new(litboard_light_theme());
    let mut target = Offscreen::new(1920.0, 1080.0, 1.0).unwrap();
    paint(&mut ctx, &mut target, &mut app, 11, Instant::now());
    verify_bitmap(&app);
}

//! 界面性能与 PDF 交互体验回归验收测试（纯隔离临时数据，严禁触碰正式库）。

#![forbid(unsafe_code)]

use cpui::{Context, Offscreen};
use litboard_app::LitBoardApp;
use litboard_pdf_sys::{SamplePageSpec, build_sample_pdf};
use litboard_platform::{AcquireOutcome, acquire_or_forward};
use litboard_reader_pdf::{PdfDocument, select_between_points, select_in_rect};
use litboard_ui::{ReaderAction, UiAction, install_translations, litboard_dark_theme};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

/// 测量 1920×1080 HiDPI 下主界面滚动、点击切换、PDF 缩放/划词与退出释放耗时。
#[test]
fn measure_ui_scroll_click_reader_and_drop_baseline() {
    install_translations();
    let mut target = Offscreen::new(1920.0, 1080.0, 1.5).expect("offscreen");
    let mut ctx = Context::new(litboard_dark_theme());
    let mut app = LitBoardApp::with_synthetic_count(220);

    let t0 = Instant::now();
    ctx.frame(&mut target, &mut app);
    let first_ms = t0.elapsed().as_secs_f64() * 1000.0;

    let mut scroll_total = 0.0;
    for _ in 0..10 {
        ctx.input.pointer = Some((760.0, 520.0));
        ctx.input.scroll = -120.0;
        let ts = Instant::now();
        ctx.frame(&mut target, &mut app);
        scroll_total += ts.elapsed().as_secs_f64() * 1000.0;
    }
    let avg_scroll_ms = scroll_total / 10.0;

    let tc = Instant::now();
    let second_id = app.state.view.visible_papers[1].id.clone();
    app.state.dispatch(UiAction::SelectPaper(Some(second_id)));
    ctx.frame(&mut target, &mut app);
    let click_ms = tc.elapsed().as_secs_f64() * 1000.0;

    let first_id = app.state.view.visible_papers[0].id.clone();
    let to = Instant::now();
    app.state.dispatch(UiAction::OpenPaperReader(first_id));
    let tab_id = app.state.view.active_tab_id.clone().expect("tab");
    app.state.dispatch(UiAction::Reader(ReaderAction::ToggleSpreadMode { tab_id: tab_id.clone() }));
    ctx.frame(&mut target, &mut app);
    let pdf_open_ms = to.elapsed().as_secs_f64() * 1000.0;

    let mut pdf_hover_total = 0.0;
    for step in 0..10 {
        ctx.input.pointer = Some((600.0 + (step as f32) * 8.0, 420.0));
        let th = Instant::now();
        ctx.frame(&mut target, &mut app);
        pdf_hover_total += th.elapsed().as_secs_f64() * 1000.0;
    }
    let avg_pdf_hover_ms = pdf_hover_total / 10.0;

    let tz = Instant::now();
    app.state.dispatch(UiAction::Reader(ReaderAction::SetZoom { tab_id: tab_id.clone(), zoom_pct: 175 }));
    ctx.frame(&mut target, &mut app);
    let pdf_zoom_ms = tz.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(app.state.view.reader_tabs[0].zoom_pct, 175);

    app.state.dispatch(UiAction::Reader(ReaderAction::SetZoom { tab_id: tab_id.clone(), zoom_pct: 300 }));
    assert_eq!(app.state.view.reader_tabs[0].zoom_pct, 300);
    app.state.dispatch(UiAction::Reader(ReaderAction::SetZoom { tab_id, zoom_pct: 50 }));
    assert_eq!(app.state.view.reader_tabs[0].zoom_pct, 50);

    let td = Instant::now();
    drop(app);
    let drop_ms = td.elapsed().as_secs_f64() * 1000.0;

    println!(
        "[PERF_AFTER] first={first_ms:.2}ms avg_scroll={avg_scroll_ms:.2}ms click={click_ms:.2}ms pdf_open={pdf_open_ms:.2}ms avg_pdf_hover={avg_pdf_hover_ms:.2}ms pdf_zoom={pdf_zoom_ms:.2}ms drop={drop_ms:.2}ms"
    );
    #[cfg(not(debug_assertions))]
    {
        assert!(avg_scroll_ms < 8.0, "release scroll too slow: {avg_scroll_ms:.2}ms");
        assert!(click_ms < 12.0, "release click too slow: {click_ms:.2}ms");
        assert!(drop_ms < 25.0, "release drop too slow: {drop_ms:.2}ms");
    }
}

/// 验收按阅读流连续划词：从第 1 行末尾拖到第 3 行开头，必须完整覆盖第 2 行全行且不漏字。
#[test]
fn linear_text_stream_selection_captures_full_middle_line() {
    let lines = [
        "Alpha beta gamma delta epsilon",
        "Second line completely inside middle",
        "Third line start word and tail",
    ];
    let pdf_bytes = build_sample_pdf("SelectTest", &[SamplePageSpec::new(595.0, 842.0, &lines)], &[]);
    let doc = PdfDocument::open(&pdf_bytes).expect("open pdf");
    let geom = doc.cached_page_text_geometry(0).expect("cached geom");
    assert!(geom.items.len() >= 3);
    let start_bbox = geom.items[0].bbox;
    let end_bbox = geom.items[2].bbox;
    let start_pt = [start_bbox[2] - 48.0, (start_bbox[1] + start_bbox[3]) * 0.5];
    let end_pt = [end_bbox[0] + 35.0, (end_bbox[1] + end_bbox[3]) * 0.5];

    let box_sel = select_in_rect(&geom, [start_pt[0], start_pt[1], end_pt[0], end_pt[1]]);
    assert!(!box_sel.text.contains("Second line completely inside middle"));

    let stream_sel = select_between_points(&geom, start_pt, end_pt);
    assert!(
        stream_sel.text.contains("Second line completely inside middle"),
        "expected full middle line in stream selection, got: {:?}",
        stream_sel.text
    );
    assert!(stream_sel.pdf_rects.len() >= 3);
    assert!(stream_sel.text.contains("epsilon"));
    assert!(stream_sel.text.contains("Third"));
}

/// 验收单实例锁 Drop 零阻塞（不再等待 100ms TCP 回环重连超时）。
#[test]
fn single_instance_guard_drop_is_instant() {
    let ns = SystemTime::now().duration_since(UNIX_EPOCH).expect("time").as_nanos();
    let dir = std::env::temp_dir().join(format!("litboard-drop-fast-{}-{ns}", std::process::id()));
    let outcome = acquire_or_forward(&dir, &[], |_| {}).expect("acquire");
    let AcquireOutcome::Primary(guard) = outcome else { panic!("expected primary") };
    let t0 = Instant::now();
    drop(guard);
    let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
    let _ = std::fs::remove_dir_all(&dir);
    assert!(elapsed_ms < 25.0, "SingleInstanceGuard drop took {elapsed_ms:.2}ms");
}

/// 验收 PDF 1.5x HiDPI 1:1 清晰渲染、首次自动适合宽度、Ctrl+滚轮缩放、翻页快捷键与左右栏/右侧轨切换。
#[test]
fn reader_hidpi_clarity_auto_fit_width_ctrl_wheel_shortcuts_and_sidebars() {
    install_translations();
    let mut target = Offscreen::new(1920.0, 1080.0, 1.5).expect("offscreen");
    let mut ctx = Context::new(litboard_dark_theme());
    let mut app = LitBoardApp::with_synthetic_count(12);
    let first_id = app.state.view.visible_papers[0].id.clone();
    app.state.dispatch(UiAction::OpenPaperReader(first_id));
    ctx.frame(&mut target, &mut app);
    ctx.frame(&mut target, &mut app);

    let tab = &app.state.view.reader_tabs[0];
    assert!(tab.fit_width_applied, "should auto-fit width on initial open");
    assert_eq!(tab.render_dpr_x100, 150, "must sync real 1.5x HiDPI scale_factor");
    assert!(tab.zoom_pct >= 130, "1920px wide viewport should auto-fit >=130%, got {}%", tab.zoom_pct);
    let bmp_w = tab.page_bitmap.as_ref().expect("bmp").size().0;
    let expected_min_px = (f64::from(tab.viewport_w_px.saturating_sub(60)) * 1.40) as u32;
    assert!(bmp_w >= expected_min_px, "HiDPI bitmap too blurry: {bmp_w}px < {expected_min_px}px");

    let before_zoom = tab.zoom_pct;
    ctx.input.pointer = Some((900.0, 520.0));
    ctx.input.command = true;
    ctx.input.scroll = -60.0;
    ctx.frame(&mut target, &mut app);
    let zoomed_in = app.state.view.reader_tabs[0].zoom_pct;
    assert!(zoomed_in > before_zoom, "Ctrl+Wheel up must zoom in: {before_zoom} -> {zoomed_in}");
    ctx.input.command = true;
    ctx.input.scroll = 60.0;
    ctx.frame(&mut target, &mut app);
    ctx.input.command = false;
    ctx.input.scroll = 0.0;
    let zoomed_out = app.state.view.reader_tabs[0].zoom_pct;
    assert!(zoomed_out < zoomed_in, "Ctrl+Wheel down must zoom out: {zoomed_in} -> {zoomed_out}");

    ctx.input.keys.push(cpui::Key::PageDown);
    ctx.frame(&mut target, &mut app);
    assert_eq!(app.state.view.reader_tabs[0].page_index, 1, "PageDown must go to next page");
    ctx.input.keys.push(cpui::Key::PageUp);
    ctx.frame(&mut target, &mut app);
    assert_eq!(app.state.view.reader_tabs[0].page_index, 0, "PageUp must go to prev page");

    app.state.dispatch(UiAction::ToggleLeftSidebar);
    app.state.dispatch(UiAction::SetRightPanel(litboard_ui::RightPanelTab::AiAssistant));
    ctx.frame(&mut target, &mut app);
    assert!(app.state.view.left_sidebar_collapsed);
    assert_eq!(app.state.view.right_panel, litboard_ui::RightPanelTab::AiAssistant);
    app.state.dispatch(UiAction::ToggleRightSidebar);
    ctx.frame(&mut target, &mut app);
    assert!(app.state.view.right_sidebar_collapsed);
}

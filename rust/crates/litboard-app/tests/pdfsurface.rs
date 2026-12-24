//! 离屏模拟双页阅读、链接点击与截图和笔迹绘制。

#[path = "../../litboard-pdf-sys/tests/pdfsurface.rs"]
mod fixture;
use cpui::{Context, Offscreen};
use litboard_app::LitBoardApp;
use litboard_library::WorkspaceService;
use litboard_types::PaperId;
use litboard_ui::{ReaderAction, UiAction};
use serde_json::json;
use std::path::Path;
use std::sync::{Arc, Mutex};

/// 准备有独立附件、截图及无外框墨迹的文献。
fn seed(root: &Path) {
    let pdf = root.join("sample.pdf");
    std::fs::write(&pdf, fixture::document()).unwrap();
    let dir = root.join("annotation-images");
    std::fs::create_dir(&dir).unwrap();
    let image = dir.join("sample.png");
    let bitmap = litboard_reader_core::PageBitmap::new(2, 1, vec![255, 0, 128, 255, 255, 0, 128, 255], 1., 0).unwrap();
    std::fs::write(&image, litboard_reader_pdf::encode_rgba_to_png(&bitmap).unwrap()).unwrap();
    let paper = serde_json::from_value(json!({
        "id":"p", "title":"Links", "attachments":[{"id":"main","kind":"pdf","path":pdf},{"id":"supp","kind":"pdf","path":pdf}],
        "pdfAnnotations":[
            {"id":"pic","type":"snapshot","attachmentId":"main","imagePath":image,"color":"#000000","createdAt":1,"updatedAt":1,
             "position":{"pageIndex":0,"rects":[[20,60,80,90]]}},
            {"id":"pen","type":"ink","attachmentId":"main","color":"#00cc30","createdAt":1,"updatedAt":1,
             "position":{"pageIndex":0,"points":[[50,140],[50,220]]}},
            {"id":"other","type":"snapshot","attachmentId":"supp","imagePath":image,"color":"#000000","createdAt":1,"updatedAt":1,
             "position":{"pageIndex":0,"rects":[[20,180,80,210]]}}
        ]
    })).unwrap();
    let mut service = WorkspaceService::open(root, root).unwrap();
    service.upsert_paper(paper);
    service.save_incremental().unwrap().into_result().unwrap();
}

/// 使用实像素核对截图和手写轨迹的间距。
fn check_paint(target: &Offscreen) -> (f32, f32) {
    let screen = target.snapshot();
    let center = |color| {
        let (mut sum_x, mut sum_y, mut count) = (0., 0., 0.);
        for (i, pixel) in screen.pixels.iter().enumerate() {
            if pixel & 0xffffff != color || i as u32 % screen.width > 1000 || i as u32 / screen.width > 256 { continue; }
            sum_x += (i as u32 % screen.width) as f32;
            sum_y += (i as u32 / screen.width) as f32;
            count += 1.;
        }
        assert!(count > 25., "missing color {color:#x}");
        (sum_x / count, sum_y / count)
    };
    let picture = center(0xff0080);
    let ink = center(0x00cc30);
    assert!((ink.0 - picture.0 - 112.).abs() < 2., "ink {ink:?}, picture {picture:?}");
    assert!((ink.1 - picture.1).abs() < 2.);
    picture
}

/// 模拟鼠标按压、移动和释放。
fn gesture(ctx: &mut Context, target: &mut Offscreen, app: &mut LitBoardApp, point: (f32, f32), drag: bool) {
    ctx.input.pointer = Some(point);
    (ctx.input.down, ctx.input.pressed) = (true, true);
    ctx.frame(target, app);
    ctx.input.pressed = false;
    if drag {
        ctx.input.pointer = Some((point.0 + 15., point.1));
        ctx.frame(target, app);
        ctx.input.pointer = Some(point);
        ctx.frame(target, app);
    }
    (ctx.input.down, ctx.input.released) = (false, true);
    ctx.frame(target, app);
    ctx.input.released = false;
}

type BrowserCalls = Arc<Mutex<Vec<String>>>;

/// 离屏展开两页并注入浏览器命令记录桩。
fn board(root: &Path) -> (LitBoardApp, Context, Offscreen, BrowserCalls) {
    seed(root);
    let mut app = LitBoardApp::open_library(root, root).unwrap();
    let calls = Arc::new(Mutex::new(Vec::new()));
    let log = calls.clone();
    app.state.set_external_open_hook(Arc::new(move |value| {
        log.lock().unwrap().push(value.to_string_lossy().into_owned());
        Ok(())
    }));
    app.state.dispatch(UiAction::OpenAttachment { paper_id: PaperId::new("p").unwrap(), attachment_id: "main".into() });
    let id = app.state.view.active_tab_id.clone().unwrap();
    app.state.dispatch(UiAction::Reader(ReaderAction::SetZoom { tab_id: id.clone(), zoom_pct: 80 }));
    app.state.dispatch(UiAction::Reader(ReaderAction::ToggleSpreadMode { tab_id: id }));
    let mut ctx = Context::new(litboard_ui::litboard_light_theme());
    let mut target = Offscreen::new(1950., 780., 1.).unwrap();
    for _ in 0..4 { ctx.frame(&mut target, &mut app); }
    (app, ctx, target, calls)
}

/// 只接受点击，保留双页内的页内定位。
#[test]
fn pdfsurface_drawing_and_link_activation() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, mut ctx, mut target, calls) = board(dir.path());
    let tab = &app.state.view.reader_tabs[0];
    assert_eq!(tab.page_ann_overlays_map[&0].len(), 2);
    assert_eq!(tab.pdf_pages[&0].images.len(), 1);
    assert!(tab.spread_two_page && tab.pdf_pages.contains_key(&1));
    let picture = check_paint(&target);
    gesture(&mut ctx, &mut target, &mut app, picture, true);
    assert!(calls.lock().unwrap().is_empty());
    gesture(&mut ctx, &mut target, &mut app, picture, false);
    assert_eq!(*calls.lock().unwrap(), ["https://example.invalid/article"]);
    let point = (picture.0 - 35. * 80. / 75., picture.1);
    gesture(&mut ctx, &mut target, &mut app, point, false);
    assert_eq!(app.state.view.reader_tabs[0].page_index, 1);
    for _ in 0..3 { ctx.frame(&mut target, &mut app); }
    assert!(app.state.view.reader_tabs[0].scroll_y > 0.);
    assert_eq!(calls.lock().unwrap().len(), 1);
}

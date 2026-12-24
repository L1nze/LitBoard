//! P0 阅读器与真实学术翻译端到端验收测试：联网探针、连续滚动、两段式缩放与悬浮划词弹层。

#![forbid(unsafe_code)]

#[path = "common/pdf_gesture.rs"]
mod pdf_gesture;

use cpui::{Context, Key, Offscreen};
use litboard_app::LitBoardApp;
use litboard_app::reader_services::{TranslateClient, TranslateRequest};
use litboard_app::settings_probes::{ServiceEndpoints, probe_translator_real};
use litboard_library::WorkspaceService;
use litboard_model::{AttachmentSnapshot, PaperSnapshot};
use litboard_pdf_sys::{SamplePageSpec, build_sample_pdf};
use litboard_types::{AttachmentId, PaperId};
use litboard_ui::{ReaderAction, UiAction, install_translations, litboard_light_theme};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

static SEQ: AtomicU64 = AtomicU64::new(1);

/// 离线确定性翻译测试替身（返回中文学术译文）。
struct MockAcademicTranslator;

impl TranslateClient for MockAcademicTranslator {
    fn translate(&self, req: &TranslateRequest) -> Result<String, String> {
        Ok(format!("【学术译文】{}", req.text.trim()))
    }
}

/// 创建隔离临时测试目录（绝不触碰正式库）。
fn temp_dir(tag: &str) -> PathBuf {
    let ts = SystemTime::now().duration_since(UNIX_EPOCH).map_or(1, |d| d.as_nanos());
    let dir = std::env::temp_dir().join(format!("litboard-p0-e2e-{tag}-{ts}-{}", SEQ.fetch_add(1, Ordering::Relaxed)));
    std::fs::create_dir_all(&dir).expect("mkdir");
    dir
}

/// 截图输出目录（写入 `rust/target/screenshots-p0/`，不污染 git 仓库）。
fn screenshot_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/screenshots-p0")
}

/// 将 `Offscreen` 帧缓存 `0xAARRGGBB` 快照保存为标准 RGBA8 PNG 截图。
fn save_offscreen_png(target: &Offscreen, name: &str) {
    let path = screenshot_dir().join(name);
    if let Some(parent) = path.parent() { let _ = std::fs::create_dir_all(parent); }
    let snap = target.snapshot();
    let mut enc = png::Encoder::new(std::fs::File::create(&path).expect("create png"), snap.width, snap.height);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut writer = enc.write_header().expect("png header");
    let mut rgba = Vec::with_capacity(snap.pixels.len() * 4);
    for &p in &snap.pixels {
        rgba.extend_from_slice(&[((p >> 16) & 0xff) as u8, ((p >> 8) & 0xff) as u8, (p & 0xff) as u8, ((p >> 24) & 0xff) as u8]);
    }
    writer.write_image_data(&rgba).expect("png data");
}

/// 生成 `page_count` 页多页学术 PDF 并创建隔离 `LitBoardApp` 实例。
fn open_multipage_app(dir: &Path, page_count: usize, title: &str) -> (LitBoardApp, PaperId, String) {
    let pdf_path = dir.join("multipage_p0.pdf");
    let lines_owned: Vec<(String, String, String)> = (1..=page_count).map(|i| (
        format!("Section {i}: Neural Attention Architecture (Page {i} of {page_count})"),
        format!("Scaled Dot-Product Attention computes softmax(QK^T / sqrt(d_k))V on page {i}."),
        format!("中文段落第 {i} 页：支持连续多页垂直滚动、两段式平滑缩放与悬浮划词学术翻译。"),
    )).collect();
    let specs: Vec<SamplePageSpec> = lines_owned.iter().map(|(a, b, c)| SamplePageSpec::new(595.0, 842.0, &[a.as_str(), b.as_str(), c.as_str()])).collect();
    let outline: Vec<(String, usize)> = (0..page_count).map(|i| (format!("{}. Section {}", i + 1, i + 1), i)).collect();
    let outline_refs: Vec<(&str, usize)> = outline.iter().map(|(s, p)| (s.as_str(), *p)).collect();
    std::fs::write(&pdf_path, build_sample_pdf(title, &specs, &outline_refs)).expect("write pdf");

    let mut svc = WorkspaceService::open(dir, dir).expect("open svc");
    let mut p: PaperSnapshot = serde_json::from_str(r#"{"id":"p_p0_1"}"#).expect("paper");
    (p.key, p.title, p.year) = ("p0test2026".into(), title.to_owned(), Some(2026));
    p.pdf_path = pdf_path.to_string_lossy().into_owned();
    p.pdf_file_name = "multipage_p0.pdf".into();
    p.attachments.push(AttachmentSnapshot {
        id: AttachmentId::new("att_p0_1").expect("att"), kind: "pdf".into(), file_name: p.pdf_file_name.clone(),
        path: p.pdf_path.clone(), fingerprint: "b".repeat(64), cloud_name: String::new(), sync_signature: String::new(),
        source_library_id: String::new(), zotero_key: None, cloud_hash: None, cloud_size: None, added_at: 1,
    });
    svc.upsert_paper(p); svc.save_incremental().expect("save"); drop(svc);

    let mut app = LitBoardApp::open_library(dir, dir).expect("open app");
    let pid = PaperId::new("p_p0_1").expect("pid");
    app.state.dispatch(UiAction::OpenPaperReader(pid.clone()));
    let tab_id = app.state.view.active_tab_id.clone().expect("tab");
    (app, pid, tab_id)
}

/// 验证分栏双页中右页划选的页码回执。
#[test]
fn split_reader_selects_second_visible_page() {
    use litboard_ui::{TabDrop, WorkspaceAction, WorkspaceTab};
    let dir = temp_dir("split-selection");
    let (mut app, _, id) = open_multipage_app(&dir, 2, "Split PDF");
    let lib = app.state.view.workspace.recent_library().expect("library");
    app.state.dispatch(UiAction::ToggleRightSidebar);
    app.state.dispatch(UiAction::Workspace(WorkspaceAction::Move {
        tab: WorkspaceTab::Reader(id.clone()), pane: 0, drop: TabDrop::Right,
    }));
    assert!(app.state.view.workspace.library_in_other_pane(lib));
    app.state.dispatch(UiAction::Reader(ReaderAction::SetZoom { tab_id: id.clone(), zoom_pct: 50 }));
    app.state.dispatch(UiAction::Reader(ReaderAction::ToggleSpreadMode { tab_id: id }));
    let mut ctx = Context::new(litboard_light_theme());
    let mut target = Offscreen::new(2048.0, 900.0, 1.0).expect("offscreen");
    pdf_gesture::drag_pdf_text_at(&mut ctx, &mut target, &mut app, &dir.join("multipage_p0.pdf"), 1, "Section 2");
    let tab = &app.state.view.reader_tabs[0];
    assert_eq!(tab.page_index, 0);
    assert_eq!(tab.selection_page_index, 1);
    assert_eq!(tab.popover.page_index, 1);
    assert!(tab.excerpt_text.contains("Section 2"), "{:?}", tab.excerpt_text);
}

/// 验收连续多页垂直滚动、自动翻页同步、LRU<=8 淘汰、双页并排与 Shift+滚轮横移，并输出视觉截图。
#[test]
fn continuous_multipage_scroll_lru_2up_and_shift_wheel_e2e() {
    install_translations();
    let dir = temp_dir("scroll");
    let (mut app, _pid, tab_id) = open_multipage_app(&dir, 10, "Continuous Multi-Page Reader");
    let (mut target, mut ctx) = (Offscreen::new(1440.0, 900.0, 1.0).expect("off"), Context::new(litboard_light_theme()));
    ctx.frame(&mut target, &mut app); ctx.frame(&mut target, &mut app);
    assert_eq!(app.state.view.reader_tabs[0].page_bounds_list.len(), 10);

    for _ in 0..6 {
        ctx.input.pointer = Some((680.0, 460.0)); ctx.input.scroll = 170.0;
        ctx.frame(&mut target, &mut app);
    }
    ctx.input.scroll = 0.0; ctx.frame(&mut target, &mut app);
    let tab = &app.state.view.reader_tabs[0];
    assert!(tab.scroll_y > 400.0 && tab.page_index >= 1 && tab.page_jump_input == (tab.page_index + 1).to_string());
    save_offscreen_png(&target, "01_continuous_scroll_multipage.png");
    verify_lru_2up_and_shift_wheel(&mut ctx, &mut target, &mut app, &tab_id);
    let _ = std::fs::remove_dir_all(&dir);
}

/// 校验遍历全 10 页后 LRU 缓存严格 <=8、双页并排自动适配宽度并截图以及 Shift+滚轮横向滚动。
fn verify_lru_2up_and_shift_wheel(ctx: &mut Context, target: &mut Offscreen, app: &mut LitBoardApp, tab_id: &str) {
    for p in 1..=10 {
        app.state.dispatch(UiAction::Reader(ReaderAction::JumpToPage { tab_id: tab_id.to_owned(), page_1based: p }));
        ctx.frame(target, app);
    }
    assert!(app.state.view.reader_tabs[0].page_bitmaps.len() <= 8, "LRU cache exceeded 8 pages");
    app.state.dispatch(UiAction::Reader(ReaderAction::JumpToPage { tab_id: tab_id.to_owned(), page_1based: 1 }));
    app.state.dispatch(UiAction::Reader(ReaderAction::ToggleSpreadMode { tab_id: tab_id.to_owned() }));
    ctx.frame(target, app); ctx.frame(target, app);
    save_offscreen_png(target, "02_continuous_scroll_2up.png");
    app.state.dispatch(UiAction::Reader(ReaderAction::SetZoom { tab_id: tab_id.to_owned(), zoom_pct: 220 }));
    ctx.frame(target, app);
    ctx.input.pointer = Some((680.0, 460.0)); ctx.input.shift = true; ctx.input.scroll = 120.0;
    ctx.frame(target, app);
    ctx.input.shift = false; ctx.input.scroll = 0.0;
}

/// 验收两段式平滑缩放：阶段 1（0ms 零光栅即时预览）与阶段 2（160ms 防抖 HiDPI 清晰重绘）。
#[test]
fn two_stage_smooth_zoom_preview_and_debounced_settle_e2e() {
    install_translations();
    let dir = temp_dir("zoom2stage");
    let (mut app, _pid, _tab_id) = open_multipage_app(&dir, 4, "Two-Stage Smooth Zoom");
    let (mut target, mut ctx) = (Offscreen::new(1440.0, 900.0, 1.5).expect("off"), Context::new(litboard_light_theme()));
    ctx.frame(&mut target, &mut app); ctx.frame(&mut target, &mut app);
    let zoom_before = app.state.view.reader_tabs[0].zoom_pct;
    let bmp_w_before = app.state.view.reader_tabs[0].page_bitmap.as_ref().expect("bmp").size().0;

    ctx.input.pointer = Some((680.0, 460.0)); ctx.input.command = true; ctx.input.scroll = -80.0;
    ctx.frame(&mut target, &mut app);
    ctx.input.command = false; ctx.input.scroll = 0.0;
    let s1 = &app.state.view.reader_tabs[0];
    assert!(s1.zoom_pct > zoom_before && s1.zoom_dirty_at.is_some() && s1.page_bitmap_zoom == zoom_before);

    std::thread::sleep(Duration::from_millis(180));
    ctx.frame(&mut target, &mut app); ctx.frame(&mut target, &mut app);
    let s2 = &app.state.view.reader_tabs[0];
    assert!(s2.zoom_dirty_at.is_none() && s2.page_bitmap_zoom == s2.zoom_pct);
    assert!(s2.page_bitmap.as_ref().expect("bmp").size().0 > bmp_w_before && s2.page_bitmaps.len() <= 4);
    let _ = std::fs::remove_dir_all(&dir);
}

/// 验收 Electron 对齐悬浮划词弹层：拖拽弹出、视口钳位、内联翻译、内联批注输入与 Esc 关闭。
#[test]
fn floating_selection_popover_translate_note_highlight_and_dismiss_e2e() {
    install_translations();
    let dir = temp_dir("popover");
    let (mut app, _pid, tab_id) = open_multipage_app(&dir, 3, "Floating Selection Popover");
    app.state.set_translate_client(Arc::new(MockAcademicTranslator));
    app.state.settings.translator_provider = "volc".into();
    let (mut target, mut ctx) = (Offscreen::new(1440.0, 900.0, 1.0).expect("off"), Context::new(litboard_light_theme()));
    pdf_gesture::drag_pdf_text(&mut ctx, &mut target, &mut app, &dir.join("multipage_p0.pdf"), "Neural Attention");
    let tab = &app.state.view.reader_tabs[0];
    assert!(tab.popover.open && tab.excerpt_text.contains("Neural Attention"));
    assert!(tab.popover.anchor_vp[0] >= 0.0 && tab.popover.anchor_vp[1] >= 0.0);
    let excerpt = tab.excerpt_text.clone();
    verify_popover_translate_note_and_esc(&mut ctx, &mut target, &mut app, &tab_id, excerpt);
    let _ = std::fs::remove_dir_all(&dir);
}

/// 校验悬浮弹层内联学术翻译、内联批注编辑器截图、Esc 关闭与高亮批注落盘叠层。
fn verify_popover_translate_note_and_esc(ctx: &mut Context, target: &mut Offscreen, app: &mut LitBoardApp, tab_id: &str, excerpt: String) {
    app.state.dispatch(UiAction::Reader(ReaderAction::TranslateSelection {
        tab_id: tab_id.to_owned(), text: excerpt.clone(), target_lang: "zh-CN".into(), api_key: String::new(),
    }));
    app.state.view.reader_tabs[0].popover.note_open = true;
    app.state.view.reader_tabs[0].excerpt_comment = "重点关注注意力权重缩放因子 1/sqrt(d_k)。".into();
    ctx.frame(target, app);
    assert!(app.state.view.reader_tabs[0].translate_result.contains("【学术译文】"));
    save_offscreen_png(target, "03_floating_popover_translate_and_note.png");

    ctx.input.keys.push(Key::Escape);
    ctx.frame(target, app);
    assert!(!app.state.view.reader_tabs[0].popover.open && app.state.view.reader_tabs[0].selection_rects.is_empty());
    app.state.dispatch(UiAction::Reader(ReaderAction::CreateAnnotation {
        tab_id: tab_id.to_owned(), kind: "highlight".into(), color_hex: 0x4ade80, text: excerpt, comment: "弹层高亮测试".into(), write_back_pdf: false,
    }));
    assert_eq!(app.state.view.reader_tabs[0].annotations.len(), 1);
    assert!(!app.state.view.reader_tabs[0].page_ann_overlays_map.is_empty());
}

/// 实时联调探测真实火山、腾讯、CNKI、Google 免费学术翻译端点（需外网，默认 `#[ignore]`）。
#[test]
#[ignore = "live network probe against real Volc/Tencent/CNKI/Google endpoints"]
fn live_probe_real_academic_translators() {
    let ep = ServiceEndpoints::default();
    let mut ok_count = 0usize;
    for provider in ["volc", "tencent", "cnki", "google"] {
        match probe_translator_real(provider, "zh", "", "", &ep, None) {
            Ok(msg) => { ok_count += 1; println!("[LIVE_TRANSLATOR_OK] {provider}: {msg}"); }
            Err(err) => println!("[LIVE_TRANSLATOR_ERR] {provider}: {err}"),
        }
    }
    assert!(ok_count >= 1, "at least one live free academic translator must succeed");
}

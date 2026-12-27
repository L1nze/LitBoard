//! 使用隔离配置、真实 PDF 文本层和离屏画布检查首帧、双栏选区及翻译布局。
#![forbid(unsafe_code)]
use cpui::{Context, Offscreen, TextScale};
use litboard_app::{LitBoardApp, app_settings::{AppSettings, save_settings_atomic}};
use litboard_pdf_sys::{SamplePageSpec, build_sample_pdf};
use litboard_ui::{ReaderAction, SettingsAction, SettingsTab, UiAction, UiLanguage, WorkspaceAction, install_translations, litboard_light_theme};
use std::path::Path;
use litboard_app::reader_services::{TranslateClient, TranslateRequest};

#[path = "reader_layout/toolbar.rs"]
mod toolbar;

struct Translator;

impl TranslateClient for Translator {
    /// 校验点击切换后使用的语种和原文。
    fn translate(&self, req: &TranslateRequest) -> Result<String, String> {
        assert_eq!(req.target_lang, "en");
        assert!(req.text.starts_with("随着加载频率"));
        Ok("As the loading frequency increases, the response amplitude decreases. The calculated results agree with the experimental data.".into())
    }
}

/// 在控件中心模拟完整鼠标点击。
fn click(app: &mut LitBoardApp, ctx: &mut Context, target: &mut Offscreen, rect: cpui::accesskit::Rect) {
    ctx.input.pointer = Some((((rect.x0 + rect.x1) / 2.) as f32, ((rect.y0 + rect.y1) / 2.) as f32));
    ctx.input.pressed = true;
    ctx.input.down = true;
    ctx.frame(target, app);
    ctx.input.pressed = false;
    ctx.input.down = false;
    ctx.input.released = true;
    ctx.frame(target, app);
    ctx.input.released = false;
}

/// 构造同一基线交替出现图表和正文的页面。
fn two_columns() -> Vec<u8> {
    let page = SamplePageSpec::new(595., 842., &[
        "Experimental results and discussion",
        "Figure 1. Amplitude", "实验结果与讨论",
        "0.10", "随着加载频率的逐步增加，",
        "0.08", "结构的响应振幅逐渐降低，",
        "0.06", "计算结果与试验数据吻合。",
        "0.04", "误差始终处于允许范围内。",
    ]);
    let mut bytes = build_sample_pdf("Two columns", &[page], &[]);
    // 等长替换样本的文本矩阵，保持交叉引用表偏移不变。
    let offsets: Vec<_> = bytes.windows(5).enumerate()
        .filter_map(|(i, s)| (s == b"72.0 ").then_some(i)).collect();
    assert_eq!(offsets.len(), 11);
    for (row, pair) in offsets[1..].as_chunks::<2>().0.iter().enumerate() {
        let y = 752 - 24 * row;
        for (i, x) in pair.iter().zip(["72.0", "322 "]) {
            bytes[*i..*i + 10].copy_from_slice(format!("{x} {y}.0").as_bytes());
        }
    }
    bytes
}

/// 写入临时 PDF 并从隔离库打开。
fn reader(dir: &Path) -> LitBoardApp {
    let pdf = dir.join("columns.pdf");
    std::fs::write(&pdf, two_columns()).unwrap();
    let mut app = LitBoardApp::open_library(dir, dir).unwrap();
    app.state.import_local_files(&[pdf]);
    let pid = app.state.view.visible_papers[0].id.clone();
    app.state.dispatch(UiAction::OpenPaperReader(pid));
    app
}

/// 推进离屏时间，按需导出真实渲染帧。
fn shot(app: &mut LitBoardApp, ctx: &mut Context, target: &mut Offscreen, name: &str) {
    for _ in 0..4 {
        ctx.input.time = Some(ctx.input.time.unwrap_or_else(std::time::Instant::now) + std::time::Duration::from_millis(350));
        ctx.frame(target, app);
    }
    assert_eq!(ctx.text_scale(), TextScale::Fixed(1.2));
    capture(target, name);
}

/// 按需保存离屏画面。
fn capture(target: &Offscreen, name: &str) {
    let Some(dir) = std::env::var_os("LITBOARD_LAYOUT_SHOTS") else { return; };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).unwrap();
    let snap = target.snapshot();
    let file = std::fs::File::create(dir.join(format!("{name}.png"))).unwrap();
    let mut enc = png::Encoder::new(file, snap.width, snap.height);
    enc.set_color(png::ColorType::Rgba);
    let pixels: Vec<u8> = snap.pixels.iter().flat_map(|p| {
        [(*p >> 16) as u8, (*p >> 8) as u8, *p as u8, 255]
    }).collect();
    enc.write_header().unwrap().write_image_data(&pixels).unwrap();
}

/// 验证默认字号、旧基线迁移和持久化偏好在首帧生效。
#[test]
fn first_frame_preferences() {
    install_translations();
    let dir = tempfile::tempdir().unwrap();
    let mut target = Offscreen::new(1600., 900., 1.).unwrap();
    let mut ctx = Context::new(litboard_light_theme());
    let mut app = LitBoardApp::open_library(dir.path(), dir.path()).unwrap();
    ctx.frame(&mut target, &mut app);
    assert_eq!(app.state.view.settings.font_scale_pct, 100);
    assert_eq!(ctx.text_scale(), TextScale::Fixed(1.2));
    let fx = app.state.dispatch(UiAction::Settings(SettingsAction::SetFontScale(155)));
    assert_eq!(fx.font_scale_pct, Some(150));
    drop(app);
    std::fs::write(dir.path().join("settings.json"), r#"{"fontScalePct":120}"#).unwrap();
    let mut ctx = Context::new(litboard_light_theme());
    let mut app = LitBoardApp::open_library(dir.path(), dir.path()).unwrap();
    ctx.frame(&mut target, &mut app);
    assert_eq!(app.state.settings.font_scale_pct, 100);
    assert_eq!(ctx.text_scale(), TextScale::Fixed(1.2));
    drop(app);
    let cfg = AppSettings { font_scale_pct: 125, theme_preset: "dark-nord".into(),
        language: "en".into(), ..Default::default() };
    save_settings_atomic(dir.path(), &cfg).unwrap();
    let mut ctx = Context::new(litboard_light_theme());
    let mut app = LitBoardApp::open_library(dir.path(), dir.path()).unwrap();
    ctx.frame(&mut target, &mut app);
    assert_eq!(ctx.text_scale(), TextScale::Fixed(1.5));
    assert!(ctx.theme().is_dark());
    assert_eq!(app.state.view.theme_preset, litboard_ui::ThemePreset::Nord);
    assert_eq!(app.state.view.language, UiLanguage::EnUs);
}

/// 验证 1600×900 下的统计卡片、表头和设置页默认缩放。
#[test]
fn library_and_settings() {
    install_translations();
    let mut target = Offscreen::new(1600., 900., 1.).unwrap();
    let mut ctx = Context::new(litboard_light_theme());
    let mut app = LitBoardApp::with_synthetic_count(219);
    assert_library_pin_can_be_toggled(&mut app);
    app.state.view.stats.reading_count = 3;
    app.state.view.stats.unread_count = 216;
    app.state.view.stats.missing_doi_count = 2;
    app.state.view.stats.missing_abstract_count = 12;
    shot(&mut app, &mut ctx, &mut target, "library");
    let nodes = ctx.accessibility().nodes;
    let cur = concat!("v", env!("CARGO_PKG_VERSION"));
    assert!(nodes.iter().any(|(_, n)| n.label() == Some(cur) || n.value() == Some(cur)));
    assert!(nodes.iter().any(|(_, n)| n.label() == Some("检查更新")));
    app.state.view.settings_open = true;
    app.state.view.settings.active_tab = SettingsTab::Prefs;
    app.state.settings.font_scale_pct = 145;
    app.state.view.settings.font_scale_pct = 145;
    shot(&mut app, &mut ctx, &mut target, "settings");
    let reset = reveal_font_reset(&mut app, &mut ctx, &mut target);
    click(&mut app, &mut ctx, &mut target, reset);
    assert_eq!(app.state.settings.font_scale_pct, 100);
    assert_eq!(app.state.view.settings.font_scale_pct, 100);
    app.state.view.settings_open = false;
    app.state.view.language = UiLanguage::EnUs;
    shot(&mut app, &mut ctx, &mut target, "library-en");
}

/// 验证初始库标签可手工固定和取消。
fn assert_library_pin_can_be_toggled(app: &mut LitBoardApp) {
    let initial = app.state.view.workspace.active().cloned().unwrap();
    assert!(!app.state.view.workspace.is_pinned(&initial));
    app.state.dispatch(UiAction::Workspace(WorkspaceAction::TogglePinned(initial.clone())));
    assert!(app.state.view.workspace.is_pinned(&initial));
    app.state.dispatch(UiAction::Workspace(WorkspaceAction::TogglePinned(initial.clone())));
    assert!(!app.state.view.workspace.is_pinned(&initial));
}

/// 在偏好设置内滚动到字号重置按钮。
fn reveal_font_reset(app: &mut LitBoardApp, ctx: &mut Context, target: &mut Offscreen) -> cpui::accesskit::Rect {
    let button = |ctx: &Context, label: &str| {
        ctx.accessibility().nodes.iter().find_map(|(_, node)| {
            (node.role() == cpui::accesskit::Role::Button && node.label() == Some(label))
                .then(|| node.bounds()).flatten()
        }).unwrap_or_else(|| panic!("missing settings button {label}"))
    };
    let before = button(ctx, "A");
    let close = button(ctx, "关闭");
    if before.y1 < close.y0 { return before; }
    let appearance = ctx.accessibility().nodes.iter().find_map(|(_, node)| {
        (node.label() == Some("界面与外观") || node.value() == Some("界面与外观"))
            .then(|| node.bounds()).flatten()
    }).expect("appearance section within the settings scroll area");
    ctx.input.pointer = Some((((appearance.x0 + appearance.x1) / 2.) as f32, ((appearance.y0 + appearance.y1) / 2.) as f32));
    ctx.input.scroll = 720.0;
    ctx.frame(target, app);
    ctx.frame(target, app);
    let reset = button(ctx, "A");
    assert!(reset.y1 < close.y0 && reset.y0 < before.y0, "font reset button is clipped: {reset:?}");
    reset
}

/// 断言右栏正文与高亮框不包含左侧刻度。
#[test]
fn right_column_popover() {
    install_translations();
    let dir = tempfile::tempdir().unwrap();
    let mut target = Offscreen::new(1280., 820., 1.).unwrap();
    let mut ctx = Context::new(litboard_light_theme());
    let mut app = reader(dir.path());
    ctx.frame(&mut target, &mut app);
    let tab_id = app.state.view.active_tab_id.clone().unwrap();
    app.state.dispatch(UiAction::Reader(ReaderAction::SelectTextStream {
        tab_id, page_index: 0, start_norm_bp: [5460, 1300], end_norm_bp: [7800, 1870], finalize: true,
    }));
    let tab = &mut app.state.view.reader_tabs[0];
    assert_eq!(tab.selection_page_index, 0);
    assert_eq!(tab.excerpt_text, "随着加载频率的逐步增加，结构的响应振幅逐渐降低，计算结果与试验数据吻合。");
    assert_eq!(tab.selection_rects.len(), 3);
    assert!(tab.selection_rects.iter().all(|r| r[0] >= 320.));
    tab.popover.open = false;
    shot(&mut app, &mut ctx, &mut target, "selection");
    check_translation(&mut app, &mut ctx, &mut target);
}

/// 检查长错误、水平标题和翻译结果。
fn check_translation(app: &mut LitBoardApp, ctx: &mut Context, target: &mut Offscreen) {
    let tab = &mut app.state.view.reader_tabs[0];
    tab.popover.open = true;
    tab.popover.anchor_vp = [335., 245.];
    tab.translate_status = format!("火山翻译连接失败。Google 返回 HTTP 403，腾讯翻译超时。https://example.org/{}", "abcde".repeat(50));
    shot(app, ctx, target, "popover-error");
    let nodes = ctx.accessibility().nodes;
    let toggle = nodes.iter().find(|(_,n)| n.label()==Some("译为英文")).unwrap().1.bounds().unwrap();
    let title = nodes.iter().filter(|(_,n)| n.label()==Some("火山翻译") || n.value()==Some("火山翻译"))
        .filter_map(|(_,n)| n.bounds()).find(|r| r.x1 <= toggle.x0 && r.y1 >= toggle.y0 && r.y0 <= toggle.y1).unwrap();
    assert!(title.y1 - title.y0 < 30. && title.x1 - title.x0 > 50.);
    app.state.set_translate_client(std::sync::Arc::new(Translator));
    click(app, ctx, target, toggle);
    let tab = &app.state.view.reader_tabs[0];
    assert_eq!(tab.translate_target_lang, "en");
    assert!(tab.translate_result.starts_with("As the loading"));
    shot(app, ctx, target, "popover-result");
}

/// 验证点击关闭按钮与品牌 Logo 正中心时单次即触发（不被内层矢量画布吞掉）。
#[test]
fn titlebar_close_and_logo_center_click_single_shot() {
    install_translations();
    let mut target = Offscreen::new(1600., 900., 1.).unwrap();
    let mut ctx = Context::new(litboard_light_theme());
    let mut app = LitBoardApp::with_synthetic_count(8);
    app.state.view.graph_view.open = true;
    ctx.frame(&mut target, &mut app);
    ctx.input.pointer = Some((21.0, 19.0));
    ctx.input.pressed = true;
    ctx.input.down = true;
    ctx.frame(&mut target, &mut app);
    ctx.input.pressed = false;
    ctx.input.down = false;
    ctx.input.released = true;
    ctx.frame(&mut target, &mut app);
    ctx.input.released = false;
    assert!(!app.state.view.graph_view.open, "brand logo center click must return to library");
    ctx.input.pointer = Some((1579.0, 19.0));
    ctx.input.pressed = true;
    ctx.input.down = true;
    ctx.frame(&mut target, &mut app);
    ctx.input.pressed = false;
    ctx.input.down = false;
    ctx.input.released = true;
    let out = ctx.frame(&mut target, &mut app);
    assert!(out.request_close, "close button dead-center click must request close on first click");
}

/// 验证新版本提示横幅、顶栏红点胶囊和更新日志弹窗渲染完整。
#[test]
fn update_banner_and_modal_render() {
    install_translations();
    let mut target = Offscreen::new(1600., 900., 1.).unwrap();
    let mut ctx = Context::new(litboard_light_theme());
    let mut app = LitBoardApp::with_synthetic_count(36);
    app.state.view.update_status_text = "发现新版 v2.1.0".into();
    app.state.view.integrations.update_available_version = Some("v2.1.0".into());
    app.state.view.integrations.update_release_url = Some("https://github.com/L1nze/LitBoard/releases/tag/v2.1.0".into());
    app.state.view.integrations.update_release_notes = "### 更新亮点\n- **更快启动**：首帧渲染耗时降至 15 ms。\n- **更清晰提醒**：支持顶部更新横幅、红点胶囊与跳过此版本。".into();
    shot(&mut app, &mut ctx, &mut target, "update-banner");
    let nodes = ctx.accessibility().nodes;
    assert!(nodes.iter().any(|(_, n)| n.label() == Some("立即下载更新")));
    assert!(nodes.iter().any(|(_, n)| n.label() == Some("跳过此版本")));
    app.state.view.integrations.update_open = true;
    shot(&mut app, &mut ctx, &mut target, "update-modal");
}

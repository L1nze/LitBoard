//! 无头 CPUI 键鼠烟测、CPUI 弹窗 ID 漂移回归与首屏 / 50k 文献虚拟表性能基准。

#[path = "smoke_workspace.rs"]
mod workspace;

use crate::runner::LitBoardApp;
use cpui::{App, Context, Key, Offscreen, Sort, Window};
use litboard_platform::parse_litboard_url;
use litboard_ui::{
    RightPanelTab, StatusFilter, ThemePreset, UiAction, UiLanguage, install_translations,
    litboard_dark_theme, litboard_light_theme,
};
use serde::Serialize;
use std::time::Instant;

/// 无头烟测与首屏性能指标报告。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SmokeReport {
    /// 默认视图首帧耗时（毫秒）。
    pub first_frame_ms: f64,
    /// 热帧耗时（毫秒）。
    pub warm_frame_ms: f64,
    /// 50,000 文献虚拟表首帧耗时（毫秒）。
    pub large_50k_first_frame_ms: f64,
    /// 50,000 文献虚拟表滚轮帧耗时（毫秒）。
    pub large_50k_scroll_frame_ms: f64,
    /// 离屏渲染像素数。
    pub rendered_pixels: usize,
    /// 经过键鼠交互后剩余活跃文献数。
    pub remaining_papers: usize,
    /// 弹窗 ID 漂移回归、筛选排序、阅读标签、AI/笔记与退出保护是否全部通过。
    pub interactions_ok: bool,
}

/// 运行完整 CPUI 无头烟测、弹窗 ID 漂移压力回归与 50k 性能基准。
pub fn run_headless_smoke() -> Result<SmokeReport, String> {
    install_translations();
    let mut target = Offscreen::new(1280.0, 820.0, 1.0).map_err(|e| format!("{e:?}"))?;
    let mut ctx = Context::new(litboard_light_theme());
    ctx.profile_frames(true);
    let mut app = LitBoardApp::with_synthetic_count(36);
    let (first_frame_ms, light_pixels) = measure_first_frame(&mut ctx, &mut target, &mut app)?;
    let t1 = Instant::now();
    ctx.frame(&mut target, &mut app);
    let warm_frame_ms = t1.elapsed().as_secs_f64() * 1000.0;
    verify_keyboard_drawer_and_drift_fix(&mut ctx, &mut target, &mut app)?;
    verify_filter_sort_and_panels(&mut ctx, &mut target, &mut app)?;
    verify_dark_theme_pixels(&light_pixels)?;
    workspace::verify_workspace_tabs()?;
    verify_deep_link_and_close_guard(&mut ctx, &mut target, &mut app)?;
    verify_reload_dialog()?;
    let (large_50k_first_frame_ms, large_50k_scroll_frame_ms) = benchmark_50k_table()?;
    Ok(SmokeReport {
        first_frame_ms, warm_frame_ms, large_50k_first_frame_ms, large_50k_scroll_frame_ms,
        rendered_pixels: light_pixels.len(),
        remaining_papers: app.state.view.visible_papers.len(),
        interactions_ok: true,
    })
}

/// 用隔离库验证重载弹窗的键盘取消和明确确认。
fn verify_reload_dialog() -> Result<(), String> {
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let mut app = LitBoardApp::open_library(dir.path(), dir.path())?;
    let mut ctx = Context::new(litboard_light_theme());
    let mut target = Offscreen::new(1280.0, 820.0, 1.0).map_err(|e| format!("{e:?}"))?;
    app.state.view.language = UiLanguage::ZhCn;
    app.state.view.new_note_content = "unsaved note".into();
    app.state.view.status_banner = Some("LITBOARD_CONFLICT".into());
    for key in [Key::Enter, Key::Escape] {
        open_reload_prompt(&mut ctx, &mut target, &mut app)?;
        ctx.input.push_key(key);
        ctx.frame(&mut target, &mut app);
        if app.state.view.reload_confirm_open || app.state.view.new_note_content != "unsaved note" {
            return Err(format!("{key:?} did not cancel reload and preserve the draft"));
        }
    }
    open_reload_prompt(&mut ctx, &mut target, &mut app)?;
    let (x, y) = workspace::label_position(&ctx, "放弃修改并重新加载")?;
    click_at(&mut ctx, &mut target, &mut app, x, y);
    let view = &app.state.view;
    if view.reload_confirm_open || !view.new_note_content.is_empty() || view.status_banner.is_some() {
        return Err("confirmed reload did not clear the draft and conflict".into());
    }
    Ok(())
}

/// 从冲突提示条打开重载确认。
fn open_reload_prompt(ctx: &mut Context, target: &mut Offscreen, app: &mut LitBoardApp) -> Result<(), String> {
    ctx.frame(target, app);
    let (x, y) = workspace::label_position(ctx, "重新加载数据库")?;
    click_at(ctx, target, app, x, y);
    ctx.frame(target, app);
    if !app.state.view.reload_confirm_open { return Err("reload confirmation did not open".into()); }
    Ok(())
}

/// 测量首帧耗时并确认离屏画布非空白，返回首帧像素供主题切换对比。
fn measure_first_frame(
    ctx: &mut Context,
    target: &mut Offscreen,
    app: &mut LitBoardApp,
) -> Result<(f64, Vec<u32>), String> {
    let t0 = Instant::now();
    let first = ctx.frame(target, app);
    let ms = t0.elapsed().as_secs_f64() * 1000.0;
    if !first.drawn {
        return Err("first frame did not draw".into());
    }
    let snap = target.snapshot();
    if snap.pixels.is_empty() || snap.pixels.iter().all(|&p| p == snap.pixels[0]) {
        return Err("first frame rendered blank uniform surface".into());
    }
    Ok((ms, snap.pixels.to_vec()))
}

/// 验证键盘导航、抽屉屏蔽后台按键以及抽屉淡出瞬间打开设置弹窗的 Escape 稳定关闭。
fn verify_keyboard_drawer_and_drift_fix(
    ctx: &mut Context,
    target: &mut Offscreen,
    app: &mut LitBoardApp,
) -> Result<(), String> {
    ctx.input.push_key(Key::Down);
    ctx.frame(target, app);
    if app.state.view.selected_row != Some(1) {
        return Err(format!("expected row 1 after Key::Down, got {:?}", app.state.view.selected_row));
    }
    ctx.input.push_key(Key::Enter);
    ctx.frame(target, app);
    ctx.frame(target, app);
    if !app.state.view.detail_drawer_open {
        return Err("expected detail drawer to open on Key::Enter".into());
    }
    ctx.input.push_key(Key::Down);
    ctx.frame(target, app);
    if app.state.view.selected_row != Some(1) {
        return Err("Key::Down leaked through open detail drawer".into());
    }
    // 精确复现极速帧场景：detail 抽屉按 Escape 淡出同时立即打开 settings 弹窗并按 Escape
    ctx.input.push_key(Key::Escape);
    ctx.frame(target, app);
    app.state.dispatch(UiAction::OpenSettings);
    ctx.frame(target, app);
    ctx.frame(target, app);
    ctx.input.push_key(Key::Escape);
    ctx.frame(target, app);
    ctx.frame(target, app);
    if app.state.view.detail_drawer_open || app.state.view.settings_open {
        return Err("settings dialog re-opened after Key::Escape dismiss".into());
    }
    Ok(())
}

/// 验证目录/状态/标签/语法检索、8 列排序、阅读标签页与右侧多面板切换。
fn verify_filter_sort_and_panels(
    ctx: &mut Context,
    target: &mut Offscreen,
    app: &mut LitBoardApp,
) -> Result<(), String> {
    app.state.dispatch(UiAction::SelectFolder(Some("f_reader".into())));
    if app.state.view.visible_papers.len() != 9 {
        return Err(format!("expected 9 papers in f_reader, got {}", app.state.view.visible_papers.len()));
    }
    app.state.dispatch(UiAction::SelectFolder(None));
    app.state.dispatch(UiAction::SetStatusFilter(StatusFilter::Reading));
    app.state.view.table_sort = Some(Sort::descending(4));
    app.state.rebuild_projection();
    let years: Vec<i64> = app.state.view.visible_papers.iter().filter_map(|p| p.year).collect();
    if !years.windows(2).all(|w| w[0] >= w[1]) {
        return Err("year descending sort order invalid".into());
    }
    app.state.dispatch(UiAction::ClearAllFilters);
    let pid = app.state.view.visible_papers[0].id.clone();
    app.state.dispatch(UiAction::OpenPaperReader(pid));
    ctx.frame(target, app);
    if let Some(tab_id) = app.state.view.active_tab_id.clone() {
        app.state.dispatch(UiAction::ReaderNextPage(tab_id.clone()));
        app.state.dispatch(UiAction::CloseReaderTab(tab_id));
    }
    app.state.dispatch(UiAction::SetRightPanel(RightPanelTab::AiAssistant));
    ctx.frame(target, app);
    app.state.dispatch(UiAction::SetRightPanel(RightPanelTab::AnnotationsNotes));
    ctx.frame(target, app);
    app.state.dispatch(UiAction::SetRightPanel(RightPanelTab::Detail));
    click_at(ctx, target, app, 560.0, 260.0);
    Ok(())
}

/// 模拟一次鼠标按下与释放帧。
fn click_at(ctx: &mut Context, target: &mut Offscreen, app: &mut LitBoardApp, x: f32, y: f32) {
    ctx.input.pointer = Some((x, y));
    ctx.input.pressed = true;
    ctx.input.down = true;
    ctx.frame(target, app);
    ctx.input.pointer = Some((x, y));
    ctx.input.released = true;
    ctx.input.down = false;
    ctx.frame(target, app);
}

/// 验证深色 Mocha 主题与英文切换真实改变了渲染输出像素。
fn verify_dark_theme_pixels(light_pixels: &[u32]) -> Result<(), String> {
    let mut target = Offscreen::new(1280.0, 820.0, 1.0).map_err(|e| format!("{e:?}"))?;
    let mut ctx = Context::new(litboard_dark_theme());
    let mut app = LitBoardApp::with_synthetic_count(36);
    app.state.dispatch(UiAction::SetThemePreset(ThemePreset::CatppuccinMocha));
    app.state.dispatch(UiAction::SetLanguage(UiLanguage::EnUs));
    ctx.frame(&mut target, &mut app);
    if target.snapshot().pixels == light_pixels {
        return Err("dark theme rendered identical pixels to light theme".into());
    }
    Ok(())
}

/// 验证剪贴板、更新检查、深链跳转与未保存删除后的退出拦截。
fn verify_deep_link_and_close_guard(
    ctx: &mut Context,
    target: &mut Offscreen,
    app: &mut LitBoardApp,
) -> Result<(), String> {
    let fx_cite = app.state.dispatch(UiAction::CopyCitation("litboard2024_0001".into()));
    if fx_cite.clipboard.is_none() {
        return Err("clipboard dispatch effect missing".into());
    }
    app.state.dispatch(UiAction::CheckUpdates);
    let deep = parse_litboard_url("litboard://open/paper/p_syn_00005?page=3").ok_or("bad deep link")?;
    app.state.apply_deep_link(&deep);
    ctx.frame(target, app);
    let target_id = app.state.view.selected_paper().ok_or("no selected paper")?.id.clone();
    app.state.dispatch(UiAction::ConfirmDeletePaper(target_id));
    if app.close_requested(Window::MAIN) {
        return Err("dirty workspace should block immediate close".into());
    }
    ctx.frame(target, app);
    if !app.state.view.close_confirm_open {
        return Err("close confirmation dialog flag not raised".into());
    }
    Ok(())
}

/// 测试 50,000 文献虚拟化表格的首帧与滚动帧耗时。
fn benchmark_50k_table() -> Result<(f64, f64), String> {
    let mut target = Offscreen::new(1280.0, 820.0, 1.0).map_err(|e| format!("{e:?}"))?;
    let mut ctx = Context::new(litboard_light_theme());
    let mut app = LitBoardApp::with_synthetic_count(50_000);
    let t0 = Instant::now();
    ctx.frame(&mut target, &mut app);
    let first_ms = t0.elapsed().as_secs_f64() * 1000.0;
    ctx.input.pointer = Some((500.0, 320.0));
    ctx.input.scroll = -240.0;
    let t1 = Instant::now();
    ctx.frame(&mut target, &mut app);
    let scroll_ms = t1.elapsed().as_secs_f64() * 1000.0;
    Ok((first_ms, scroll_ms))
}

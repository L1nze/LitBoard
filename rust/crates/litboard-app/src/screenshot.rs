//! 离屏渲染 1280×820 视觉自检截图导出器（亮色、暗色与 AI/面板切换视图）。

use crate::runner::LitBoardApp;
use cpui::{Context, Offscreen};
use litboard_ui::{
    RightPanelTab, ThemePreset, UiAction, install_translations, theme_for_preset,
};
use std::fs::{self, File};
use std::io::BufWriter;
use std::path::{Path, PathBuf};

/// 导出三张 1280×820 真实 CPUI 渲染截图，供协调者与人工视觉复核。
pub fn export_visual_screenshots(out_dir: &Path) -> Result<Vec<PathBuf>, String> {
    install_translations();
    fs::create_dir_all(out_dir).map_err(|e| format!("create dir failed: {e}"))?;
    let mut written = Vec::new();

    let light_path = out_dir.join("litboard-ui-light.png");
    render_preset_screenshot(&light_path, ThemePreset::AcademicSlate, |app| {
        app.state.dispatch(UiAction::SetRightPanel(RightPanelTab::Detail));
    })?;
    written.push(light_path);

    let dark_path = out_dir.join("litboard-ui-dark.png");
    render_preset_screenshot(&dark_path, ThemePreset::CatppuccinMocha, |app| {
        app.state.dispatch(UiAction::SetThemePreset(ThemePreset::CatppuccinMocha));
        app.state.dispatch(UiAction::SetRightPanel(RightPanelTab::Detail));
    })?;
    written.push(dark_path);

    let panels_path = out_dir.join("litboard-ui-panels.png");
    render_preset_screenshot(&panels_path, ThemePreset::WarmEditorial, |app| {
        app.state.dispatch(UiAction::SetThemePreset(ThemePreset::WarmEditorial));
        app.state.dispatch(UiAction::SetRightPanel(RightPanelTab::AiAssistant));
        app.state.dispatch(UiAction::SendAgentPrompt("请总结当前文献的核心架构优势".into()));
    })?;
    written.push(panels_path);

    Ok(written)
}

/// 在 1280×820 离屏画布渲染两帧（确保图表尺寸稳定）并编码写入 PNG。
fn render_preset_screenshot(
    out_path: &Path,
    preset: ThemePreset,
    setup: impl FnOnce(&mut LitBoardApp),
) -> Result<(), String> {
    let mut target = Offscreen::new(1280.0, 820.0, 1.0).map_err(|e| format!("{e:?}"))?;
    let mut ctx = Context::new(theme_for_preset(preset));
    let mut app = LitBoardApp::with_synthetic_count(36);
    setup(&mut app);
    ctx.frame(&mut target, &mut app);
    ctx.frame(&mut target, &mut app);
    let snap = target.snapshot();
    write_argb_png(out_path, snap.width, snap.height, &snap.pixels)
}

/// 将 CPUI 离屏快照的 `0xAARRGGBB` 像素切片编码为标准 RGBA8 PNG 文件。
fn write_argb_png(path: &Path, width: u32, height: u32, pixels: &[u32]) -> Result<(), String> {
    let file = File::create(path).map_err(|e| format!("create png failed: {e}"))?;
    let mut encoder = png::Encoder::new(BufWriter::new(file), width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().map_err(|e| format!("png header failed: {e}"))?;
    let mut rgba = Vec::with_capacity(pixels.len() * 4);
    for &p in pixels {
        rgba.push(((p >> 16) & 0xff) as u8);
        rgba.push(((p >> 8) & 0xff) as u8);
        rgba.push((p & 0xff) as u8);
        rgba.push(((p >> 24) & 0xff) as u8);
    }
    writer.write_image_data(&rgba).map_err(|e| format!("png write failed: {e}"))
}

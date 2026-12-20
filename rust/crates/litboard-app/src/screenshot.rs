//! 离屏渲染 1280×820 视觉自检截图导出器（亮色、暗色、右侧栏收起态与治理弹窗视图）。

use crate::runner::LitBoardApp;
use cpui::{Context, Offscreen};
use litboard_ui::{
    GovAction, QueryCondRow, QueryField, QueryJoin, ReaderAction, RightPanelTab, ThemePreset,
    UiAction, install_translations, theme_for_preset,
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
    render_preset_screenshot(&light_path, ThemePreset::LinearLight, |app| {
        app.state.dispatch(UiAction::SetRightPanel(RightPanelTab::Detail));
    })?;
    written.push(light_path);

    let dark_path = out_dir.join("litboard-ui-dark.png");
    render_preset_screenshot(&dark_path, ThemePreset::ObsidianDark, |app| {
        app.state.dispatch(UiAction::SetThemePreset(ThemePreset::ObsidianDark));
        app.state.dispatch(UiAction::SetRightPanel(RightPanelTab::Detail));
    })?;
    written.push(dark_path);

    let everforest_path = out_dir.join("litboard-ui-everforest.png");
    render_preset_screenshot(&everforest_path, ThemePreset::EverforestLight, |app| {
        app.state.dispatch(UiAction::SetThemePreset(ThemePreset::EverforestLight));
        app.state.dispatch(UiAction::SetRightPanel(RightPanelTab::AiAssistant));
        app.state.dispatch(UiAction::SendAgentPrompt("请总结当前文献的核心架构优势".into()));
    })?;
    written.push(everforest_path);

    let rose_dawn_path = out_dir.join("litboard-ui-rosepine-dawn.png");
    render_preset_screenshot(&rose_dawn_path, ThemePreset::RosePineDawn, |app| {
        app.state.dispatch(UiAction::SetThemePreset(ThemePreset::RosePineDawn));
        app.state.dispatch(UiAction::SetRightPanel(RightPanelTab::Detail));
    })?;
    written.push(rose_dawn_path);

    let rose_moon_path = out_dir.join("litboard-ui-rosepine-moon.png");
    render_preset_screenshot(&rose_moon_path, ThemePreset::RosePineMoon, |app| {
        app.state.dispatch(UiAction::SetThemePreset(ThemePreset::RosePineMoon));
        app.state.dispatch(UiAction::SetRightPanel(RightPanelTab::AiAssistant));
    })?;
    written.push(rose_moon_path);

    let collapsed_path = out_dir.join("litboard-ui-right-collapsed.png");
    render_preset_screenshot(&collapsed_path, ThemePreset::LinearLight, |app| {
        app.state.dispatch(UiAction::ToggleRightSidebar);
        if let Some(p0) = app.state.view.visible_papers.first().map(|p| p.id.clone()) {
            app.state.dispatch(UiAction::Governance(GovAction::ToggleCheckPaper(p0)));
        }
        if let Some(p1) = app.state.view.visible_papers.get(1).map(|p| p.id.clone()) {
            app.state.dispatch(UiAction::Governance(GovAction::ToggleCheckPaper(p1)));
        }
    })?;
    written.push(collapsed_path);

    let gov_path = out_dir.join("litboard-ui-governance.png");
    render_preset_screenshot(&gov_path, ThemePreset::LinearLight, |app| {
        app.state.view.gov.query_rows = vec![
            QueryCondRow { join: QueryJoin::And, field: QueryField::Year, op: ">=".into(), value: "2024".into() },
            QueryCondRow { join: QueryJoin::And, field: QueryField::Tag, op: "=".into(), value: "Rust".into() },
            QueryCondRow { join: QueryJoin::Not, field: QueryField::Missing, op: "=".into(), value: "doi".into() },
        ];
        app.state.view.gov.query_builder_open = true;
    })?;
    written.push(gov_path);

    let reader_path = out_dir.join("litboard-ui-reader.png");
    render_preset_screenshot(&reader_path, ThemePreset::AcademicSlate, |app| {
        if let Some(pid) = app.state.view.visible_papers.first().map(|p| p.id.clone()) {
            app.state.dispatch(UiAction::OpenPaperReader(pid));
            if let Some(tid) = app.state.view.active_tab_id.clone() {
                app.state.dispatch(UiAction::Reader(ReaderAction::CreateAnnotation {
                    tab_id: tid.clone(),
                    kind: "highlight".into(),
                    color_hex: 0xffd400,
                    text: "Pure Rust CPU-rendered workspace achieves 1.2ms virtual table scroll.".into(),
                    comment: "核心性能基准结论".into(),
                    write_back_pdf: false,
                }));
                if let Some(tab) = app.state.view.reader_tabs.iter_mut().find(|t| t.id == tid) {
                    tab.excerpt_text = "Pure Rust CPU-rendered workspace achieves 1.2ms virtual table scroll.".into();
                    tab.translate_result = "纯 Rust CPU 渲染工作台可实现 1.2 毫秒虚拟表格滚动。".into();
                    tab.translate_status = "翻译完成".into();
                    tab.ocr_status = "OCR 已识别 1 页并写入全文检索".into();
                }
            }
        }
    })?;
    written.push(reader_path);

    let cols_saved_path = out_dir.join("litboard-ui-columns-saved.png");
    render_preset_screenshot(&cols_saved_path, ThemePreset::AcademicSlate, |app| {
        app.state.dispatch(UiAction::Governance(GovAction::SaveCurrentSearch {
            name: "近两年 Rust".into(),
            query: "year>=2024 tag:Rust".into(),
        }));
        app.state.dispatch(UiAction::Governance(GovAction::SaveCurrentSearch {
            name: "缺 DOI 待补全".into(),
            query: "missing:doi".into(),
        }));
        app.state.view.gov.show_col_tags = true;
        app.state.view.gov.show_col_doi = true;
        app.state.view.gov.columns_open = true;
    })?;
    written.push(cols_saved_path);

    Ok(written)
}

/// 在 1280×820 离屏画布推进动画时间渲染稳态帧并编码写入 PNG。
fn render_preset_screenshot(
    out_path: &Path,
    preset: ThemePreset,
    setup: impl FnOnce(&mut LitBoardApp),
) -> Result<(), String> {
    let mut target = Offscreen::new(1280.0, 820.0, 1.0).map_err(|e| format!("{e:?}"))?;
    let mut ctx = Context::new(theme_for_preset(preset));
    let mut app = LitBoardApp::with_synthetic_count(36);
    setup(&mut app);
    let t0 = std::time::Instant::now();
    ctx.input.time = Some(t0);
    ctx.frame(&mut target, &mut app);
    ctx.input.time = Some(t0 + std::time::Duration::from_millis(600));
    ctx.frame(&mut target, &mut app);
    ctx.input.time = Some(t0 + std::time::Duration::from_millis(1200));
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

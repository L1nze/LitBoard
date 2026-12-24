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

/// 导出文献库和阅读区的离屏截图。
pub fn export_visual_screenshots(out_dir: &Path) -> Result<Vec<PathBuf>, String> {
    install_translations();
    fs::create_dir_all(out_dir).map_err(|e| format!("create dir failed: {e}"))?;
    let mut written = Vec::new();
    for (name, preset, setup) in screenshot_views() {
        let path = out_dir.join(name);
        render_preset_screenshot(&path, preset, setup)?;
        written.push(path);
    }
    Ok(written)
}

type ScreenshotView = (&'static str, ThemePreset, fn(&mut LitBoardApp));

/// 列出截图的主题和内容入口。
fn screenshot_views() -> [ScreenshotView; 9] {
    [
        ("litboard-ui-light.png", ThemePreset::DEFAULT_LIGHT, show_details),
        ("litboard-ui-dark.png", ThemePreset::ObsidianDark, show_details),
        ("litboard-ui-everforest.png", ThemePreset::EverforestLight, show_ask),
        ("litboard-ui-rosepine-dawn.png", ThemePreset::RosePineDawn, show_details),
        ("litboard-ui-rosepine-moon.png", ThemePreset::RosePineMoon, show_assistant),
        ("litboard-ui-right-collapsed.png", ThemePreset::DEFAULT_LIGHT, show_right_collapsed),
        ("litboard-ui-governance.png", ThemePreset::DEFAULT_LIGHT, show_query),
        ("litboard-ui-reader.png", ThemePreset::AcademicSlate, show_reader),
        ("litboard-ui-columns-saved.png", ThemePreset::AcademicSlate, show_saved_columns),
    ]
}

/// 显示文献详情。
fn show_details(app: &mut LitBoardApp) {
    app.state.dispatch(UiAction::SetRightPanel(RightPanelTab::Detail));
}

/// 显示助手面板。
fn show_assistant(app: &mut LitBoardApp) {
    app.state.dispatch(UiAction::SetRightPanel(RightPanelTab::AiAssistant));
}

/// 显示助手面板中的示例问题。
fn show_ask(app: &mut LitBoardApp) {
    show_assistant(app);
    app.state.dispatch(UiAction::SendAgentPrompt("请总结当前文献的核心架构优势".into()));
}

/// 收起右栏并选中两篇文献。
fn show_right_collapsed(app: &mut LitBoardApp) {
    app.state.dispatch(UiAction::ToggleRightSidebar);
    for index in 0..2 {
        if let Some(id) = app.state.view.visible_papers.get(index).map(|paper| paper.id.clone()) {
            app.state.dispatch(UiAction::Governance(GovAction::ToggleCheckPaper(id)));
        }
    }
}

/// 展示高级检索条件。
fn show_query(app: &mut LitBoardApp) {
    app.state.view.gov.query_rows = vec![
        QueryCondRow { join: QueryJoin::And, field: QueryField::Year, op: ">=".into(), value: "2024".into() },
        QueryCondRow { join: QueryJoin::And, field: QueryField::Tag, op: "=".into(), value: "Rust".into() },
        QueryCondRow { join: QueryJoin::Not, field: QueryField::Missing, op: "=".into(), value: "doi".into() },
    ];
    app.state.view.gov.query_builder_open = true;
}

/// 显示 PDF 批注和翻译结果。
fn show_reader(app: &mut LitBoardApp) {
    let Some(pid) = app.state.view.visible_papers.first().map(|p| p.id.clone()) else { return };
    app.state.dispatch(UiAction::OpenPaperReader(pid));
    let Some(tid) = app.state.view.active_tab_id.clone() else { return };
    let excerpt = "Pure Rust CPU-rendered workspace achieves 1.2ms virtual table scroll.";
    app.state.dispatch(UiAction::Reader(ReaderAction::CreateAnnotation {
        tab_id: tid.clone(), kind: "highlight".into(), color_hex: 0xffd400, text: excerpt.into(),
        comment: "核心性能基准结论".into(), write_back_pdf: false,
    }));
    if let Some(tab) = app.state.view.reader_tabs.iter_mut().find(|t| t.id == tid) {
        tab.excerpt_text = excerpt.into();
        tab.translate_result = "纯 Rust CPU 渲染工作台可实现 1.2 毫秒虚拟表格滚动。".into();
        tab.translate_status = "翻译完成".into();
        tab.ocr_status = "OCR 已识别 1 页并写入全文检索".into();
    }
}

/// 显示已保存检索及列设置。
fn show_saved_columns(app: &mut LitBoardApp) {
    for (name, query) in [("近两年 Rust", "year>=2024 tag:Rust"), ("缺 DOI 待补全", "missing:doi")] {
        app.state.dispatch(UiAction::Governance(GovAction::SaveCurrentSearch { name: name.into(), query: query.into() }));
    }
    app.state.view.gov.show_col_tags = true;
    app.state.view.gov.show_col_doi = true;
    app.state.view.gov.columns_open = true;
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
    app.state.dispatch(UiAction::SetThemePreset(preset));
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
pub(crate) fn write_argb_png(path: &Path, width: u32, height: u32, pixels: &[u32]) -> Result<(), String> {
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

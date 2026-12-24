//! 渲染设置长页，验证滚动后的翻译配置和 Zotero 预览。
use cpui::{Context, Offscreen};
use litboard_ui::{SettingsTab, settings_state::{ZoteroPreviewView, ZoteroReportRow, ZoteroReportView}};
use std::{fs, path::Path};

/// 离屏滚动弹窗并写出 PNG。
fn render_scrolled_dialog_png(out_path: &Path, scroll_y: f32, setup: impl FnOnce(&mut litboard_app::LitBoardApp)) {
    litboard_ui::install_translations();
    if let Some(p) = out_path.parent() { fs::create_dir_all(p).expect("dir"); }
    let mut target = Offscreen::new(1280.0, 820.0, 1.0).expect("offscreen");
    let mut app = litboard_app::LitBoardApp::with_synthetic_count(24);
    setup(&mut app);
    let mut theme = litboard_ui::theme_for_preset(app.state.view.theme_preset);
    theme.motion = 0.0;
    let mut ctx = Context::new(theme);
    ctx.frame(&mut target, &mut app);
    ctx.input.pointer = Some((640.0, 420.0));
    ctx.input.scroll = scroll_y;
    ctx.frame(&mut target, &mut app);
    ctx.input.scroll = 0.0;
    ctx.frame(&mut target, &mut app);
    let snap = target.snapshot();
    let mut enc = png::Encoder::new(std::io::BufWriter::new(fs::File::create(out_path).expect("png")), snap.width, snap.height);
    enc.set_color(png::ColorType::Rgba); enc.set_depth(png::BitDepth::Eight);
    let rgba: Vec<u8> = snap.pixels.iter().flat_map(|&p| [((p >> 16) & 0xff) as u8, ((p >> 8) & 0xff) as u8, (p & 0xff) as u8, ((p >> 24) & 0xff) as u8]).collect();
    enc.write_header().expect("hdr").write_image_data(&rgba).expect("png");
}

/// 输出翻译和导入设置截图。
pub(super) fn render_settings(out: &Path) {
    render_scrolled_dialog_png(&out.join("p2b-settings-translator-dynamic.png"), 420.0, |app| {
        app.state.view.settings_open = true; app.state.view.settings.active_tab = SettingsTab::Integrations;
        app.state.view.settings.translator_provider = "aliyun".into();
    });
    render_scrolled_dialog_png(&out.join("p2b-settings-zotero-preview.png"), 380.0, |app| {
        app.state.view.settings_open = true; app.state.view.settings.active_tab = SettingsTab::Storage;
        app.state.view.settings.zotero_dir = "C:\\Users\\Demo\\Zotero".into();
        app.state.view.settings.zotero_preview = Some(ZoteroPreviewView {
            source_dir: app.state.view.settings.zotero_dir.clone(),
            new_count: 14, dup_count: 3, att_count: 11, folder_count: 4, note_count: 6,
            missing_count: 2, issue_count: 1,
            sample_titles: vec!["Attention Is All You Need".into(), "Deep Residual Learning".into()],
            import_tags: true, import_folders: true, import_notes: true,
        });
    });
    render_scrolled_dialog_png(&out.join("p2b-settings-zotero-report.png"), -500.0, |app| {
        app.state.view.settings_open = true;
        app.state.view.settings.active_tab = SettingsTab::Storage;
        app.state.view.settings.zotero_report_open = true;
        app.state.view.settings.zotero_report = Some(ZoteroReportView {
            operation: "local-import".into(), status: "partial".into(),
            counts: vec![("papersAdded".into(), 1), ("missing".into(), 1), ("unconverted".into(), 1)],
            rows: vec![ZoteroReportRow { category: "missing".into(), entity: "attachment".into(), key: "ATTDEMO1".into(), parent_key: "PAPER001".into(), detail: "sample.pdf：源文件不存在或尚未下载".into() },
                ZoteroReportRow { category: "unconverted".into(), entity: "paper".into(), key: "PAPER001".into(), parent_key: String::new(), detail: "date：无法识别有效年份".into() }],
        });
    });
}

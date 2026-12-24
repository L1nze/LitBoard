//! 用长题名和真实合成 PDF 验证右侧详情布局。

use super::{AppSettings, Desktop, LitBoardApp, Rect, Role, ThemePreset, install_translations, save_settings_atomic};
use cpui::Key;
use litboard_app::build_synthetic_workspace;
use litboard_library::WorkspaceService;
use litboard_pdf_sys::{SamplePageSpec, build_sample_pdf};
use litboard_types::PaperId;
use litboard_ui::{UiAction, UiLanguage};
use std::path::Path;

#[path = "sections.rs"]
mod sections;

const DOI: &str = "10.1234/very-long-publication.identifier.sidebar.layout-2026.1234567890";
const LONG_TITLE: &str = "用于右侧面板回归的离线研究：跨栏可读性、长字段布局和附件操作稳定性 / Accessible Long Article Title for the Detail Panel at Large Font Sizes";
const FILE_NAME: &str = "research-supplement-with-a-very-long-file-name-for-detail-panel-layout.pdf";

/// 在隔离库写入合成题录和临时 PDF。
fn seed_detail(dir: &Path, long: bool) -> PaperId {
    let mut workspace = build_synthetic_workspace(8);
    let paper = &mut workspace.papers[0];
    if long {
        paper.title = LONG_TITLE.into();
        paper.doi = DOI.into();
        paper.url = "https://example.org/article/detail-layout".into();
        paper.abstract_text = "这段合成摘要用于验证窄栏正文换行。Synthetic abstract for the layout test. ".repeat(4);
        let files = dir.join("local-source-papers").join("primary-research-collection").join("journal-articles-and-appendices");
        std::fs::create_dir_all(&files).unwrap();
        let path = files.join(FILE_NAME);
        let page = SamplePageSpec::new(595.0, 842.0, &["Synthetic paper for the detail panel"]);
        std::fs::write(&path, build_sample_pdf("Detail panel fixture", &[page], &[])).unwrap();
        paper.attachments = vec![serde_json::from_value(serde_json::json!({
            "id":"detail-pdf", "path":path, "kind":"pdf", "fileName":FILE_NAME
        })).unwrap()];
    }
    let id = paper.id.clone();
    WorkspaceService::open(dir, dir).unwrap().replace_all(workspace).unwrap();
    id
}

/// 用指定真实桌面偏好打开这一篇合成文献。
fn detail_window(preset: ThemePreset, language: UiLanguage, scale: u16, size: (f32, f32), long: bool)
    -> (tempfile::TempDir, Desktop)
{
    install_translations();
    let dir = tempfile::tempdir().unwrap();
    let id = seed_detail(dir.path(), long);
    let settings = AppSettings {
        theme_preset: preset.theme_id().into(),
        appearance: if preset.is_dark() { "dark" } else { "light" }.into(),
        language: language.tag().into(), font_scale_pct: scale, ..AppSettings::default()
    };
    save_settings_atomic(dir.path(), &settings).unwrap();
    let mut app = LitBoardApp::open_library(dir.path(), dir.path()).unwrap();
    app.state.dispatch(UiAction::SelectPaper(Some(id)));
    let desk = Desktop::with_app(app, size, preset.is_dark());
    (dir, desk)
}

impl Desktop {
    /// 在右侧视口定位可见文本或可操作控件。
    fn detail_bounds(&self, text: &str, button: bool) -> Rect {
        self.ctx.accessibility().nodes.iter().map(|(_, node)| node)
            .filter(|node| !button || node.role() == Role::Button)
            .filter(|node| [node.value(), node.label(), node.description()].into_iter()
                .flatten().any(|label| label == text))
            .filter_map(|node| node.bounds()).find(|rect| rect.x0 > f64::from(self.size.0) / 2.0
                && rect.x1 <= f64::from(self.size.0) - 28.0 && rect.y0 >= 39.0
                && rect.y1 <= f64::from(self.size.1) && rect.width() > 0.0 && rect.height() > 0.0)
            .unwrap_or_else(|| panic!("missing or clipped right detail {text} at {:?}", self.size))
    }

    /// 将详情滚动区移到可见的下半段。
    fn scroll_detail_down(&mut self) {
        self.ctx.input.pointer = Some((self.size.0 - 130.0, self.size.1 * 0.77));
        self.ctx.input.scroll = 860.0;
        self.ctx.frame(&mut self.target, &mut self.app);
        self.ctx.input.scroll = 0.0;
        self.render();
    }

    /// 附件标题应容纳实际字号下的完整英文。
    fn check_files_heading(&self) {
        let panel_left = self.detail_bounds("Journal rank", false).x0;
        let header = self.ctx.accessibility().nodes.iter().map(|(_, node)| node)
            .filter(|node| node.role() == Role::Button && node.label() == Some("Files") && node.is_expanded() == Some(true))
            .filter_map(|node| node.bounds()).find(|rect| rect.x0 >= panel_left - 1.0
                && rect.y0 >= 39.0 && rect.y1 <= f64::from(self.size.1)).expect("visible Files heading");
        let measured = f64::from(self.app.files_heading_width);
        let disclosure_chrome = 32.0; // 原生标题两侧内边距、箭头和间隔。
        assert!(measured > 0.0 && header.width() + 1.0 >= measured + disclosure_chrome,
            "Files heading clips: {header:?} too narrow for {measured}px of text");
    }
}

/// 记录同类示例数据的浅绿详情界面。
#[test]
fn detail_sample_layout_in_everforest() {
    let (_dir, mut desk) = detail_window(ThemePreset::EverforestLight, UiLanguage::ZhCn, 100, (1600.0, 900.0), false);
    desk.capture("detail/1600-zh-everforest-sample");
    desk.detail_bounds("复制标题", true);
    desk.detail_bounds("复制 DOI", true);
    desk.detail_bounds("补全", true);
    desk.scroll_detail_down();
    desk.detail_bounds("管理归类", true);
    desk.detail_bounds("阅读笔记", false);
    desk.capture("detail/1600-zh-everforest-sample-lower");
}

/// 深色及窄窗放大后保留长字段、附件和笔记。
#[test]
fn long_detail_layout_and_controls_remain_available() {
    for (preset, lang, scale, size, label) in [
        (ThemePreset::ObsidianDark, UiLanguage::ZhCn, 100, (1600.0, 900.0), "1600-zh-dark"),
        (ThemePreset::EverforestLight, UiLanguage::EnUs, 125, (1120.0, 820.0), "1120-en-everforest-125"),
    ] {
        let (_dir, mut desk) = detail_window(preset, lang, scale, size, true);
        desk.capture(&format!("detail/{label}-long"));
        if lang == UiLanguage::EnUs { desk.check_files_heading(); }
        check_upper_detail(&mut desk, lang);
        desk.scroll_detail_down();
        let (folders, notes) = if lang == UiLanguage::ZhCn {
            ("管理归类", "阅读笔记")
        } else { ("Manage folders", "Notes") };
        desk.detail_bounds(folders, true);
        desk.detail_bounds(notes, false);
        desk.capture(&format!("detail/{label}-lower"));
    }
}

/// 核对题名和 DOI 复制、外链、评分及补全入口。
fn check_upper_detail(desk: &mut Desktop, lang: UiLanguage) {
    let names = if lang == UiLanguage::ZhCn {
        ["复制标题", "复制 DOI", "原始链接", "补全", "期刊分区", "评分", "设为 4 星", "强制重查本篇…"]
    } else {
        ["Copy title", "Copy DOI", "Source", "Enrich", "Journal rank", "Rating", "Rate 4 ★", "Force metadata refresh…"]
    };
    assert_eq!(desk.click_capture(desk.detail_bounds(names[0], true)).as_deref(), Some(LONG_TITLE));
    assert_eq!(desk.click_capture(desk.detail_bounds(names[1], true)).as_deref(), Some(DOI));
    desk.detail_bounds(names[2], true);
    desk.detail_bounds(names[4], false);
    desk.detail_bounds(names[5], false);
    desk.click(desk.detail_bounds(names[6], true));
    assert_eq!(desk.app.inner.state.view.selected_paper().unwrap().rating, 4);
    desk.click(desk.detail_bounds(names[3], true));
    desk.click(desk.bounds(names[7]));
    let view = &desk.app.inner.state.view;
    let review = view.gov.paper_batch_review.as_ref().unwrap();
    assert_eq!(review.ids.as_slice(), std::slice::from_ref(&view.selected_paper().unwrap().id));
    desk.ctx.input.push_key(Key::Escape);
    desk.render();
}

//! P1 端到端集成测试：附件展开子行、全文命中页徽标、归入文件夹、批注 CRUD/标签/内嵌笔记与离屏视觉截图。

use cpui::{Bitmap, Context, Offscreen, Ui};
use litboard_app::{AppState, LitBoardApp};
use litboard_pdf_sys::{SamplePageSpec, build_sample_pdf};
use litboard_reader_core::ReaderDocument;
use litboard_reader_pdf::PdfDocument;
use litboard_ui::{
    OutlineNodeView, PageThumbView, PaperAttachmentView, ReaderAction, ReaderFindState,
    ReaderSidebarTab, ThemePreset, UiAction, UiPalette, UiViewState, install_translations,
    render_reader_find_bar, render_reader_left_sidebar, render_reader_workbench_with_notes,
    theme_for_preset,
};
use std::fs::{self, File};
use std::io::BufWriter;
use std::path::{Path, PathBuf};

/// 创建隔离于生产目录的临时测试目录。
fn temp_dir(tag: &str) -> PathBuf {
    let ns = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("litboard-p1-{tag}-{ns}"));
    fs::create_dir_all(&dir).expect("mkdir temp");
    dir
}

/// 写出含两页独立正文的真实样本 PDF 供全文索引、跳页与缩略图测试使用。
fn write_two_page_pdf(dir: &Path, name: &str) -> PathBuf {
    let bytes = build_sample_pdf(
        "P1 Parity Paper",
        &[
            SamplePageSpec::new(595.0, 842.0, &["Rust architecture overview", "Virtual table scroll"]),
            SamplePageSpec::new(595.0, 842.0, &["Quantum kernel benchmark", "Second page findings"]),
        ],
        &[("1. Architecture", 0), ("2. Benchmark", 1)],
    );
    let path = dir.join(name);
    fs::write(&path, bytes).expect("write pdf");
    path
}

/// 将 CPUI 离屏快照编码写入 PNG 供视觉自检。
fn save_snapshot_png(path: &Path, width: u32, height: u32, pixels: &[u32]) {
    let file = File::create(path).expect("create png");
    let mut enc = png::Encoder::new(BufWriter::new(file), width, height);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut w = enc.write_header().expect("png header");
    let mut rgba = Vec::with_capacity(pixels.len() * 4);
    for &p in pixels {
        rgba.extend_from_slice(&[((p >> 16) & 0xff) as u8, ((p >> 8) & 0xff) as u8, (p & 0xff) as u8, ((p >> 24) & 0xff) as u8]);
    }
    w.write_image_data(&rgba).expect("png data");
}

#[test]
fn table_fulltext_page_badges_open_at_page_and_folder_toggle_persist() {
    let dir = temp_dir("ft-folder");
    let pdf_path = write_two_page_pdf(&dir, "p1_paper.pdf");
    let mut state = AppState::open_library(&dir, &dir).expect("open sqlite");
    state.import_local_files(&[pdf_path]);
    assert_eq!(state.view.visible_papers.len(), 1);
    let pid = state.view.visible_papers[0].id.clone();

    state.dispatch(UiAction::BuildPaperFulltext(pid.clone()));
    state.wait_for_background_jobs(std::time::Duration::from_secs(10));
    state.dispatch(UiAction::ToggleFulltextSearch);
    state.dispatch(UiAction::SearchChanged("Quantum".into()));
    assert_eq!(state.view.visible_papers.len(), 1);
    assert_eq!(state.view.visible_papers[0].fulltext_hit_pages, vec![2]);

    state.dispatch(UiAction::OpenPaperAtPage { paper_id: pid.clone(), page_index: 1 });
    let tab = state.view.reader_tabs.iter().find(|t| t.paper_id == pid).expect("reader tab opened");
    assert_eq!(tab.page_index, 1, "should jump directly to 0-based page 1 (page 2)");

    state.dispatch(UiAction::CreateFolder { name: "系统架构".into(), parent_id: String::new() });
    let fid = state.view.folders[0].id.clone();
    state.dispatch(UiAction::TogglePaperFolder(pid.clone(), fid.clone()));
    assert!(state.view.visible_papers[0].folder_ids.contains(&fid));
    drop(state);

    let reopened = AppState::open_library(&dir, &dir).expect("reopen sqlite");
    assert!(reopened.view.visible_papers[0].folder_ids.contains(&fid));
    drop(reopened);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn reader_workbench_annotation_crud_tags_batch_note_and_undo_persist() {
    let dir = temp_dir("workbench");
    let pdf_path = write_two_page_pdf(&dir, "wb_paper.pdf");
    let mut state = AppState::open_library(&dir, &dir).expect("open sqlite");
    state.import_local_files(&[pdf_path]);
    let pid = state.view.visible_papers[0].id.clone();
    state.dispatch(UiAction::OpenPaperReader(pid.clone()));
    let tid = state.view.active_tab_id.clone().expect("active tab");

    state.dispatch(UiAction::Reader(ReaderAction::CreateAnnotation {
        tab_id: tid.clone(), kind: "highlight".into(), color_hex: 0xffd400,
        text: "Virtual table scroll".into(), comment: "初版评论".into(), write_back_pdf: false,
    }));
    state.dispatch(UiAction::Reader(ReaderAction::JumpToPage { tab_id: tid.clone(), page_1based: 2 }));
    state.dispatch(UiAction::Reader(ReaderAction::CreateAnnotation {
        tab_id: tid.clone(), kind: "underline".into(), color_hex: 0x60a5fa,
        text: "Quantum kernel benchmark".into(), comment: String::new(), write_back_pdf: false,
    }));
    assert_eq!(state.view.reader_tabs[0].annotations.len(), 2);
    let ann1 = state.view.reader_tabs[0].annotations[0].id.clone();
    let ann2 = state.view.reader_tabs[0].annotations[1].id.clone();
    assert_eq!(state.view.annotation_pages.get(&ann2), Some(&2));

    state.dispatch(UiAction::UpdateAnnotationComment { paper_id: pid.clone(), annotation_id: ann1.clone(), comment: "已修订评论".into() });
    assert_eq!(state.view.reader_tabs[0].annotations[0].comment, "已修订评论");

    state.dispatch(UiAction::AddAnnotationTag { paper_id: pid.clone(), annotation_id: ann1.clone(), tag: "核心结论".into() });
    state.dispatch(UiAction::AddAnnotationTag { paper_id: pid.clone(), annotation_id: ann1.clone(), tag: "待复现".into() });
    state.dispatch(UiAction::RemoveAnnotationTag { paper_id: pid.clone(), annotation_id: ann1.clone(), tag: "待复现".into() });
    assert_eq!(state.view.annotation_tags.get(&ann1), Some(&vec!["核心结论".to_owned()]));

    state.dispatch(UiAction::BatchAnnotationsToNote { paper_id: pid.clone(), annotation_ids: vec![ann1.clone(), ann2.clone()], target_note_id: None });
    assert_eq!(state.view.selected_paper_notes.len(), 1);
    let nid = state.view.selected_paper_notes[0].id.clone();
    assert!(state.view.selected_paper_notes[0].content.contains("Virtual table scroll"));
    assert!(state.view.selected_paper_notes[0].content.contains("#核心结论"));

    state.dispatch(UiAction::UpdateNoteContent { note_id: nid.clone(), content: "## 精炼笔记\n已持久化保存".into() });
    assert!(state.view.selected_paper_notes[0].content.contains("已持久化保存"));

    state.dispatch(UiAction::DeletePaperAnnotation { paper_id: pid.clone(), annotation_id: ann2.clone() });
    assert_eq!(state.view.reader_tabs[0].annotations.len(), 1);
    state.dispatch(UiAction::Undo);
    assert_eq!(state.view.reader_tabs[0].annotations.len(), 2, "undo should restore deleted annotation");
    drop(state);

    let reopened = AppState::open_library(&dir, &dir).expect("reopen sqlite");
    assert_eq!(reopened.view.visible_papers[0].annotations.len(), 2);
    assert_eq!(reopened.view.annotation_tags.get(&ann1), Some(&vec!["核心结论".to_owned()]));
    assert!(reopened.view.selected_paper_notes[0].content.contains("已持久化保存"));
    drop(reopened);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn offscreen_visual_screenshots_cover_all_p1_ui_deliverables() {
    install_translations();
    let out_dir = std::env::temp_dir().join("litboard-p1-screenshots");
    fs::create_dir_all(&out_dir).expect("mkdir screenshots");

    render_table_expanded_and_ft_screenshot(&out_dir.join("p1-table-expanded-ft.png"));
    render_folder_submenu_screenshot(&out_dir.join("p1-table-folder-submenu.png"));
    render_workbench_notes_screenshot(&out_dir.join("p1-reader-workbench-notes.png"));
    render_sidebar_outline_find_screenshot(&out_dir.join("p1-reader-sidebar-find.png"));
}

/// 渲染文献表展开附件子行与全文命中页徽标截图。
fn render_table_expanded_and_ft_screenshot(path: &Path) {
    let mut target = Offscreen::new(1280.0, 820.0, 1.0).expect("offscreen");
    let mut ctx = Context::new(theme_for_preset(ThemePreset::LinearLight));
    let mut app = LitBoardApp::with_synthetic_count(18);
    let first_id = app.state.view.visible_papers[1].id.clone();
    app.state.view.visible_papers[1].attachments.push(PaperAttachmentView {
        id: "att_epub_demo".into(), kind: "epub".into(), file_name: "supplement_notes.epub".into(),
        path: String::new(), cloud_name: "cloud/supplement.epub".into(), is_local: false, is_primary: false,
    });
    app.state.view.visible_papers[1].fulltext_hit_pages = vec![1, 3, 7];
    app.state.view.visible_papers[2].fulltext_hit_pages = vec![2, 5];
    app.state.view.fulltext_enabled = true;
    app.state.view.fulltext_status = "全文命中 2 篇".into();
    app.state.view.right_sidebar_collapsed = true;
    app.state.view.expanded_paper_ids.insert(first_id);
    step_frames(&mut ctx, &mut target, &mut app);
    let snap = target.snapshot();
    save_snapshot_png(path, snap.width, snap.height, &snap.pixels);
}

/// 渲染表格行右键「归入文件夹」层级子菜单截图。
fn render_folder_submenu_screenshot(path: &Path) {
    let mut target = Offscreen::new(1280.0, 820.0, 1.0).expect("offscreen");
    let mut ctx = Context::new(theme_for_preset(ThemePreset::LinearLight));
    let mut app = LitBoardApp::with_synthetic_count(16);
    step_frames(&mut ctx, &mut target, &mut app);
    ctx.input.pointer = Some((520.0, 295.0));
    ctx.input.secondary = true;
    ctx.frame(&mut target, &mut app);
    ctx.input.secondary = false;
    ctx.frame(&mut target, &mut app);
    ctx.input.pointer = Some((580.0, 470.0));
    let t = std::time::Instant::now() + std::time::Duration::from_millis(900);
    ctx.input.time = Some(t);
    ctx.frame(&mut target, &mut app);
    ctx.input.time = Some(t + std::time::Duration::from_millis(500));
    ctx.frame(&mut target, &mut app);
    let snap = target.snapshot();
    save_snapshot_png(path, snap.width, snap.height, &snap.pixels);
}

/// 渲染升级版阅读器右侧工作台（批注全生命周期 + 内嵌 Markdown 笔记面板）截图。
fn render_workbench_notes_screenshot(path: &Path) {
    let mut target = Offscreen::new(1040.0, 820.0, 1.0).expect("offscreen");
    let mut ctx = Context::new(theme_for_preset(ThemePreset::LinearLight));
    let mut state = AppState::with_synthetic_count(8);
    let pid = state.view.visible_papers[0].id.clone();
    state.dispatch(UiAction::OpenPaperReader(pid.clone()));
    let tid = state.view.active_tab_id.clone().expect("tab");
    state.dispatch(UiAction::Reader(ReaderAction::CreateAnnotation {
        tab_id: tid.clone(), kind: "highlight".into(), color_hex: 0xffd400,
        text: "Pure Rust CPU-rendered workspace achieves sub-2ms table scroll.".into(),
        comment: "对比实验基线数据".into(), write_back_pdf: false,
    }));
    let ann_id = state.view.reader_tabs[0].annotations[0].id.clone();
    state.dispatch(UiAction::AddAnnotationTag { paper_id: pid.clone(), annotation_id: ann_id.clone(), tag: "性能".into() });
    state.dispatch(UiAction::AddAnnotationTag { paper_id: pid, annotation_id: ann_id.clone(), tag: "Rust".into() });
    state.view.reader_workbench.selected_annotation_ids.insert(ann_id.clone());
    state.view.reader_workbench.editing_comment_id = Some(ann_id);
    state.view.reader_workbench.editing_comment_draft = "对比实验基线数据（已校验）".into();
    let palette = UiPalette::for_preset(ThemePreset::LinearLight);
    let mut host = WorkbenchHarness { view: state.view, palette };
    for ms in [0u64, 500, 1000] {
        ctx.input.time = Some(std::time::Instant::now() + std::time::Duration::from_millis(ms));
        ctx.frame(&mut target, &mut host);
    }
    let snap = target.snapshot();
    save_snapshot_png(path, snap.width, snap.height, &snap.pixels);
}

/// 渲染独立 `reader_sidebar`（缩略图 + 层级大纲）与 `Aa`/`W`/上下命中查找栏截图。
fn render_sidebar_outline_find_screenshot(path: &Path) {
    let dir = temp_dir("sidebar-shot");
    let pdf_path = write_two_page_pdf(&dir, "thumb.pdf");
    let doc = PdfDocument::open(&fs::read(&pdf_path).unwrap()).expect("open pdf");
    let thumbs: Vec<PageThumbView> = (0..doc.page_count()).map(|i| {
        let bmp = doc.render_thumbnail(i, 120).ok().and_then(|b| Bitmap::from_rgba(b.width, b.height, b.rgba));
        PageThumbView { page_index: i, bitmap: bmp }
    }).collect();
    let outline = vec![
        OutlineNodeView { title: "1. Architecture Overview".into(), page_index: Some(0), depth: 0 },
        OutlineNodeView { title: "1.1 Virtualized Table".into(), page_index: Some(0), depth: 1 },
        OutlineNodeView { title: "2. Benchmark & Results".into(), page_index: Some(1), depth: 0 },
    ];
    let mut target = Offscreen::new(920.0, 560.0, 1.0).expect("offscreen");
    let mut ctx = Context::new(theme_for_preset(ThemePreset::LinearLight));
    let mut harness = SidebarHarness {
        palette: UiPalette::for_preset(ThemePreset::LinearLight),
        thumbs, outline,
        find: ReaderFindState { query: "Rust".into(), case_sensitive: true, whole_word: true, active_hit_idx: 2, total_hits: 12 },
    };
    ctx.frame(&mut target, &mut harness);
    let snap = target.snapshot();
    save_snapshot_png(path, snap.width, snap.height, &snap.pixels);
    let _ = fs::remove_dir_all(&dir);
}

/// 推进 3 帧使动画到达稳态。
fn step_frames(ctx: &mut Context, target: &mut Offscreen, app: &mut LitBoardApp) {
    let t0 = std::time::Instant::now();
    for ms in [0u64, 500, 1000] {
        ctx.input.time = Some(t0 + std::time::Duration::from_millis(ms));
        ctx.frame(target, app);
    }
}

/// 离屏渲染双栏对比（编辑态与预览态）升级工作台的测试宿主。
struct WorkbenchHarness { view: UiViewState, palette: UiPalette }
impl cpui::App for WorkbenchHarness {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        let mut actions = Vec::new();
        let mut tab = self.view.reader_tabs[0].clone();
        ui.row().fill().p(12).gap(12).bg(self.palette.shell_bg).children(|ui| {
            self.view.reader_workbench.note_preview_mode = false;
            ui.column().w(490).h_fill().rounded(12).bg(self.palette.glass_panel).border(1, self.palette.glass_rim).children(|ui| {
                render_reader_workbench_with_notes(ui, &mut self.view, &mut tab, &self.palette, &mut actions);
            });
            self.view.reader_workbench.note_preview_mode = true;
            ui.column().w(490).h_fill().rounded(12).bg(self.palette.glass_panel).border(1, self.palette.glass_rim).children(|ui| {
                render_reader_workbench_with_notes(ui, &mut self.view, &mut tab, &self.palette, &mut actions);
            });
        });
    }
}

/// 离屏渲染缩略图、大纲与查找栏的测试宿主。
struct SidebarHarness { palette: UiPalette, thumbs: Vec<PageThumbView>, outline: Vec<OutlineNodeView>, find: ReaderFindState }
impl cpui::App for SidebarHarness {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        let mut actions = Vec::new();
        ui.column().fill().p(12).gap(10).bg(self.palette.shell_bg).children(|ui| {
            render_reader_find_bar(ui, "tab_1", &mut self.find, &self.palette, &mut actions);
            ui.row().fill().gap(12).children(|ui| {
                let mut t1 = ReaderSidebarTab::Thumbs;
                ui.column().w(220).h_fill().children(|ui| {
                    render_reader_left_sidebar(ui, "tab_1", &mut t1, 0, &self.thumbs, &self.outline, &self.palette, &mut actions);
                });
                let mut t2 = ReaderSidebarTab::Outline;
                ui.column().w(240).h_fill().children(|ui| {
                    render_reader_left_sidebar(ui, "tab_1", &mut t2, 1, &self.thumbs, &self.outline, &self.palette, &mut actions);
                });
            });
        });
    }
}

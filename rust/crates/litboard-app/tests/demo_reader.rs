//! 验证演示库阅读真实导入、示例兜底和临时目录生命周期。

use cpui::{Context, Offscreen};
use litboard_app::{AppState, LitBoardApp};
use litboard_pdf_sys::{SamplePageSpec, build_sample_pdf};
use litboard_reader_epub::{SampleEpubChapter, build_sample_epub};
use litboard_ui::{PaperRowView, UiAction, UiLanguage, install_translations, litboard_light_theme};
use std::path::Path;
use std::time::{Duration, Instant};

/// 演示文献双击与精确附件进入同一真实阅读标签。
#[test]
fn demo_readers_use_imported_documents_and_clean_copies() {
    let source = tempfile::tempdir().unwrap();
    write_documents(source.path());
    let mut app = LitBoardApp::open_demo().unwrap();
    assert_eq!(app.state.view.stats.total_active, 36);
    assert_synthetic_reader(&mut app.state);
    import_documents(&mut app.state, source.path());
    let pdf = imported_paper(&app.state, "pdf");
    let epub = imported_paper(&app.state, "epub");
    check_reader(&mut app.state, &pdf, "PDF", "Original PDF sample");
    check_reader(&mut app.state, &epub, "EPUB", "Original EPUB chapter");
    let managed = Path::new(&pdf.attachments[0].path);
    let root = managed.ancestors().nth(4).unwrap();
    assert!(root.starts_with(std::env::temp_dir()));
    assert!(managed.starts_with(root.join("synced-attachments")));
    assert!(Path::new(&epub.attachments[0].path).starts_with(root.join("synced-attachments")));
    assert!(!root.join("litboard.sqlite").exists());
    assert_missing_attachment(&mut app.state, &pdf, managed);
    drop(app);
    assert!(!root.exists());
    assert!(source.path().join("chapter/test.pdf").is_file());
    assert!(source.path().join("chapter/test.epub").is_file());
    let fresh = LitBoardApp::open_demo().unwrap();
    assert_eq!(fresh.state.view.stats.total_active, 36);
}

/// 写入可区分真实内容的嵌套 PDF 和 EPUB。
fn write_documents(root: &Path) {
    let chapter = root.join("chapter");
    std::fs::create_dir(&chapter).unwrap();
    let pages = [SamplePageSpec::new(595.0, 842.0, &["Original PDF sample"])];
    std::fs::write(chapter.join("test.pdf"), build_sample_pdf("Demo imported PDF", &pages, &[])).unwrap();
    let epub = build_sample_epub("Demo imported EPUB", &[SampleEpubChapter {
        id: "one".into(), title: "One".into(), css: String::new(), body_html: "<p>Original EPUB chapter</p>".into(),
    }]);
    std::fs::write(chapter.join("test.epub"), epub).unwrap();
}

/// 推进后台扫描及本次运行的目录导入。
fn import_documents(app: &mut AppState, source: &Path) {
    app.start_folder_import(vec![source.to_path_buf()], None).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while app.view.integrations.folder_import_running && Instant::now() < deadline {
        app.poll_folder_import();
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(!app.view.integrations.folder_import_running);
    assert_eq!(app.view.stats.total_active, 38, "{:?}", app.view.status_banner);
}

/// 选出包含指定格式附件的新增文献。
fn imported_paper(app: &AppState, kind: &str) -> PaperRowView {
    app.view.visible_papers.iter().find(|p| !p.id.as_str().starts_with("p_syn_")
        && p.attachments[0].kind == kind).unwrap().clone()
}

/// 核对阅读格式、真实正文与精确附件复用。
fn check_reader(app: &mut AppState, paper: &PaperRowView, kind: &str, text: &str) {
    app.dispatch(UiAction::OpenPaperReader(paper.id.clone()));
    let id = app.view.active_tab_id.clone().unwrap();
    let tab = app.view.reader_tabs.iter().find(|tab| tab.id == id).unwrap();
    assert_eq!(tab.kind, kind);
    assert!(tab.page_text.contains(text), "{}", tab.page_text);
    assert_eq!(tab.page_count, 1);
    assert_eq!(tab.attachment_id, paper.attachments[0].id);
    let count = app.view.reader_tabs.len();
    app.dispatch(UiAction::OpenAttachment { paper_id: paper.id.clone(), attachment_id: paper.attachments[0].id.clone() });
    assert_eq!(app.view.active_tab_id.as_deref(), Some(id.as_str()));
    assert_eq!(app.view.reader_tabs.len(), count);
    app.dispatch(UiAction::CloseReaderTab(id));
    app.dispatch(UiAction::OpenAttachment { paper_id: paper.id.clone(), attachment_id: paper.attachments[0].id.clone() });
    let tab = app.view.reader_tabs.iter().find(|tab| Some(&tab.id) == app.view.active_tab_id.as_ref()).unwrap();
    assert_eq!(tab.kind, kind);
    assert!(tab.page_text.contains(text));
}

/// 验证内置示例保留双页样本内容。
fn assert_synthetic_reader(app: &mut AppState) {
    let sample = app.view.visible_papers.iter().find(|p| !p.attachments.is_empty()).unwrap();
    app.dispatch(UiAction::OpenPaperReader(sample.id.clone()));
    let tab = app.view.reader_tabs.first().unwrap();
    assert_eq!(tab.page_count, 2);
    assert_eq!(tab.outline, ["1. Overview", "2. Notes"]);
}

/// 演示导入文件丢失时沿用真实附件提示。
fn assert_missing_attachment(app: &mut AppState, paper: &PaperRowView, path: &Path) {
    let tab = app.view.reader_tabs.iter().find(|tab| tab.paper_id == paper.id).unwrap();
    app.dispatch(UiAction::CloseReaderTab(tab.id.clone()));
    std::fs::rename(path, path.with_extension("missing")).unwrap();
    let fx = app.dispatch(UiAction::OpenPaperReader(paper.id.clone()));
    assert!(fx.toast.as_deref().unwrap().contains("本地附件文件不存在"));
    assert!(app.view.reader_tabs.iter().all(|tab| tab.paper_id != paper.id));
}

/// 在离屏窗口验证演示提示双语与普通库隔离。
#[test]
fn demo_notice_is_visible_and_localized() {
    install_translations();
    let mut demo = LitBoardApp::open_demo().unwrap();
    let mut context = Context::new(litboard_light_theme());
    let mut target = Offscreen::new(960.0, 720.0, 1.0).unwrap();
    for (language, label) in [
        (UiLanguage::ZhCn, "演示模式 · 退出不保存"),
        (UiLanguage::EnUs, "Demo mode · Changes are discarded on exit"),
    ] {
        demo.state.dispatch(UiAction::SetLanguage(language));
        for _ in 0..3 { context.frame(&mut target, &mut demo); }
        let tree = context.accessibility();
        let rect = tree.nodes.iter().filter(|(_, node)| node.label() == Some(label) || node.value() == Some(label))
            .find_map(|(_, node)| node.bounds()).unwrap_or_else(|| panic!("标题未显示：{label}"));
        assert!(rect.x0 >= 0.0 && rect.x1 <= 960.0 && rect.y0 >= 0.0 && rect.y1 <= 75.0, "{rect:?}");
    }
    let root = tempfile::tempdir().unwrap();
    assert!(!LitBoardApp::open_library(root.path(), root.path()).unwrap().state.view.demo_mode);
    assert!(!LitBoardApp::with_synthetic_count(0).state.view.demo_mode);
}

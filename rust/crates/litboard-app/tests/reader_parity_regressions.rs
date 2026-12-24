//! 隔离文献库的阅读器错误及定位回归。
#![forbid(unsafe_code)]

use litboard_app::AppState;
use litboard_library::WorkspaceService;
use litboard_model::{NoteSnapshot, PaperSnapshot};
use litboard_ocr::{OcrEngine, OcrError};
use litboard_pdf_sys::{SamplePageSpec, build_sample_pdf};
use litboard_reader_core::PageBitmap;
use litboard_reader_epub::{SampleEpubChapter, build_sample_epub};
use litboard_types::PaperId;
use litboard_ui::epub_reader::EpubAction;
use litboard_ui::{ReaderAction, UiAction};
use std::path::Path;
use std::sync::{Arc, Mutex};

/// 创建真实 PDF、EPUB 和笔记，所有文件位于隔离目录。
fn seed(root: &Path) {
    let mut paper: PaperSnapshot = serde_json::from_str(r#"{"id":"paper","title":"Initial"}"#).unwrap();
    let pdf = root.join("main.pdf");
    let pages = [SamplePageSpec::new(400.0, 300.0, &["Reading sample"])];
    std::fs::write(&pdf, build_sample_pdf("Initial", &pages, &[])).unwrap();
    let epub = root.join("book.epub");
    let chapters = [SampleEpubChapter { id: "chapter".into(), title: "Chapter".into(), css: String::new(),
        body_html: "<p>First match.</p><p>Second match.</p>".into() }];
    std::fs::write(&epub, build_sample_epub("Book", &chapters)).unwrap();
    for (id, path, kind) in [("pdf", &pdf, "pdf"), ("epub", &epub, "epub")] {
        paper.attachments.push(serde_json::from_value(serde_json::json!({"id":id,"path":path,"kind":kind})).unwrap());
    }
    let note: NoteSnapshot = serde_json::from_str(r#"{"id":"note","paperId":"paper","title":"Reading note","content":"Initial note","createdAt":1,"updatedAt":1}"#).unwrap();
    let mut svc = WorkspaceService::open(root, root).unwrap();
    svc.upsert_paper(paper);
    svc.upsert_note(note);
    svc.save_incremental().unwrap().into_result().unwrap();
}

/// 打开指定文献附件并返回活动阅读标签标识。
fn open(app: &mut AppState, att: &str) -> String {
    app.dispatch(UiAction::OpenAttachment { paper_id: PaperId::new("paper").unwrap(), attachment_id: att.into() });
    app.view.active_tab_id.clone().unwrap()
}

/// 通过另一库连接保存文献标题修改以制造冲突。
fn edit_remote_paper(root: &Path) {
    let mut other = WorkspaceService::open(root, root).unwrap();
    let mut p = other.workspace().papers[0].clone();
    p.title = "External title".into();
    other.upsert_paper(p);
    other.save_incremental().unwrap().into_result().unwrap();
}

/// 批注提交冲突不得写回文件，且保留未保存的本地批注。
#[test]
fn pdf_annotation_conflict_never_writes_back() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    seed(root);
    let mut app = AppState::open_library(root, root).unwrap();
    let tab_id = open(&mut app, "pdf");
    edit_remote_paper(root);
    let bytes = std::fs::read(root.join("main.pdf")).unwrap();
    let fx = app.dispatch(UiAction::Reader(ReaderAction::CreateAnnotation {
        tab_id, kind: "highlight".into(), color_hex: 0xffd400, text: "Selected text".into(),
        comment: "Local annotation".into(), write_back_pdf: true,
    }));
    assert!(fx.toast.as_deref().unwrap_or_default().contains("保存冲突"), "{:?}", fx.toast);
    assert!(app.has_unsaved_library_changes());
    assert_eq!(std::fs::read(root.join("main.pdf")).unwrap(), bytes);
    assert!(!root.join("main.pdf.litbak").exists());
    let reopened = WorkspaceService::open(root, root).unwrap();
    assert_eq!(reopened.workspace().papers[0].title, "External title");
    assert!(reopened.workspace().papers[0].pdf_annotations.is_empty());
}

/// EPUB 保存冲突不关闭选区，也不宣称已保存批注。
#[test]
fn epub_annotation_conflict_preserves_selection() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    seed(root);
    let mut app = AppState::open_library(root, root).unwrap();
    let tab_id = open(&mut app, "epub");
    edit_remote_paper(root);
    app.dispatch(UiAction::Epub { tab_id: tab_id.clone(), action: EpubAction::SelectRange(0, 0, 5) });
    let view = &app.view.reader_workbench.epub_views[&tab_id];
    let action = EpubAction::SaveAnnotation { kind: "highlight".into(), color_hex: 0xffd400,
        text: view.selected_text.clone(), comment: "Comment".into(), cfi: view.selected_cfi.clone() };
    let fx = app.dispatch(UiAction::Epub { tab_id: tab_id.clone(), action });
    assert!(fx.toast.as_deref().unwrap_or_default().contains("保存冲突"));
    assert!(app.has_unsaved_library_changes());
    assert!(app.view.reader_workbench.epub_views[&tab_id].popover_open);
    assert!(WorkspaceService::open(root, root).unwrap().workspace().papers[0].pdf_annotations.is_empty());
}

/// 笔记正文提交失败时保留本地草稿，重开可见另一连接的正文。
#[test]
fn reader_note_conflict_keeps_unsaved_text() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    seed(root);
    let mut app = AppState::open_library(root, root).unwrap();
    let mut other = WorkspaceService::open(root, root).unwrap();
    let mut note = other.workspace().notes[0].clone();
    note.content = "External note".into();
    other.upsert_note(note);
    other.save_incremental().unwrap().into_result().unwrap();
    app.view.reader_workbench.active_note_id = Some("note".into());
    let fx = app.dispatch(UiAction::UpdateNoteContent { note_id: "note".into(), content: "Local draft".into() });
    assert!(fx.toast.as_deref().unwrap_or_default().contains("保存冲突"));
    assert!(app.has_unsaved_library_changes());
    assert_eq!(app.view.reader_workbench.note_draft_content, "Local draft");
    assert_eq!(WorkspaceService::open(root, root).unwrap().workspace().notes[0].content, "External note");
}

#[derive(Default)]
struct BitmapProbe(Mutex<Vec<(u32, u32)>>);
impl OcrEngine for BitmapProbe {
    /// 记录OCR收到的页面位图尺寸并返回模拟识别正文。
    fn predict_page(&self, page: &PageBitmap) -> Result<String, OcrError> {
        self.0.lock().unwrap().push((page.width, page.height));
        Ok("Recognized text".into())
    }
}

/// 识别分辨率独立于当前阅读缩放。
#[test]
fn ocr_resolution_is_independent_of_reader_zoom() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    seed(root);
    let mut app = AppState::open_library(root, root).unwrap();
    let tab_id = open(&mut app, "pdf");
    let engine = Arc::new(BitmapProbe::default());
    app.set_ocr_engine(engine.clone());
    for zoom in [50, 300] {
        app.dispatch(UiAction::Reader(ReaderAction::SetZoom { tab_id: tab_id.clone(), zoom_pct: zoom }));
        app.dispatch(UiAction::Reader(ReaderAction::RunOcr { tab_id: tab_id.clone(), full_document: false }));
    }
    let sizes = engine.0.lock().unwrap();
    assert_eq!(sizes.len(), 2);
    assert_eq!(sizes[0], sizes[1]);
    assert!(sizes[0].0 >= 800 && sizes[0].1 >= 600);
}

/// 封面无文字、后续页面有正文时，不应显示扫描件提示。
#[test]
fn text_on_second_page_suppresses_scan_prompt() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    seed(root);
    let pages = [SamplePageSpec::new(400.0, 300.0, &[]),
        SamplePageSpec::new(400.0, 300.0, &["A synthetic document with an actual text layer"])];
    std::fs::write(root.join("main.pdf"), build_sample_pdf("Text", &pages, &[])).unwrap();
    let mut app = AppState::open_library(root, root).unwrap();
    open(&mut app, "pdf");
    assert!(!app.view.reader_tabs[0].is_scanned_no_text);
}

/// 同章节重复词的前后定位应更新到实际 CFI 命中。
#[test]
fn epub_find_moves_to_exact_hit_anchor() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    seed(root);
    let mut app = AppState::open_library(root, root).unwrap();
    let tab_id = open(&mut app, "epub");
    app.dispatch(UiAction::Epub { tab_id: tab_id.clone(), action: EpubAction::Search("match".into()) });
    let view = &app.view.reader_workbench.epub_views[&tab_id];
    assert_eq!(view.search_matches.len(), 2);
    assert_eq!(view.selected_cfi, view.search_matches[0].cfi);
    app.dispatch(UiAction::Epub { tab_id: tab_id.clone(), action: EpubAction::NextMatch });
    let view = &app.view.reader_workbench.epub_views[&tab_id];
    assert_eq!(view.selected_cfi, view.search_matches[1].cfi);
}

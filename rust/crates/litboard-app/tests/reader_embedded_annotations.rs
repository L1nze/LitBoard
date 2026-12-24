//! PDF 内嵌批注的只读发现、附件隔离及显式导入。
#![forbid(unsafe_code)]

use litboard_app::{AppState, LitBoardApp};
use cpui::{Context, Offscreen};
use litboard_library::WorkspaceService;
use litboard_model::PaperSnapshot;
use litboard_pdf_sys::{BuiltinPdfBackend, PdfBackend, RawPdfAnnotation, RawPdfAnnotationKind, SamplePageSpec, WriteAnnotationsOptions, build_sample_pdf};
use litboard_types::PaperId;
use litboard_ui::{ReaderAction, UiAction};
use std::path::Path;
use std::time::{Duration, Instant};

/// 生成内含高亮及文本批注的合成PDF字节。
fn annotated_pdf() -> Vec<u8> {
    let bytes = build_sample_pdf("Embedded", &[SamplePageSpec::new(400., 300., &["Selected text for embedded annotation"])], &[]);
    let annotations = [RawPdfAnnotation { id: "foreign-highlight".into(), kind: RawPdfAnnotationKind::Highlight, color: "#ffd400".into(), page_index: 0,
        rects: vec![[20., 210., 150., 230.]], points: None, comment: "Existing markup".into(), author: "External".into() },
        RawPdfAnnotation { id: "foreign-note".into(), kind: RawPdfAnnotationKind::Note, color: "#123456".into(), page_index: 0,
            rects: vec![[180., 150., 200., 170.]], points: None, comment: "External note".into(), author: "External".into() }];
    BuiltinPdfBackend::new().write_annotations(&bytes, &annotations, WriteAnnotationsOptions::default()).unwrap().bytes
}

/// 保存两个内容相同附件及既有高亮批注的测试文献。
fn seed(root: &Path) -> Vec<u8> {
    let bytes = annotated_pdf();
    let mut paper: PaperSnapshot = serde_json::from_value(serde_json::json!({"id":"p","title":"Embedded", "pdfAnnotations":[{
        "id":"different-id", "type":"highlight", "attachmentId":"main", "color":"#ffd400", "text":"Selected text", "position":{"pageIndex":0,"rects":[[20,210,150,230]]},"createdAt":1,"updatedAt":1
    }]})).unwrap();
    for id in ["main", "supp"] {
        let path = root.join(format!("{id}.pdf"));
        std::fs::write(&path, &bytes).unwrap();
        paper.attachments.push(serde_json::from_value(serde_json::json!({"id":id,"kind":"pdf","path":path})).unwrap());
    }
    let mut svc = WorkspaceService::open(root, root).unwrap();
    svc.upsert_paper(paper);
    svc.save_incremental().unwrap().into_result().unwrap();
    bytes
}

/// 打开指定附件并返回活动阅读标签标识。
fn open(app: &mut AppState, att: &str) -> String {
    app.dispatch(UiAction::OpenAttachment { paper_id: PaperId::new("p").unwrap(), attachment_id: att.into() });
    app.view.active_tab_id.clone().unwrap()
}

/// 等待指定标签的内嵌批注扫描完成并核对待导入数。
fn wait_offer(app: &mut AppState, id: &str, count: usize) {
    let start = Instant::now();
    loop {
        app.poll_reader_jobs();
        if app.view.reader_tabs.iter().any(|t| t.id == id && !t.embedded_annotation_scanning) {
            assert_eq!(app.view.reader_tabs.iter().find(|t| t.id == id).unwrap().embedded_annotation_count, count);
            return;
        }
        assert!(start.elapsed() < Duration::from_secs(5), "expected {count} embedded annotations");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// 向指定阅读标签发送内嵌批注导入确认或取消动作。
fn confirm(app: &mut AppState, id: &str, import: bool) -> litboard_app::DispatchEffects {
    app.dispatch(UiAction::Reader(ReaderAction::ConfirmEmbeddedAnnotations { tab_id: id.to_owned(), import }))
}

/// 核对原PDF字节未修改且无写回备份文件。
fn assert_source(root: &Path, bytes: &[u8]) {
    for id in ["main", "supp"] {
        assert_eq!(std::fs::read(root.join(format!("{id}.pdf"))).unwrap(), bytes);
        assert!(!root.join(format!("{id}.pdf.litbak")).exists());
    }
}

/// 验证内嵌批注须确认、去重并按附件独立导入。
#[test]
fn embedded_annotation_import_is_explicit_deduplicated_and_attachment_scoped() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let bytes = seed(root);
    let mut app = AppState::open_library(root, root).unwrap();
    let main = open(&mut app, "main");
    wait_offer(&mut app, &main, 1);
    assert_eq!(WorkspaceService::open(root, root).unwrap().workspace().papers[0].pdf_annotations.len(), 1);
    confirm(&mut app, &main, false);
    assert_eq!(app.view.reader_tabs[0].embedded_annotation_count, 0);
    app.dispatch(UiAction::CloseReaderTab(main));
    let main = open(&mut app, "main");
    wait_offer(&mut app, &main, 1);
    assert!(confirm(&mut app, &main, true).toast.unwrap().contains("已导入 1 条"));
    assert_eq!(app.view.reader_tabs[0].annotations.len(), 2);
    let supp = open(&mut app, "supp");
    wait_offer(&mut app, &supp, 2);
    assert!(confirm(&mut app, &supp, true).toast.unwrap().contains("已导入 2 条"));
    confirm(&mut app, &supp, true);
    drop(app);
    assert_saved(root);
    assert_source(root, &bytes);
    let mut reopened = AppState::open_library(root, root).unwrap();
    let supp = open(&mut reopened, "supp");
    wait_offer(&mut reopened, &supp, 0);
}

/// 核对持久化批注数量、标识唯一性及附件归属。
fn assert_saved(root: &Path) {
    let svc = WorkspaceService::open(root, root).unwrap();
    let anns = &svc.workspace().papers[0].pdf_annotations;
    assert_eq!(anns.len(), 4);
    assert_eq!(anns.iter().map(|a| &a.id).collect::<std::collections::HashSet<_>>().len(), 4);
    assert_eq!(anns.iter().filter(|a| a.attachment_id == "supp").count(), 2);
    assert_eq!(anns.iter().filter(|a| a.comment == "External note").count(), 2);
}

/// 验证点击内嵌批注提示条完成导入并刷新批注列表。
#[test]
fn embedded_banner_click_imports_and_refreshes_annotations() {
    let tmp = tempfile::tempdir().unwrap();
    let bytes = seed(tmp.path());
    let mut app = LitBoardApp::open_library(tmp.path(), tmp.path()).unwrap();
    let id = open(&mut app.state, "main");
    assert!(app.state.view.reader_tabs[0].embedded_annotation_scanning);
    wait_offer(&mut app.state, &id, 1);
    litboard_ui::install_translations();
    let mut target = Offscreen::new(1280., 820., 1.).unwrap();
    let mut ctx = Context::new(litboard_ui::litboard_light_theme());
    ctx.frame(&mut target, &mut app);
    let rect = ctx.accessibility().nodes.iter().find(|(_, node)| node.label() == Some("导入到库")).unwrap().1.bounds().unwrap();
    ctx.input.pointer = Some((((rect.x0 + rect.x1) / 2.) as f32, ((rect.y0 + rect.y1) / 2.) as f32));
    ctx.input.pressed = true;
    ctx.input.down = true;
    ctx.frame(&mut target, &mut app);
    ctx.input.pressed = false;
    ctx.input.down = false;
    ctx.input.released = true;
    ctx.frame(&mut target, &mut app);
    assert_eq!(app.state.view.reader_tabs[0].embedded_annotation_count, 0);
    assert_eq!(app.state.view.reader_tabs[0].annotations.len(), 2);
    assert_source(tmp.path(), &bytes);
}

/// 验证确认导入时重新检查扫描后新建的重复批注。
#[test]
fn embedded_confirmation_rechecks_duplicates_created_after_discovery() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let bytes = seed(root);
    let mut app = AppState::open_library(root, root).unwrap();
    let id = open(&mut app, "main");
    wait_offer(&mut app, &id, 1);
    app.view.reader_tabs[0].selection_rects = vec![[180., 150., 200., 170.]];
    app.dispatch(UiAction::Reader(ReaderAction::CreateAnnotation { tab_id: id.clone(), kind: "note".into(), color_hex: 0x123456,
        text: "New note text".into(), comment: "External note".into(), write_back_pdf: false }));
    confirm(&mut app, &id, true);
    assert_eq!(app.view.reader_tabs[0].embedded_annotation_count, 0);
    assert_eq!(WorkspaceService::open(root, root).unwrap().workspace().papers[0].pdf_annotations.len(), 2);
    assert_source(root, &bytes);
}

/// 验证内嵌批注导入冲突保留源PDF及远端记录。
#[test]
fn embedded_import_conflict_keeps_source_and_remote_record() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let bytes = seed(root);
    let mut app = AppState::open_library(root, root).unwrap();
    let id = open(&mut app, "main");
    wait_offer(&mut app, &id, 1);
    let mut other = WorkspaceService::open(root, root).unwrap();
    let mut paper = other.workspace().papers[0].clone();
    paper.title = "Remote edit".into();
    other.upsert_paper(paper);
    other.save_incremental().unwrap().into_result().unwrap();
    assert!(confirm(&mut app, &id, true).toast.unwrap().contains("保存冲突"));
    assert!(app.has_unsaved_library_changes());
    assert_eq!(app.view.reader_tabs[0].embedded_annotation_count, 1);
    let reopened = WorkspaceService::open(root, root).unwrap();
    assert_eq!(reopened.workspace().papers[0].title, "Remote edit");
    assert_eq!(reopened.workspace().papers[0].pdf_annotations.len(), 1);
    assert_source(root, &bytes);
}

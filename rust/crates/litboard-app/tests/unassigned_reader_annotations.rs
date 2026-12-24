//! 验证未确认归属的旧批注隔离及恢复。
#![forbid(unsafe_code)]

use litboard_app::{AppState, excerpt_sync::parse_excerpts};
use litboard_library::WorkspaceService;
use litboard_model::AnnotationSnapshot;
use litboard_pdf_sys::{SamplePageSpec, build_sample_pdf};
use litboard_reader_core::ReaderDocument;
use litboard_reader_pdf::PdfDocument;
use litboard_sync::{create_sync_envelope, parse_sync_envelope};
use litboard_types::PaperId;
use litboard_ui::{ReaderAction, UiAction};
use serde_json::{Value, json};
use std::{fs, io::Read, path::Path};

/// 构造同页不同选区的旧格式批注。
fn mark(id: &str, x: u32) -> Value {
    json!({"id":id,"type":"highlight","color":"#ffd400","text":id,"comment":format!("{id} comment"),
        "sourceLibraryId":"zotero:1","zoteroKey":id,"tags":["review"],
        "createdAt":x,"updatedAt":x+1,"position":{"pageIndex":0,"rects":[[x,100,x+12,120]]}})
}

/// 保存主件、补充件及三种旧批注。
fn seed(root: &Path) -> Vec<u8> {
    let pdf = build_sample_pdf("Reader", &[SamplePageSpec::new(500., 700., &["Offline test page"])], &[]);
    let attachments = ["main", "supp"].map(|id| {
        let path = root.join(format!("{id}.pdf"));
        fs::write(&path, &pdf).unwrap();
        json!({"id":id,"kind":"pdf","path":path})
    });
    let mut main = mark("MAIN", 20);
    main["attachmentId"] = json!("main");
    let mut supp = mark("SUPP", 40);
    supp["attachmentId"] = json!("supp");
    let mut unresolved = mark("UNRESOLVED", 60);
    unresolved["attachmentId"] = json!("supp");
    unresolved["sourceStatus"] = json!("unresolved");
    let mut pending = mark("PENDING", 80);
    pending["pendingAssociation"] = json!(true);
    let mut legacy = mark("LEGACY", 100);
    legacy["pendingAssociation"] = json!(false);
    let snapshot = json!({"papers":[{"id":"p","title":"Reader test","attachments":attachments,
        "pdfAnnotations":[main,supp,unresolved,pending,legacy]}]});
    WorkspaceService::open(root, root).unwrap().replace_all(serde_json::from_value(snapshot).unwrap()).unwrap();
    pdf
}

/// 打开附件并核对列表与页面叠加层。
fn open(app: &mut AppState, att: &str, expected: &[&str]) -> String {
    app.dispatch(UiAction::OpenAttachment { paper_id: PaperId::new("p").unwrap(), attachment_id: att.into() });
    app.rebuild_projection();
    let id = app.view.active_tab_id.clone().unwrap();
    let tab = app.view.reader_tabs.iter().find(|tab| tab.id == id).unwrap();
    assert_eq!(tab.annotations.iter().map(|a| a.id.as_str()).collect::<Vec<_>>(), expected);
    let overlays = &tab.page_ann_overlays_map[&0];
    assert_eq!(overlays.len(), expected.len());
    id
}

/// 核对新建汇总及 Word 导出的批注范围。
fn check_summary_and_export(app: &mut AppState, root: &Path, tab_id: &str, expected: &[&str]) {
    app.dispatch(UiAction::Reader(ReaderAction::AllAnnotationsToNote { tab_id: tab_id.into() }));
    let blocks = parse_excerpts(&app.view.reader_workbench.note_draft_content);
    assert_eq!(blocks.iter().map(|b| b.meta.annotation_id.as_str()).collect::<Vec<_>>(), expected);
    let requested = app.dispatch(UiAction::Reader(ReaderAction::RequestExportAnnotationsDocx { tab_id: tab_id.into() }));
    assert_eq!(requested.open_note_docx_tab_id.as_deref(), Some(tab_id));
    let path = root.join("marks.docx");
    let effect = app.dispatch(UiAction::Reader(ReaderAction::ExportNoteDocxTo {
        tab_id: tab_id.into(), path: path.to_string_lossy().into_owned(),
    }));
    assert!(effect.toast.unwrap().contains("已导出"));
    let mut zip = zip::ZipArchive::new(fs::File::open(path).unwrap()).unwrap();
    let mut xml = String::new();
    zip.by_name("word/document.xml").unwrap().read_to_string(&mut xml).unwrap();
    for id in ["MAIN", "SUPP", "LEGACY", "PENDING", "UNRESOLVED"] {
        assert_eq!(xml.contains(id), expected.contains(&id), "{id}");
    }
}

/// 向源文件写回并检查嵌入批注及首份备份。
fn check_writeback(app: &mut AppState, root: &Path, att: &str, tab_id: String, expected: &[&str], original: &[u8]) {
    let effect = app.dispatch(UiAction::Reader(ReaderAction::CreateAnnotation {
        tab_id, kind: "highlight".into(), color_hex: 0x112233,
        text: "new".into(), comment: "new comment".into(), write_back_pdf: true,
    }));
    assert!(effect.toast.unwrap().contains(&format!("已写回 PDF {} 条", expected.len() + 1)));
    let bytes = fs::read(root.join(format!("{att}.pdf"))).unwrap();
    let mut ids: Vec<_> = PdfDocument::open(&bytes).unwrap().annotations().unwrap().into_iter()
        .map(|annotation| annotation.id).collect();
    let previous_count = ids.len();
    ids.retain(|id| !id.starts_with("ann_"));
    assert_eq!(previous_count, ids.len() + 1);
    ids.sort_unstable();
    assert_eq!(ids, expected);
    assert_eq!(fs::read(root.join(format!("{att}.pdf.litbak"))).unwrap(), original);
}

/// 按旧版语义重建预期记录并比对完整内容。
fn assert_quarantined(annotations: &[AnnotationSnapshot]) {
    for (id, x, attachment) in [("UNRESOLVED", 60, "supp"), ("PENDING", 80, "")] {
        let mut expected = mark(id, x);
        expected["attachmentId"] = json!(attachment);
        expected["sourceStatus"] = json!("unresolved");
        let expected: AnnotationSnapshot = serde_json::from_value(expected).unwrap();
        assert_eq!(annotations.iter().find(|a| a.id == id), Some(&expected));
        assert_eq!(serde_json::to_value(expected).unwrap()["sourceStatus"], "unresolved");
    }
}

/// 验证旧记录可由同步信封及库备份完整恢复。
fn check_recovery(root: &Path) {
    let mut service = WorkspaceService::open(root, root).unwrap();
    let paper = &service.workspace().papers[0];
    assert_quarantined(&paper.pdf_annotations);
    let wire = serde_json::to_string(&create_sync_envelope(service.workspace())).unwrap();
    let envelope = parse_sync_envelope(&wire).unwrap();
    assert_quarantined(&envelope.papers[0].pdf_annotations);
    let backups = root.join("backups");
    let backup = service.create_backup(&backups, 1).unwrap();
    service.restore_backup(&backups, &backup.snapshot_id).unwrap();
    assert_quarantined(&service.workspace().papers[0].pdf_annotations);
}

/// 隔离未确认批注且保留可恢复的原始记录。
#[test]
fn unassigned_annotations_stay_out_of_reader_outputs() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let original = seed(root);
    let mut app = AppState::open_library(root, root).unwrap();
    for (att, expected) in [("main", &["MAIN", "LEGACY"][..]), ("supp", &["SUPP"][..])] {
        let tab = open(&mut app, att, expected);
        check_summary_and_export(&mut app, root, &tab, expected);
        let mut written = expected.to_vec();
        written.sort_unstable();
        check_writeback(&mut app, root, att, tab, &written, &original);
    }
    drop(app);
    check_recovery(root);
}

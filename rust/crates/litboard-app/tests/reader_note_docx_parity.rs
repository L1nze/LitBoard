//! 阅读笔记 Word 导出与旧版摘录/引文/图片契约。
#![forbid(unsafe_code)]

use litboard_app::AppState;
use litboard_app::excerpt_sync::{ExcerptMeta, build_excerpt_block};
use litboard_library::WorkspaceService;
use litboard_model::{NoteSnapshot, PaperSnapshot};
use litboard_pdf_sys::{SamplePageSpec, build_sample_pdf};
use litboard_types::PaperId;
use litboard_ui::{ReaderAction, UiAction};
use std::io::Read;
use std::path::Path;

/// 生成指定路径的小型RGB图片用于笔记导出测试。
fn sample_png(path: &Path) {
    let file = std::fs::File::create(path).unwrap();
    let mut encoder = png::Encoder::new(file, 2, 2);
    encoder.set_color(png::ColorType::Rgb);
    encoder.write_header().unwrap().write_image_data(&[128; 12]).unwrap();
}

/// 保存模拟笔记、PDF 与图片，验证导出使用真实桌面动作。
fn seed(root: &Path) -> AppState {
    let pdf = root.join("source.pdf");
    let page = SamplePageSpec::new(400.0, 300.0, &["Source"]);
    std::fs::write(&pdf, build_sample_pdf("Source", &[page], &[])).unwrap();
    let mut paper: PaperSnapshot = serde_json::from_str(r#"{"id":"paper","title":"Source","authors":["Chen"],"year":2020}"#).unwrap();
    paper.attachments.push(serde_json::from_value(serde_json::json!({"id":"pdf","kind":"pdf","path":pdf})).unwrap());
    let quote = build_excerpt_block(&ExcerptMeta { paper_id: "paper".into(), page_index: Some(1), ..Default::default() }, "Important quotation", "My comment");
    let content = format!("# Heading\n\n{quote}\n\n See [Chen](litboard://open/paper/paper?locator=p.%2012&prefix=see&suppressAuthor=1)\n\n![img](note-assets/note/pic.png)\n\n![bad](note-assets/../outside.png)");
    let note: NoteSnapshot = serde_json::from_value(serde_json::json!({"id":"note","paperId":"paper","title":"Note","content":content,"createdAt":1,"updatedAt":1})).unwrap();
    std::fs::create_dir_all(root.join("note-assets/note")).unwrap();
    sample_png(&root.join("note-assets/note/pic.png"));
    sample_png(&root.join("outside.png"));
    let mut svc = WorkspaceService::open(root, root).unwrap();
    svc.upsert_paper(paper);
    svc.upsert_note(note);
    svc.save_incremental().unwrap().into_result().unwrap();
    drop(svc);
    AppState::open_library(root, root).unwrap()
}

/// 验证笔记Word导出保留引文并仅嵌入受管图片。
#[test]
fn note_export_preserves_citations_and_embeds_only_managed_images() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let mut app = seed(root);
    app.dispatch(UiAction::OpenAttachment { paper_id: PaperId::new("paper").unwrap(), attachment_id: "pdf".into() });
    let tab = app.view.active_tab_id.clone().unwrap();
    let path = root.join("note.docx");
    let fx = app.dispatch(UiAction::Reader(ReaderAction::ExportNoteDocxTo { tab_id: tab, path: path.to_string_lossy().into_owned() }));
    assert!(fx.toast.as_deref().unwrap_or_default().contains("已导出"));
    let mut docx = zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
    let mut xml = String::new();
    docx.by_name("word/document.xml").unwrap().read_to_string(&mut xml).unwrap();
    assert!(xml.contains("Important quotation") && xml.contains("My comment"));
    assert!(xml.contains("ADDIN LitBoard.Citation.1") && xml.contains("suppressAuthor"));
    assert!(xml.contains("p. 12") && xml.contains("<w:b/>"));
    assert!(!xml.contains("lbex"));
    assert!(xml.contains("rIdImg1") && docx.by_name("word/media/image1.png").is_ok());
    assert!(docx.by_name("word/media/image2.png").is_err());
}

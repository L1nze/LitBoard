//! 旧版 HTML 笔记、Zotero 引用与受管图片的隔离回归。

use litboard_app::{AppState, excerpt_sync::parse_excerpts, reader_note_export::export_note_markdown};
use litboard_library::WorkspaceService;
use litboard_model::{NoteSnapshot, PaperSnapshot};
use litboard_types::PaperId;
use litboard_ui::{AgentAction, ReaderAction, UiAction};
use serde_json::json;
use std::{io::Read, path::Path};

const HTML: &str = concat!(
    r#"<h2>研究</h2><p>Title <strong>Bold</strong> <span class="lb-citation" data-paperid="paper" data-locator="12" data-label="Chen" data-prefix="see" data-suppressauthor="true">Chen</span></p>"#,
    r#"<blockquote class="lb-excerpt" data-lbex="{&quot;v&quot;:1,&quot;paperId&quot;:&quot;paper&quot;,&quot;attachmentId&quot;:&quot;pdf&quot;,&quot;annotationId&quot;:&quot;ann&quot;,&quot;pageIndex&quot;:1,&quot;epubcfi&quot;:&quot;epubcfi(/6/4!/4/2/1:2)&quot;,&quot;sourceUpdatedAt&quot;:1}">Quote<br>Next</blockquote><p class="lbex-comment">Comment</p>"#,
    r#"<table><tbody><tr><th>H</th><th>S</th></tr><tr><td>V|W</td><td>1</td></tr></tbody></table><img src="note-assets/note/pic.png" alt="picture">"#,
    r#"<p>$x^2$ <span class="math">y+1</span></p><a href="litboard://open/paper/paper?att=pdf&amp;page=2">来源</a>"#,
    r#"<img src="https://example.invalid/leak.png"><img src="file:///outside.png"><img src="note-assets/../outside.png"><img src="note-assets/other/pic.png"><script>injected</script><figure>未知内容</figure>"#,
);

/// 创建隔离库和两张相同的受管位图。
fn fixture() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let page = litboard_pdf_sys::SamplePageSpec::new(400., 300., &["Source"]);
    let pdf = root.join("source.pdf");
    std::fs::write(&pdf, litboard_pdf_sys::build_sample_pdf("Source", &[page], &[])).unwrap();
    for name in ["note", "other"] {
        let folder = root.join("note-assets").join(name);
        std::fs::create_dir_all(&folder).unwrap();
        let mut png = png::Encoder::new(std::fs::File::create(folder.join("pic.png")).unwrap(), 2, 2);
        png.set_color(png::ColorType::Rgb);
        png.write_header().unwrap().write_image_data(&[128; 12]).unwrap();
    }
    let ws = json!({"papers":[{"id":"paper","title":"Source","year":2020,"authors":["Chen"],
        "attachments":[{"id":"pdf","kind":"pdf","path":pdf}],"pdfAnnotations":[{"id":"ann","type":"highlight",
        "attachmentId":"pdf","color":"#ffd400","text":"Updated","position":{"pageIndex":1},"createdAt":1,"updatedAt":2}]}],
        "notes":[{"id":"note","title":"Legacy","paperId":"paper","format":"richtext","content":HTML,
        "sourceMarkdown":"original Markdown","sourceHtml":"<p>import</p>","createdAt":1,"updatedAt":1}]});
    WorkspaceService::open(root, root).unwrap().replace_all(serde_json::from_value(ws).unwrap()).unwrap();
    dir
}

/// 旧公式保留源码，重复编辑不覆盖首次归档。
#[test]
fn formula_aliases_preserve_first_html_after_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let html = r#"<p><span class="lb-math">x^2</span></p><div class="lb-math-block" data-latex="y+1">fallback</div>"#;
    let ws = json!({"papers":[{"id":"paper","title":"Source"}],
        "notes":[{"id":"note","paperId":"paper","title":"Old","content":html,"format":"html","createdAt":1,"updatedAt":1}]});
    WorkspaceService::open(root, root).unwrap().replace_all(serde_json::from_value(ws).unwrap()).unwrap();
    let text = export_note_markdown(&stored(root), &[]);
    assert!(text.contains("$x^2$") && text.contains("$$\ny+1\n$$") && !text.contains("fallback"));
    for (i, suffix) in ["", " one", " two"].iter().enumerate() {
        let mut app = AppState::open_library(root, root).unwrap();
        let content = format!("{text}{suffix}");
        app.dispatch(UiAction::Agent(AgentAction::UpdateNote {
            note_id: "note".into(), title: format!("Title {i}"), content: content.clone(),
        }));
        drop(app);
        let note = stored(root);
        assert_eq!(note.title, format!("Title {i}"));
        assert_eq!(note.content, if i == 0 { html } else { &content });
        assert_eq!(note.format, if i == 0 { "html" } else { "markdown" });
        assert_eq!(note.source_html.as_deref(), (i > 0).then_some(html));
    }
}

/// 读取权威存储中的完整笔记。
fn stored(root: &Path) -> NoteSnapshot {
    WorkspaceService::open(root, root).unwrap().workspace().notes[0].clone()
}

/// 验证打开、只改标题与保存正文的不同结果。
#[test]
fn metadata_and_edit_preserve_sources() {
    let dir = fixture();
    let root = dir.path();
    let before = stored(root);
    let mut app = AppState::open_library(root, root).unwrap();
    app.dispatch(UiAction::SelectPaper(Some(PaperId::new("paper").unwrap())));
    let text = app.view.reader_workbench.detail_notes_draft.clone();
    assert!(text.contains("**Bold**") && text.contains("$y+1$") && text.contains("V\\|W"));
    assert!(text.contains("epubcfi%28") && text.contains("原始 HTML 已保留"));
    assert!(!text.contains("injected") && !text.contains("example.invalid"));
    app.view.begin_inline_edit();
    let mut draft = app.view.edit_draft.clone();
    draft.title = "New title".into();
    app.dispatch(UiAction::SavePaperEdits(draft));
    assert_eq!(stored(root), before);
    app.dispatch(UiAction::Agent(AgentAction::UpdateNote { note_id: "note".into(), title: "Changed".into(), content: text.clone() }));
    assert_eq!(stored(root).content, HTML);
    app.view.reader_workbench.detail_notes_draft.push_str("\n\nEdited");
    app.dispatch(UiAction::SaveNoteDrafts);
    drop(app);
    let note = stored(root);
    assert_eq!(note.content, format!("{text}\n\nEdited"));
    assert_eq!(note.format, "markdown");
    assert_eq!(note.source_html, before.source_html);
    assert_eq!(note.source_markdown, before.source_markdown);
    assert_eq!(note.source_meta.unwrap()["litboardOriginalHtml"], HTML);
}

/// 检查摘录来源与过期处理的回链。
#[test]
fn stale_and_append_keep_attachment_identity() {
    let dir = fixture();
    let root = dir.path();
    let mut app = AppState::open_library(root, root).unwrap();
    let pid = PaperId::new("paper").unwrap();
    app.dispatch(UiAction::SelectPaper(Some(pid.clone())));
    app.sync_advanced_notes();
    assert_eq!(app.view.agent.notes_extra.stale_items[0].annotation_id, "ann");
    app.dispatch(UiAction::Agent(AgentAction::AdoptStaleExcerpt { note_id: "note".into(), annotation_id: "ann".into() }));
    app.dispatch(UiAction::OpenAttachment { paper_id: pid.clone(), attachment_id: "pdf".into() });
    app.dispatch(UiAction::Reader(ReaderAction::ExcerptToNote {
        paper_id: pid, text: "New quote".into(), comment: "New comment".into(), create_new_note: false,
    }));
    let note = stored(root);
    let excerpts = parse_excerpts(&note.content);
    assert_eq!(excerpts.len(), 2);
    assert_eq!(excerpts[0].quote, "Updated");
    assert_eq!(excerpts[1].quote, "New quote");
    assert!(excerpts.iter().all(|ex| ex.meta.attachment_id == "pdf"));
    assert_eq!(note.source_meta.unwrap()["litboardOriginalHtml"], HTML);
}

/// 通过阅读器保存框目标导出指定格式。
fn export(app: &mut AppState, root: &Path, name: &str) -> std::path::PathBuf {
    let tab_id = app.view.active_tab_id.clone().unwrap();
    let path = root.join(name);
    app.dispatch(UiAction::Reader(ReaderAction::RequestExportNoteDocx { tab_id: tab_id.clone() }));
    let fx = app.dispatch(UiAction::Reader(ReaderAction::ExportNoteDocxTo { tab_id, path: path.to_string_lossy().into_owned() }));
    assert!(fx.toast.as_deref().unwrap_or_default().contains("已导出"), "{name} {:?}", fx.toast);
    path
}

/// 核对 Markdown 及 Word 正文、域和媒体关系。
#[test]
fn word_and_markdown_use_same_safe_projection() {
    let dir = fixture();
    let root = dir.path();
    let mut app = AppState::open_library(root, root).unwrap();
    app.dispatch(UiAction::OpenAttachment { paper_id: PaperId::new("paper").unwrap(), attachment_id: "pdf".into() });
    let md = std::fs::read_to_string(export(&mut app, root, "note.md")).unwrap();
    assert_eq!(md, app.view.reader_workbench.note_draft_content);
    assert_eq!(parse_excerpts(&md)[0].comment, "Comment");
    let file = std::fs::File::open(export(&mut app, root, "note.docx")).unwrap();
    let mut zip = zip::ZipArchive::new(file).unwrap();
    let mut xml = String::new();
    zip.by_name("word/document.xml").unwrap().read_to_string(&mut xml).unwrap();
    for part in ["<w:tbl>", "<w:b/>", "V|W", "Quote", "Next", "Comment", "ADDIN LitBoard.Citation.1", "suppressAuthor", "$x^2$", "rIdImg1"] {
        assert!(xml.contains(part), "missing {part}");
    }
    assert!(!xml.contains("lbex") && !xml.contains("example.invalid") && !xml.contains("injected"));
    let mut rels = String::new();
    zip.by_name("word/_rels/document.xml.rels").unwrap().read_to_string(&mut rels).unwrap();
    assert_eq!(rels.matches("/image\"").count(), 1);
    assert!(rels.contains("media/image1.png") && !rels.contains("External"));
    assert!(zip.by_name("word/media/image1.png").is_ok());
    assert_eq!(stored(root).content, HTML);
}

/// 验证 Zotero 组合引文与纯 Markdown 原样导出。
#[test]
fn zotero_html_and_plain_markdown() {
    let paper: PaperSnapshot = serde_json::from_value(json!({"id":"custom","zoteroKey":"ABC","sourceLibraryId":"lib"})).unwrap();
    let mut note: NoteSnapshot = serde_json::from_value(json!({"id":"z","format":"richtext","sourceLibraryId":"lib",
        "content":r#"<div data-schema-version="9"><p><span class="citation" data-citation="%7B%22citationItems%22%3A%5B%7B%22uris%22%3A%5B%22https%3A%2F%2Fzotero.org%2Fusers%2F1%2Fitems%2FABC%22%5D%2C%22locator%22%3A%223%22%7D%5D%7D"><span class="citation-item">Chen 2020</span></span></p></div>"#,
        "createdAt":1,"updatedAt":1})).unwrap();
    assert_eq!(export_note_markdown(&note, &[&paper]), "[Chen 2020](litboard://open/paper/custom?locator=3)");
    note.format = "markdown".into();
    note.content = "  # Header\r\n\r\n$x$ and <p>text</p>\n".into();
    assert_eq!(export_note_markdown(&note, &[&paper]), note.content);
}

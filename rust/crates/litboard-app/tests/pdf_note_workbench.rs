//! PDF 阅读笔记目标、附件批注和异步 Word 导出回归。

use cpui::{Context, Offscreen};
use litboard_app::{AppState, LitBoardApp, excerpt_sync::parse_excerpts};
use litboard_library::WorkspaceService;
use litboard_pdf_sys::{SamplePageSpec, build_sample_pdf};
use litboard_types::PaperId;
use litboard_ui::{AgentAction, ReaderAction, ResultViewMode, UiAction};
use serde_json::{Value, json};
use std::{io::Read, path::Path};

/// 生成带主件与补充件的文献及同名旧笔记。
fn fixture() -> tempfile::TempDir {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(3).unwrap()
        .join(".tmp/solFix20261224/evidence/pdfreader");
    std::fs::create_dir_all(&root).unwrap();
    let dir = tempfile::tempdir_in(root).unwrap();
    let pdf = |id: &str| {
        let path = dir.path().join(format!("{id}.pdf"));
        let page = SamplePageSpec::new(500., 700., &["Example paper page"]);
        std::fs::write(&path, build_sample_pdf(id, &[page], &[])).unwrap();
        json!({"id":id,"path":path,"kind":"pdf","fileName":format!("{id}.pdf")})
    };
    let data = json!({"papers":[{"id":"A","title":"Paper A","notes":"DraftA","attachments":[pdf("attA")]},
        {"id":"B","title":"Paper B","lastReadAt":std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as i64,
         "attachments":[pdf("attB"),pdf("supp")],"pdfAnnotations":[mark("legacy", "", "OLDMARK"),mark("a", "attB", "MAINMARK"),mark("b", "supp", "SUPPMARK")]}],
         "notes":[{"id":"nB","paperId":"B","title":"批注汇总 · Paper B","content":"DraftB","createdAt":1,"updatedAt":1},
         {"id":"nB2","paperId":"B","title":"Second","content":"SECONDONLY","createdAt":2,"updatedAt":2}]});
    WorkspaceService::open(dir.path(), dir.path()).unwrap().replace_all(serde_json::from_value(data).unwrap()).unwrap();
    dir
}

/// 构造批注及旧版无附件标识的样本。
fn mark(id: &str, att: &str, text: &str) -> Value {
    let mut item = json!({"id":id,"type":"highlight","color":"#ffd400","text":text,
        "position":{"pageIndex":0},"createdAt":1,"updatedAt":1});
    if !att.is_empty() { item["attachmentId"] = json!(att); }
    item
}

/// 保留库内选区，直接打开另一篇文献的附件。
fn open(state: &mut AppState, attachment: &str) -> String {
    state.dispatch(UiAction::OpenAttachment { paper_id: PaperId::new("B").unwrap(), attachment_id: attachment.into() });
    state.view.active_tab_id.clone().unwrap()
}

/// 通过独立连接读取保存后的笔记。
fn stored(dir: &Path, id: &str) -> String {
    WorkspaceService::open(dir, dir).unwrap().workspace().notes.iter().find(|n| n.id == id).unwrap().content.clone()
}

/// 核对附件子行及批注命中的编辑上下文。
#[test]
fn direct_open_preserves_library_selection() {
    let dir = fixture();
    let mut app = AppState::open_library(dir.path(), dir.path()).unwrap();
    app.dispatch(UiAction::SelectPaper(Some(PaperId::new("A").unwrap())));
    open(&mut app, "attB");
    assert_eq!(app.view.reader_workbench.active_note_id.as_deref(), Some("nB"));
    assert_eq!(app.view.selected_paper().unwrap().id.as_str(), "A");
    assert_eq!(app.view.focused_paper().unwrap().id.as_str(), "B");
    assert_eq!(app.view.focused_primary_note.as_ref().unwrap().id, "nB");
    app.dispatch(UiAction::SelectTab(None));
    app.dispatch(UiAction::SetResultView(ResultViewMode::Annotations));
    let hit = app.view.entity_hits.iter().find(|h| h.entity_id == "b").unwrap().clone();
    app.dispatch(UiAction::OpenSearchHit(Box::new(hit)));
    assert_eq!(app.view.reader_workbench.note_draft_content, "DraftB");
    assert_eq!(app.view.reader_workbench.detail_notes_draft, "DraftA");
    assert_eq!(app.view.reader_tabs.last().unwrap().attachment_id, "supp");
    app.dispatch(UiAction::SelectTab(None));
    app.dispatch(UiAction::OpenPaperAtPage { paper_id: PaperId::new("B").unwrap(), page_index: 0 });
    assert_eq!(app.view.reader_workbench.active_note_id.as_deref(), Some("nB"));
}

/// 追加与批量写入只影响选中笔记和当前附件。
#[test]
fn append_and_batch_respect_active_note() {
    let dir = fixture();
    let mut app = AppState::open_library(dir.path(), dir.path()).unwrap();
    open(&mut app, "supp");
    app.dispatch(UiAction::SelectWorkbenchNote("nB2".into()));
    let pid = PaperId::new("B").unwrap();
    app.dispatch(UiAction::Reader(ReaderAction::ExcerptToNote {
        paper_id: pid.clone(), text: "Selected passage".into(), comment: String::new(), create_new_note: false,
    }));
    for target in [Some("nlegacy_A".into()), Some("gone".into()), None] {
        app.dispatch(UiAction::BatchAnnotationsToNote { paper_id: pid.clone(),
            annotation_ids: vec!["legacy".into(),"a".into(),"b".into()], target_note_id: target });
    }
    let text = stored(dir.path(), "nB2");
    let blocks = parse_excerpts(&text);
    assert_eq!(blocks.len(), 2);
    assert!(blocks.iter().all(|e| e.meta.attachment_id == "supp"));
    assert_eq!(blocks[1].quote, "SUPPMARK");
    assert_eq!(stored(dir.path(), "nB"), "DraftB");
    assert_eq!(stored(dir.path(), "nlegacy_A"), "DraftA");
}

/// 新汇总按附件隔离，旧批注只归主件。
#[test]
fn summaries_preserve_existing_notes() {
    let dir = fixture();
    let mut app = AppState::open_library(dir.path(), dir.path()).unwrap();
    for (att, marks) in [("supp", vec!["b"]), ("attB", vec!["legacy", "a"])] {
        let tab_id = open(&mut app, att);
        app.dispatch(UiAction::Reader(ReaderAction::AllAnnotationsToNote { tab_id }));
        let wb = &app.view.reader_workbench;
        let blocks = parse_excerpts(&wb.note_draft_content);
        assert_eq!(blocks.iter().map(|e| e.meta.annotation_id.as_str()).collect::<Vec<_>>(), marks);
        assert!(blocks.iter().all(|e| e.meta.attachment_id == att));
    }
    assert_eq!(stored(dir.path(), "nB"), "DraftB");
    assert_eq!(app.view.reader_workbench.reader_notes.len(), 4);
}

/// 返回真实 Word 包的正文 XML。
fn export(app: &mut AppState, root: &Path, tab_id: String, name: &str) -> String {
    let path = root.join(name);
    let fx = app.dispatch(UiAction::Reader(ReaderAction::ExportNoteDocxTo { tab_id, path: path.to_string_lossy().into_owned() }));
    assert!(fx.toast.unwrap().contains("已导出"));
    let mut zip = zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
    let mut xml = String::new();
    zip.by_name("word/document.xml").unwrap().read_to_string(&mut xml).unwrap();
    xml
}

/// 保存框始终指向原笔记或原附件。
#[test]
fn export_freezes_note_and_attachment() {
    let dir = fixture();
    let mut app = AppState::open_library(dir.path(), dir.path()).unwrap();
    let tab = open(&mut app, "supp");
    app.dispatch(UiAction::SelectWorkbenchNote("nB2".into()));
    let fx = app.dispatch(UiAction::Reader(ReaderAction::RequestExportNoteDocx { tab_id: tab.clone() }));
    assert_eq!(fx.open_note_docx_tab_id.as_ref(), Some(&tab));
    app.dispatch(UiAction::SelectWorkbenchNote("nB".into()));
    open(&mut app, "attB");
    let xml = export(&mut app, dir.path(), tab.clone(), "note.docx");
    assert!(xml.contains("SECONDONLY"));
    assert!(!xml.contains("DraftB") && !xml.contains("MARK"));
    app.dispatch(UiAction::SelectTab(Some(tab.clone())));
    app.dispatch(UiAction::Reader(ReaderAction::RequestExportAnnotationsDocx { tab_id: tab.clone() }));
    open(&mut app, "attB");
    let xml = export(&mut app, dir.path(), tab, "marks.docx");
    assert!(xml.contains("SUPPMARK"));
    assert!(!xml.contains("MAINMARK") && !xml.contains("OLDMARK") && !xml.contains("DraftB"));
}

/// 主题笔记的来源更新与删除可在阅读器内处理。
#[test]
fn topic_tracks_source_changes() {
    let dir = fixture();
    let mut app = AppState::open_library(dir.path(), dir.path()).unwrap();
    let tab = open(&mut app, "supp");
    app.dispatch(UiAction::Agent(AgentAction::CreateTopicNote { title: "Topic".into(), content: String::new() }));
    let id = app.view.reader_workbench.active_note_id.clone().unwrap();
    let pid = PaperId::new("B").unwrap();
    app.dispatch(UiAction::BatchAnnotationsToNote { paper_id: pid.clone(), annotation_ids: vec!["b".into()], target_note_id: None });
    app.dispatch(UiAction::UpdateAnnotationComment { paper_id: pid.clone(), annotation_id: "b".into(), comment: "Revised".into() });
    app.dispatch(UiAction::Agent(AgentAction::SyncAdvancedNotes));
    assert_eq!(app.view.agent.notes_extra.stale_items[0].note_id, id);
    app.dispatch(UiAction::Agent(AgentAction::AdoptStaleExcerpt { note_id: id.clone(), annotation_id: "b".into() }));
    assert!(stored(dir.path(), &id).contains("Revised"));
    let xml = export(&mut app, dir.path(), tab, "topic.docx");
    assert!(xml.contains("Revised") && !xml.contains("DraftB") && !xml.contains("MAINMARK"));
    app.dispatch(UiAction::DeletePaperAnnotation { paper_id: pid, annotation_id: "b".into() });
    app.dispatch(UiAction::Agent(AgentAction::SyncAdvancedNotes));
    assert_eq!(app.view.agent.notes_extra.stale_items[0].status, "deleted");
    app.dispatch(UiAction::Agent(AgentAction::RemoveStaleExcerpt { note_id: id.clone(), annotation_id: "b".into() }));
    let remaining = stored(dir.path(), &id);
    assert!(parse_excerpts(&remaining).is_empty());
    assert!(!remaining.contains("SUPPMARK") && !remaining.contains("Revised"));
}

/// 在真实离屏编辑框输入并切换笔记。
#[test]
fn offscreen_input_and_switch() {
    let dir = fixture();
    litboard_ui::install_translations();
    let mut app = LitBoardApp::open_library(dir.path(), dir.path()).unwrap();
    let mut ctx = Context::new(litboard_ui::litboard_light_theme());
    let mut target = Offscreen::new(1600., 1420., 1.).unwrap();
    open(&mut app.state, "supp");
    app.state.view.reader_workbench.note_preview_mode = false;
    for _ in 0..4 { ctx.frame(&mut target, &mut app); }
    let tree = ctx.accessibility();
    let rect = tree.nodes.iter().filter(|(_, n)| n.value() == Some("DraftB") || n.label() == Some("DraftB"))
        .filter_map(|(_, n)| n.bounds()).find(|r| r.x0 > 1100.).unwrap();
    ctx.input.pointer = Some(((rect.x0 + rect.x1) as f32 / 2., (rect.y0 + rect.y1) as f32 / 2.));
    (ctx.input.pressed, ctx.input.down) = (true, true);
    ctx.frame(&mut target, &mut app);
    (ctx.input.down, ctx.input.released) = (false, true);
    ctx.frame(&mut target, &mut app);
    ctx.input.text.push_str("NEW");
    ctx.frame(&mut target, &mut app);
    assert!(app.state.view.reader_workbench.note_draft_content.contains("NEW"));
    app.state.dispatch(UiAction::SelectWorkbenchNote("nB2".into()));
    assert!(stored(dir.path(), "nB").contains("NEW"));
    assert_eq!(app.state.view.reader_workbench.note_draft_content, "SECONDONLY");
}

//! 阅读器附件隔离、识别、检索和来源锚点回归。
#![forbid(unsafe_code)]

use litboard_app::AppState;
use litboard_app::epub_ops::TtsBackend;
use litboard_app::excerpt_sync::{detect_stale_excerpts, parse_excerpts};
use litboard_app::tools_bridge::init_fulltext_store;
use litboard_library::WorkspaceService;
use litboard_model::PaperSnapshot;
use litboard_ocr::{OcrEngine, OcrError};
use litboard_pdf_sys::{SamplePageSpec, build_sample_pdf};
use litboard_reader_core::{PageBitmap, ReaderDocument};
use litboard_reader_epub::{SampleEpubChapter, build_sample_epub};
use litboard_reader_pdf::{PdfDocument, sha256_hex};
use litboard_search::{FulltextEntry, FulltextSearchOptions, FulltextStore};
use litboard_types::PaperId;
use litboard_ui::epub_reader::EpubAction;
use litboard_ui::{AgentAction, ReaderAction, UiAction};
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

struct Library(PathBuf);

impl Drop for Library {
    /// 清理本测试的隔离目录。
    fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); }
}

impl Library {
    /// 创建含两个 PDF 和电子书的真实主库。
    fn new() -> Self {
        let ns = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let root = std::env::temp_dir().join(format!("lb-reader-{}-{ns}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let mut svc = WorkspaceService::open(&root, &root).unwrap();
        let mut paper: PaperSnapshot = serde_json::from_value(serde_json::json!({"id":"paper", "title":"Reader"})).unwrap();
        for (id, kind) in [("main", "pdf"), ("supp", "pdf"), ("book", "epub")] {
            let path = root.join(format!("{id}.{kind}"));
            let bytes = if kind == "pdf" {
                let page = SamplePageSpec::new(400.0, 300.0, &["Rust rust Rustacean"]);
                build_sample_pdf(id, &vec![page; 16], &[])
            } else { sample_book() };
            fs::write(&path, bytes).unwrap();
            paper.attachments.push(serde_json::from_value(serde_json::json!({"id":id, "path":path, "kind":kind})).unwrap());
        }
        svc.upsert_paper(paper);
        svc.save_incremental().unwrap();
        Self(root)
    }

    /// 从临时主库启动应用。
    fn app(&self) -> AppState { AppState::open_library(&self.0, &self.0).unwrap() }

    /// 重新打开独立查询连接。
    fn service(&self) -> WorkspaceService { WorkspaceService::open(&self.0, &self.0).unwrap() }
}

/// 生成离线测试用两章电子书。
fn sample_book() -> Vec<u8> {
    let chapters = ["First. Second.", "Last."].map(|text| SampleEpubChapter {
        id: text[..3].into(), title: text.into(), body_html: format!("<p>{text}</p>"), css: String::new(),
    });
    build_sample_epub("Reader", &chapters)
}

/// 打开测试附件并返回标签键。
fn open(app: &mut AppState, attachment: &str) -> String {
    app.dispatch(UiAction::OpenAttachment { paper_id: PaperId::new("paper").unwrap(), attachment_id: attachment.into() });
    app.view.active_tab_id.clone().unwrap()
}

/// 在指定附件上创建不同颜色的批注。
fn annotate(app: &mut AppState, tab: &str, text: &str, color_hex: u32, write_back_pdf: bool) -> String {
    app.dispatch(UiAction::Reader(ReaderAction::CreateAnnotation {
        tab_id: tab.into(), kind: "highlight".into(), color_hex, text: text.into(), comment: String::new(), write_back_pdf,
    })).toast.unwrap()
}

/// 验证批注隔离、首次备份和失败保护。
#[test]
fn isolated_overlays_atomic_backup_and_failure() {
    let root = Library::new();
    let mut app = root.app();
    let a = open(&mut app, "main");
    let b = open(&mut app, "supp");
    let path = root.0.join("main.pdf");
    let original = fs::read(&path).unwrap();
    annotate(&mut app, &b, "OnlyB", 0x112233, false);
    annotate(&mut app, &a, "OnlyA", 0x445566, true);
    app.rebuild_projection();
    for (tab, color) in app.view.reader_tabs.iter().zip([0x445566, 0x112233]) {
        assert_eq!(tab.annotations.len(), 1);
        assert_eq!(tab.page_ann_overlays_map[&0].len(), 1);
        assert_eq!(tab.page_ann_overlays[0].color_hex, color);
    }
    let first = fs::read(&path).unwrap();
    assert!(first.len() > original.len());
    let written = PdfDocument::open(&first).unwrap().annotations().unwrap();
    assert_eq!(written.len(), 1);
    assert_eq!(written[0].id, app.view.reader_tabs[0].annotations[0].id);
    annotate(&mut app, &a, "NextA", 0x445566, true);
    assert!(fs::metadata(&path).unwrap().len() > first.len() as u64);
    assert_eq!(fs::read(root.0.join("main.pdf.litbak")).unwrap(), original);
    let original_b = fs::read(root.0.join("supp.pdf")).unwrap();
    fs::create_dir(root.0.join("supp.pdf.litbak")).unwrap();
    assert!(annotate(&mut app, &b, "NextB", 0x112233, true).contains("失败"));
    assert_eq!(fs::read(root.0.join("supp.pdf")).unwrap(), original_b);
}

/// 验证旧键回退及附件进度独立恢复。
#[test]
fn readpos_and_link() {
    let root = Library::new();
    root.service().set_read_position("readpos:paper", &serde_json::json!({"page":2, "zoom":125})).unwrap();
    let mut app = root.app();
    let tab_id = open(&mut app, "main");
    assert_eq!(app.view.reader_tabs[0].page_index, 2);
    app.dispatch(UiAction::Reader(ReaderAction::SetZoom { tab_id, zoom_pct: 155 }));
    app.dispatch(UiAction::Agent(AgentAction::JumpToLitboardLink("litboard://paper/paper?att=supp&page=15".into())));
    let tab_id = app.view.active_tab_id.clone().unwrap();
    assert_eq!(app.view.reader_tabs[1].attachment_id, "supp");
    app.dispatch(UiAction::Reader(ReaderAction::SetZoom { tab_id, zoom_pct: 85 }));
    drop(app);
    let mut app = root.app();
    open(&mut app, "supp");
    open(&mut app, "main");
    let positions: Vec<_> = app.view.reader_tabs.iter().map(|t| (t.page_index, t.zoom_pct)).collect();
    assert_eq!(positions, [(14, 85), (2, 155)]);
}

/// 验证大小写、全词、跨页回绕和缩略图。
#[test]
fn find_options_hit_navigation_and_lazy_thumbs() {
    let root = Library::new();
    let mut app = root.app();
    let id = open(&mut app, "main");
    assert!(app.view.reader_workbench.sidebar_thumbs[&id][15].bitmap.is_none());
    for (case, word, n) in [(false, false, 48), (true, false, 32), (true, true, 16)] {
        app.view.reader_workbench.find_state.case_sensitive = case;
        app.view.reader_workbench.find_state.whole_word = word;
        app.dispatch(UiAction::Reader(ReaderAction::SearchInPage { tab_id: id.clone(), query: "Rust".into() }));
        assert_eq!(app.view.reader_workbench.find_state.total_hits, n);
        assert_eq!(app.view.reader_tabs[0].search_hits.len(), n);
    }
    for (forward, target) in [(false, 15), (true, 0), (true, 1)] {
        app.dispatch(UiAction::Reader(ReaderAction::StepFind { tab_id: id.clone(), forward }));
        let tab = &app.view.reader_tabs[0];
        assert_eq!((tab.page_index, tab.pending_scroll_to_page), (target, Some(target)));
        assert_eq!(tab.search_hit_rects.len(), 1);
        assert!(app.view.reader_workbench.sidebar_thumbs[&id][target].bitmap.is_some());
    }
}

struct MockOcr(Option<(mpsc::Sender<()>, Mutex<mpsc::Receiver<()>>)>);
impl OcrEngine for MockOcr {
    /// 用通道控制识别完成时机。
    fn predict_page(&self, _: &PageBitmap) -> Result<String, OcrError> {
        if let Some((started, release)) = &self.0 {
            started.send(()).unwrap();
            release.lock().unwrap().recv_timeout(Duration::from_secs(5)).unwrap();
        }
        Ok("RecoveredText".into())
    }
}

/// 等待后台任务退出并处理消息。
fn wait_ocr(app: &mut AppState, engine: &Arc<MockOcr>) {
    let start = Instant::now();
    while Arc::strong_count(engine) > 2 {
        assert!(start.elapsed() < Duration::from_secs(10));
        app.poll_reader_jobs();
        std::thread::sleep(Duration::from_millis(5));
    }
    app.poll_reader_jobs();
}

/// 识别单页并跨连接验证全文和指纹。
#[test]
fn disk_ocr_merges_and_survives_reopen() {
    let root = Library::new();
    let store = init_fulltext_store(Some(&root.0), root.service().workspace()).unwrap();
    store.put(&FulltextEntry { paper_id: "paper".into(), attachment_id: "supp".into(), fingerprint: "old".into(),
        method: "extract".into(), pages: vec!["Kept".into(), "Old".into(), "Tail".into()], updated_at: 1 }).unwrap();
    drop(store);
    let mut app = root.app();
    let id = open(&mut app, "supp");
    app.dispatch(UiAction::Reader(ReaderAction::JumpToPage { tab_id: id.clone(), page_1based: 2 }));
    let engine = Arc::new(MockOcr(None));
    app.set_ocr_engine(engine.clone());
    app.start_reader_ocr(&id, false).unwrap();
    open(&mut app, "main");
    wait_ocr(&mut app, &engine);
    assert_eq!(app.view.reader_tabs[0].ocr_progress_pct, 100);
    drop(app);
    let store = FulltextStore::open_library(&root.0).unwrap();
    let rec = store.get("paper", "supp", false).unwrap().unwrap();
    assert_eq!(rec.fingerprint, sha256_hex(&fs::read(root.0.join("supp.pdf")).unwrap()));
    assert_eq!(&rec.pages[..3], ["Kept", "RecoveredText", "Tail"]);
    assert!(store.get("paper", "main", false).unwrap().is_none());
    let hits = store.search("RecoveredText", FulltextSearchOptions::default()).unwrap().hits;
    assert_eq!(hits[0].attachment_id, "supp");
    assert_eq!(hits[0].pages, [1]);
}

/// 在识别尚未返回时取消，不写入索引。
#[test]
fn cancel_inflight_ocr() {
    let root = Library::new();
    let mut app = root.app();
    let tab_id = open(&mut app, "main");
    let (started, wait) = mpsc::channel();
    let (release, gate) = mpsc::channel();
    let engine = Arc::new(MockOcr(Some((started, Mutex::new(gate)))));
    app.set_ocr_engine(engine.clone());
    app.start_reader_ocr(&tab_id, true).unwrap();
    wait.recv_timeout(Duration::from_secs(5)).unwrap();
    app.dispatch(UiAction::Reader(ReaderAction::CancelOcr { tab_id }));
    release.send(()).unwrap();
    wait_ocr(&mut app, &engine);
    assert!(!app.view.reader_tabs[0].ocr_running);
    assert!(FulltextStore::open_library(&root.0).unwrap().get("paper", "main", false).unwrap().is_none());
}

struct Speech;
impl TtsBackend for Speech {
    /// 模拟朗读。
    fn speak(&self, _: &str, _: u8) -> Result<(), String> { Ok(()) }
    /// 模拟暂停。
    fn pause(&self) -> Result<(), String> { Ok(()) }
    /// 模拟恢复。
    fn resume(&self) -> Result<(), String> { Ok(()) }
    /// 模拟停止。
    fn stop(&self) -> Result<(), String> { Ok(()) }
    /// 每次轮询模拟一句完成。
    fn try_poll_finished(&self) -> Result<bool, String> { Ok(true) }
}

/// 朗读自动换句、跨章并恢复章节锚点。
#[test]
fn epub_auto_advance_and_position() {
    let root = Library::new();
    let mut app = root.app();
    let id = open(&mut app, "book");
    app.set_epub_tts_backend(Arc::new(Speech));
    app.dispatch(UiAction::Epub { tab_id: id.clone(), action: EpubAction::TtsPlayPause });
    app.poll_reader_jobs();
    assert_eq!(app.view.reader_workbench.epub_views[&id].tts_sentence_index, 1);
    app.poll_reader_jobs();
    let view = &app.view.reader_workbench.epub_views[&id];
    assert_eq!(view.chapter_index, 1);
    let cfi = view.selected_cfi.clone();
    assert!(cfi.starts_with("epubcfi("));
    app.poll_reader_jobs();
    assert!(!app.view.reader_workbench.epub_views[&id].tts_playing);
    drop(app);
    let mut app = root.app();
    open(&mut app, "book");
    assert_eq!(app.view.reader_workbench.epub_views[&id].selected_cfi, cfi);
}

/// 电子书摘录应引用实际附件和选区锚点。
#[test]
fn epub_excerpt_anchor() {
    let root = Library::new();
    let mut app = root.app();
    let id = open(&mut app, "book");
    app.dispatch(UiAction::Epub { tab_id: id.clone(), action: EpubAction::SelectParagraph { para_idx: 0, text: String::new() } });
    let v = &app.view.reader_workbench.epub_views[&id];
    let (paper_id, text, cfi) = (v.paper_id.clone(), v.selected_text.clone(), v.selected_cfi.clone());
    let action = EpubAction::SaveAnnotation { kind: "highlight".into(), color_hex: 0x123456, text: text.clone(), comment: String::new(), cfi: cfi.clone() };
    app.dispatch(UiAction::Epub { tab_id: id, action });
    app.dispatch(UiAction::Reader(ReaderAction::ExcerptToNote { paper_id, text, comment: String::new(), create_new_note: true }));
    let meta = parse_excerpts(&root.service().workspace().notes[0].content).remove(0).meta;
    assert_eq!((meta.attachment_id.as_str(), meta.epubcfi), ("book", cfi));
    assert!(!meta.annotation_id.is_empty());
}

/// 验证新增与追加摘录能追踪来源变化。
#[test]
fn excerpts_track_annotation_changes() {
    let root = Library::new();
    let mut app = root.app();
    let tab = open(&mut app, "supp");
    annotate(&mut app, &tab, "Source", 0x123456, false);
    let paper_id = PaperId::new("paper").unwrap();
    let annotation_id = app.view.reader_tabs[0].annotations[0].id.clone();
    app.dispatch(UiAction::Reader(ReaderAction::ExcerptToNote { paper_id: paper_id.clone(), text: "Source".into(), comment: String::new(), create_new_note: true }));
    app.dispatch(UiAction::BatchAnnotationsToNote { paper_id: paper_id.clone(), annotation_ids: vec![annotation_id.clone()], target_note_id: None });
    let svc = root.service();
    let content = &svc.workspace().notes[0].content;
    assert!(content.contains("<!--lbex "));
    let parsed = parse_excerpts(content);
    assert_eq!(parsed.len(), 2);
    assert!(parsed.iter().all(|e| e.meta.attachment_id == "supp" && e.meta.annotation_id == annotation_id));
    assert!(detect_stale_excerpts(content, svc.workspace()).is_empty());
    app.dispatch(UiAction::UpdateAnnotationComment { paper_id, annotation_id, comment: "Updated".into() });
    assert_eq!(detect_stale_excerpts(content, root.service().workspace()).len(), 2);
}

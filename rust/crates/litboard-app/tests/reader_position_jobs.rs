//! 阅读进度、朗读及 OCR 任务的隔离生命周期回归。
#![forbid(unsafe_code)]

use litboard_app::{AppState, epub_ops::TtsBackend};
use litboard_library::WorkspaceService;
use litboard_model::PaperSnapshot;
use litboard_ocr::{OcrEngine, OcrError};
use litboard_pdf_sys::{SamplePageSpec, build_sample_pdf};
use litboard_reader_core::PageBitmap;
use litboard_reader_epub::{SampleEpubChapter, build_chapter_cfi, build_sample_epub};
use litboard_search::FulltextStore;
use litboard_types::PaperId;
use litboard_ui::epub_reader::{EpubAction, EpubTheme};
use litboard_ui::{ReaderAction, UiAction};
use std::path::Path;
use std::sync::{Arc, Mutex, mpsc, atomic::{AtomicUsize, Ordering}};
use std::time::{Duration, Instant};

/// 准备含扫描PDF及双EPUB附件的阅读测试库。
fn seed(root: &Path) {
    let pdf = root.join("scan.pdf");
    let blank = SamplePageSpec::new(400.0, 300.0, &[]);
    std::fs::write(&pdf, build_sample_pdf("Scan", &[blank], &[])).unwrap();
    let book = root.join("book.epub");
    let chapters = [SampleEpubChapter { id: "c1".into(), title: "Chapter".into(), css: String::new(), body_html: "<p>Read this sentence.</p><p>Next sentence.</p>".into() }];
    std::fs::write(&book, build_sample_epub("Book", &chapters)).unwrap();
    let mut paper: PaperSnapshot = serde_json::from_str(r#"{"id":"p","title":"Reader"}"#).unwrap();
    for (id, path, kind) in [("scan", &pdf, "pdf"), ("book1", &book, "epub"), ("book2", &book, "epub")] {
        paper.attachments.push(serde_json::from_value(serde_json::json!({"id":id,"kind":kind,"path":path})).unwrap());
    }
    let mut svc = WorkspaceService::open(root, root).unwrap();
    svc.upsert_paper(paper);
    svc.save_incremental().unwrap().into_result().unwrap();
}

/// 打开指定阅读附件并读取活动标签标识。
fn open(app: &mut AppState, att: &str) -> String {
    app.dispatch(UiAction::OpenAttachment { paper_id: PaperId::new("p").unwrap(), attachment_id: att.into() });
    app.view.active_tab_id.clone().unwrap()
}

/// 验证旧版EPUB阅读偏好兼容及字体主题修改持久化。
#[test]
fn epub_restores_legacy_and_current_reading_preferences() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    seed(root);
    let cfi = build_chapter_cfi(0, "c1", 0, 0);
    WorkspaceService::open(root, root).unwrap().set_read_position("readpos:epub:p:book1", &serde_json::json!({"cfi":cfi,"fontSize":23,"theme":"dark"})).unwrap();
    let mut app = AppState::open_library(root, root).unwrap();
    let id = open(&mut app, "book1");
    let view = &app.view.reader_workbench.epub_views[&id];
    assert_eq!((view.prefs.font_size, view.prefs.theme), (23, EpubTheme::Night));
    app.dispatch(UiAction::Epub { tab_id: id.clone(), action: EpubAction::SetFontSize(18) });
    app.dispatch(UiAction::Epub { tab_id: id, action: EpubAction::SetTheme(EpubTheme::Sepia) });
    drop(app);
    let mut reopened = AppState::open_library(root, root).unwrap();
    let id = open(&mut reopened, "book1");
    let view = &reopened.view.reader_workbench.epub_views[&id];
    assert_eq!((view.prefs.font_size, view.prefs.theme), (18, EpubTheme::Sepia));
}

#[derive(Default)]
struct Speech(AtomicUsize);
impl TtsBackend for Speech {
    /// 模拟朗读开始并返回成功。
    fn speak(&self, _: &str, _: u8) -> Result<(), String> { Ok(()) }
    /// 模拟暂停朗读并返回成功。
    fn pause(&self) -> Result<(), String> { Ok(()) }
    /// 模拟恢复朗读并返回成功。
    fn resume(&self) -> Result<(), String> { Ok(()) }
    /// 记录停止朗读调用次数并返回成功。
    fn stop(&self) -> Result<(), String> { self.0.fetch_add(1, Ordering::Relaxed); Ok(()) }
}

/// 验证关闭其他EPUB标签不会停止所属标签朗读。
#[test]
fn closing_another_epub_does_not_stop_the_speech_owner() {
    let tmp = tempfile::tempdir().unwrap();
    seed(tmp.path());
    let mut app = AppState::open_library(tmp.path(), tmp.path()).unwrap();
    let speech = Arc::new(Speech::default());
    app.set_epub_tts_backend(speech.clone());
    let first = open(&mut app, "book1");
    let second = open(&mut app, "book2");
    app.dispatch(UiAction::SelectTab(Some(first.clone())));
    app.dispatch(UiAction::Epub { tab_id: first.clone(), action: EpubAction::TtsPlayPause });
    app.dispatch(UiAction::CloseReaderTab(second));
    assert_eq!(speech.0.load(Ordering::Relaxed), 0);
    assert!(app.view.reader_workbench.epub_views[&first].tts_playing);
    app.dispatch(UiAction::CloseReaderTab(first));
    assert_eq!(speech.0.load(Ordering::Relaxed), 1);
}

struct ControlledOcr { started: mpsc::Sender<()>, release: Mutex<mpsc::Receiver<()>> }
impl OcrEngine for ControlledOcr {
    /// 通知OCR任务开始，待测试释放后返回识别正文。
    fn predict_page(&self, _: &PageBitmap) -> Result<String, OcrError> {
        self.started.send(()).unwrap();
        self.release.lock().unwrap().recv_timeout(Duration::from_secs(5)).unwrap();
        Ok("Recognized text".into())
    }
}

/// 轮询阅读任务直到受控OCR工作结束并处理结果。
fn wait_ocr(app: &mut AppState, engine: &Arc<ControlledOcr>) {
    let start = Instant::now();
    while Arc::strong_count(engine) > 2 {
        assert!(start.elapsed() < Duration::from_secs(10));
        app.poll_reader_jobs();
        std::thread::sleep(Duration::from_millis(5));
    }
    app.poll_reader_jobs();
}

/// 关闭其他标签不影响 OCR，关闭所属标签即时取消。
#[test]
fn closing_ocr_tab_controls_only_its_own_job() {
    for close_target in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        seed(root);
        let mut app = AppState::open_library(root, root).unwrap();
        let target = open(&mut app, "scan");
        let other = open(&mut app, "book1");
        let (started, wait) = mpsc::channel();
        let (release, gate) = mpsc::channel();
        let engine = Arc::new(ControlledOcr { started, release: Mutex::new(gate) });
        app.set_ocr_engine(engine.clone());
        app.start_reader_ocr(&target, false).unwrap();
        wait.recv_timeout(Duration::from_secs(5)).unwrap();
        app.dispatch(UiAction::CloseReaderTab(if close_target { target } else { other }));
        release.send(()).unwrap();
        wait_ocr(&mut app, &engine);
        let saved = FulltextStore::open_library(root).unwrap().get("p", "scan", false).unwrap();
        assert_eq!(saved.is_none(), close_target);
        if !close_target {
            drop(app);
            let mut reopened = AppState::open_library(root, root).unwrap();
            open(&mut reopened, "scan");
            assert!(!reopened.view.reader_tabs[0].is_scanned_no_text);
        }
    }
}

/// 自动翻译在阅读器与设置页共享状态，并可重开恢复。
#[test]
fn auto_translate_preference_is_persistent() {
    let tmp = tempfile::tempdir().unwrap();
    seed(tmp.path());
    let mut app = AppState::open_library(tmp.path(), tmp.path()).unwrap();
    let tab_id = open(&mut app, "scan");
    app.dispatch(UiAction::Reader(ReaderAction::ToggleAutoTranslate { tab_id, enabled: true }));
    assert!(app.settings.auto_translate && app.view.settings.translator_auto);
    drop(app);
    let reopened = AppState::open_library(tmp.path(), tmp.path()).unwrap();
    assert!(reopened.settings.auto_translate);
}

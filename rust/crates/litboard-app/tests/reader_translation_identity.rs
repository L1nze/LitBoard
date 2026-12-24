//! 异步翻译逆序、重复来源与标签生命周期回归，无外部请求。
#![forbid(unsafe_code)]

use litboard_app::AppState;
use litboard_app::reader_services::{TranslateClient, TranslateRequest};
use litboard_library::WorkspaceService;
use litboard_model::PaperSnapshot;
use litboard_pdf_sys::{SamplePageSpec, build_sample_pdf};
use litboard_types::PaperId;
use litboard_ui::reader_types::ReaderTranslationSource as Source;
use litboard_ui::{ReaderAction, SettingsAction, UiAction};
use std::path::Path;
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

type Response = mpsc::Sender<Result<String, String>>;
struct ControlledTranslator(mpsc::Sender<(TranslateRequest, Response)>);
impl TranslateClient for ControlledTranslator {
    /// 声明模拟翻译客户端在后台运行。
    fn runs_in_background(&self) -> bool { true }
    /// 将翻译请求交给测试线程并等待受控响应。
    fn translate(&self, request: &TranslateRequest) -> Result<String, String> {
        let (tx, rx) = mpsc::channel();
        self.0.send((request.clone(), tx)).unwrap();
        rx.recv_timeout(Duration::from_secs(5)).unwrap()
    }
}

/// 准备两个正文相同的PDF附件并打开隔离应用。
fn seed(root: &Path) -> AppState {
    let mut paper: PaperSnapshot = serde_json::from_str(r#"{"id":"p","title":"Translation"}"#).unwrap();
    let pdf = build_sample_pdf("Translation", &[SamplePageSpec::new(400., 300., &["Repeated selection text"])], &[]);
    for id in ["main", "supp"] {
        let path = root.join(format!("{id}.pdf"));
        std::fs::write(&path, &pdf).unwrap();
        paper.attachments.push(serde_json::from_value(serde_json::json!({"id":id,"kind":"pdf","path":path})).unwrap());
    }
    let mut svc = WorkspaceService::open(root, root).unwrap();
    svc.upsert_paper(paper);
    svc.save_incremental().unwrap().into_result().unwrap();
    AppState::open_library(root, root).unwrap()
}

/// 打开指定PDF附件并返回活动阅读标签标识。
fn open(app: &mut AppState, att: &str) -> String {
    app.dispatch(UiAction::OpenAttachment { paper_id: PaperId::new("p").unwrap(), attachment_id: att.into() });
    app.view.active_tab_id.clone().unwrap()
}

/// 安装受控翻译客户端并返回请求接收通道。
fn controlled(app: &mut AppState) -> mpsc::Receiver<(TranslateRequest, Response)> {
    let (tx, rx) = mpsc::channel();
    app.set_translate_client(Arc::new(ControlledTranslator(tx)));
    rx
}

/// 发起指定来源及语言的翻译并返回响应发送通道。
fn start(app: &mut AppState, id: &str, source: Source, lang: &str, rx: &mpsc::Receiver<(TranslateRequest, Response)>) -> Response {
    app.dispatch(UiAction::Reader(ReaderAction::TranslateFrom { tab_id: id.to_owned(), source, target_lang: lang.into(), api_key: String::new() }));
    let (request, release) = rx.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(request.target_lang, lang);
    release
}

/// 轮询后台任务直到阅读标签呈现预期翻译结果。
fn wait_result(app: &mut AppState, expected: &str) {
    let since = Instant::now();
    loop {
        app.poll_background_jobs();
        if app.view.reader_tabs[0].translate_result == expected { return; }
        assert!(since.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// 设置模拟选区正文并打开选区弹窗。
fn prepare_selection(app: &mut AppState) {
    let tab = &mut app.view.reader_tabs[0];
    tab.excerpt_text = "Repeated selection text".into();
    tab.popover.open = true;
}

/// 验证相同翻译请求逆序返回时忽略过期结果及错误。
#[test]
fn repeated_identical_translation_rejects_reverse_completions_and_old_errors() {
    let tmp = tempfile::tempdir().unwrap();
    let mut app = seed(tmp.path());
    let rx = controlled(&mut app);
    let id = open(&mut app, "main");
    prepare_selection(&mut app);
    let first = start(&mut app, &id, Source::Popover, "en", &rx);
    let second = start(&mut app, &id, Source::Popover, "en", &rx);
    let third = start(&mut app, &id, Source::Popover, "en", &rx);
    third.send(Ok("newest".into())).unwrap();
    wait_result(&mut app, "newest");
    second.send(Ok("stale".into())).unwrap();
    first.send(Err("stale error".into())).unwrap();
    let effects = app.wait_for_background_jobs(Duration::from_secs(5));
    assert!(effects.toast.is_none());
    assert_eq!(app.view.reader_tabs[0].translate_result, "newest");
    assert!(!app.view.gov.issues.iter().any(|issue| issue.message.contains("stale error")));
}

/// 验证公式与选区翻译来源独立且迟到选区结果被丢弃。
#[test]
fn formula_and_selection_requests_have_distinct_sources() {
    let tmp = tempfile::tempdir().unwrap();
    let mut app = seed(tmp.path());
    let rx = controlled(&mut app);
    let id = open(&mut app, "main");
    prepare_selection(&mut app);
    app.view.reader_tabs[0].vlm_result = "Formula recognition".into();
    let selection = start(&mut app, &id, Source::Popover, "en", &rx);
    let formula = start(&mut app, &id, Source::Formula, "zh-CN", &rx);
    formula.send(Ok("formula result".into())).unwrap();
    wait_result(&mut app, "formula result");
    selection.send(Ok("late selection".into())).unwrap();
    app.wait_for_background_jobs(Duration::from_secs(5));
    assert_eq!(app.view.reader_tabs[0].translate_result, "formula result");
    assert_eq!(app.view.reader_tabs[0].translation_text(), "Formula recognition");
}

/// 验证阅读标签切换返回、关闭重开均使旧翻译请求失效。
#[test]
fn close_reopen_and_switch_back_cannot_restore_old_request() {
    let tmp = tempfile::tempdir().unwrap();
    let mut app = seed(tmp.path());
    let rx = controlled(&mut app);
    let id = open(&mut app, "main");
    prepare_selection(&mut app);
    let switched = start(&mut app, &id, Source::Popover, "en", &rx);
    let other = open(&mut app, "supp");
    app.dispatch(UiAction::SelectTab(Some(id.clone())));
    assert!(app.view.reader_tabs[0].translation_request.is_none());
    let closed = start(&mut app, &id, Source::Popover, "en", &rx);
    app.dispatch(UiAction::CloseReaderTab(id.clone()));
    app.dispatch(UiAction::CloseReaderTab(other));
    assert_eq!(open(&mut app, "main"), id);
    prepare_selection(&mut app);
    let current = start(&mut app, &id, Source::Popover, "en", &rx);
    current.send(Ok("current".into())).unwrap();
    wait_result(&mut app, "current");
    switched.send(Ok("switched".into())).unwrap();
    closed.send(Ok("closed".into())).unwrap();
    app.wait_for_background_jobs(Duration::from_secs(5));
    assert_eq!(app.view.reader_tabs[0].translate_result, "current");
}

/// 验证重新选择同一段文字即使未重译也作废旧请求。
#[test]
fn reselecting_identical_text_without_retranslation_invalidates_old_request() {
    let tmp = tempfile::tempdir().unwrap();
    let mut app = seed(tmp.path());
    let rx = controlled(&mut app);
    let id = open(&mut app, "main");
    app.settings.auto_translate = false;
    let select = UiAction::Reader(ReaderAction::SelectRectOnPage { tab_id: id.clone(), norm_rect_bp: [0, 0, 10_000, 10_000] });
    app.dispatch(select.clone());
    let text = app.view.reader_tabs[0].excerpt_text.clone();
    assert!(text.contains("Repeated selection text"));
    let pending = start(&mut app, &id, Source::Popover, "en", &rx);
    app.dispatch(select);
    assert_eq!(app.view.reader_tabs[0].excerpt_text, text);
    assert!(app.view.reader_tabs[0].translation_request.is_none());
    pending.send(Ok("old selection".into())).unwrap();
    app.wait_for_background_jobs(Duration::from_secs(5));
    assert!(app.view.reader_tabs[0].translate_result.is_empty());
}

/// 同步已开标签并丢弃旧服务的迟到结果。
#[test]
fn settings_update_open_tabs_and_supersede_pending_translation() {
    let tmp = tempfile::tempdir().unwrap();
    let mut app = seed(tmp.path());
    let rx = controlled(&mut app);
    let other = open(&mut app, "supp");
    let id = open(&mut app, "main");
    app.view.reader_tabs[1].excerpt_text = "Repeated selection text".into();
    let late = start(&mut app, &id, Source::Excerpt, "zh-CN", &rx);
    app.view.settings.translator_provider = "google".into();
    app.view.settings.translator_target = "en".into();
    app.view.settings.translator_auto = true;
    app.dispatch(UiAction::Settings(SettingsAction::SaveNow));
    for tab in &app.view.reader_tabs {
        assert_eq!(tab.translate_target_lang, "en");
        assert_eq!(tab.translator_provider_label, litboard_app::reader_services::translator_provider_label("google"));
        assert!(tab.auto_translate && tab.translation_request.is_none());
    }
    assert_eq!(app.view.reader_tabs[0].id, other);
    let current = start(&mut app, &id, Source::Excerpt, "en", &rx);
    late.send(Ok("obsolete".into())).unwrap();
    current.send(Ok("current".into())).unwrap();
    app.wait_for_background_jobs(Duration::from_secs(5));
    assert_eq!(app.view.reader_tabs[1].translate_result, "current");
}

/// 验证关闭弹窗或更换翻译语言、服务商会丢弃旧结果。
#[test]
fn dismissing_popover_and_changing_language_or_provider_discards_results() {
    let tmp = tempfile::tempdir().unwrap();
    let mut app = seed(tmp.path());
    let rx = controlled(&mut app);
    let id = open(&mut app, "main");
    for change in ["popover", "language", "provider"] {
        prepare_selection(&mut app);
        let release = start(&mut app, &id, Source::Popover, "en", &rx);
        match change {
            "popover" => app.view.reader_tabs[0].popover.open = false,
            "language" => app.view.reader_tabs[0].translate_target_lang = "zh-CN".into(),
            _ => app.settings.translator_provider = "different-provider".into(),
        }
        release.send(Ok("obsolete".into())).unwrap();
        let effects = app.wait_for_background_jobs(Duration::from_secs(5));
        assert!(effects.toast.is_none());
        assert!(app.view.reader_tabs[0].translate_result.is_empty());
        assert!(app.view.reader_tabs[0].translation_request.is_none());
    }
}

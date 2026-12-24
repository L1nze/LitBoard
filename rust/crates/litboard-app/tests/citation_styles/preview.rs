//! 离线测试引用弹窗样式、复制及保存后重开。

use litboard_app::{AppState, state::DispatchEffects};
use litboard_net::UrlPolicy;
use litboard_platform::ClipboardAction;
use litboard_ui::{CitationStyle, IntegrationAction, UiAction, WordStyleOption};
use litboard_ui::integration_state::{CslAction, CslTarget};
use serde::Deserialize;
use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::thread::{self, JoinHandle};
use std::time::Duration;

const OLD_STYLES: &str = include_str!("../../../litboard-citation/tests/fixtures/csl/v1-rendered.json");
const NATURE: &str = include_str!("../../../litboard-citation/tests/fixtures/csl/nature.csl");

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LegacyStyle { style_id: String, ref_text: Vec<String> }

/// 核对全部十一种样式的预览和复制。
#[test]
fn citation_preview_and_copy_match_all_eleven_builtin_styles() {
    let root = super::test_dir();
    let mut app = open(root.path());
    let legacy: Vec<LegacyStyle> = serde_json::from_str(OLD_STYLES).unwrap();
    let ids: Vec<_> = WordStyleOption::ALL.iter().map(|style| style.id()).filter(|id| !id.is_empty()).collect();
    assert_eq!(ids, legacy.iter().map(|style| style.style_id.as_str()).collect::<Vec<_>>());
    for style in legacy {
        let expected = &style.ref_text[0];
        csl(&mut app, CslAction::Select(style.style_id.clone()));
        assert_eq!(app.view.integrations.citation.style_key, style.style_id);
        let preview = &app.view.integrations.citation.bibliography;
        assert_eq!(visible(preview), visible(expected), "{}", style.style_id);
        let preview = preview.clone();
        assert_eq!(copy(&mut app), preview);
    }
    let style = app.view.integrations.citation.style_key.clone();
    drop(app);
    let mut reopened = open(root.path());
    assert_eq!(reopened.view.integrations.citation.style_key, style);
    assert!(!copy(&mut reopened).is_empty());
}

/// 离屏渲染引用弹窗的首次预览。
#[test]
fn citation_dialog_requests_preview_offscreen() {
    let root = super::test_dir();
    let mut app = PreviewHost(open(root.path()));
    app.0.view.integrations.citation.paper_id = None;
    let mut theme = litboard_ui::litboard_light_theme();
    theme.motion = 0.0;
    let mut context = cpui::Context::new(theme);
    let mut target = cpui::Offscreen::new(960.0, 720.0, 1.0).unwrap();
    context.frame(&mut target, &mut app);
    context.frame(&mut target, &mut app);
    assert!(app.0.view.cite_dialog_open);
    assert!(app.0.view.integrations.citation.paper_id.is_some());
    assert!(app.0.view.integrations.citation.bibliography.contains("Source"));
}

struct PreviewHost(AppState);

impl cpui::App for PreviewHost {
    /// 渲染工作区并分发预览动作。
    fn ui(&mut self, ui: &mut cpui::Ui<'_>) {
        for action in litboard_ui::render_workspace(ui, &mut self.0.view) {
            self.0.dispatch(action);
        }
    }
}

/// 固定引文复制与弹窗预览输出一致。
#[test]
fn citation_fixed_copy_preserves_literal_title_markup() {
    let root = super::test_dir();
    let mut app = open(root.path());
    let id = app.view.selected_paper().unwrap().id.clone();
    let fx = app.dispatch(UiAction::SubmitPasteBibtex("@article{literal, title={A <b>literal</b> & text}, author={Chen, San}, year={2025}, journal={Archive}}".into()));
    assert_ne!(app.view.visible_papers.len(), 1, "{:?}", fx.toast);
    let literal = app.view.visible_papers.iter().find(|paper| paper.id != id).unwrap().id.clone();
    app.dispatch(UiAction::SelectPaper(Some(literal.clone())));
    let text = app.view.citation_previews.iter().find(|(_, style, _)| *style == CitationStyle::Apa).unwrap().2.clone();
    let copy = app.dispatch(UiAction::CopyFormattedCitation(literal, CitationStyle::Apa));
    assert_eq!(copy.clipboard, Some(ClipboardAction::CopyText(text.clone())));
    assert!(text.contains("<b>literal</b> & text"), "{text}");
}

/// 本地样式复制到缓存并随选择重开。
#[test]
fn citation_import_is_reusable_and_does_not_track_source_changes() {
    let root = super::test_dir();
    let mut app = open(root.path());
    let source = root.path().join("fixture.csl");
    fs::write(&source, NATURE).unwrap();
    let fx = csl(&mut app, CslAction::Import);
    assert_eq!(fx.csl_dialog_target, Some(CslTarget::Citation));
    csl(&mut app, CslAction::FilePicked(source.display().to_string()));
    let custom = app.view.integrations.citation.style_key.clone();
    assert!(custom.starts_with("local:"));
    let preview = copy(&mut app);
    fs::remove_file(source).unwrap();
    let fx = csl(&mut app, CslAction::FilePicked("missing.csl".into()));
    assert!(fx.toast.unwrap().contains("载入 CSL 失败"));
    assert_eq!(app.view.integrations.citation.style_key, custom);
    csl(&mut app, CslAction::Select("apa".into()));
    drop(app);
    let mut reopened = open(root.path());
    assert!(reopened.view.integrations.custom_csl_styles.iter().any(|(key, _)| key == &custom));
    csl(&mut reopened, CslAction::Select(custom));
    assert_eq!(copy(&mut reopened), preview);
}

/// 本地样式删除源文件后仍能随配置搬移。
#[test]
fn local_csl_survives_merge_and_document_reopen() {
    let root = super::test_dir();
    let mut app = super::open_word(root.path());
    let source = root.path().join("fixture.csl");
    fs::write(&source, NATURE).unwrap();
    csl(&mut app, CslAction::FilePicked(source.display().to_string()));
    let custom = app.view.integrations.citation.style_key.clone();
    assert!(custom.starts_with("local:"));
    app.dispatch(UiAction::Integration(IntegrationAction::Csl(CslTarget::Word, CslAction::Select(custom.clone()))));
    assert_eq!(app.settings.word_doc_styles["fixture.docx"], custom);
    fs::remove_file(source).unwrap();
    let merged = root.path().join("merged");
    app.apply_picked_settings_path("data", &merged);
    app.dispatch(UiAction::Settings(litboard_ui::SettingsAction::ApplyDataDirs));
    drop(app);
    let mut reopened = AppState::open_library(&merged, &merged).unwrap();
    assert_eq!(reopened.view.integrations.citation.style_key, custom);
    assert_eq!(reopened.settings.word_doc_styles["fixture.docx"], custom);
    reopened.dispatch(UiAction::Integration(IntegrationAction::SelectWordDoc("fixture.docx".into())));
    assert_eq!(reopened.view.integrations.word.style, WordStyleOption::CustomCsl);
    assert!(csl(&mut reopened, CslAction::Select(custom)).toast.is_none());
}

/// 仅点击获取时连接回环，重开只读取缓存。
#[test]
fn online_style_can_be_copied_and_restored_offline() {
    let root = super::test_dir();
    let mut app = open(root.path());
    let (base, server) = serve_csl(&format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{NATURE}", NATURE.len()));
    app.set_csl_fetch_override(base.clone(), UrlPolicy::PublicHttpsOnly);
    assert!(csl(&mut app, CslAction::Fetch("fixture".into())).toast.unwrap().contains("安全校验"));
    app.set_csl_fetch_override(base, UrlPolicy::HttpsOrLocalhost);
    assert!(csl(&mut app, CslAction::Fetch("fixture".into())).toast.unwrap().contains("Nature"));
    assert!(server.join().unwrap().starts_with("GET /fixture "));
    let expected = copy(&mut app);
    drop(app);
    let mut reopened = open(root.path());
    assert_eq!(reopened.view.integrations.citation.style_key, "online:fixture");
    assert_eq!(copy(&mut reopened), expected);
    fs::remove_file(root.path().join("cfg/csl-styles/fixture.csl")).unwrap();
    csl(&mut reopened, CslAction::Preview);
    assert!(reopened.view.integrations.citation.status.contains("CSL 渲染失败"));
    let id = reopened.view.selected_paper().unwrap().id.clone();
    assert!(csl(&mut reopened, CslAction::Copy(id)).clipboard.is_none());
}

/// 阻止重定向和带指令的 CSL 进入缓存。
#[test]
fn online_style_rejects_redirects_and_invalid_xml() {
    let root = super::test_dir();
    let mut app = open(root.path());
    let rejected = [
        ("HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:1/private\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".into(), "HTTP 302"),
        (invalid_style_response(), "DTD"),
    ];
    for (response, expected) in rejected {
        let (base, server) = serve_csl(&response);
        app.set_csl_fetch_override(base, UrlPolicy::HttpsOrLocalhost);
        let fx = csl(&mut app, CslAction::Fetch("invalid".into()));
        let message = fx.toast.unwrap();
        assert!(message.contains(expected), "{message}");
        assert!(server.join().unwrap().starts_with("GET /invalid "));
        assert!(!root.path().join("cfg/csl-styles/invalid.csl").exists());
    }
}

/// 生成带有禁止语法的模拟响应。
fn invalid_style_response() -> String {
    let xml = "<!DOCTYPE style><style><script>invalid</script></style>";
    format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{xml}", xml.len())
}

/// 创建用于剪贴板和样式验证的隔离文献库。
fn open(root: &Path) -> AppState {
    let mut app = AppState::open_library(&root.join("cfg"), &root.join("lib")).unwrap();
    if app.view.visible_papers.is_empty() {
        app.dispatch(UiAction::SubmitPasteBibtex("@article{source, title={Source}, author={Chen, San}, year={2024}, journal={Archive}}".into()));
    }
    app.view.cite_dialog_open = true;
    csl(&mut app, CslAction::Preview);
    app
}

/// 调用弹窗的真实应用入口。
fn csl(app: &mut AppState, action: CslAction) -> DispatchEffects {
    app.dispatch(UiAction::Integration(IntegrationAction::Csl(CslTarget::Citation, action)))
}

/// 提取剪贴板操作中的纯文本。
fn copy(app: &mut AppState) -> String {
    let id = app.view.selected_paper().unwrap().id.clone();
    let Some(ClipboardAction::CopyText(text)) = csl(app, CslAction::Copy(id)).clipboard else {
        panic!("missing clipboard text: {:?}", app.view.integrations.citation);
    };
    text
}

/// 比较书目时忽略制表位呈现差异。
fn visible(text: &str) -> String { text.split_whitespace().collect::<Vec<_>>().join(" ") }

/// 启动单次请求的本机 CSL 服务。
fn serve_csl(response: &str) -> (String, JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    listener.set_nonblocking(true).unwrap();
    let response = response.to_owned();
    let handle = thread::spawn(move || reply_to_csl(listener, &response));
    (base, handle)
}

/// 记录请求路径并反馈固定样式资源。
fn reply_to_csl(listener: TcpListener, response: &str) -> String {
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    let mut stream = loop {
        match listener.accept() {
            Ok((stream, _)) => break stream,
            Err(err) if err.kind() == std::io::ErrorKind::WouldBlock && std::time::Instant::now() < deadline => {
                thread::sleep(Duration::from_millis(10));
            }
            Err(err) => panic!("mock CSL HTTP: {err}"),
        }
    };
    stream.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
    let mut request = [0; 2048];
    let size = stream.read(&mut request).unwrap();
    stream.write_all(response.as_bytes()).unwrap();
    String::from_utf8_lossy(&request[..size]).into_owned()
}

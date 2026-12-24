//! 通过本机浏览器扩展接口验证重复收藏与多版本 PDF 的保存。

use litboard_app::AppState;
use litboard_pdf_sys::{SamplePageSpec, build_sample_pdf};
use litboard_ui::UiAction;

/// 多次提交相同附件只存一次，新版本不覆盖旧文件。
#[test]
fn bridge_pdf_versions_are_distinct_and_searchable() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = AppState::open_library(dir.path(), dir.path()).unwrap();
    app.dispatch(UiAction::SubmitPasteBibtex("@article{ref,title={Bridge sample}}".into()));
    let id = app.view.visible_papers[0].id.clone();
    let port = app.bridge_manager_mut().start_on_port(0).unwrap();
    let token = app.bridge_manager_mut().token().to_owned();
    let url = format!("http://127.0.0.1:{port}/attach-pdf?paperId={id}&fileName=file.pdf");
    let first = pdf("BridgeNeedleOne");
    let second = pdf("BridgeNeedleTwo");
    for bytes in [&first, &second, &first] {
        ureq::post(&url).set("Content-Type", "application/pdf").set("X-LitBoard-Token", &token)
            .send_bytes(bytes).unwrap();
        app.poll_background_integrations();
    }
    app.bridge_manager_mut().stop();
    drop(app);
    let mut reopened = AppState::open_library(dir.path(), dir.path()).unwrap();
    let files = &reopened.view.visible_papers[0].attachments;
    assert_eq!(files.len(), 2);
    assert_eq!(std::fs::read(&files[0].path).unwrap(), second);
    assert_eq!(std::fs::read(&files[1].path).unwrap(), first);
    reopened.dispatch(UiAction::ToggleFulltextSearch);
    reopened.dispatch(UiAction::SearchChanged("BridgeNeedleTwo".into()));
    assert_eq!(reopened.view.visible_papers.len(), 1);
}

/// 构造本地文献样本。
fn pdf(title: &str) -> Vec<u8> {
    build_sample_pdf(title, &[SamplePageSpec::new(595.0, 842.0, &[title])], &[])
}

/// 页面链接从本机模拟服务取得，不联系外部站点。
#[test]
fn page_pdf_link_and_extended_bibliography_persist() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = AppState::open_library(dir.path(), dir.path()).unwrap();
    app.enable_pdf_import_enrichment();
    app.set_oa_url_policy(litboard_net::UrlPolicy::HttpsOrLocalhost);
    let port = app.bridge_manager_mut().start_on_port(0).unwrap();
    let token = app.bridge_manager_mut().token().to_owned();
    let (url, server) = page_pdf_server();
    let item = serde_json::json!({"title":"Bookmark", "pdfUrl":url,
        "volume":"30", "issue":"4", "pages":"10-15", "issn":"1234-5678", "date":"2025-06-08"});
    let response: serde_json::Value = serde_json::from_str(&ureq::post(&format!("http://127.0.0.1:{port}/save"))
        .set("Content-Type", "application/json").set("X-LitBoard-Token", &token)
        .send_string(&item.to_string()).unwrap().into_string().unwrap()).unwrap();
    assert_eq!(response["enrichPending"], true);
    let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while !app.view.visible_papers.first().is_some_and(|p| p.has_local_pdf) {
        app.poll_background_integrations();
        assert!(std::time::Instant::now() < end);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    server.join().unwrap();
    app.bridge_manager_mut().stop();
    drop(app);
    let reopened = AppState::open_library(dir.path(), dir.path()).unwrap();
    let p = &reopened.view.visible_papers[0];
    assert_eq!((&*p.volume, &*p.issue, &*p.pages, p.year), ("30", "4", "10-15", Some(2025)));
    assert_eq!(std::fs::read(&p.attachments[0].path).unwrap(), pdf("DownloadedSample"));
}

/// 只返回一个隔离的 PDF 样本。
fn page_pdf_server() -> (String, std::thread::JoinHandle<()>) {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/sample.pdf", listener.local_addr().unwrap());
    let worker = std::thread::spawn(move || {
        let (mut connection, _) = listener.accept().unwrap();
        let mut request = [0u8; 1024];
        let n = connection.read(&mut request).unwrap();
        assert!(request[..n].starts_with(b"GET /sample.pdf "));
        let bytes = pdf("DownloadedSample");
        write!(connection, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", bytes.len()).unwrap();
        connection.write_all(&bytes).unwrap();
    });
    (url, worker)
}

/// 移库后扩展仍使用原配对，把附件保存到新目录。
#[test]
fn bridge_follows_library_move() {
    let temp = tempfile::tempdir().unwrap();
    let (config, old, new) = (temp.path().join("cfg"), temp.path().join("old"), temp.path().join("new"));
    let mut app = AppState::open_library(&config, &old).unwrap();
    app.dispatch(UiAction::SubmitPasteBibtex("@article{m,title={Moving catalog}}".into()));
    let id = app.view.visible_papers[0].id.clone();
    let port = app.bridge_manager_mut().start_on_port(0).unwrap();
    let token = app.bridge_manager_mut().token().to_owned();
    app.view.settings.library_dir = new.to_string_lossy().into_owned();
    app.dispatch(UiAction::Settings(litboard_ui::SettingsAction::ApplyDataDirs));
    let url = format!("http://127.0.0.1:{port}/attach-pdf?paperId={id}&fileName=local.pdf");
    ureq::post(&url).set("Content-Type", "application/pdf").set("X-LitBoard-Token", &token)
        .send_bytes(&pdf("AfterLibraryMove")).unwrap();
    app.poll_background_integrations();
    app.bridge_manager_mut().stop();
    let attached = std::path::Path::new(&app.view.visible_papers[0].attachments[0].path);
    assert!(attached.is_file() && attached.starts_with(&new));
    assert!(!old.join("bridge_pdfs").exists());
}

/// 已被用户替换的受管原件保留，新上传独立登记。
#[test]
fn reupload_keeps_a_modified_managed_pdf() {
    let root = tempfile::tempdir().unwrap();
    let mut app = AppState::open_library(root.path(), root.path()).unwrap();
    app.dispatch(UiAction::SubmitPasteBibtex("@article{p,title={Local PDF}}".into()));
    let id = app.view.visible_papers[0].id.clone();
    let port = app.bridge_manager_mut().start_on_port(0).unwrap();
    let token = app.bridge_manager_mut().token().to_owned();
    let url = format!("http://127.0.0.1:{port}/attach-pdf?paperId={id}&fileName=local.pdf");
    let original = pdf("OriginalContent");
    post_pdf(&mut app, &url, &token, &original);
    let old = app.view.visible_papers[0].attachments[0].clone();
    let replacement = pdf("UserReplacement");
    std::fs::write(&old.path, &replacement).unwrap();
    post_pdf(&mut app, &url, &token, &original);
    post_pdf(&mut app, &url, &token, &original);
    let attachments = &app.view.visible_papers[0].attachments;
    assert_eq!(attachments.len(), 2);
    assert_eq!(attachments[1].id, old.id);
    assert_eq!(std::fs::read(&old.path).unwrap(), replacement);
    assert_eq!(std::fs::read(&attachments[0].path).unwrap(), original);
}

/// 向测试回环端口上传一个 PDF 并提交事件。
fn post_pdf(app: &mut AppState, url: &str, token: &str, bytes: &[u8]) {
    let reply = ureq::post(url).timeout(std::time::Duration::from_secs(3))
        .set("Content-Type", "application/pdf").set("X-LitBoard-Token", token)
        .send_bytes(bytes).unwrap();
    let status: serde_json::Value = reply.into_json().unwrap();
    assert_eq!(status["attached"], true);
    app.poll_background_integrations();
}

//! 补充对齐端到端集成测试：Word COM UTF-8 JSON 传参防注入、.docx 可刷新引文导出、GitHub Releases 更新检查、凭据透传与 OA PDF 下载防 SSRF。

#![forbid(unsafe_code)]

use litboard_app::AppState;
use litboard_app::live_enrich::{EnrichCredentials, EnrichHttpClient, lookup_metadata};
use litboard_app::live_oa_pdf::download_oa_pdf_bytes;
use litboard_app::live_update::check_github_release_sync;
use litboard_app::live_word_transport::encode_word_payload_json;
use litboard_integrations::{JournalRankProvider, WordCommand};
use litboard_net::UrlPolicy;
use litboard_platform::UpdateStatus;
use litboard_ui::{IntegrationAction, UiAction};
use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use zip::ZipArchive;

/// 创建隔离测试临时目录。
fn temp_dir(tag: &str) -> PathBuf {
    let ns = SystemTime::now().duration_since(UNIX_EPOCH).expect("time").as_nanos();
    let dir = std::env::temp_dir().join(format!("litboard-parity-{tag}-{ns}"));
    fs::create_dir_all(&dir).expect("mkdir");
    dir
}

/// ① 验证 Word COM JSON 参数编码对 `$()`、引号、换行、反引号及中英文混合文本零损坏、零注入。
#[test]
fn word_com_json_payload_preserves_special_chars_without_injection() {
    let tricky_title = "论文「深度$学习」: $(Write-Error INJECTED) `rm` \"quote\" 'apos'\r\n第二行";
    let cmd = WordCommand::Insert {
        payload_json: format!(r#"{{"version":1,"items":[{{"paperId":"p_1","note":"{}"}}]}}"#, tricky_title.replace('"', "\\\"")),
        rendered_text: tricky_title.to_owned(),
    };
    let encoded = encode_word_payload_json("C:\\docs\\论文$1.docx", &cmd).expect("encode json");
    let parsed: serde_json::Value = serde_json::from_str(&encoded).expect("valid utf8 json");
    assert_eq!(parsed["op"], "insert");
    assert_eq!(parsed["documentId"], "C:\\docs\\论文$1.docx");
    assert_eq!(parsed["renderedText"], tricky_title);

    #[cfg(target_os = "windows")]
    {
        let dir = temp_dir("ps-json");
        let file = dir.join("payload.json");
        fs::write(&file, encoded.as_bytes()).expect("write json");
        let ps = "$p = Get-Content -LiteralPath $env:LITBOARD_WORD_JSON -Raw -Encoding UTF8 | ConvertFrom-Json; [Console]::OutputEncoding=[Text.Encoding]::UTF8; Write-Output $p.renderedText";
        let out = std::process::Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command", ps])
            .env("LITBOARD_WORD_JSON", &file)
            .output()
            .expect("powershell");
        assert!(out.status.success(), "ps stderr: {}", String::from_utf8_lossy(&out.stderr));
        let stdout = String::from_utf8_lossy(&out.stdout).trim_end_matches(['\r', '\n']).to_owned();
        assert_eq!(stdout, tricky_title);
        let _ = fs::remove_dir_all(&dir);
    }
}

/// ② 验证导出的 `.docx` 为合法 ZIP 归档且 `word/document.xml` 含完整 `ADDIN LitBoard.Citation.1` 与参考文献域。
#[test]
fn export_refreshable_docx_is_valid_zip_with_litboard_citation_fields() {
    let dir = temp_dir("docx");
    let mut state = AppState::open_library(&dir, &dir).expect("open");
    state.dispatch(UiAction::SubmitPasteBibtex(
        r#"@article{a2025, title={Rust & CPUI <Fast> Engine}, author={Lin, Ze}, year={2025}, journal={Nature}}
@article{b2024, title={SQLite WAL Architecture}, author={Chen, Wei}, year={2024}, journal={Science}}"#.into(),
    ));
    let out_docx = dir.join("export.docx");
    let fx = state.dispatch(UiAction::Integration(IntegrationAction::ExportWordDocxTo(
        out_docx.to_string_lossy().into_owned(),
    )));
    assert!(fx.toast.as_deref().unwrap_or("").contains("已导出 Word"));

    let file = fs::File::open(&out_docx).expect("open docx");
    let mut archive = ZipArchive::new(file).expect("valid zip");
    assert!(archive.by_name("[Content_Types].xml").is_ok());
    assert!(archive.by_name("_rels/.rels").is_ok());
    let mut doc_xml = String::new();
    archive.by_name("word/document.xml").expect("document.xml").read_to_string(&mut doc_xml).expect("read xml");
    assert!(doc_xml.contains("ADDIN LitBoard.Citation.1"));
    assert!(doc_xml.contains("ADDIN LitBoard.Bibliography.1"));
    assert!(doc_xml.contains("Rust &amp; CPUI &lt;Fast&gt; Engine"));
    assert!(doc_xml.contains("w:fldCharType=\"begin\""));
    let _ = fs::remove_dir_all(&dir);
}

/// 记录测试 HTTP 请求 `(URL, 请求头列表)`。
type RecordedCall = (String, Vec<(String, String)>);

/// 模拟固定 HTTP 响应客户端（用于更新检查与凭据透传断言）。
struct StaticClient {
    status: u16,
    body: String,
    fail_err: Option<String>,
    recorded: Mutex<Vec<RecordedCall>>,
}

impl EnrichHttpClient for StaticClient {
    fn get_text(&self, url: &str, headers: &[(&str, &str)]) -> Result<(u16, String), String> {
        let hdrs = headers.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect();
        self.recorded.lock().expect("lock").push((url.to_owned(), hdrs));
        if let Some(err) = &self.fail_err {
            return Err(err.clone());
        }
        Ok((self.status, self.body.clone()))
    }

    fn post_text(&self, _url: &str, _headers: &[(&str, &str)], _body: &[u8]) -> Result<(u16, String), String> {
        Ok((404, "{}".into()))
    }
}

/// ③ 验证 GitHub Releases 版本比较（已是最新 / 发现新版 / 网络错误）及 `AppState` 非阻塞回显。
#[test]
fn github_release_update_check_handles_up_to_date_available_and_error() {
    let same = StaticClient {
        status: 200,
        body: r#"{"tag_name":"v0.2.0","html_url":"https://github.com/L1nze/LitBoard/releases/tag/v0.2.0"}"#.into(),
        fail_err: None, recorded: Mutex::new(Vec::new()),
    };
    assert_eq!(check_github_release_sync(&same, "0.2.0"), UpdateStatus::UpToDate { current_version: "v0.2.0".into() });

    let newer = Arc::new(StaticClient {
        status: 200,
        body: r####"{"tag_name":"v2.1.0","html_url":"https://github.com/L1nze/LitBoard/releases/tag/v2.1.0","body":"### 新增\n- 更醒目的更新横幅与红点胶囊"}"####.into(),
        fail_err: None, recorded: Mutex::new(Vec::new()),
    });
    assert_eq!(
        check_github_release_sync(newer.as_ref(), "2.0.0"),
        UpdateStatus::Available {
            version: "v2.1.0".into(),
            release_url: "https://github.com/L1nze/LitBoard/releases/tag/v2.1.0".into(),
        }
    );

    let broken = Arc::new(StaticClient { status: 503, body: String::new(), fail_err: Some("offline".into()), recorded: Mutex::new(Vec::new()) });
    assert!(matches!(check_github_release_sync(broken.as_ref(), "2.0.0"), UpdateStatus::Error(_)));

    let mut state = AppState::with_synthetic_count(4);
    state.set_update_client(broken);
    state.schedule_startup_update_check(0);
    wait_until(|| { state.poll_background_integrations(); !matches!(state.update_status, UpdateStatus::Checking) });
    assert!(state.view.update_status_text.starts_with("v2."), "silent error must not clutter status: {}", state.view.update_status_text);

    state.set_update_client(newer.clone());
    state.dispatch(UiAction::CheckUpdates);
    wait_until(|| { state.poll_background_integrations(); state.view.integrations.update_release_url.is_some() });
    assert_eq!(state.view.update_status_text, "发现新版 v2.1.0");
    assert_eq!(state.view.integrations.update_available_version.as_deref(), Some("v2.1.0"));
    assert!(state.view.integrations.update_release_notes.contains("更新横幅"));
    assert!(!state.view.integrations.update_banner_dismissed);

    state.dispatch(UiAction::Integration(IntegrationAction::SkipUpdateVersion("v2.1.0".into())));
    assert_eq!(state.settings.ignored_update_version, "v2.1.0");
    assert!(state.view.integrations.update_banner_dismissed);
    state.set_update_client(newer);
    state.schedule_startup_update_check(0);
    wait_until(|| { state.poll_background_integrations(); !matches!(state.update_status, UpdateStatus::Checking) });
    assert!(state.view.integrations.update_banner_dismissed, "skipped version must stay dismissed on silent check");
}

/// ④ 验证凭据透传、防 SSRF 拦截、`%PDF-` 魔数校验与本地 `127.0.0.1` OA PDF 下载挂入 SQLite。
#[test]
fn oa_pdf_download_validates_ssrf_pdf_magic_and_persists_to_sqlite() {
    let creds = EnrichCredentials {
        openalex_email: "researcher@example.edu".into(),
        openalex_api_key: "oa_secret_key".into(),
        s2_api_key: "s2_secret_key".into(),
        journal_provider: JournalRankProvider::SciGreat,
        journal_api_key: "jr_key".into(),
    };
    let spy = StaticClient { status: 404, body: "{}".into(), fail_err: None, recorded: Mutex::new(Vec::new()) };
    let _ = lookup_metadata(&spy, "10.1000/cred-test", &creds);
    let calls = spy.recorded.lock().expect("lock").clone();
    assert!(calls.iter().any(|(u, _)| u.contains("mailto=researcher%40example.edu") && u.contains("api_key=oa_secret_key")));
    assert!(calls.iter().any(|(u, h)| u.contains("semanticscholar.org") && h.iter().any(|(k, v)| k == "x-api-key" && v == "s2_secret_key")));

    let (port, server_handle) = spawn_local_pdf_server();
    let good_url = format!("http://127.0.0.1:{port}/good.pdf");
    let bad_url = format!("http://127.0.0.1:{port}/not-a-pdf.html");

    assert!(download_oa_pdf_bytes(&good_url, UrlPolicy::PublicHttpsOnly, 1024 * 1024).is_err());
    assert!(download_oa_pdf_bytes("https://10.0.0.1/private.pdf", UrlPolicy::PublicHttpsOnly, 1024 * 1024).is_err());
    assert!(download_oa_pdf_bytes("file:///C:/Windows/win.ini", UrlPolicy::PublicHttpsOnly, 1024 * 1024).is_err());
    assert!(download_oa_pdf_bytes(&bad_url, UrlPolicy::HttpsOrLocalhost, 1024 * 1024).is_err());

    let dir = temp_dir("oapdf");
    let mut state = AppState::open_library(&dir, &dir).expect("open");
    state.dispatch(UiAction::SubmitPasteBibtex(r#"@article{oa2025, title={Open Access Paper}, author={Lin, Ze}, year={2025}, doi={10.1000/oa1}}"#.into()));
    let pid = state.view.visible_papers[0].id.clone();
    let oa_client = Arc::new(StaticClient {
        status: 200,
        body: format!(r#"{{"id":"https://openalex.org/W1","title":"Open Access Paper","best_oa_location":{{"pdf_url":"{good_url}"}}}}"#),
        fail_err: None, recorded: Mutex::new(Vec::new()),
    });
    state.set_enrich_client(oa_client);
    state.set_enrich_credentials(creds);
    state.set_oa_url_policy(UrlPolicy::HttpsOrLocalhost);
    state.dispatch(UiAction::Integration(IntegrationAction::FetchPaperOaPdf(pid)));
    wait_until(|| { state.poll_background_integrations(); state.view.integrations.enrich.pdf_fetching_id.is_none() });
    assert!(state.view.visible_papers[0].has_local_pdf);
    drop(state);

    let reopened = AppState::open_library(&dir, &dir).expect("reopen");
    assert!(reopened.view.visible_papers[0].has_local_pdf);
    let _ = server_handle.join();
    let _ = fs::remove_dir_all(&dir);
}

/// 启动本地 `127.0.0.1:0` 临时测试 HTTP 服务，响应 `/good.pdf` 与 `/not-a-pdf.html`。
fn spawn_local_pdf_server() -> (u16, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let handle = thread::spawn(move || {
        for _ in 0..2 {
            let Ok((mut stream, _)) = listener.accept() else { break };
            let mut req = [0u8; 1024];
            let n = stream.read(&mut req).unwrap_or(0);
            let head = String::from_utf8_lossy(&req[..n]);
            let (ct, body): (&str, &[u8]) = if head.contains("/good.pdf") {
                ("application/pdf", b"%PDF-1.7\n1 0 obj<<>>endobj\n%%EOF")
            } else {
                ("text/html", b"<html><body>Sign in required</body></html>")
            };
            let resp = format!("HTTP/1.1 200 OK\r\nContent-Type: {ct}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
            let _ = stream.write_all(resp.as_bytes());
            let _ = stream.write_all(body);
        }
    });
    (port, handle)
}

fn wait_until(mut cond: impl FnMut() -> bool) {
    for _ in 0..120 {
        if cond() { return; }
        thread::sleep(Duration::from_millis(25));
    }
    panic!("condition timed out");
}

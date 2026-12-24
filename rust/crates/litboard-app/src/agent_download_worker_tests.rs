//! 下载使用同一轮令牌，主库与全文索引只在有效提交后更新。
use super::*;
use litboard_research::ResearchWork;
use litboard_ui::UiAction;
use litboard_library::WorkspaceService;
use litboard_net::{HttpRequest, HttpResponse, MockHttpClient, NetError, SseStream};
use litboard_pdf_sys::{SamplePageSpec, build_sample_pdf};
use litboard_protocol::JsonPayload;
use litboard_search::FulltextStore;
use litboard_types::RequestId;
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// 创建含单篇文献的隔离应用状态。
fn fixture() -> (tempfile::TempDir, AppState) {
    let dir = tempfile::tempdir().unwrap();
    let mut svc = WorkspaceService::open(dir.path(), dir.path()).unwrap();
    svc.replace_all(serde_json::from_value(json!({"papers":[{"id":"p1","title":"Test"}]})).unwrap()).unwrap();
    drop(svc);
    let app = AppState::open_library(dir.path(), dir.path()).unwrap();
    (dir, app)
}

/// 构造向已有文献下载附件的域命令。
fn command() -> CommandEnvelope {
    let payload = json!({"args":{"items":[{"paperId":"p1","title":"Test","url":"https://example.org/test.pdf"}]}});
    CommandEnvelope::new(RequestId::new("test-download").unwrap(), "library:download-pdfs", JsonPayload::new(payload.to_string()))
}

/// 构造返回合成PDF正文的成功响应。
fn pdf_response() -> HttpResponse {
    HttpResponse { status: 200, headers: Default::default(), body: build_sample_pdf("Test", &[SamplePageSpec::new(595.0, 842.0, &["DownloadNeedle"])], &[]) }
}

/// 模拟下载并准备待提交附件。
fn prepared(cancel: &CancelToken) -> PreparedDownloads {
    let http = MockHttpClient::default();
    http.push_response(Ok(pdf_response()));
    PreparedDownloads::prepare(&command(), None, &http, &PdfAccess::default(), cancel, || PermissionMode::Auto, true).unwrap()
}

struct BlockingHttp(mpsc::Sender<()>);
impl HttpClient for BlockingHttp {
    /// 等待取消信号后返回延迟到达的PDF响应。
    fn send(&self, _: &HttpRequest, cancel: &CancelToken) -> Result<HttpResponse, NetError> {
        self.0.send(()).unwrap();
        let end = Instant::now() + Duration::from_secs(5);
        while Instant::now() < end {
            if cancel.is_cancelled() { return Ok(pdf_response()); }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("download did not receive turn cancellation");
    }
    /// 拒绝下载测试中意外发起的流式请求。
    fn send_stream(&self, _: &HttpRequest, _: &CancelToken) -> Result<SseStream, NetError> { unreachable!() }
}

/// 验证后台读取期间取消会拒收迟到附件。
#[test]
fn cancel_during_background_read_rejects_late_pdf() {
    let (dir, app) = fixture();
    let cancel = CancelToken::new();
    let worker_token = cancel.clone();
    let (tx, rx) = mpsc::channel();
    let thread = std::thread::spawn(move || PreparedDownloads::prepare(&command(), None, &BlockingHttp(tx), &PdfAccess::default(), &worker_token, || PermissionMode::Full, false));
    rx.recv_timeout(Duration::from_secs(5)).unwrap();
    cancel.cancel();
    assert!(thread.join().unwrap().is_err());
    assert!(app.workspace_ref().papers[0].attachments.is_empty());
    assert!(WorkspaceService::open(dir.path(), dir.path()).unwrap().workspace().papers[0].attachments.is_empty());
}

/// 验证下载后取消阻止排队提交并清理暂存目录。
#[test]
fn cancel_after_download_rejects_queued_commit_and_cleans_stage() {
    let (dir, mut app) = fixture();
    let cancel = CancelToken::new();
    let files = prepared(&cancel);
    let stage = files.dir.clone();
    assert!(files.items[0].pdf.path.is_file());
    cancel.cancel();
    assert!(app.commit_agent_downloads("unused-explicit-target", files, &cancel, true).is_err());
    assert!(!stage.exists());
    assert!(WorkspaceService::open(dir.path(), dir.path()).unwrap().workspace().papers[0].attachments.is_empty());
}

/// 验证获批下载保存受管附件及全文索引。
#[test]
fn approved_download_uses_managed_attachment_and_index() {
    let (dir, mut app) = fixture();
    let cancel = CancelToken::new();
    let files = prepared(&cancel);
    let stage = files.dir.clone();
    let receipt = app.commit_agent_downloads("unused-explicit-target", files, &cancel, true).unwrap();
    assert_eq!(receipt["ok"], true, "{receipt}");
    assert_eq!(receipt["count"], 1);
    assert!(!stage.exists());
    let saved = WorkspaceService::open(dir.path(), dir.path()).unwrap();
    let attachment = &saved.workspace().papers[0].attachments[0];
    assert!(!attachment.fingerprint.is_empty());
    assert!(std::path::Path::new(&attachment.path).is_file());
    let ft = FulltextStore::open_library(dir.path()).unwrap();
    assert!(ft.get("p1", attachment.id.as_str(), false).unwrap().is_some());
}

/// 验证权限收紧后未获批下载无法提交。
#[test]
fn unapproved_download_is_blocked_after_permission_tightens() {
    let (dir, mut app) = fixture();
    let cancel = CancelToken::new();
    let files = prepared(&cancel);
    app.permission_mode = PermissionMode::Auto;
    assert!(app.commit_agent_downloads("unused-explicit-target", files, &cancel, false).is_err());
    assert!(WorkspaceService::open(dir.path(), dir.path()).unwrap().workspace().papers[0].attachments.is_empty());
}

/// 构造含标识、DOI和开放获取地址的调研文献。
fn research_work(id: &str, doi: &str) -> ResearchWork {
    ResearchWork { id: id.into(), doi: doi.into(), title: "Test".into(), oa_url: "https://example.org/test.pdf".into(), ..Default::default() }
}

/// 向调研库写入合成文献。
fn seed_works(app: &AppState, works: &[ResearchWork]) {
    app.research_db.as_ref().unwrap().with_db_mut(|db| db.upsert_works(works)).unwrap();
}

/// 封装指定通道和参数的域命令。
fn domain_command(channel: &str, args: Value) -> CommandEnvelope {
    CommandEnvelope::new(RequestId::new("test-domain").unwrap(), channel, JsonPayload::new(json!({"args":args}).to_string()))
}

/// 模拟按文献标识下载至会话并返回文件引用。
fn session_download(app: &mut AppState, sid: &str, id: &str) -> String {
    let cmd = domain_command("library:download-pdfs", json!({"workIds":[id]}));
    let http = MockHttpClient::default();
    http.push_response(Ok(pdf_response()));
    let cancel = CancelToken::new();
    let files = PreparedDownloads::prepare(&cmd, app.research_db.as_deref(), &http, &PdfAccess::default(), &cancel, || PermissionMode::Auto, true).unwrap();
    assert_eq!(http.recorded_requests().len(), 1);
    let receipt = app.commit_agent_downloads(sid, files, &cancel, true).unwrap();
    assert_eq!(receipt["ok"], true, "{receipt}");
    assert_eq!(receipt["results"][0]["workId"], id);
    receipt["results"][0]["file"].as_str().unwrap().to_owned()
}

/// 构造会话PDF入库域命令。
fn import_command(file: &str, id: &str) -> CommandEnvelope {
    domain_command("library:add-pdfs-to-folder", json!({"files":[{"file":file,"workId":id}]}))
}

/// 验证按标识下载留在会话，入库补元数据和索引且去重。
#[test]
fn work_id_download_is_session_only_then_imports_with_real_metadata_and_index() {
    let (dir, mut app) = fixture();
    seed_works(&app, &[research_work("W123456", "10.1000/first")]);
    let (entry, _) = app.agent_store.create("Downloads", "mock").unwrap();
    let file = session_download(&mut app, &entry.id, "W123456");
    assert_eq!(app.workspace_ref().papers.len(), 1);
    assert!(app.workspace_ref().papers[0].attachments.is_empty());
    let saved = app.agent_store.read(&entry.id).unwrap();
    assert_eq!(saved.attachments[0].research_work_id, "W123456");
    assert_eq!(saved.attachments[0].fingerprint.len(), 64);
    let cancel = CancelToken::new();
    let result = app.apply_agent_domain_command(import_command(&file, "W123456"), &entry.id, &cancel).unwrap();
    assert_eq!(result["ok"], true, "{result}");
    let id = result["files"][0]["paperId"].as_str().unwrap();
    let persisted = WorkspaceService::open(dir.path(), dir.path()).unwrap();
    let paper = persisted.workspace().papers.iter().find(|p| p.id.as_str() == id).unwrap();
    assert_eq!(paper.doi, "10.1000/first");
    assert_eq!(paper.research_ids, ["W123456"]);
    let att = &paper.attachments[0];
    assert!(FulltextStore::open_library(dir.path()).unwrap().get(id, att.id.as_str(), false).unwrap().is_some());
    let again = app.apply_agent_domain_command(import_command(&file, "W123456"), &entry.id, &cancel).unwrap();
    assert_eq!(again["files"][0]["paperId"], id);
    assert_eq!(app.agent_paper(id).unwrap().attachments.len(), 1);
    assert_eq!(app.workspace_ref().papers.len(), 2);
}

/// 验证错误文献、跨会话引用及篡改附件均被拒绝。
#[test]
fn session_pdf_rejects_wrong_work_cross_session_and_tampered_content() {
    let (_dir, mut app) = fixture();
    seed_works(&app, &[research_work("W123456", "10.1000/first"), research_work("W123457", "10.1000/second")]);
    let (entry, _) = app.agent_store.create("Source", "mock").unwrap();
    let (other, _) = app.agent_store.create("Other", "mock").unwrap();
    let file = session_download(&mut app, &entry.id, "W123456");
    let cancel = CancelToken::new();
    for (sid, id) in [(&entry.id, "W123457"), (&other.id, "W123456")] {
        let receipt = app.apply_agent_domain_command(import_command(&file, id), sid, &cancel).unwrap();
        assert_eq!(receipt["ok"], false, "{receipt}");
    }
    let (_, path) = app.agent_store.registered_attachment(&entry.id, &file).unwrap();
    std::fs::write(path, build_sample_pdf("Replaced", &[SamplePageSpec::new(595.0, 842.0, &["other PDF"])], &[])).unwrap();
    let receipt = app.apply_agent_domain_command(import_command(&file, "W123456"), &entry.id, &cancel).unwrap();
    assert_eq!(receipt["ok"], false);
    assert!(receipt["files"][0]["error"].as_str().unwrap().contains("内容已变化"));
    assert_eq!(app.workspace_ref().papers.len(), 1);
}

/// 验证收藏使用当前文件夹并按DOI匹配文献。
#[test]
fn collect_uses_current_folder_and_doi_not_title() {
    let (dir, mut app) = fixture();
    let mut paper = app.agent_paper("p1").unwrap();
    paper.doi = "10.1000/first".into();
    app.persist_paper(paper).unwrap();
    seed_works(&app, &[research_work("W123456", "https://doi.org/10.1000/FIRST"), research_work("W123457", "10.1000/second")]);
    app.dispatch(UiAction::CreateFolder { name: "Chosen".into(), parent_id: String::new() });
    let folder = app.view.folders.iter().find(|f| f.name == "Chosen").unwrap().id.clone();
    app.dispatch(UiAction::SelectFolder(Some(folder.clone())));
    let cmd = domain_command("library:collect-papers", json!({"workIds":["W123456","W123457"]}));
    let result = app.apply_agent_domain_command(cmd, "test", &CancelToken::new()).unwrap();
    assert_eq!(result["ok"], true, "{result}");
    assert_eq!(result["added"], 1);
    assert_eq!(result["merged"], 1);
    assert_eq!(result["items"][0]["paperId"], "p1");
    let saved = WorkspaceService::open(dir.path(), dir.path()).unwrap();
    assert_eq!(saved.workspace().papers.len(), 2);
    assert!(saved.workspace().papers.iter().all(|p| p.folder_ids.contains(&folder) && p.research_ids.len() == 1));
}

/// 验证仅地址下载留在会话，超量请求提前拒绝。
#[test]
fn url_only_download_stays_in_session_and_limit_rejects_before_network() {
    let (_dir, mut app) = fixture();
    let (entry, _) = app.agent_store.create("Unbound", "mock").unwrap();
    let item = json!({"url":"https://example.org/test.pdf","title":"Only download"});
    let http = MockHttpClient::default();
    let cancel = CancelToken::new();
    let over = domain_command("library:download-pdfs", json!({"items":vec![item.clone();6]}));
    assert!(PreparedDownloads::prepare(&over, None, &http, &PdfAccess::default(), &cancel, || PermissionMode::Auto, true).is_err());
    assert!(http.recorded_requests().is_empty());
    http.push_response(Ok(pdf_response()));
    let cmd = domain_command("library:download-pdfs", json!({"items":[item]}));
    let files = PreparedDownloads::prepare(&cmd, None, &http, &PdfAccess::default(), &cancel, || PermissionMode::Auto, true).unwrap();
    let receipt = app.commit_agent_downloads(&entry.id, files, &cancel, true).unwrap();
    assert_eq!(receipt["ok"], true);
    assert_eq!(app.workspace_ref().papers.len(), 1);
    assert!(app.workspace_ref().papers[0].attachments.is_empty());
    assert_eq!(app.agent_store.read(&entry.id).unwrap().attachments.len(), 1);
}

/// 验证会话文件入库复用同指纹附件并拒绝DOI冲突。
#[test]
fn session_intake_reuses_matching_fingerprint_and_rejects_conflicting_doi() {
    let (_dir, mut app) = fixture();
    let cancel = CancelToken::new();
    app.commit_agent_downloads("explicit-target", prepared(&cancel), &cancel, true).unwrap();
    seed_works(&app, &[research_work("W123456", "10.1000/first"), research_work("W123457", "10.1000/second")]);
    let (entry, _) = app.agent_store.create("Fingerprint", "mock").unwrap();
    let first = session_download(&mut app, &entry.id, "W123456");
    let receipt = app.apply_agent_domain_command(import_command(&first, "W123456"), &entry.id, &cancel).unwrap();
    assert_eq!(receipt["files"][0]["paperId"], "p1");
    assert_eq!(app.agent_paper("p1").unwrap().attachments.len(), 1);
    assert_eq!(app.agent_paper("p1").unwrap().research_ids, ["W123456"]);
    let second = session_download(&mut app, &entry.id, "W123457");
    let receipt = app.apply_agent_domain_command(import_command(&second, "W123457"), &entry.id, &cancel).unwrap();
    assert_eq!(receipt["ok"], false);
    assert!(receipt["files"][0]["error"].as_str().unwrap().contains("DOI 冲突"));
    assert_eq!(app.workspace_ref().papers.len(), 1);
}

/// 验证取消会话文件入库后主库未新增文献。
#[test]
fn cancelled_session_intake_does_not_create_main_library_entry() {
    let (dir, mut app) = fixture();
    seed_works(&app, &[research_work("W123456", "10.1000/first")]);
    let (entry, _) = app.agent_store.create("Cancelled", "mock").unwrap();
    let file = session_download(&mut app, &entry.id, "W123456");
    let cancel = CancelToken::new();
    cancel.cancel();
    let receipt = app.apply_agent_domain_command(import_command(&file, "W123456"), &entry.id, &cancel).unwrap();
    assert_eq!(receipt["ok"], false);
    assert_eq!(app.agent_store.read(&entry.id).unwrap().attachments.len(), 1);
    assert_eq!(WorkspaceService::open(dir.path(), dir.path()).unwrap().workspace().papers.len(), 1);
}

#[path = "agent_download_extended_tests.rs"]
mod extended;

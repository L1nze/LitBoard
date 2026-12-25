//! 用本地模拟服务核对 PDF 自动补全的请求边界、回退、超时和落盘。

use super::*;
use litboard_pdf_sys::{SamplePageSpec, build_sample_pdf};
use std::sync::Mutex;

#[derive(Default)]
struct Stub {
    calls: Mutex<Vec<String>>,
    delay: Duration,
    direct: bool,
    wrong_title: bool,
}

const ARTICLE: &str = r#"{"title":["A Reliable Research Title"],"DOI":"10.1234/trial","issued":{"date-parts":[[2025]]},"volume":"12","issue":3,"page":"61-69","author":[{"family":"Reader","given":"Jo"}]}"#;

impl EnrichHttpClient for Stub {
    /// 拒绝所有非预期的请求和自定义请求头。
    fn get_text(&self, url: &str, headers: &[(&str, &str)]) -> Result<(u16, String), String> {
        assert!(headers.is_empty());
        self.calls.lock().unwrap().push(url.to_owned());
        std::thread::sleep(self.delay);
        if self.direct && url.contains("/works/10.1234") {
            return Ok((200, format!(r#"{{"message":{ARTICLE}}}"#)));
        }
        if url.contains("query.title=") {
            let article = if self.wrong_title { r#"{"title":["Unrelated article"],"DOI":"10.1234/trial"}"# } else { ARTICLE };
            return Ok((200, format!(r#"{{"message":{{"items":[{article}]}}}}"#)));
        }
        if self.wrong_title && url.contains("api.openalex.org/works?search=") {
            return Ok((200, r#"{"results":[{"title":"A Reliable Research Title","doi":"https://doi.org/10.1234/wrong"},{"title":"A Reliable Research Title","doi":"https://doi.org/10.1234/trial"}]}"#.into()));
        }
        if url.contains("/sources?filter=issn:") {
            return Ok((200, r#"{"results":[{"display_name":"Research","alternate_titles":["研究学报"]}]}"#.into()));
        }
        Ok((404, String::new()))
    }

    /// 测试中不允许上传。
    fn post_text(&self, _: &str, _: &[(&str, &str)], _: &[u8]) -> Result<(u16,String),String> {
        panic!("unexpected POST");
    }
}

/// 在独立数据库注入模拟 REST 客户端。
fn fixture(stub: Arc<Stub>) -> (tempfile::TempDir, AppState) {
    let root = tempfile::tempdir().unwrap();
    let mut app = AppState::open_library(root.path(), root.path()).unwrap();
    app.enable_pdf_import_enrichment();
    app.integrations.enrich.pdf.as_mut().unwrap().transport = Some(stub);
    (root, app)
}

/// 用公开检索字段和非查询的私有文本生成样本。
fn source(root: &std::path::Path) -> std::path::PathBuf {
    let path = root.join("private-filename.pdf");
    let lines = ["Title: A Reliable Research Title", "Author: Local Writer",
        "DOI: 10.1234/trial", "ISSN: 1234-5678", "Abstract: PrivateAbstract", "Keywords: PrivateKeywords"];
    let page = SamplePageSpec::new(595.0, 842.0, &lines);
    std::fs::write(&path, build_sample_pdf("Untitled", &[page], &[])).unwrap();
    path
}

/// 驱动后台事件直到本次队列清空。
fn finish(app: &mut AppState) {
    let end = Instant::now() + Duration::from_secs(5);
    loop {
        let messages = app.poll_background_integrations();
        assert!(messages.is_empty(), "{messages:?}");
        let pool = app.integrations.enrich.pdf.as_ref().unwrap();
        if pool.active == 0 && pool.queue.is_empty() { break; }
        assert!(Instant::now() < end);
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// 文件导入只发题录检索字段，按 DOI、题名、ISSN 回退。
#[test]
fn import_uses_only_lookup_fields_and_persists() {
    let stub = Arc::new(Stub::default());
    let (root, mut app) = fixture(stub.clone());
    app.import_local_files(&[source(root.path())]);
    assert_eq!(app.view.visible_papers.len(), 1);
    finish(&mut app);
    let calls = stub.calls.lock().unwrap().clone();
    assert_eq!(calls, [
        "https://api.crossref.org/works/10.1234%2Ftrial",
        "https://api.openalex.org/works/https://doi.org/10.1234%2Ftrial",
        "https://api.semanticscholar.org/graph/v1/paper/DOI:10.1234%2Ftrial?fields=title,authors,year,venue,abstract,externalIds,citationCount,url,journal,openAccessPdf",
        "https://api.crossref.org/works?query.title=A%20Reliable%20Research%20Title&rows=3",
        "https://api.openalex.org/sources?filter=issn:1234-5678&per-page=5",
    ]);
    app.import_local_files(&[source(root.path())]);
    finish(&mut app);
    assert_eq!(stub.calls.lock().unwrap().len(), calls.len());
    drop(app);
    let reopened = AppState::open_library(root.path(), root.path()).unwrap();
    let row = &reopened.view.visible_papers[0];
    assert_eq!(row.venue, "研究学报");
    assert_eq!(row.year, Some(2025));
    assert_eq!((&*row.volume, &*row.issue, &*row.pages), ("12", "3", "61-69"));
    assert!(row.authors.contains("Writer") && !row.authors.contains("Reader"));
    assert!(row.abstract_text.contains("PrivateAbstract"));
}

/// 迟到的结果不落库，超时后不再发送回退请求。
#[test]
fn deadline_is_shared_and_preserves_local_data() {
    let stub = Arc::new(Stub { direct: true, delay: Duration::from_millis(80), ..Default::default() });
    let (root, mut app) = fixture(stub.clone());
    let pool = app.integrations.enrich.pdf.as_mut().unwrap();
    assert_eq!(pool.budget, Duration::from_secs(8));
    pool.budget = Duration::from_millis(30);
    app.import_local_files(&[source(root.path())]);
    let local = app.workspace_ref().clone();
    finish(&mut app);
    assert_eq!(stub.calls.lock().unwrap().len(), 1);
    assert_eq!(app.workspace_ref(), &local);
}

/// DOI 命中后无需再查题名，原有刊名保留。
#[test]
fn doi_match_skips_title_and_rejects_conflicting_results() {
    let stub = Stub { direct: true, ..Default::default() };
    let query = Query::new("10.1234/trial", "A Reliable Research Title", "");
    let (result, exact) = query.lookup(&stub, Instant::now()+BUDGET).unwrap();
    assert!(exact);
    assert_eq!(result.year, Some(2025));
    assert_eq!(stub.calls.lock().unwrap().len(), 1);
    for query in [
        Query::new("", "This is a completely different paper", ""),
        Query::new("10.1234/other", "A Reliable Research Title", ""),
    ] {
        assert!(query.lookup(&stub, Instant::now()+BUDGET).is_none());
    }
}

/// 题名回退须继续筛选，拒绝冲突 DOI。
#[test]
fn title_lookup_continues_after_wrong_candidate() {
    let stub = Stub { wrong_title: true, ..Default::default() };
    let query = Query::new("10.1234/trial", "A Reliable Research Title", "");
    let (result, exact) = query.lookup(&stub, Instant::now()+BUDGET).unwrap();
    assert!(!exact);
    assert_eq!(result.doi,"10.1234/trial");
    assert_eq!(result.source,"OpenAlex");
    assert!(stub.calls.lock().unwrap().iter().any(|url| url.contains("api.openalex.org/works?search=")));
}

/// 切换库后即使有相同 ID 也不接收旧响应。
#[test]
fn resetting_queue_discards_inflight_results() {
    let (root, mut app) = fixture(Arc::new(Stub { direct: true, ..Default::default() }));
    app.import_local_files(&[source(root.path())]);
    let previous = app.workspace_ref().clone();
    app.reset_pdf_lookups();
    app.poll_background_integrations();
    assert_eq!(app.workspace_ref(), &previous);
}

/// 不将路径和不完整标识交给服务。
#[test]
fn skips_paths_and_malformed_fields() {
    let q = Query::new("10.1234/secret?path=data", r"D:\secret\name.pdf", "1234-5678/extra");
    let stub = Stub::default();
    assert!(q.lookup(&stub, Instant::now()+BUDGET).is_none());
    assert!(stub.calls.lock().unwrap().is_empty());
}

/// 没有可信题名时按 DOI 补题名，不查询文件名。
#[test]
fn doi_fills_fallback_title_without_using_filename() {
    let stub = Arc::new(Stub { direct: true, ..Default::default() });
    let (root, mut app) = fixture(stub.clone());
    let path = root.path().join("confidential_name.pdf");
    let page = SamplePageSpec::new(595.0, 842.0, &["DOI: 10.1234/trial"]);
    std::fs::write(&path, build_sample_pdf("Untitled", &[page], &[])).unwrap();
    app.import_local_files(&[path]);
    finish(&mut app);
    assert_eq!(app.view.visible_papers[0].title, "A Reliable Research Title");
    assert_eq!(*stub.calls.lock().unwrap(), ["https://api.crossref.org/works/10.1234%2Ftrial"]);
}

/// 普通文件、手动挂附件和未识别文档都不自动出网。
#[test]
fn local_files_without_lookup_keys_stay_offline() {
    use litboard_ui::UiAction;
    let stub = Arc::new(Stub::default());
    let (root, mut app) = fixture(stub.clone());
    let path = root.path().join("private_name.pdf");
    let page = SamplePageSpec::new(595.0, 842.0, &["Unlabelled paragraph of private body text"]);
    std::fs::write(&path, build_sample_pdf("Untitled", &[page], &[])).unwrap();
    let doc = root.path().join("notes.docx");
    std::fs::write(&doc, b"synthetic").unwrap();
    app.import_local_files(&[path, doc]);
    let paper_id = app.view.visible_papers[0].id.clone();
    app.dispatch(UiAction::AttachFilesToPaper {
        paper_id, paths: vec![source(root.path()).to_string_lossy().into_owned()]
    });
    finish(&mut app);
    assert!(stub.calls.lock().unwrap().is_empty());
}

/// 可靠查询题名可不同于界面题名，用户随后改动则不再回填。
#[test]
fn displayed_title_and_lookup_title_are_independent() {
    let stub = Arc::new(Stub { direct: true, ..Default::default() });
    let (root, mut app) = fixture(stub);
    app.import_local_files(&[source(root.path())]);
    let mut paper = app.workspace_ref().papers[0].clone();
    paper.title = "用户录入的原始题名".into();
    app.persist_paper(paper.clone()).unwrap();
    finish(&mut app);
    assert_eq!(app.workspace_ref().papers[0].year, None);
    app.enqueue_pdf_lookup(&paper.id, &paper.pdf_fingerprint, &paper.doi, Some("A Reliable Research Title"), "");
    finish(&mut app);
    assert_eq!(app.workspace_ref().papers[0].year, Some(2025));
    assert_eq!(app.workspace_ref().papers[0].title, paper.title);
}

/// 在线题名补回 DOI 后只保留既有文献，全文仍能检索。
#[test]
fn title_lookup_reunites_pdf_with_existing_doi() {
    use litboard_ui::UiAction;
    let (root, mut app) = fixture(Arc::new(Stub::default()));
    let bib = "@article{original, title={Manual title}, author={Lin, Wei}, doi={10.1234/trial}}";
    app.dispatch(UiAction::SubmitPasteBibtex(bib.into()));
    let original = app.view.visible_papers[0].clone();
    let path = root.path().join("incoming.pdf");
    let lines = ["Title: A Reliable Research Title", "Abstract: OnlineMatchNeedle"];
    let page = SamplePageSpec::new(595.0, 842.0, &lines);
    std::fs::write(&path, build_sample_pdf("Untitled", &[page], &[])).unwrap();
    app.import_local_files(&[path]);
    finish(&mut app);
    drop(app);
    let mut reopened = AppState::open_library(root.path(), root.path()).unwrap();
    assert_eq!(reopened.view.visible_papers.len(), 1);
    let row = &reopened.view.visible_papers[0];
    assert_eq!(row.id, original.id);
    assert_eq!(row.title, original.title);
    assert_eq!(row.authors, original.authors);
    assert_eq!(row.attachments.len(), 1);
    reopened.dispatch(UiAction::ToggleFulltextSearch);
    reopened.dispatch(UiAction::SearchChanged("OnlineMatchNeedle".into()));
    assert_eq!(reopened.view.visible_papers.len(), 1);
    assert_eq!(reopened.view.visible_papers[0].id, original.id);
}

/// 对齐旧版，精确 DOI 的题录纠正错误版面标题。
#[test]
fn exact_doi_corrects_the_new_record_only() {
    let stub = Arc::new(Stub { direct: true, ..Default::default() });
    let (root, mut app) = fixture(stub);
    let path = root.path().join("paper.pdf");
    let lines = ["Title: A Local Title That Is Wrong", "Author: Incorrect Author", "DOI: 10.1234/trial"];
    let page = SamplePageSpec::new(595.0, 842.0, &lines);
    std::fs::write(&path, build_sample_pdf("Untitled", &[page], &[])).unwrap();
    app.import_local_files(&[path]);
    assert_eq!(app.view.visible_papers[0].title, "A Local Title That Is Wrong");
    finish(&mut app);
    let row = &app.view.visible_papers[0];
    assert_eq!(row.title, "A Reliable Research Title");
    assert!(row.authors.contains("Reader"));
    assert_eq!(row.year, Some(2025));
}

/// 在隔离临时库对外部目录执行文件夹导入与后台补全实测。
#[test]
#[ignore = "requires LITBOARD_REAL_PDF_TEST_DIR"]
fn real_folder_import_isolated_smoke() {
    let dir = std::path::PathBuf::from(std::env::var_os("LITBOARD_REAL_PDF_TEST_DIR").unwrap());
    let root = tempfile::tempdir().unwrap();
    let mut app = AppState::open_library(root.path(), root.path()).unwrap();
    app.enable_pdf_import_enrichment();
    app.start_folder_import(vec![dir], None).unwrap();
    let deadline = Instant::now() + Duration::from_secs(60);
    while app.view.integrations.folder_import_running && Instant::now() < deadline {
        app.poll_folder_import();
        std::thread::sleep(Duration::from_millis(10));
    }
    let wait_end = Instant::now() + Duration::from_secs(30);
    while Instant::now() < wait_end {
        app.poll_background_integrations();
        let pool = app.integrations.enrich.pdf.as_ref().unwrap();
        if pool.active == 0 && pool.queue.is_empty() { break; }
        std::thread::sleep(Duration::from_millis(50));
    }
    for p in &app.workspace_ref().papers {
        println!("PAPER | title={} | authors={:?} | year={:?} | venue={} | doi={}", p.title, p.authors, p.year, p.venue, p.doi);
    }
}

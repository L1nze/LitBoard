//! 离线题录匹配及在线建条回归测试。
use litboard_app::{AppState, live_enrich::{EnrichCredentials, EnrichHttpClient, lookup_metadata}};
use litboard_library::WorkspaceService;
use litboard_ui::{IntegrationAction, UiAction};
use serde_json::json;
use std::sync::{Arc, atomic::{AtomicBool, AtomicUsize, Ordering}};
use std::time::{Duration, Instant};

struct Stub;
impl EnrichHttpClient for Stub {
    /// 返回与题名无关的 Crossref 条目。
    fn get_text(&self, url: &str, _: &[(&str, &str)]) -> Result<(u16, String), String> {
        let item = json!({"title":["Orchid pollination in coastal forests"],"DOI":"10.1000/orchid",
            "volume":"52","issue":"4","page":"45-58","ISSN":["1234-5679"],
            "publisher":"Mock press","ISBN":["9781234567890"],"is-referenced-by-count":0,"URL":"https://example.invalid/orchid"});
        if url.contains("api.crossref.org/works?") { return Ok((200,json!({"message":{"items":[item]}}).to_string())); }
        if url.contains("api.crossref.org/works/") { return Ok((200,json!({"message":item}).to_string())); }
        Ok((404,"{}".into()))
    }
    /// 桩不接受上传。
    fn post_text(&self, _: &str, _: &[(&str, &str)], _: &[u8]) -> Result<(u16,String),String> { panic!("unexpected POST") }
}

/// 拒绝无关标题命中。
#[test]
fn unrelated_title_is_rejected() {
    assert!(lookup_metadata(&Stub,"Dynamics of solar magnetic fields",&EnrichCredentials::default()).is_err());
}

/// 在线回填字段随同一条记录提交。
#[test]
fn quick_add_persists_metadata() {
    let root = tempfile::tempdir().unwrap();
    let mut app = AppState::open_library(root.path(),root.path()).unwrap();
    app.set_enrich_client(Arc::new(Stub));
    app.dispatch(UiAction::Integration(IntegrationAction::LookupAddPaperOnline("10.1000/orchid".into())));
    let end = Instant::now()+Duration::from_secs(5);
    while app.view.integrations.enrich.add_lookup_busy {
        assert!(Instant::now()<end);
        app.poll_background_integrations();
        std::thread::sleep(Duration::from_millis(5));
    }
    let mut draft = app.view.add_draft.clone();
    assert_eq!(draft.pages,"45-58");
    draft.pages = "45-59".into();
    app.dispatch(UiAction::SubmitAddPaper(draft));
    drop(app);
    let db = WorkspaceService::open(root.path(),root.path()).unwrap();
    let p = &db.workspace().papers[0];
    assert_eq!(p.volume,"52");
    assert_eq!(p.issue,"4");
    assert_eq!(p.pages,"45-59");
    assert_eq!(p.issn,"1234-5679");
    assert_eq!(p.publisher,"Mock press");
    assert_eq!(p.isbn,"9781234567890");
    assert_eq!(p.citations,Some(0));
    assert_eq!(p.url,"https://example.invalid/orchid");
}

#[derive(Default)]
struct Branches {
    started: AtomicBool,
    blocked: AtomicBool,
    calls: AtomicUsize,
    match_title: bool,
    first_match: bool,
}

impl EnrichHttpClient for Branches {
    /// 固定返回错配、精确和后续题名命中。
    fn get_text(&self, url: &str, _: &[(&str,&str)]) -> Result<(u16,String),String> {
        self.calls.fetch_add(1,Ordering::SeqCst);
        self.started.store(true,Ordering::SeqCst);
        wait(|| !self.blocked.load(Ordering::SeqCst));
        let data = if url.contains("crossref.org/works?") && self.first_match {
            json!({"message":{"items":[{"title":["Dynamics of solar magnetic fields"],"DOI":"10.1000/solar"}]}})
        } else if url.contains("crossref.org/works?") {
            json!({"message":{"items":[{"title":["Unrelated title"],"DOI":"10.1000/wrong"}]}})
        } else if url.contains("crossref.org/works/") {
            json!({"message":{"title":["Unrelated title"],"DOI":"10.1000/wrong"}})
        } else if url.contains("openalex.org/works") && self.match_title {
            let item = json!({"id":"https://openalex.org/W123","title":"Dynamics of solar magnetic fields",
                "doi":"https://doi.org/10.1000/solar","cited_by_count":0,"open_access":{"oa_url":"https://example.invalid/oa"},
                "publication_year":2024,"biblio":{"volume":"3","issue":"2","first_page":"17","last_page":"24"}});
            if url.contains("search=") { json!({"results":[{"title":"Wrong title"},item]}) } else { item }
        } else if url.contains("eutils.ncbi.nlm.nih.gov") {
            json!({"result":{"12345678":{"uid":"12345678","title":"PMID article.","authors":[{"name":"Reader A"}],"pubdate":"2024 May","articleids":[{"idtype":"doi","value":"10.1000/pmid"}]}}})
        } else if url.contains("openlibrary.org") {
            json!({"ISBN:9781234567890":{"title":"ISBN book","publish_date":"2020","publishers":[{"name":"Mock Press"}]}})
        } else { return Ok((404,"{}".into())); };
        Ok((200,data.to_string()))
    }
    /// 桩不接受上传。
    fn post_text(&self, _: &str, _: &[(&str,&str)], _: &[u8]) -> Result<(u16,String),String> { panic!("unexpected POST") }
}

/// 等待后台线程的确定性同步点。
fn wait(mut ready: impl FnMut()->bool) {
    let end = Instant::now()+Duration::from_secs(6);
    while !ready() {
        assert!(Instant::now()<end);
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// 等待后台批次完整结束。
fn finish(app: &mut AppState) {
    wait(|| { app.poll_background_integrations(); !app.view.integrations.enrich.running });
}

/// 新建隔离条目并注入离线桩。
fn open(root: &std::path::Path, stub: Arc<Branches>) -> AppState {
    let mut app = AppState::open_library(root,root).unwrap();
    app.set_enrich_client(stub);
    app
}

/// 使用真实入口运行批次。
fn batch(app: &mut AppState, action: IntegrationAction) {
    app.dispatch(UiAction::Integration(action));
}

/// 不匹配的首条后继续筛选后续匹配。
#[test]
fn later_provider_and_exact_doi() {
    let stub = Branches { match_title: true, ..Default::default() };
    let creds = EnrichCredentials::default();
    for query in ["Dynamics of solar magnetic fields", "10.1000/solar"] {
        let meta = lookup_metadata(&stub,query,&creds).unwrap();
        assert_eq!(meta.doi,"10.1000/solar");
        assert_eq!(meta.openalex_id,"https://openalex.org/W123");
        assert_eq!(meta.oa_url,"https://example.invalid/oa");
        assert_eq!(meta.citations,Some(0));
    }
    assert!(lookup_metadata(&stub,"10.1000/different",&creds).is_err());
}

/// PMID 及 ISBN 保持精确身份与缺失值。
#[test]
fn explicit_pubmed_and_isbn_identifiers() {
    let stub = Branches::default();
    let creds = EnrichCredentials::default();
    for query in ["PMID:12345678", "12345678"] {
        let meta = lookup_metadata(&stub,query,&creds).unwrap();
        assert_eq!(meta.title,"PMID article");
        assert_eq!(meta.doi,"10.1000/pmid");
        assert_eq!(meta.citations,None);
    }
    for query in ["ISBN 978-1234567890", "9781234567890"] {
        let meta = lookup_metadata(&stub,query,&creds).unwrap();
        assert_eq!(meta.title,"ISBN book");
        assert_eq!(meta.isbn,"9781234567890");
        assert_eq!(meta.publisher,"Mock Press");
        assert_eq!(meta.citations,None);
    }
}

/// 未命中台账跨重启，显式重查绕过台账。
#[test]
fn missed_attempts_persist_and_force_retries() {
    let root = tempfile::tempdir().unwrap();
    let stub = Arc::new(Branches::default());
    let mut app = open(root.path(),stub.clone());
    app.dispatch(UiAction::SubmitPasteBibtex("@article{solar,title={Dynamics of solar magnetic fields}}".into()));
    batch(&mut app,IntegrationAction::StartBatchEnrich);
    finish(&mut app);
    let calls = stub.calls.load(Ordering::SeqCst);
    assert!(calls>0);
    assert!(app.view.visible_papers[0].doi.is_empty());
    drop(app);
    let mut app = open(root.path(),stub.clone());
    batch(&mut app,IntegrationAction::StartBatchEnrich);
    assert!(!app.view.integrations.enrich.running);
    assert_eq!(stub.calls.load(Ordering::SeqCst),calls);
    batch(&mut app,IntegrationAction::ForceBatchEnrich);
    finish(&mut app);
    assert!(stub.calls.load(Ordering::SeqCst)>calls);
    assert!(app.view.visible_papers[0].doi.is_empty());
    drop(app);
    let ledger = rusqlite::Connection::open(root.path().join("enrich-attempts.sqlite")).unwrap();
    ledger.execute("UPDATE attempts SET at=0",[]).unwrap();
    drop(ledger);
    let mut app = open(root.path(),stub);
    batch(&mut app,IntegrationAction::StartBatchEnrich);
    assert!(app.view.integrations.enrich.running);
    finish(&mut app);
}

/// 已有完整基本字段但缺被引时仍联网补查。
#[test]
fn citation_only_missing_is_enriched() {
    let root = tempfile::tempdir().unwrap();
    let stub = Arc::new(Branches { match_title: true, ..Default::default() });
    let mut app = open(root.path(),stub);
    app.dispatch(UiAction::SubmitPasteBibtex("@article{solar,title={Dynamics of solar magnetic fields},author={A Reader},year={2024},journal={Botany},doi={10.1000/solar},abstract={Complete abstract}}".into()));
    batch(&mut app,IntegrationAction::StartBatchEnrich);
    finish(&mut app);
    let other = WorkspaceService::open(root.path(),root.path()).unwrap();
    let p = &other.workspace().papers[0];
    assert_eq!(p.citations,Some(0));
    assert_eq!(p.citation_source,"OpenAlex");
    assert_eq!(p.abstract_text,"Complete abstract");
}

/// 用户取消后，即使服务返回正确结果也不应用。
#[test]
fn cancelled_lookup_cannot_patch() {
    let root = tempfile::tempdir().unwrap();
    let stub = Arc::new(Branches { first_match: true, blocked: AtomicBool::new(true), ..Default::default() });
    let mut app = open(root.path(),stub.clone());
    app.dispatch(UiAction::SubmitPasteBibtex("@article{solar,title={Dynamics of solar magnetic fields}}".into()));
    batch(&mut app,IntegrationAction::StartBatchEnrich);
    wait(|| stub.started.load(Ordering::SeqCst));
    batch(&mut app,IntegrationAction::CancelBatchEnrich);
    stub.blocked.store(false,Ordering::SeqCst);
    finish(&mut app);
    assert_eq!(app.view.integrations.enrich.updated,0);
    assert!(app.view.visible_papers[0].doi.is_empty());
    assert!(app.view.integrations.enrich.status_text.contains("中断"));
    batch(&mut app,IntegrationAction::StartBatchEnrich);
    finish(&mut app);
    assert_eq!(app.view.visible_papers[0].doi,"10.1000/solar");
}

/// 请求中的用户修改阻止迟到补丁覆盖草稿。
#[test]
fn quick_lookup_preserves_user_changes() {
    let root = tempfile::tempdir().unwrap();
    let stub = Arc::new(Branches { match_title: true, blocked: AtomicBool::new(true), ..Default::default() });
    let mut app = open(root.path(),stub.clone());
    batch(&mut app,IntegrationAction::LookupAddPaperOnline("10.1000/solar".into()));
    wait(|| stub.started.load(Ordering::SeqCst));
    app.view.add_draft.title = "User edited title".into();
    stub.blocked.store(false,Ordering::SeqCst);
    wait(|| { app.poll_background_integrations(); !app.view.integrations.enrich.add_lookup_busy });
    assert_eq!(app.view.add_draft.title,"User edited title");
    assert!(app.view.add_draft.doi.is_empty());
}

/// 补全保存冲突保留对方修改，重新打开后可重试。
#[test]
fn conflict_does_not_mark_attempted() {
    let root = tempfile::tempdir().unwrap();
    let stub = Arc::new(Branches { first_match: true, blocked: AtomicBool::new(true), ..Default::default() });
    let mut app = open(root.path(),stub.clone());
    app.dispatch(UiAction::SubmitPasteBibtex("@article{solar,title={Dynamics of solar magnetic fields}}".into()));
    batch(&mut app,IntegrationAction::StartBatchEnrich);
    wait(|| stub.started.load(Ordering::SeqCst));
    let mut other = WorkspaceService::open(root.path(),root.path()).unwrap();
    let mut p = other.workspace().papers[0].clone();
    p.tags.push("Other edit".into());
    other.upsert_paper(p);
    other.save_incremental().unwrap().into_result().unwrap();
    stub.blocked.store(false,Ordering::SeqCst);
    finish(&mut app);
    assert_eq!(app.view.integrations.enrich.updated,0);
    assert!(app.has_unsaved_library_changes());
    let ledger = rusqlite::Connection::open(root.path().join("enrich-attempts.sqlite")).unwrap();
    assert_eq!(ledger.query_row("SELECT count(*) FROM attempts",[],|row| row.get::<_,i64>(0)).unwrap(),0);
    drop(ledger);
    drop(other);
    drop(app);
    let mut app = open(root.path(),stub);
    batch(&mut app,IntegrationAction::StartBatchEnrich);
    finish(&mut app);
    assert_eq!(app.view.visible_papers[0].doi,"10.1000/solar");
    let other = WorkspaceService::open(root.path(),root.path()).unwrap();
    assert!(other.workspace().papers[0].tags.contains(&"Other edit".into()));
}

/// OA、OpenAlex 身份和零被引随在线新建落盘。
#[test]
fn openalex_fields_survive_quick_add() {
    let root = tempfile::tempdir().unwrap();
    let stub = Arc::new(Branches { match_title: true, ..Default::default() });
    let mut app = open(root.path(),stub);
    batch(&mut app,IntegrationAction::LookupAddPaperOnline("10.1000/solar".into()));
    wait(|| { app.poll_background_integrations(); !app.view.integrations.enrich.add_lookup_busy });
    app.dispatch(UiAction::SubmitAddPaper(app.view.add_draft.clone()));
    drop(app);
    let other = WorkspaceService::open(root.path(),root.path()).unwrap();
    let p = &other.workspace().papers[0];
    assert_eq!(p.oa_url,"https://example.invalid/oa");
    assert_eq!(p.openalex_id,"https://openalex.org/W123");
    assert_eq!(p.citations,Some(0));
    assert_eq!(p.citation_source,"OpenAlex");
}

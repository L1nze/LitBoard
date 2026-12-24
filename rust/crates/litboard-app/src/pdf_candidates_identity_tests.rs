//! 用合成主库验证 PubMed 收藏后的 PMC 下载身份及重定向边界。

use super::{identity, acquire_pdf, CancelToken, ExtId, PdfAccess, ResearchWork};
use crate::state::AppState;
use litboard_library::WorkspaceService;
use litboard_model::PaperSnapshot;
use litboard_net::{HttpResponse, MockHttpClient};
use litboard_ui::{UiAction, research_view::Action};

const PUBMED: &str = "https://pubmed.ncbi.nlm.nih.gov/12345678/";
const PMC: &str = "https://pmc.ncbi.nlm.nih.gov/articles/PMC123456/";

/// 收藏、重开、回读真实数据库中的合成 PubMed 题录。
fn reopened_pubmed() -> PaperSnapshot {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let mut app = AppState::open_library(root,root).unwrap();
    let work = ResearchWork {
        id: "local:pubmed-sample".into(), title: "Synthetic PubMed article".into(), page_url: PUBMED.into(),
        extra_ids: [("pmid","12345678"),("pmcid","pmc123456"),("pmc_url","https://invalid.example/PMC999999")]
            .into_iter().map(|(kind,value)| ExtId {kind:kind.into(),value:value.into()}).collect(),
        ..Default::default()
    };
    app.research_db.as_ref().unwrap().with_db_mut(|db| db.upsert_works(std::slice::from_ref(&work))).unwrap();
    app.view.integrations.discovery.rows = vec![(work,"pubmed".into())];
    assert!(app.dispatch(UiAction::Discovery(Action::ImportToLibrary(0))).toast.is_some());
    drop(app);
    let saved = WorkspaceService::open(root,root).unwrap();
    assert_eq!(saved.workspace().papers.len(),1);
    saved.workspace().papers[0].clone()
}

/// PMCID 保留原生身份，任意 PMC 字段与授权不被误读。
#[test]
fn collection_pmcid_reaches_guarded_download_identity() {
    let paper = reopened_pubmed();
    assert_eq!(paper.url,PUBMED);
    assert!(paper.oa_url.is_empty());
    assert!(paper.research_ids.contains(&"local:pubmed-sample".into()));
    assert!(paper.research_ids.contains(&"pmcid:PMC123456".into()));
    assert!(!paper.research_ids.iter().any(|s| s.starts_with("pmc_url:")));
    let work = identity(&paper);
    assert_eq!(work.page_url,PUBMED);
    assert!(!work.is_oa && work.oa_url.is_empty());
    assert!(work.extra_ids.iter().any(|id| id.kind == "pmid" && id.value == "12345678"));
    assert!(work.extra_ids.iter().any(|id| id.kind == "pmcid" && id.value == "PMC123456"));
    let http = MockHttpClient::default();
    let foreign = "https://pmc.ncbi.nlm.nih.gov/articles/PMC999999/pdf/other.pdf";
    http.push_response(Ok(HttpResponse {status:200,headers:Default::default(),body:
        format!("<meta name='citation_pmcid' content='PMC123456'><meta name='citation_pdf_url' content='{foreign}'>").into_bytes()}));
    assert!(acquire_pdf(&http,&work,&PdfAccess::default(),&CancelToken::new()).is_err());
    let urls = http.recorded_requests();
    assert!(urls.iter().any(|request| request.url == PMC));
    assert!(urls.iter().all(|request| !request.url.contains("PMC999999") && !request.url.contains("invalid.example")));
}

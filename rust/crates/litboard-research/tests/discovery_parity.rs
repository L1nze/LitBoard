//! 旧版学术源恢复及最终调研身份的离线回归。
use litboard_net::{CancelToken, HttpResponse, MockHttpClient};
use litboard_research::{DiscoveryQuery, DiscoverySource, LiveDiscoveryClient, ResearchWork, SharedResearchDb};
use litboard_research::discovery_live::persist_discovery_report;
use std::sync::Arc;

/// 将文本正文封装为成功HTTP响应。
fn response(body: &str) -> HttpResponse {
    HttpResponse { status: 200, headers: Default::default(), body: body.as_bytes().to_vec() }
}

/// 模拟官方三种响应，核验原生身份、真实摘要和年份过滤。
#[test]
fn restores_arxiv_pubmed_and_preprints() {
    let http = MockHttpClient::default();
    mock_legacy_responses(&http);
    let disc = LiveDiscoveryClient::new(Arc::new(http.clone()));
    let report = disc.search(&DiscoveryQuery {
        query: "Graph".into(), sources: vec![DiscoverySource::Arxiv, DiscoverySource::Pubmed, DiscoverySource::Preprints],
        per_source: 5, year_from: Some(2024), year_to: Some(2024),
    }, &CancelToken::new()).unwrap();
    assert_eq!(report.candidates.len(), 3);
    assert!(report.statuses.iter().all(|status| status.error.is_none()));
    let works: Vec<_> = report.candidates.iter().map(|c| &c.work).collect();
    assert_eq!(works[0].extra_ids[0].value, "2401.12345");
    assert_eq!(works[0].abstract_text, "A & B");
    assert_eq!(works[1].extra_ids[0].value, "12345");
    assert_eq!(works[1].abstract_text, "RESULTS: Real text");
    assert_eq!(works[2].extra_ids[0].value, "PPR123");
    assert_eq!(http.recorded_requests().len(), 4);
}

/// 为三路旧来源提供官方格式的合成响应。
fn mock_legacy_responses(http: &MockHttpClient) {
    http.push_response(Ok(response(r#"<feed xmlns="http://www.w3.org/2005/Atom"><entry>
        <id>http://arxiv.org/abs/2401.12345v2</id><title>Atom title</title>
        <published>2024-01-10</published><summary>A &amp; B</summary><author><name>Alice</name></author>
        <link type="application/pdf" href="https://arxiv.org/pdf/2401.12345v2"/></entry></feed>"#)));
    http.push_response(Ok(response(r#"{"esearchresult":{"count":"1","idlist":["12345"]}}"#)));
    http.push_response(Ok(response(r#"<PubmedArticleSet><PubmedArticle><MedlineCitation><PMID>12345</PMID>
        <Article><ArticleTitle>Med title</ArticleTitle><Journal><Title>Journal</Title>
        <JournalIssue><PubDate><Year>2024</Year></PubDate></JournalIssue></Journal>
        <Abstract><AbstractText Label="RESULTS">Real <i>text</i></AbstractText></Abstract>
        <AuthorList><Author><ForeName>Bob</ForeName><LastName>Smith</LastName></Author></AuthorList>
        </Article></MedlineCitation></PubmedArticle></PubmedArticleSet>"#)));
    http.push_response(Ok(response(r#"{"hitCount":1,"resultList":{"result":[{
        "id":"PPR123","source":"PPR","title":"Preprint title","firstPublicationDate":"2024-04-09",
        "abstractText":"<p>Preprint body</p>","authorString":"Chen A","isOpenAccess":"Y"}]}}"#)));
}

/// 中文默认路由恢复旧版五个国际源和两个国内源，不进行真实网络请求。
#[test]
fn defaults_match_legacy_international_and_chinese_routes() {
    let client = MockHttpClient::default();
    let disc = LiveDiscoveryClient::new(Arc::new(client.clone()));
    let report = disc.search(&DiscoveryQuery { query:"引文".into(), sources: vec![], per_source:1,
        year_from:None, year_to:None }, &CancelToken::new()).unwrap();
    let names: Vec<_> = report.statuses.iter().map(|s| s.source.as_str()).collect();
    assert_eq!(names, ["openalex", "crossref", "arxiv", "pubmed", "preprints", "cnki", "wanfang"]);
    assert!(report.statuses.iter().all(|s| s.error.is_some()));
}

/// 已有 DOI 身份优先，返回值可立即按最终 ID 读取。
#[test]
fn discovery_returns_final_persisted_work_identity() {
    let db = SharedResearchDb::open_in_memory().unwrap();
    db.with_db_mut(|d| d.upsert_works(&[ResearchWork { id:"W12345".into(), doi:"10.1000/identity".into(), title:"Existing".into(), ..Default::default() }])).unwrap();
    let mock = MockHttpClient::default();
    mock.push_response(Ok(response(r#"{"message":{"items":[{"DOI":"10.1000/identity","title":["Existing"]}]}}"#)));
    let disc = LiveDiscoveryClient::new(Arc::new(mock));
    let report = disc.search(&DiscoveryQuery { query:"Existing".into(), sources:vec![DiscoverySource::Crossref], per_source:1, year_from:None, year_to:None }, &CancelToken::new()).unwrap();
    let report = persist_discovery_report(&db, report).unwrap();
    assert_eq!(report.candidates[0].work.id, "W12345");
    assert_eq!(db.with_db(|d| d.get_works(&[report.candidates[0].work.id.clone()])).unwrap().len(), 1);
}

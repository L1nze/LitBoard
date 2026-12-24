//! 国际 Feed 来源元数据、真实 OA 链接和查询语法的离线核查。
use litboard_net::{CancelToken,HttpResponse,MockHttpClient};
use litboard_research::{DiscoveryQuery, DiscoverySource, LiveDiscoveryClient};
use std::sync::Arc;

/// 将文本正文封装为成功HTTP响应。
fn body(text:&str)->HttpResponse{HttpResponse{status:200,headers:Default::default(),body:text.as_bytes().to_vec()}}
/// 构造指定来源及年份范围的检索查询。
fn query(source:DiscoverySource)->DiscoveryQuery{DiscoveryQuery{query:"heart failure".into(),sources:vec![source],per_source:5,year_from:Some(2024),year_to:Some(2024)}}

/// 验证arXiv原生编号、版本PDF链接和期刊引用解析。
#[test]
fn arxiv_version_link_and_journal_reference() {
    let mock=MockHttpClient::default();
    mock.push_response(Ok(body(r#"<feed xmlns="http://www.w3.org/2005/Atom" xmlns:arxiv="http://arxiv.org/schemas/atom"><entry xml:lang="en"><id>http://arxiv.org/abs/2401.12345v3</id><title>Preprint</title><published>2024-01-15</published><summary>Official abstract</summary><arxiv:journal_ref>Journal of Example 2024</arxiv:journal_ref><arxiv:doi>10.1234/actual</arxiv:doi><author><name>Example Author</name></author><link type="application/pdf" href="https://arxiv.org/pdf/2401.99999v3"/><link type="application/pdf" href="http://arxiv.org/pdf/2401.12345v3.pdf"/></entry></feed>"#)));
    let report=LiveDiscoveryClient::new(Arc::new(mock.clone())).search(&query(DiscoverySource::Arxiv),&CancelToken::new()).unwrap();
    let w=&report.candidates[0].work;
    assert_eq!(w.extra_ids[0].value,"2401.12345");assert_eq!(w.oa_url,"https://arxiv.org/pdf/2401.12345v3.pdf");assert!(w.is_oa);
    assert_eq!(w.source_name,"Journal of Example 2024");assert_eq!(w.doi,"10.1234/actual");assert_eq!(w.pubdate,"2024-01-15");
    assert_eq!(w.evidence_providers.abstract_provider.as_deref(),Some("arxiv"));
    let url=&mock.recorded_requests()[0].url;assert!(url.contains("all%3Aheart%20AND%20all%3Afailure"));assert!(url.contains("sortOrder=descending"));
}

/// 验证PubMed发表日期、ISSN、PMC标识及题录解析。
#[test]
fn pubmed_year_window_issns_pmc_and_native_identifier() {
    let mock=MockHttpClient::default();mock.push_response(Ok(body(r#"{"esearchresult":{"count":"1","idlist":["123456"]}}"#)));
    mock.push_response(Ok(body(r#"<PubmedArticleSet><PubmedArticle><MedlineCitation><PMID>123456</PMID><MedlineJournalInfo><ISSNLinking>1000-1234</ISSNLinking></MedlineJournalInfo><Article><Journal><ISSN IssnType="Electronic">2049-3630</ISSN><Title>Example Journal</Title><JournalIssue><PubDate><Year>2024</Year><Month>Apr</Month><Day>5</Day></PubDate></JournalIssue></Journal><ArticleTitle>Heart failure preprint</ArticleTitle><ArticleDate><Year>2023</Year><Month>12</Month><Day>20</Day></ArticleDate><PublicationTypeList><PublicationType>Preprint</PublicationType></PublicationTypeList><Abstract><AbstractText Label="RESULTS">Real evidence</AbstractText></Abstract><AuthorList><Author><ForeName>Jane</ForeName><LastName>Doe</LastName><Identifier Source="ORCID">https://orcid.org/0000-0001-2345-6789</Identifier></Author></AuthorList></Article></MedlineCitation><PubmedData><ArticleIdList><ArticleId IdType="doi">10.1234/med</ArticleId><ArticleId IdType="pmc">PMC123456</ArticleId></ArticleIdList></PubmedData></PubmedArticle></PubmedArticleSet>"#)));
    let report=LiveDiscoveryClient::new(Arc::new(mock.clone())).search(&query(DiscoverySource::Pubmed),&CancelToken::new()).unwrap();
    let w=&report.candidates[0].work;assert_eq!(w.pubdate,"2024-04-05");assert_eq!(w.work_type,"preprint");
    assert_eq!(w.issns,["2049-3630","1000-1234"]);assert_eq!(w.doi,"10.1234/med");assert_eq!(w.abstract_text,"RESULTS: Real evidence");
    assert!(w.extra_ids.iter().any(|id|id.kind=="pmcid" && id.value=="PMC123456"));
    assert!(w.extra_ids.iter().any(|id|id.kind=="pmc_url" && id.value=="https://pmc.ncbi.nlm.nih.gov/articles/PMC123456/"));
    assert!(w.oa_url.is_empty());assert!(!w.is_oa);
    assert_eq!(w.authors[0].orcid.as_deref(),Some("0000-0001-2345-6789"));
    assert!(mock.recorded_requests()[0].url.contains("heart%5Btiab%5D%20AND%20failure%5Btiab%5D"));
}

/// 验证预印本平台识别并仅采用明确开放的PDF链接。
#[test]
fn preprint_platform_and_explicit_open_pdf_exclude_restricted_link() {
    let mock=MockHttpClient::default();mock.push_response(Ok(body(r#"{"hitCount":1,"resultList":{"result":[{"id":"PPR123","source":"PPR","title":"Preprint","firstPublicationDate":"2024-05-05","abstractText":"<p>Source abstract</p>","isOpenAccess":"Y","bookOrReportDetails":{"publisher":"Example publisher"},"journalInfo":{"journal":{"issn":"2049-3630"}},"fullTextUrlList":{"fullTextUrl":[{"documentStyle":"pdf","availability":"Subscription required","url":"https://example.org/restricted.pdf"},{"documentStyle":"html","url":"https://www.biorxiv.org/content/10.1234/example"},{"documentStyle":"pdf","availability":"Open access","url":"https://www.biorxiv.org/content/10.1234/example.full.pdf"}]}}]}}"#)));
    let report=LiveDiscoveryClient::new(Arc::new(mock.clone())).search(&query(DiscoverySource::Preprints),&CancelToken::new()).unwrap();
    let w=&report.candidates[0].work;assert_eq!(w.extra_ids[0].value,"PPR123");assert_eq!(w.source_name,"bioRxiv");
    assert_eq!(w.abstract_text,"Source abstract");assert_eq!(w.oa_url,"https://www.biorxiv.org/content/10.1234/example.full.pdf");
    assert_eq!(w.page_url,"https://www.biorxiv.org/content/10.1234/example");assert!(w.is_oa);assert_eq!(w.issns,["2049-3630"]);
    assert!(mock.recorded_requests()[0].url.contains("TITLE_ABS%3A%28%22heart%22%20AND%20%22failure%22%29"));
}

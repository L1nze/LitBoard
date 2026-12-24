//! 中文来源实际结构、浏览器指引、官方万方授权和原生身份回归（不访问真实网站）。
use litboard_net::{CancelToken,HttpResponse,MockHttpClient};
use litboard_research::{DiscoveryQuery,DiscoverySource,LiveDiscoveryClient,SharedResearchDb};
use litboard_research::discovery_live::persist_discovery_report;
use litboard_research::normalize::{ext_ids_for_work,normalize_chinese_id};
use serde_json::{Value,json};
use std::sync::Arc;

const OPENAIRE: &str = "https://api.openaire.eu/graph/v4/research-products";
const SOURCE: &str = "openaire____::5b0a44e9440d46c9597500f1bbfd2643";
const WANFANG: &str = "https://s.wanfangdata.com.cn/paper";
const CNKI: &str = "https://kns.cnki.net/kns8s/search";

/// 将JSON正文封装为成功HTTP响应。
fn response(body: Value) -> HttpResponse { HttpResponse { status:200,headers:Default::default(),body:body.to_string().into_bytes() } }
/// 构造带中文学术源端点的模拟客户端。
fn client(mock: &MockHttpClient) -> LiveDiscoveryClient {
    LiveDiscoveryClient::new(Arc::new(mock.clone())).with_cn_endpoints(OPENAIRE.into(),CNKI.into(),WANFANG.into())
}
/// 构造仅查询指定来源的中文检索参数。
fn query(source: DiscoverySource) -> DiscoveryQuery {
    DiscoveryQuery{query:"轴承 诊断".into(),sources:vec![source],per_source:5,year_from:None,year_to:None}
}
/// 构造含多个来源实例的PubScholar文献样本。
fn sample() -> Value {
    json!({"mainTitle":"<b>中文期刊题录</b>","originalIds":["other:record","pubscholar:sample/native"],"publicationDate":"2024-04-05T00:00:00Z",
        "authors":[{"fullName":"甲"},{"fullName":"Smith, Alice"}],"descriptions":["<p>真实摘要。</p>"],"language":{"code":"chi/zho"},
        "container":{"name":"示例期刊","issn":"1000-1234","eissn":"2049-3630"},"subjects":[{"subject":{"scheme":"keyword","value":"轴承"}}],
        "instances":[{"collectedFrom":{"key":"other"},"urls":["https://example.org/wrong.pdf"],"alternateIdentifiers":[{"scheme":"doi","value":"10.9999/wrong"}]},
            {"collectedFrom":{"key":SOURCE},"accessRight":{"code":"OPEN"},"urls":["https://pubscholar.cn/articles/v2/sample%2Fnative","https://example.org/verified.pdf"],"alternateIdentifiers":[{"scheme":"DOI","value":"10.1234/Real"}]}]})
}

/// 验证PubScholar指定实例解析及原生编号入库保留。
#[test]
fn pubscholar_shared_instance_and_native_id_survive_persistence() {
    let mock=MockHttpClient::default();
    mock.push_response(Ok(response(json!({"header":{"numFound":1},"results":[sample()]}))));
    let report=client(&mock).search(&query(DiscoverySource::PubScholar),&CancelToken::new()).unwrap();
    let req=&mock.recorded_requests()[0];
    assert!(req.url.contains(&format!("filter=collectedFrom.key%3A{}",SOURCE.replace(':',"%3A"))));
    assert!(req.url.contains("page_size=5"));
    let work=&report.candidates[0].work;
    assert_eq!(work.title,"中文期刊题录"); assert_eq!(work.doi,"10.1234/real"); assert_eq!(work.pubdate,"2024-04-05");
    assert_eq!(work.abstract_text,"真实摘要。"); assert_eq!(work.issns,["1000-1234","2049-3630"]);
    assert_eq!(work.authors[1].name,"Smith, Alice"); assert_eq!(work.oa_url,"https://example.org/verified.pdf");
    assert!(work.is_oa); assert_eq!(work.lang,"zh"); assert_eq!(work.source_name,"示例期刊");
    assert!(work.extra_ids.iter().any(|id|id.kind=="pubscholar" && id.value=="sample%2Fnative"));
    let db=SharedResearchDb::open_in_memory().unwrap();let persisted=persist_discovery_report(&db,report).unwrap();
    let work=db.with_db(|d|d.get_works(&[persisted.candidates[0].work.id.clone()])).unwrap().pop().unwrap();
    assert!(ext_ids_for_work(&work).iter().any(|id|id.kind=="pubscholar" && id.value=="sample%2Fnative"));
    assert_eq!(work.issns,["1000-1234","2049-3630"]);
}

/// 验证OpenAIRE计数冲突、缺少标识报错及零结果成功。
#[test]
fn openaire_bad_count_is_error_and_zero_is_success() {
    for (body, valid) in [(json!({"header":{"numFound":0},"results":[]}),true),
        (json!({"header":{"numFound":1},"results":[]}),false),
        (json!({"header":{"numFound":true},"results":[sample()]}),false),
        (json!({"header":{"numFound":0},"results":[sample()]}),false),
        (json!({"header":{"numFound":1},"results":[{"mainTitle":"缺少原生编号"}]}),false)] {
        let mock=MockHttpClient::default();mock.push_response(Ok(response(body)));
        let report=client(&mock).search(&query(DiscoverySource::PubScholar),&CancelToken::new()).unwrap();
        assert_eq!(report.statuses[0].error.is_none(),valid);
        assert!(report.candidates.is_empty());
    }
}

/// 构造万方期刊题录成功查询响应。
fn periodical() -> Value {
    json!({"numFound":1,"documents":[{"resourceType":"Periodical","fields":{
        "Id":"dbch202004054","Title":["轴承诊断"],"Creator":["王明","李华"],"Abstract":["完整摘要"],
        "DOI":"https://doi.org/10.1234%2FExample","PublishDate":"2020-04-10T00:00:00Z","PeriodicalTitle":"电测与仪表",
        "ISSN":"1001-1390","CitedCount":3,"Language":"chi","Keywords":["轴承"]}}]})
}

/// 子进程设置隔离模拟环境，证明桌面 Key 优先且不会传给自定义端点。
#[test]
fn wanfang_env_fallback_is_fixed_and_desktop_key_wins() {
    if std::env::var_os("LITBOARD_TEST_WF_ENV").is_none() {
        let status=std::process::Command::new(std::env::current_exe().unwrap()).args(["--exact","wanfang_env_fallback_is_fixed_and_desktop_key_wins"])
            .env("LITBOARD_TEST_WF_ENV","1").env("WFDATA_APP_KEY","simulated-env-key").env("WFDATA_COLLECTIONS","OpenPeriodicalChi")
            .env_remove("S2_API_KEY").env_remove("LITBOARD_ELSEVIER_API_KEY").env_remove("ELSEVIER_API_KEY").env_remove("SCOPUS_API_KEY").status().unwrap();
        assert!(status.success());
        let status=std::process::Command::new(std::env::current_exe().unwrap()).args(["--exact","wanfang_env_fallback_is_fixed_and_desktop_key_wins"])
            .env("LITBOARD_TEST_WF_ENV","no-key").env_remove("WFDATA_APP_KEY").env_remove("WFDATA_COLLECTIONS")
            .env_remove("S2_API_KEY").env_remove("LITBOARD_ELSEVIER_API_KEY").env_remove("ELSEVIER_API_KEY").env_remove("SCOPUS_API_KEY").status().unwrap();
        assert!(status.success());return;
    }
    if std::env::var_os("LITBOARD_TEST_WF_ENV").as_deref() == Some(std::ffi::OsStr::new("no-key")) {
        let mock=MockHttpClient::default();mock.push_response(Ok(response(json!({"records":[]}))));
        let report=client(&mock).with_document_type(Some("master")).search(&query(DiscoverySource::Wanfang),&CancelToken::new()).unwrap();
        assert!(report.statuses[0].error.is_none());
        let request=&mock.recorded_requests()[0];
        assert!(request.url.starts_with(WANFANG));assert!(request.url.contains("facet="));
        assert_eq!(request.method,litboard_net::HttpMethod::Get);assert!(!request.headers.contains_key("X-App-Key"));return;
    }
    for (key,expected) in [("","simulated-env-key"),("simulated-desktop-key","simulated-desktop-key")] {
        let mock=MockHttpClient::default();mock.push_response(Ok(response(periodical())));
        let report=client(&mock).with_wanfang_key(key.into()).search(&query(DiscoverySource::Wanfang),&CancelToken::new()).unwrap();
        assert_wanfang(&mock,&report,expected);
    }
    let mock=MockHttpClient::default();mock.push_response(Ok(response(json!({"results":[]}))));
    let report=client(&mock).with_wanfang_key("simulated-desktop-key".into()).with_cn_endpoints(OPENAIRE.into(),CNKI.into(),"https://test.example.org/query".into()).search(&query(DiscoverySource::Wanfang),&CancelToken::new()).unwrap();
    assert!(report.statuses[0].error.is_none()); assert!(!mock.recorded_requests()[0].headers.contains_key("X-App-Key"));
}

/// 核对万方官方请求授权、检索参数和题录解析。
fn assert_wanfang(mock:&MockHttpClient,report:&litboard_research::DiscoveryReport,key:&str) {
    let captured=mock.recorded_requests();assert_eq!(captured.len(),1);let req=&captured[0];
    assert_eq!(req.url,"https://api.wfdata.com/openwanfang/getQuery");assert_eq!(req.method,litboard_net::HttpMethod::Post);
    assert_eq!(req.headers.get("X-App-Key").map(String::as_str),Some(key));
    let body:Value=serde_json::from_slice(req.body.as_ref().unwrap()).unwrap();
    assert_eq!(body,json!({"collections":["OpenPeriodicalChi"],"query":"轴承 诊断","rows":5}));
    let work=&report.candidates[0].work;
    assert_eq!(work.title,"轴承诊断");assert_eq!(work.doi,"10.1234/example");assert_eq!(work.year,Some(2020));
    assert_eq!(work.issns,["1001-1390"]);assert_eq!(work.page_url,"https://d.wanfangdata.com.cn/periodical/dbch202004054");
    assert!(!work.is_oa); assert_eq!(work.extra_ids[0].value,"periodical_dbch202004054");
}

/// 验证知网维普人工检索指引及知网学位类型解析。
#[test]
fn cnki_and_cqvip_have_real_browser_instructions_and_native_types() {
    for source in [DiscoverySource::Cnki,DiscoverySource::Cqvip] {
        let mock=MockHttpClient::default();let report=client(&mock).search(&query(source),&CancelToken::new()).unwrap();
        let status=&report.statuses[0]; assert!(mock.recorded_requests().is_empty());
        assert!(status.error.as_deref().unwrap().contains("人工")); assert!(status.browser_url.as_deref().unwrap().starts_with("https://"));
    }
    let mock=MockHttpClient::default();mock.push_response(Ok(response(json!({"records":[{"title":"硕士题录","dbname":"CMFD2024","filename":"D123.NH","authors":["王明"],"source":"大学","date":"2024-06-05","snippet":"列表预览"},{"title":"博士题录","dbname":"CDFD","filename":"D456.NH","date":"2024"}]}))));
    let report=client(&mock).with_cn_endpoints(OPENAIRE.into(),"https://test.example.org/cnki".into(),WANFANG.into()).with_document_type(Some("master")).search(&query(DiscoverySource::Cnki),&CancelToken::new()).unwrap();
    let work=&report.candidates[0].work; assert_eq!(report.candidates.len(),1);assert_eq!(work.work_type,"master-thesis");assert_eq!(work.extra_ids[0].value,"CMFD.D123");
    assert_eq!(work.snippet,"列表预览");assert!(work.abstract_text.is_empty());assert_eq!(work.evidence_providers.snippet_provider.as_deref(),Some("cnki"));
    assert!(work.page_url.contains("dbcode=CMFD"));
}

/// 验证中英文默认来源差异及显式选源路由。
#[test]
fn english_default_sources_and_explicit_chinese_selection() {
    let mock=MockHttpClient::default();let disc=client(&mock);
    let mut query=DiscoveryQuery{query:"heart failure".into(),sources:vec![],per_source:1,year_from:None,year_to:None};
    let report=disc.search(&query,&CancelToken::new()).unwrap();
    assert_eq!(report.statuses.iter().map(|s|s.source.as_str()).collect::<Vec<_>>(),["openalex","crossref","arxiv","pubmed","preprints"]);
    query.query="𠀀".into();
    let report=disc.search(&query,&CancelToken::new()).unwrap();
    assert_eq!(report.statuses.len(),7);
    query.sources=vec![DiscoverySource::Cqvip];
    let report=disc.search(&query,&CancelToken::new()).unwrap();
    assert_eq!(report.statuses.len(),1);assert_eq!(report.statuses[0].source,DiscoverySource::Cqvip);
}

/// 验证中文来源原生编号规范化幂等并拒绝路径穿越。
#[test]
fn opaque_ids_are_stable_and_traversal_is_rejected() {
    for (kind,raw,expected) in [("pubscholar","sample/native","sample%2Fnative"),("wanfang","periodical.dbch202004054","periodical_dbch202004054"),
        ("wanfang","thesis_甲%2FA%252F%23%3F","thesis_%E7%94%B2%2FA%252F%23%3F"),("wanfang","nstlqk_ABC","nstlqk_ABC")] {
        let canonical=normalize_chinese_id(kind,raw);assert_eq!(canonical,expected);assert_eq!(normalize_chinese_id(kind,&canonical),canonical);
    }
    for bad in ["../bad","%2E%2E%2Fbad","a%5Cb","bad%QZ"] { assert!(normalize_chinese_id("pubscholar",bad).is_empty()); }
}

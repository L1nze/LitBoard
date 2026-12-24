//! Scopus COMPLETE / STANDARD、隔离质量筛查和凭据边界回归。

use litboard_net::{CancelToken, HttpResponse, MockHttpClient, NetError};
use litboard_research::{
    DiscoveryQuery, DiscoverySource, LiveDiscoveryClient, ResearchError, ResearchWork,
    SharedResearchDb,
};
use serde_json::{Value, json};
use std::sync::Arc;

#[path = "scopus_discovery/loopback.rs"]
mod loopback;
#[path = "scopus_discovery/screen.rs"]
mod screen;
#[path = "scopus_discovery/security.rs"]
mod security;
const KEY: &str = "synthetic-scopus-credential";
const OFFICIAL: &str = "https://api.elsevier.com";

/// 构造带测试密钥和模拟网络的Scopus客户端。
fn client(http: &MockHttpClient) -> LiveDiscoveryClient {
    LiveDiscoveryClient::new(Arc::new(http.clone())).with_scopus(OFFICIAL.into(), KEY.into())
}
/// 构造仅检索Scopus的年份范围查询。
fn query() -> DiscoveryQuery {
    DiscoveryQuery {
        query: "battery".into(),
        sources: vec![DiscoverySource::Scopus],
        per_source: 25,
        year_from: Some(2022),
        year_to: Some(2025),
    }
}
/// 构造含原生标识、题录及引文信息的Scopus条目。
fn row(id: usize) -> Value {
    json!({"eid":format!("2-s2.0-{id}"), "dc:title":format!("Synthetic paper {id}"), "prism:doi":format!("10.1234/paper{id}"), "dc:description":"<p>Source abstract text</p>", "prism:publicationName":"Synthetic Journal", "prism:issn":"12345678", "prism:eIssn":"8765-432X", "prism:coverDate":"2024-03-02", "dc:creator":"Sample author", "citedby-count":"42"})
}
/// 向模拟客户端加入指定状态码的JSON响应。
fn push(http: &MockHttpClient, status: u16, data: Value) {
    http.push_response(Ok(HttpResponse {
        status,
        headers: Default::default(),
        body: data.to_string().into_bytes(),
    }));
}
/// 将文献条目封装为Scopus成功检索响应。
fn results(http: &MockHttpClient, rows: Vec<Value>) {
    push(
        http,
        200,
        json!({"search-results":{"opensearch:totalResults":rows.len().to_string(),"entry":rows}}),
    );
}
/// 按给定结果上限执行Scopus直接检索。
fn direct(client: &LiveDiscoveryClient, limit: usize) -> Result<Vec<ResearchWork>, ResearchError> {
    client.search_scopus(
        "battery",
        limit,
        Some(2022),
        Some(2025),
        &CancelToken::new(),
    )
}

/// 验证优先完整视图、题录字段解析和结果硬上限。
#[test]
fn complete_view_is_first_and_metadata_is_saveable_with_hard_cap() {
    let http = MockHttpClient::default();
    results(&http, (1..=30).map(row).collect());
    let rows = direct(&client(&http), 1000).unwrap();
    assert_eq!(rows.len(), 25);
    let first = &rows[0];
    assert_eq!(first.id, "scopus:2-s2.0-1");
    assert_eq!(first.abstract_text, "Source abstract text");
    assert_eq!(
        first.evidence_providers.abstract_provider.as_deref(),
        Some("scopus")
    );
    assert_eq!(first.issns, ["1234-5678", "8765-432X"]);
    assert_eq!(first.pubdate, "2024-03-02");
    assert_eq!(first.source_name, "Synthetic Journal");
    let requests = http.recorded_requests();
    assert_eq!(requests.len(), 1);
    assert!(requests[0].url.contains("&count=25&view=COMPLETE"));
    assert!(requests[0].url.contains("PUBYEAR%20%3E%202021"));
    assert!(requests[0].url.contains("PUBYEAR%20%3C%202026"));
    assert_eq!(requests[0].headers["X-ELS-APIKey"], KEY);
}

/// 验证授权受限时仅降级一次并保留标准视图题录。
#[test]
fn authorization_restriction_falls_back_once_and_keeps_standard_rows() {
    for status in [401, 403] {
        let http = MockHttpClient::default();
        http.push_response(Err(NetError::HttpStatus {
            status,
            retry_after_secs: None,
            body_snippet: KEY.into(),
        }));
        let mut standard = row(1);
        standard.as_object_mut().unwrap().remove("dc:description");
        results(&http, vec![standard]);
        let works = direct(&client(&http), 1).unwrap();
        assert_eq!(works.len(), 1);
        assert!(works[0].abstract_text.is_empty());
        assert!(works[0].evidence_providers.abstract_provider.is_none());
        let reqs = http.recorded_requests();
        assert_eq!(reqs.len(), 2);
        assert!(reqs[0].url.ends_with("view=COMPLETE"));
        assert!(reqs[1].url.ends_with("view=STANDARD"));
        assert!(
            reqs.iter()
                .all(|req| req.headers["X-ELS-APIKey"] == KEY && req.url.contains("&count=1&"))
        );
    }
}

/// 验证Scopus降级及缺失原生编号文献可保存。
#[test]
fn scopus_fallback_and_missing_id_are_safe() {
    let http = MockHttpClient::default();
    push(&http, 403, json!({"error":KEY}));
    let mut no_eid = row(2);
    no_eid.as_object_mut().unwrap().remove("eid");
    no_eid["dc:identifier"] = json!("SCOPUS_ID:2");
    let mut no_native = row(3);
    no_native.as_object_mut().unwrap().remove("eid");
    results(&http, vec![no_eid, no_native]);
    let rows = direct(&client(&http), 2).unwrap();
    assert_eq!(rows[0].id, "scopus:2-s2.0-2");
    assert!(rows[1].id.starts_with("local:"));
    let db = SharedResearchDb::open_in_memory().unwrap();
    db.with_db_mut(|d| d.upsert_works(&rows)).unwrap();
    assert_eq!(
        db.with_db(|d| d.get_works(&rows.iter().map(|w| w.id.clone()).collect::<Vec<_>>()))
            .unwrap()
            .len(),
        2
    );
}

/// 验证限流等失败不降级且错误不泄漏密钥。
#[test]
fn rate_limit_and_other_failures_never_fall_back_or_leak_key() {
    for status in [400, 429, 500, 503, 302] {
        let http = MockHttpClient::default();
        push(&http, status, json!({"error":KEY}));
        let error = direct(&client(&http), 1).unwrap_err().to_string();
        assert!(error.contains(&status.to_string()) && !error.contains(KEY));
        if status == 429 {
            assert!(error.contains("限流"));
        }
        assert_eq!(http.recorded_requests().len(), 1);
    }
    let http = MockHttpClient::default();
    push(&http, 401, json!({}));
    push(&http, 403, json!({"error":KEY}));
    let error = direct(&client(&http), 1).unwrap_err().to_string();
    assert!(error.contains("403") && !error.contains(KEY));
    assert_eq!(http.recorded_requests().len(), 2);
}

/// 验证合法空结果、异常响应及非法输入分别处理。
#[test]
fn empty_vs_bad_result_and_invalid_input_are_distinct() {
    let http = MockHttpClient::default();
    push(
        &http,
        200,
        json!({"search-results":{"opensearch:totalResults":"0","entry":[{"error":"Result set was empty"}]}}),
    );
    assert!(direct(&client(&http), 10).unwrap().is_empty());
    push(&http, 200, json!({"error":KEY}));
    assert!(direct(&client(&http), 10).is_err());
    let c = client(&http);
    let cancel = CancelToken::new();
    assert!(c.search_scopus("", 1, None, None, &cancel).is_err());
    assert!(
        c.search_scopus("battery", 1, Some(i32::MIN), None, &cancel)
            .is_err()
    );
    cancel.cancel();
    assert!(direct_cancel(&c, &cancel).is_err());
    assert_eq!(http.recorded_requests().len(), 2);
}
/// 带指定取消令牌直接执行Scopus检索。
fn direct_cancel(
    c: &LiveDiscoveryClient,
    cancel: &CancelToken,
) -> Result<Vec<ResearchWork>, ResearchError> {
    c.search_scopus("battery", 1, None, None, cancel)
}

/// 验证Scopus别名、序列化及仅显式选用的路由。
#[test]
fn source_alias_serialization_and_explicit_routing() {
    assert_eq!(
        DiscoverySource::from_name("Elsevier"),
        Some(DiscoverySource::Scopus)
    );
    assert_eq!(
        DiscoverySource::from_name("scopus"),
        Some(DiscoverySource::Scopus)
    );
    assert_eq!(DiscoverySource::Scopus.as_str(), "scopus");
    assert_eq!(
        serde_json::to_value(DiscoverySource::Scopus).unwrap(),
        json!("scopus")
    );
    let http = MockHttpClient::default();
    results(&http, vec![row(1)]);
    let report = client(&http).search(&query(), &CancelToken::new()).unwrap();
    assert_eq!(report.statuses[0].source, DiscoverySource::Scopus);
    assert_eq!(report.candidates[0].found_in, [DiscoverySource::Scopus]);
    let mut default = query();
    default.sources.clear();
    let report = client(&http).search(&default, &CancelToken::new()).unwrap();
    assert!(
        !report
            .statuses
            .iter()
            .any(|status| status.source == DiscoverySource::Scopus)
    );
}

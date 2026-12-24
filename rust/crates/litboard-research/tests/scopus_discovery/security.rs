//! 密钥仅官方域、显式回环注入、跳转拒绝及补全请求。

use super::*;
use litboard_net::{HttpClient, HttpRequest, SseStream};
use std::{
    process::Command,
    time::{Duration, Instant},
};
const S2_TEST: &str = concat!("s2", "-fixture");

/// 验证环境变量指定的Scopus端点无法获授权。
#[test]
fn env_overrides_never_authorize_scopus_credentials() {
    const MARKER: &str = "LITBOARD_SCOPUS_ISOLATED_ENV_TEST";
    if std::env::var_os(MARKER).is_some() {
        let http = MockHttpClient::default();
        let c = LiveDiscoveryClient::new(Arc::new(http.clone())).with_service_keys("", "", KEY);
        assert!(direct(&c, 1).is_err());
        assert!(http.recorded_requests().is_empty());
        check_environment_s2(&http, c);
        return;
    }
    for base in ["https://proxy.invalid", "http://127.0.0.1:9001"] {
        let status = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "security::env_overrides_never_authorize_scopus_credentials",
            ])
            .env(MARKER, "1")
            .env("LITBOARD_SCOPUS_BASE", base)
            .env("LITBOARD_ELSEVIER_API_KEY", KEY)
            .env("S2_API_KEY", S2_TEST)
            .status()
            .unwrap();
        assert!(status.success());
    }
}

/// 验证S2环境密钥仅随官方端点请求发送。
fn check_environment_s2(http: &MockHttpClient, c: LiveDiscoveryClient) {
    let mut q = query();
    q.sources = vec![DiscoverySource::SemanticScholar];
    for _ in 0..2 {
        push(http, 200, json!({"data":[]}));
    }
    c.search(&q, &CancelToken::new()).unwrap();
    let custom = c.with_endpoints(
        "https://unused.invalid".into(),
        "https://unused.invalid".into(),
        "https://s2.invalid".into(),
    );
    custom.search(&q, &CancelToken::new()).unwrap();
    let requests = http.recorded_requests();
    assert_eq!(requests[0].headers["x-api-key"], S2_TEST);
    assert!(!requests[1].headers.contains_key("x-api-key"));
}

/// 验证显式回环端点仅允许配对注入的密钥。
#[test]
fn explicit_loopback_allows_only_paired_injected_key() {
    let http = MockHttpClient::default();
    let base = "http://127.0.0.1:9876";
    let c = client(&http).with_scopus(base.into(), KEY.into());
    results(&http, vec![row(1)]);
    assert_eq!(direct(&c, 1).unwrap().len(), 1);
    let request = &http.recorded_requests()[0];
    assert!(request.url.starts_with(base));
    assert_eq!(request.headers["X-ELS-APIKey"], KEY);
    let replaced = c.with_service_keys("", "", "later-configured-key");
    assert!(direct(&replaced, 1).is_err());
    let c = client(&http).with_scopus("https://api.elsevier.com.proxy.invalid".into(), KEY.into());
    assert!(direct(&c, 1).is_err());
    assert_eq!(http.recorded_requests().len(), 1);
}

/// 验证S2密钥仅用于官方HTTPS且期限约束请求超时。
#[test]
fn s2_header_only_official_https_and_deadline_preserves_single_hop() {
    let http = MockHttpClient::default();
    let key = S2_TEST;
    let c = client(&http).with_service_keys("", key, "");
    let mut q = query();
    q.sources = vec![DiscoverySource::SemanticScholar];
    s2_hit(&http);
    let report = c
        .with_deadline(Instant::now() + Duration::from_secs(4))
        .search(&q, &CancelToken::new())
        .unwrap();
    assert_eq!(report.candidates.len(), 1);
    let custom = endpoints(
        c,
        "https://unused.invalid",
        "https://api.semanticscholar.org.external.invalid",
    );
    s2_hit(&http);
    let report = custom.search(&q, &CancelToken::new()).unwrap();
    assert_eq!(report.candidates.len(), 1);
    let reqs = http.recorded_requests();
    assert_eq!(reqs[0].headers["x-api-key"], key);
    assert!(!reqs[1].headers.contains_key("x-api-key"));
    assert!(reqs[0].timeout_ms <= 4000);
}

/// 加入含单篇题录的S2检索成功响应。
fn s2_hit(http: &MockHttpClient) {
    push(
        http,
        200,
        json!({"data":[{"paperId":"abc","title":"S2 paper"}]}),
    );
}
/// 为检索客户端设置指定的OpenAlex和S2端点。
fn endpoints(c: LiveDiscoveryClient, oa: &str, s2: &str) -> LiveDiscoveryClient {
    c.with_endpoints(oa.into(), "https://unused.invalid".into(), s2.into())
}

/// 验证实体自动补全仅官方端点带密钥且返回实体。
#[test]
fn autocomplete_signs_official_only_and_keeps_entity_result() {
    let http = MockHttpClient::default();
    let key = "synthetic-openalex-key";
    let c = client(&http).with_service_keys(key, "", "");
    for _ in 0..2 {
        push(
            &http,
            200,
            json!({"results":[{"id":"https://openalex.org/A8","display_name":"Author"}]}),
        );
    }
    let entities = c
        .autocomplete_entity("authors", "Author", 1, &CancelToken::new())
        .unwrap();
    assert_eq!(entities[0].id, "A8");
    let custom = endpoints(c, "http://127.0.0.1:9876", "https://unused.invalid");
    let custom_result = custom
        .autocomplete_entity("author", "Author", 1, &CancelToken::new())
        .unwrap();
    assert_eq!(custom_result.len(), 1);
    let reqs = http.recorded_requests();
    assert!(
        reqs[0]
            .url
            .starts_with("https://api.openalex.org/autocomplete/authors?")
    );
    assert!(reqs[0].url.contains(&format!("api_key={key}")));
    assert!(!reqs[1].url.contains("api_key="));
}

#[derive(Default)]
struct SingleHop(MockHttpClient);
impl HttpClient for SingleHop {
    /// 拦截未采用单跳接口的带凭据请求。
    fn send(&self, _: &HttpRequest, _: &CancelToken) -> Result<HttpResponse, NetError> {
        panic!("credentialed request must be single hop")
    }
    /// 委托模拟客户端执行单跳请求。
    fn send_once(&self, req: &HttpRequest, cancel: &CancelToken) -> Result<HttpResponse, NetError> {
        self.0.send_once(req, cancel)
    }
    /// 禁止带凭据题录检索发起流式请求。
    fn send_stream(&self, _: &HttpRequest, _: &CancelToken) -> Result<SseStream, NetError> {
        panic!("metadata only")
    }
}

/// 构造在跨域跳转地址中回显密钥的响应。
fn redirect(mock: &MockHttpClient) {
    mock.push_response(Ok(HttpResponse {
        status: 302,
        headers: [(
            "Location".into(),
            format!("https://external.invalid/?key={KEY}"),
        )]
        .into(),
        body: vec![],
    }));
}

/// 验证三类带凭据请求拒绝跳转且错误脱敏。
#[test]
fn credentialed_scopus_s2_openalex_redirects_are_single_hop_and_redacted() {
    let http = Arc::new(SingleHop::default());
    let c = LiveDiscoveryClient::new(http.clone())
        .with_scopus(OFFICIAL.into(), KEY.into())
        .with_service_keys(KEY, KEY, KEY);
    redirect(&http.0);
    let error = direct(&c, 1).unwrap_err().to_string();
    assert!(error.contains("302") && !error.contains(KEY));
    redirect(&http.0);
    let mut q = query();
    q.sources = vec![DiscoverySource::SemanticScholar];
    let report = c.search(&q, &CancelToken::new()).unwrap();
    let error = report.statuses[0].error.as_deref().unwrap();
    assert!(error.contains("302") && !error.contains(KEY));
    redirect(&http.0);
    let error = c
        .autocomplete_entity("authors", "Author", 1, &CancelToken::new())
        .unwrap_err()
        .to_string();
    assert!(error.contains("302") && !error.contains(KEY));
    let reqs = http.0.recorded_requests();
    assert_eq!(reqs.len(), 3);
    assert!(
        reqs.iter()
            .all(|r| !r.url.starts_with("https://external.invalid"))
    );
}

/// 验证Scopus返回带密钥的网址时移除题录链接。
#[test]
fn scopus_response_link_cannot_republish_configured_key() {
    let http = MockHttpClient::default();
    let mut item = row(1);
    item["prism:url"] = json!(format!(
        "https://api.elsevier.com/content/abstract/scopus_id/1?apiKey={KEY}"
    ));
    results(&http, vec![item]);
    let rows = direct(&client(&http), 1).unwrap();
    assert!(rows[0].page_url.is_empty());
}

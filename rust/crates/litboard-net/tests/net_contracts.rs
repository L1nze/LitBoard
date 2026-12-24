//! litboard-net 契约测试：SSRF 防护、白名单、重定向、主机节流、退避与取消。

use litboard_net::{
    CancelToken, HostThrottle, HostThrottlePolicy, HostWhitelist, HttpRequest, HttpResponse,
    MockClock, MockDnsResolver, MockHttpClient, NetError, SafeHttpClient, SafeHttpConfig,
    SseStream, TestErrorCode, UrlPolicy, is_public_ip, validate_url,
};
use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Arc;

/// 构建带预置公网 DNS 与虚拟时钟的安全客户端。
fn make_client(
    whitelist: Option<HostWhitelist>,
) -> (SafeHttpClient<MockHttpClient, MockDnsResolver>, MockHttpClient, MockDnsResolver, Arc<MockClock>)
{
    let mock = MockHttpClient::default();
    let dns = MockDnsResolver::default();
    dns.bind("api.openalex.org", vec!["104.18.2.5".parse().unwrap()]);
    dns.bind("arxiv.org", vec!["128.84.21.199".parse().unwrap()]);
    let clock = Arc::new(MockClock::new(10_000));
    let throttle = HostThrottle::new(HostThrottlePolicy { concurrency: 2, min_interval_ms: 400 });
    let config = SafeHttpConfig { whitelist, ..SafeHttpConfig::default() };
    let client = SafeHttpClient::new(mock.clone(), dns.clone(), throttle, clock.clone(), config);
    (client, mock, dns, clock)
}

#[test]
fn url_policy_blocks_dangerous_schemes_credentials_and_ssrf_ips() {
    assert!(matches!(validate_url("file:///etc/passwd", UrlPolicy::HttpsOrLocalhost), Err(NetError::BlockedScheme(_))));
    assert!(matches!(validate_url("ftp://example.com/a", UrlPolicy::PublicHttpsOnly), Err(NetError::BlockedScheme(_))));
    assert!(matches!(validate_url("http://example.com/a", UrlPolicy::HttpsOrLocalhost), Err(NetError::BlockedScheme(_))));
    assert!(matches!(
        validate_url("https://user:pass@api.openalex.org/works", UrlPolicy::PublicHttpsOnly),
        Err(NetError::CredentialsForbidden)
    ));
    assert!(validate_url("http://localhost:11434/v1", UrlPolicy::HttpsOrLocalhost).is_ok());
    assert!(validate_url("http://127.0.0.1:11434/v1", UrlPolicy::HttpsOrLocalhost).is_ok());
    assert!(matches!(
        validate_url("https://localhost/secret", UrlPolicy::PublicHttpsOnly),
        Err(NetError::BlockedHost(_))
    ));
    assert!(matches!(
        validate_url("https://localhost./secret", UrlPolicy::PublicHttpsOnly),
        Err(NetError::BlockedHost(_))
    ));
    assert!(matches!(
        validate_url("https://169.254.169.254/latest", UrlPolicy::HttpsOrLocalhost),
        Err(NetError::BlockedIp(_))
    ));
    assert!(!is_public_ip("::ffff:127.0.0.1".parse::<IpAddr>().unwrap()));
    assert!(!is_public_ip("fc00::1".parse::<IpAddr>().unwrap()));
    assert!(!is_public_ip("100.64.0.1".parse::<IpAddr>().unwrap()));
    assert!(is_public_ip("1.1.1.1".parse::<IpAddr>().unwrap()));
}

#[test]
fn whitelist_enforces_exact_domain_boundaries() {
    let wl = HostWhitelist::academic_defaults();
    assert!(wl.is_allowed("www.cambridge.org"));
    assert!(wl.is_allowed("cambridge.org"));
    assert!(wl.is_allowed("cs.stanford.edu"));
    assert!(!wl.is_allowed("evilcambridge.org"));
    assert!(!wl.is_allowed("edu"));
    assert!(!wl.is_allowed("example.com"));
}

/// 验证 DNS 重绑定、指向内网的重定向以及跨源认证头处理。
#[test]
fn dns_rebinding_and_redirect_ssrf_are_blocked() {
    let (client, mock, dns, _) = make_client(Some(HostWhitelist::academic_defaults()));
    dns.bind("rebind.arxiv.org", vec!["10.0.0.5".parse().unwrap()]);
    let cancel = CancelToken::new();
    let req = HttpRequest::get("https://rebind.arxiv.org/abs/1234.5678");
    assert!(matches!(client.execute(&req, &cancel), Err(NetError::BlockedIp(_))));

    let mut headers = HashMap::new();
    headers.insert("Location".to_string(), "https://127.0.0.1/internal".to_string());
    mock.push_response(Ok(HttpResponse { status: 302, headers, body: Vec::new() }));
    let req2 = HttpRequest::get("https://arxiv.org/pdf/1234.5678");
    assert!(matches!(client.execute(&req2, &cancel), Err(NetError::HostNotAllowed(_) | NetError::BlockedHost(_) | NetError::BlockedIp(_))));

    assert_cross_origin_redirect_strips_sensitive_headers(&client, &mock, &cancel);
}

/// 验证跨源重定向剥离敏感认证头。
fn assert_cross_origin_redirect_strips_sensitive_headers(
    client: &SafeHttpClient<MockHttpClient, MockDnsResolver>,
    mock: &MockHttpClient,
    cancel: &CancelToken,
) {
    let mut redir = HashMap::new();
    redir.insert("Location".to_string(), "https://api.openalex.org/works/W1".to_string());
    mock.push_response(Ok(HttpResponse { status: 302, headers: redir, body: Vec::new() }));
    mock.push_response(Ok(HttpResponse { status: 200, headers: HashMap::new(), body: b"ok".to_vec() }));
    let mut auth_req = HttpRequest::get("https://arxiv.org/abs/1234.5678");
    auth_req.headers.insert("Authorization".to_string(), "Bearer secret".to_string());
    auth_req.headers.insert("Cookie".to_string(), "sid=1".to_string());
    auth_req.headers.insert("X-ELS-APIKey".into(), "simulated-elsevier".into());
    auth_req.headers.insert("X-API-Key".into(), "simulated-api".into());
    let resp = client.execute(&auth_req, cancel).expect("cross-origin redirect ok");
    assert_eq!(resp.text(), "ok");
    let recorded = mock.recorded_requests();
    let forwarded = recorded.last().expect("forwarded req");
    assert!(!forwarded.headers.contains_key("Authorization"));
    assert!(!forwarded.headers.contains_key("Cookie"));
    assert!(!forwarded.headers.contains_key("X-ELS-APIKey"));
    assert!(!forwarded.headers.contains_key("X-API-Key"));
}

/// 验证携带应用密钥时直接拒绝重定向。
#[test]
fn app_key_refuses_all_redirects_without_forwarding_request() {
    for location in ["https://api.openalex.org/works", "/same-origin"] {
        let (client, mock, _, _) = make_client(None);
        mock.push_response(Ok(HttpResponse { status: 307, headers: HashMap::from([("Location".into(), location.into())]), body: Vec::new() }));
        let mut req = HttpRequest::post_json("https://arxiv.org/start", "{}");
        req.headers.insert("x-App-Key".into(), "simulated-app-key".into());
        assert!(matches!(client.execute(&req, &CancelToken::new()), Err(NetError::HttpStatus { status: 307, .. })));
        assert_eq!(mock.recorded_requests().len(), 1);
    }
}

#[test]
fn per_host_throttle_retry_after_and_long_quota_block() {
    let (client, mock, _, clock) = make_client(None);
    let cancel = CancelToken::new();
    let mut hdr_short = HashMap::new();
    hdr_short.insert("Retry-After".to_string(), "2".to_string());
    mock.push_response(Ok(HttpResponse { status: 429, headers: hdr_short, body: b"slow".to_vec() }));
    mock.push_response(Ok(HttpResponse { status: 200, headers: HashMap::new(), body: b"ok".to_vec() }));

    let req = HttpRequest::get("https://api.openalex.org/works");
    let resp = client.execute(&req, &cancel).expect("retry should succeed");
    assert_eq!(resp.text(), "ok");
    assert!(clock.slept_ms() >= 2000);

    let mut hdr_quota = HashMap::new();
    hdr_quota.insert("Retry-After".to_string(), "7200".to_string());
    mock.push_response(Ok(HttpResponse { status: 429, headers: hdr_quota, body: Vec::new() }));
    let err = client.execute(&req, &cancel).expect_err("long 429 triggers quota cooldown");
    assert_eq!(err.classify_test_error(), TestErrorCode::RateLimited);
    let err2 = client.execute(&req, &cancel).expect_err("subsequent call fails fast during cooldown");
    assert!(matches!(err2, NetError::QuotaBlocked { .. }));
    assert_eq!(mock.recorded_requests().len(), 3);
}

#[test]
fn cancel_token_and_sse_stream_work_deterministically() {
    let (client, mock, _, _) = make_client(None);
    let cancel = CancelToken::new();
    mock.push_stream(Ok(SseStream {
        status: 200,
        headers: HashMap::new(),
        lines: vec!["data: {\"ok\":true}".to_string(), "data: [DONE]".to_string()],
    }));
    let req = HttpRequest::post_json("https://api.openalex.org/stream", "{}");
    let stream = client.execute_stream(&req, &cancel).expect("stream ok");
    assert_eq!(stream.lines.len(), 2);

    cancel.cancel();
    assert!(matches!(client.execute(&req, &cancel), Err(NetError::Cancelled)));
}

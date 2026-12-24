//! 上游错误、取消、重定向不触发不同条件的查询。

use super::*;
use litboard_net::{HttpClient, HttpRequest, SseStream};

/// 验证HTTP错误脱敏且不触发中文检索回退。
#[test]
fn http_errors_are_redacted_and_do_not_trigger_chinese_fallback() {
    for status in [400, 401, 403, 429, 503, 302] {
        let f = Fixture::new();
        f.http.push_response(Err(NetError::HttpStatus {
            status,
            retry_after_secs: None,
            body_snippet: format!("api_key={KEY}"),
        }));
        let error = f
            .search("search_chinese", json!({"query":"锂电池"}))
            .unwrap_err()
            .to_string();
        assert!(error.contains(&status.to_string()));
        assert!(!error.contains(KEY) && !error.contains("api_key="));
        assert_eq!(f.urls().len(), 1);
    }
}

/// 验证异常列表返回错误且网络故障脱敏。
#[test]
fn malformed_lists_and_transport_failures_are_not_empty_hits() {
    for payload in [
        json!({"error":KEY}),
        json!({"results":[null]}),
        json!({"results":{}}),
    ] {
        let f = Fixture::new();
        push(&f.http, 200, payload);
        assert!(
            f.search("search_chinese", json!({"query":"锂电池"}))
                .is_err()
        );
        assert_eq!(f.urls().len(), 1);
    }
    let f = Fixture::new();
    f.http
        .push_response(Err(NetError::Transport(format!("signed URL {KEY}"))));
    assert!(
        !f.search("search_keyword", json!({"query":"battery"}))
            .unwrap_err()
            .to_string()
            .contains(KEY)
    );
    assert_eq!(f.urls().len(), 1);
}

struct SingleHop {
    mock: MockHttpClient,
    cancel_after: bool,
}
impl HttpClient for SingleHop {
    /// 拦截未使用单跳接口的题录请求。
    fn send(&self, _: &HttpRequest, _: &CancelToken) -> Result<HttpResponse, NetError> {
        panic!("metadata request must use guarded single hop")
    }
    /// 转发单跳请求并按配置模拟响应后取消。
    fn send_once(&self, req: &HttpRequest, cancel: &CancelToken) -> Result<HttpResponse, NetError> {
        let result = self.mock.send(req, cancel);
        if self.cancel_after {
            cancel.cancel();
        }
        result
    }
    /// 拒绝题录搜索发起流式请求。
    fn send_stream(&self, _: &HttpRequest, _: &CancelToken) -> Result<SseStream, NetError> {
        panic!("no streaming or content download")
    }
}

/// 验证跳转至全文接口时拒绝跟随并隐藏密钥。
#[test]
fn redirect_to_content_is_rejected_without_following() {
    let mock = MockHttpClient::default();
    mock.push_response(Ok(HttpResponse {
        status: 302,
        headers: [(
            "Location".into(),
            format!("https://content.openalex.org/works/W1.pdf?api_key={KEY}"),
        )]
        .into(),
        body: vec![],
    }));
    let client = LiveDiscoveryClient::new(Arc::new(SingleHop {
        mock: mock.clone(),
        cancel_after: false,
    }));
    let error = client
        .search_openalex_filtered(
            "search_chinese",
            &json!({"query":"电池"}),
            &CancelToken::new(),
        )
        .unwrap_err()
        .to_string();
    assert!(error.contains("302") && !error.contains(KEY));
    assert_eq!(mock.recorded_requests().len(), 1);
}

/// 验证中文检索首个响应后取消会阻止下一请求。
#[test]
fn cancellation_after_response_stops_second_chinese_request() {
    let mock = MockHttpClient::default();
    push(&mock, 200, json!({"results":[]}));
    let client = LiveDiscoveryClient::new(Arc::new(SingleHop {
        mock: mock.clone(),
        cancel_after: true,
    }));
    let error = client
        .search_openalex_filtered(
            "search_chinese",
            &json!({"query":"电池"}),
            &CancelToken::new(),
        )
        .unwrap_err()
        .to_string();
    assert!(error.contains("取消"));
    assert_eq!(mock.recorded_requests().len(), 1);
}

//! 两个入口的语义权限、限长与进程级共享派发间隔。

use super::*;
use litboard_net::{HttpClient, HttpRequest, SseStream};
use litboard_research::{DiscoveryQuery, DiscoverySource};
use std::{
    sync::Mutex,
    time::{Duration, Instant},
};

/// 验证语义检索需宿主授权且限制查询字符数。
#[test]
fn semantic_needs_host_permission_and_respects_character_limit() {
    let mut f = Fixture::new();
    let args = json!({"query":"battery"});
    assert!(f.search("search_semantic", args.clone()).is_err());
    assert!(f.urls().is_empty());
    f.client = f.client.with_semantic_access(true);
    assert!(f.search("search_semantic", json!({"query":""})).is_err());
    assert!(
        f.search("search_semantic", json!({"query":"概".repeat(1501)}))
            .is_err()
    );
    assert!(f.urls().is_empty());
    f.reply(json!([row("W1", "")]));
    let output = f.search("search_semantic",json!({"query":"概".repeat(1500),"page":3,"source_country_code":"CN","publication_year":""})).unwrap();
    assert_eq!(ids(&output), ["W1"]);
    let urls = f.urls();
    assert_eq!(urls.len(), 1);
    assert!(urls[0].contains("search.semantic="));
    assert!(urls[0].contains("page=3") && urls[0].contains("per_page=50"));
    assert!(urls[0].contains("primary_location.source.country_code%3Acn"));
    assert!(!urls[0].contains("publication_year") && !urls[0].contains("&search="));
}

#[derive(Default)]
struct TimingHttp {
    mock: MockHttpClient,
    dispatched: Mutex<Vec<Instant>>,
}
impl HttpClient for TimingHttp {
    /// 记录派发时间并发送模拟HTTP请求。
    fn send(&self, req: &HttpRequest, cancel: &CancelToken) -> Result<HttpResponse, NetError> {
        self.dispatched.lock().unwrap().push(Instant::now());
        self.mock.send(req, cancel)
    }
    /// 经计时发送接口执行单跳请求。
    fn send_once(&self, req: &HttpRequest, cancel: &CancelToken) -> Result<HttpResponse, NetError> {
        self.send(req, cancel)
    }
    /// 委托模拟客户端处理流式请求。
    fn send_stream(&self, req: &HttpRequest, cancel: &CancelToken) -> Result<SseStream, NetError> {
        self.mock.send_stream(req, cancel)
    }
}

/// 验证两个语义检索入口共享进程级请求间隔。
#[test]
fn old_and_new_semantic_entrances_use_one_process_throttle() {
    let http = Arc::new(TimingHttp::default());
    push(&http.mock, 200, json!({"results":[]}));
    push(&http.mock, 200, json!({"results":[]}));
    let first = LiveDiscoveryClient::new(http.clone()).with_semantic_access(true);
    let second = LiveDiscoveryClient::new(http.clone()).with_semantic_access(true);
    let query = DiscoveryQuery {
        query: "topic".into(),
        sources: vec![DiscoverySource::OpenAlex],
        per_source: 10,
        year_from: None,
        year_to: None,
    };
    let cancel = CancelToken::new();
    first.search_semantic(&query, &cancel).unwrap();
    second
        .search_openalex_filtered(
            "search_semantic",
            &json!({"query":"related topic"}),
            &cancel,
        )
        .unwrap();
    let dispatched = http.dispatched.lock().unwrap();
    assert_eq!(dispatched.len(), 2);
    assert!(dispatched[1].duration_since(dispatched[0]) >= Duration::from_millis(950));
}

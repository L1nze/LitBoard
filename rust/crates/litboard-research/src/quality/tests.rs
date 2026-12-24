//! 无真实网络和等待的规则、缓存有效期及节流测试。

use super::*;
use litboard_net::{
    Clock, HttpRequest, HttpResponse, MockClock, MockHttpClient, NetError, SseStream,
};
use serde_json::{Value, json};
use std::collections::BTreeMap;
#[path = "tests_extra.rs"]
mod extra;

/// 构造 SciGreat 期刊等级查询配置。
fn sci_config() -> RankConfig {
    RankConfig {
        provider: "scigreat".into(),
        scigreat_key: "synthetic-scigreat-key".into(),
        ..Default::default()
    }
}

/// 将状态码和JSON封装为HTTP响应。
fn response(status: u16, value: Value) -> HttpResponse {
    HttpResponse {
        status,
        headers: Default::default(),
        body: value.to_string().into_bytes(),
    }
}

/// 构造 SciGreat 期刊查询成功响应。
fn sci_response(data: Value) -> HttpResponse {
    response(200, json!({"code":200,"results":[{"data":data}]}))
}
/// 构造含期刊名和ISSN的调研文献。
fn work() -> ResearchWork {
    ResearchWork {
        id: "W1".into(),
        source_name: "Sample Journal".into(),
        issns: vec!["0028-0836".into()],
        ..Default::default()
    }
}

/// 构造含多种期刊等级及自定义标签的样本。
fn sample_rank() -> Rank {
    Rank {
        matched: true,
        jcr: "Q1".into(),
        cas: "1区".into(),
        cas_top: true,
        xr: "1区".into(),
        xr_top: true,
        impact_factor: Some(56.1),
        wos_core: "SCIE".into(),
        ccf: "A".into(),
        ei: true,
        pku: true,
        cssci: true,
        cscd: true,
        istic: "Q1".into(),
        tags: BTreeMap::from([
            ("sjtu".into(), "A+".into()),
            ("nij".into(), "Nature Index".into()),
        ]),
        ..Default::default()
    }
}

const MATCHING_ALIASES: &[&str] = &[
    "中科院1区",
    "中科院一二区",
    "CAS:1-2区",
    "中科院TOP",
    "JCR Q1",
    "Q1-Q2",
    "SCIE",
    "SCI",
    "新锐1区",
    "新锐TOP",
    "CCF A",
    "CCF A-B",
    "EI",
    "北大核心",
    "CSSCI",
    "CSCD",
    "科技核心",
    "Nature Index",
    "IF>=50",
    "影响因子>10",
    "JCR Q1+IF>=50",
    "sjtu:a+",
    "sjtu:a+ + IF>=50",
    "中科院2区,CCF A",
    "JCR一至二区",
    "SCI JCR Q1",
    "XR：一二区",
    "CCF ABC",
    "IF<=56.1",
    "IF=56.1",
];

/// 验证等级别名、组合条件、自定义标签和徽章。
#[test]
fn rule_matches_reference_aliases_and_custom_tags() {
    let rank = sample_rank();
    for &expr in MATCHING_ALIASES {
        assert!(parse_rule(expr).unwrap().unwrap().matches(&rank), "{expr}");
    }
    for expr in ["JCR Q2", "JCR Q1 + IF>=60", "IF<56.1", "SSCI", "CCF T2"] {
        assert!(!parse_rule(expr).unwrap().unwrap().matches(&rank), "{expr}");
    }
    assert_eq!(rank.badge(), "中科院1区 Top / JCR Q1 / CCF A / IF 56.1");
}

/// 验证非法筛查规则和占位密钥无法通过校验。
#[test]
fn invalid_rules_and_placeholder_credentials_fail_before_requests() {
    let cfg = sci_config();
    for expr in ["1区", "foobar", "sjtu:", ",,,", "JCR Q5", "IF>=no"] {
        assert!(validate(expr, &cfg).is_err(), "{expr}");
    }
    assert!(validate(&format!("IF={}", "9".repeat(400)), &cfg).is_err());
    let placeholder = RankConfig {
        scigreat_key: "your-scigreat-api-key-here".into(),
        ..Default::default()
    };
    assert!(validate("Q1", &placeholder).is_err());
    assert!(validate("  ", &placeholder).is_ok());
    let bad = RankConfig {
        provider: "bad,scigreat".into(),
        ..cfg
    };
    assert!(validate("Q1", &bad).is_err());
}

/// 使用模拟网络和时钟执行期刊等级筛查。
fn run(
    works: &mut Vec<ResearchWork>,
    db: &SharedResearchDb,
    client: &MockHttpClient,
    clock: &MockClock,
    pacer: &HostThrottle,
) -> Result<RankReport, ResearchError> {
    let cancel = CancelToken::new();
    let ctx = RequestContext {
        client,
        cancel: &cancel,
        clock,
        throttle: pacer,
    };
    screen_with_context(works, "JCR Q1", db, &sci_config(), &ctx)
}

/// 验证期刊等级正负缓存各自到期并重新查询。
#[test]
fn positive_and_negative_cache_expire_independently() {
    let db = SharedResearchDb::open_in_memory().unwrap();
    let client = MockHttpClient::default();
    let clock = MockClock::new(1000);
    let pacer = new_pacer();
    assert_positive_cache(&db, &client, &clock, &pacer);
    assert_negative_cache(&db, &client, &clock, &pacer);
    clock.advance(2 * 24 * 60 * 60 * 1000);
    client.push_response(Ok(sci_response(json!({"jcr":"Q1"}))));
    assert_eq!(
        run(&mut vec![work()], &db, &client, &clock, &pacer)
            .unwrap()
            .kept,
        1
    );
    assert_eq!(client.recorded_requests().len(), 3);
}

/// 正缓存有效期内复用等级。
fn assert_positive_cache(
    db: &SharedResearchDb,
    client: &MockHttpClient,
    clock: &MockClock,
    pacer: &HostThrottle,
) {
    client.push_response(Ok(sci_response(json!({"jcr":"Q1"}))));
    assert_eq!(
        run(&mut vec![work()], db, client, clock, pacer)
            .unwrap()
            .kept,
        1
    );
    clock.advance(29 * 24 * 60 * 60 * 1000);
    assert_eq!(
        run(&mut vec![work()], db, client, clock, pacer)
            .unwrap()
            .providers,
        ["cache"]
    );
}

/// 正缓存到期后保存未命中，负缓存有效期内跳过请求。
fn assert_negative_cache(
    db: &SharedResearchDb,
    client: &MockHttpClient,
    clock: &MockClock,
    pacer: &HostThrottle,
) {
    let day = 24 * 60 * 60 * 1000;
    clock.advance(2 * day);
    client.push_response(Ok(sci_response(Value::Null)));
    assert_eq!(
        run(&mut vec![work()], db, client, clock, pacer)
            .unwrap()
            .unknown,
        1
    );
    clock.advance(6 * day);
    assert_eq!(
        run(&mut vec![work()], db, client, clock, pacer)
            .unwrap()
            .providers,
        ["cache"]
    );
}

/// 验证限流重试次数和请求间隔。
#[test]
fn rate_limit_retries_are_bounded_and_paced() {
    let db = SharedResearchDb::open_in_memory().unwrap();
    let client = MockHttpClient::default();
    let clock = MockClock::new(1000);
    let pacer = new_pacer();
    let mut limited = response(429, json!({"code":429,"status":"rate_limited"}));
    limited.headers.insert("Retry-After".into(), "2".into());
    client.push_response(Ok(limited));
    client.push_response(Err(NetError::HttpStatus {
        status: 429,
        retry_after_secs: None,
        body_snippet: "rate_limit".into(),
    }));
    client.push_response(Ok(sci_response(json!({"jcr":"Q1"}))));
    let report = run(&mut vec![work()], &db, &client, &clock, &pacer).unwrap();
    assert_eq!(report.kept, 1);
    assert_eq!(client.recorded_requests().len(), 3);
    assert!(clock.slept_ms() >= 4400);
    let mut distinct = work();
    distinct.issns = vec!["1234-5678".into()];
    distinct.source_name = "Another".into();
    client.push_response(Ok(sci_response(json!({"jcr":"Q1"}))));
    run(&mut vec![distinct], &db, &client, &clock, &pacer).unwrap();
    assert!(clock.slept_ms() >= 5000);
}

struct CancelOnSend;
impl HttpClient for CancelOnSend {
    /// 模拟请求取消后才返回期刊等级。
    fn send(&self, _: &HttpRequest, cancel: &CancelToken) -> Result<HttpResponse, NetError> {
        cancel.cancel();
        Ok(sci_response(json!({"jcr":"Q1"})))
    }
    /// 禁止期刊等级测试发起流式请求。
    fn send_stream(&self, _: &HttpRequest, _: &CancelToken) -> Result<SseStream, NetError> {
        unreachable!()
    }
}

/// 验证取消筛查后文献不变且无缓存写入。
#[test]
fn cancelled_request_has_no_partial_mutation_or_cache() {
    let db = SharedResearchDb::open_in_memory().unwrap();
    let clock = MockClock::new(1000);
    let pacer = new_pacer();
    let cancel = CancelToken::new();
    let ctx = RequestContext {
        client: &CancelOnSend,
        cancel: &cancel,
        clock: &clock,
        throttle: &pacer,
    };
    let mut works = vec![work()];
    let before = works.clone();
    assert!(
        screen_with_context(&mut works, "Q1", &db, &sci_config(), &ctx)
            .unwrap_err()
            .to_string()
            .contains("取消")
    );
    assert_eq!(works, before);
    let client = MockHttpClient::default();
    client.push_response(Ok(sci_response(json!({"jcr":"Q1"}))));
    run(&mut works, &db, &client, &clock, &pacer).unwrap();
    assert_eq!(client.recorded_requests().len(), 1);
    assert!(clock.now_ms() >= 1600);
}

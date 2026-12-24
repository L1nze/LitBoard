//! LitMCP OpenAlex 过滤检索：真实请求构造、脱敏与隔离 Mock HTTP。

use litboard_net::{CancelToken, HttpResponse, MockHttpClient, NetError};
use litboard_research::{DiscoveryReport, LiveDiscoveryClient, ResearchError};
use serde_json::{Value, json};
use std::sync::Arc;

#[path = "openalex_filtered/errors.rs"]
mod errors;
#[path = "openalex_filtered/semantic.rs"]
mod semantic;

const KEY: &str = "synthetic-key+/sentinel";

struct Fixture {
    http: MockHttpClient,
    client: LiveDiscoveryClient,
    cancel: CancelToken,
}

impl Fixture {
    /// 创建带模拟HTTP和测试密钥的检索客户端。
    fn new() -> Self {
        let http = MockHttpClient::default();
        let client =
            LiveDiscoveryClient::new(Arc::new(http.clone())).with_service_keys(KEY, "", "");
        Self {
            http,
            client,
            cancel: CancelToken::new(),
        }
    }
    /// 向模拟客户端加入OpenAlex文献列表响应。
    fn reply(&self, rows: Value) {
        push(&self.http, 200, json!({"results":rows}));
    }
    /// 调用指定的OpenAlex过滤检索入口。
    fn search(&self, name: &str, args: Value) -> Result<DiscoveryReport, ResearchError> {
        self.client
            .search_openalex_filtered(name, &args, &self.cancel)
    }
    /// 提取检索过程中记录的请求网址。
    fn urls(&self) -> Vec<String> {
        self.http
            .recorded_requests()
            .into_iter()
            .map(|r| r.url)
            .collect()
    }
}

/// 加入指定状态码和JSON正文的HTTP响应。
fn push(http: &MockHttpClient, status: u16, value: Value) {
    http.push_response(Ok(HttpResponse {
        status,
        headers: Default::default(),
        body: value.to_string().into_bytes(),
    }));
}

/// 构造含OpenAlex标识及DOI的题录条目。
fn row(id: &str, doi: &str) -> Value {
    json!({"id":format!("https://openalex.org/{id}"),"title":"Shared title never merges distinct IDs","doi":doi,"publication_year":2024,"cited_by_count":12})
}

/// 提取检索报告候选文献的标识。
fn ids(report: &DiscoveryReport) -> Vec<&str> {
    report
        .candidates
        .iter()
        .map(|c| c.work.id.as_str())
        .collect()
}

/// 验证无关键词时结构化过滤条件映射和分页。
#[test]
fn structured_filters_mapping_and_page_without_keyword() {
    let f = Fixture::new();
    f.reply(json!([row("W1", "")]));
    let result = f.search("search_keyword", json!({"author_id":"https://openalex.org/A8|A9","cited_by":"W3","cites":"W4","related_to":"W5","source_id":"S10","institution_id":"I11","publisher_id":"P12","funder_id":"F13","source_country_code":"CN","cited_by_count":">50","publication_year":"2022-2025","page":2})).unwrap();
    assert_eq!(ids(&result), ["W1"]);
    let url = &f.urls()[0];
    assert_mapped_filters(url);
    assert!(!url.contains("search="));
    assert!(url.contains(&format!(
        "api_key={}",
        KEY.replace('+', "%2B").replace('/', "%2F")
    )));
}

/// 核对请求中筛选字段编码、分页及排序参数。
fn assert_mapped_filters(url: &str) {
    for part in [
        "authorships.author.id%3AA8%7CA9",
        "cited_by%3AW3",
        "cites%3AW4",
        "related_to%3AW5",
        "primary_location.source.id%3AS10",
        "authorships.institutions.id%3AI11",
        "primary_location.source.host_organization%3AP12",
        "grants.funder%3AF13",
        "primary_location.source.country_code%3Acn",
        "cited_by_count%3A%3E50",
        "publication_year%3A2022-2025",
        "page=2",
        "per_page=100",
        "sort=cited_by_count%3Adesc",
    ] {
        assert!(url.contains(part), "missing {part}");
    }
}

/// 验证布尔关键词编码及显式空年份覆盖默认限制。
#[test]
fn keyword_boolean_default_year_and_explicit_empty_year() {
    let f = Fixture::new();
    f.reply(json!([]));
    f.reply(json!([]));
    let query = "battery AND \"thermal runaway\" OR machin*";
    f.search("search_keyword", json!({"query":query})).unwrap();
    f.search(
        "search_keyword",
        json!({"query":query,"publication_year":""}),
    )
    .unwrap();
    let urls = f.urls();
    assert!(urls[0].contains("publication_year%3A%3E2021"));
    assert!(!urls[1].contains("filter="));
    for url in urls {
        assert!(url.contains("search=battery%20AND%20%22thermal%20runaway%22%20OR%20machin%2A"));
        assert!(url.contains("sort=relevance_score%3Adesc"));
    }
}

/// 验证非法过滤条件或检索参数不会触发请求。
#[test]
fn invalid_filters_and_arguments_never_request() {
    let f = Fixture::new();
    for args in [
        json!({"page":0}),
        json!({"page":1.5}),
        json!({"author_id":"S12"}),
        json!({"cites":"W1|"}),
        json!({"cites":"!!W1"}),
        json!({"source_country_code":"chn"}),
        json!({"publication_year":"2025-2021"}),
        json!({"cited_by_count":"10,publication_year:2024"}),
        json!({"source_id":false}),
        json!({"query":"","publication_year":""}),
        json!({"filter":"publication_year:2024"}),
    ] {
        assert!(f.search("search_keyword", args).is_err());
    }
    assert!(
        f.search(
            "search_chinese",
            json!({"query":"锂电池","source_country_code":"us"})
        )
        .is_err()
    );
    assert!(f.search("search_chinese", json!({"query":" , "})).is_err());
    assert!(f.search("bad", json!({})).is_err());
    assert!(f.urls().is_empty());
}

/// 验证中文检索标题优先、摘要补充并去重。
#[test]
fn chinese_exact_title_first_and_deduplication() {
    let f = Fixture::new();
    f.reply(json!([row("W2", ""), row("W1", "")]));
    f.reply(json!([row("W1", ""), row("W3", "")]));
    let report = f
        .search(
            "search_chinese",
            json!({"query":"锂电池,  热失控","publication_year":"2024","cited_by_count":10}),
        )
        .unwrap();
    assert_eq!(ids(&report), ["W2", "W1", "W3"]);
    let urls = f.urls();
    assert_eq!(urls.len(), 2);
    assert!(urls[0].contains("filter=title.search%3A"));
    assert!(urls[1].contains("filter=abstract.search%3A"));
    for url in urls {
        assert!(url.contains("%E9%94%82%E7%94%B5%E6%B1%A0%20%E7%83%AD%E5%A4%B1%E6%8E%A7"));
        assert!(url.contains("primary_location.source.country_code%3Acn"));
        assert!(url.contains("publication_year%3A2024"));
        assert!(url.contains("cited_by_count%3A10"));
        assert!(!url.contains("search="));
    }
}

/// 验证中文精确搜索均无结果才回退并支持后续分页。
#[test]
fn chinese_only_empty_exact_results_fallback_and_later_page() {
    let f = Fixture::new();
    f.reply(json!([]));
    f.reply(json!([]));
    f.reply(json!([row("W1", "")]));
    f.reply(json!([row("W2", "")]));
    let result = f
        .search("search_chinese", json!({"query":"锂电池"}))
        .unwrap();
    assert_eq!(ids(&result), ["W1"]);
    let result = f
        .search("search_chinese", json!({"query":"锂电池","page":2}))
        .unwrap();
    assert_eq!(ids(&result), ["W2"]);
    let urls = f.urls();
    assert_eq!(urls.len(), 4);
    for url in &urls[2..] {
        assert!(url.starts_with("https://api.openalex.org/works?"));
        assert!(url.contains("search=%E9%94%82%E7%94%B5%E6%B1%A0"));
        assert!(url.contains("filter=primary_location.source.country_code%3Acn"));
        assert!(!url.contains("publication_year"));
    }
    assert!(urls[3].contains("page=2"));
}

/// 验证混合ID及DOI检索去重并排除无关题录。
#[test]
fn mixed_ids_and_dois_preserve_matches_and_ignore_unrequested_rows() {
    let f = Fixture::new();
    f.reply(json!([row("W1", ""), row("W999", "")]));
    f.reply(json!([
        row("W3", "https://doi.org/10.1234/ABC"),
        row("W4", "10.1234/other")
    ]));
    let query = "W1,https://openalex.org/W2,W1,doi:10.1234/ABC,https://doi.org/10.1234%2Fabc,10.1234/missing";
    let result = f.search("search_ids", json!({"query":query})).unwrap();
    assert_eq!(ids(&result), ["W1", "W3"]);
    assert_eq!(result.statuses[0].count, 2);
    let urls = f.urls();
    assert_eq!(urls.len(), 2);
    assert!(urls[0].contains("filter=openalex_id%3AW1%7CW2"));
    assert!(urls[1].contains("filter=doi%3A10.1234%2Fabc%7C10.1234%2Fmissing"));
    assert!(
        urls.iter()
            .all(|url| url.contains("per_page=100") && !url.contains("publication_year"))
    );
}

/// 验证ID全部校验通过后才按上限分批查询。
#[test]
fn ids_batch_and_validate_all_before_network() {
    let f = Fixture::new();
    assert!(
        f.search("search_ids", json!({"query":"W1,invalid"}))
            .is_err()
    );
    assert!(
        f.search("search_ids", json!({"query":"W1","page":1}))
            .is_err()
    );
    assert!(f.urls().is_empty());
    f.reply(json!([row("W1", "")]));
    f.reply(json!([row("W101", "")]));
    let query = (1..=101)
        .map(|n| format!("W{n}"))
        .collect::<Vec<_>>()
        .join(",");
    let report = f.search("search_ids", json!({"query":query})).unwrap();
    assert_eq!(ids(&report), ["W1", "W101"]);
    assert_eq!(f.urls().len(), 2);
}

/// 验证取消不发请求且调用参数不能启用全文下载。
#[test]
fn cancellation_and_host_owned_options_do_not_enable_content() {
    let f = Fixture::new();
    f.cancel.cancel();
    assert!(
        f.search("search_keyword", json!({"query":"battery"}))
            .is_err()
    );
    assert!(f.urls().is_empty());
    let f = Fixture::new();
    f.reply(json!([row("W1", "")]));
    f.search("search_keyword",json!({"query":"battery","fetch_fulltext":true,"use_openalex_content_api":true,"journal_rank":"SCI"})).unwrap();
    let urls = f.urls();
    assert_eq!(urls.len(), 1);
    assert!(urls[0].starts_with("https://api.openalex.org/works?"));
    assert!(!urls[0].contains("content_api") && !urls[0].contains("fetch_fulltext"));
}

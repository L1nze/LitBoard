//! 公共期刊质量筛查接口的隔离 SQLite 与 HTTP mock 回归。

use litboard_net::{
    CancelToken, HttpClient, HttpMethod, HttpRequest, HttpResponse, MockHttpClient, NetError,
    SseStream,
};
use litboard_research::{
    ResearchError, ResearchWork, SharedResearchDb,
    quality::{RankConfig, RankReport, screen, validate},
};
use serde_json::{Value, json};
use std::sync::{Arc, mpsc};

const SCI: &str = "synthetic-scigreat-credential";
const EASY: &str = "synthetic-easyscholar-credential";

/// 按指定渠道构造期刊等级服务测试配置。
fn config(provider: &str) -> RankConfig {
    RankConfig {
        provider: provider.into(),
        scigreat_key: SCI.into(),
        easyscholar_key: EASY.into(),
    }
}

/// 按编号、期刊名和ISSN构造文献。
fn work(id: usize, name: &str, issns: &[&str]) -> ResearchWork {
    ResearchWork {
        id: format!("W{id}"),
        title: format!("Paper {id}"),
        source_name: name.into(),
        issns: issns.iter().map(|s| (*s).into()).collect(),
        ..Default::default()
    }
}

/// 按状态码和JSON正文构造HTTP响应。
fn response(status: u16, payload: Value) -> HttpResponse {
    HttpResponse {
        status,
        headers: Default::default(),
        body: payload.to_string().into_bytes(),
    }
}
/// 封装 SciGreat 批量期刊等级响应。
fn push_sci(client: &MockHttpClient, data: &[Value]) {
    let entries: Vec<_> = data.iter().map(|item| json!({"data":item})).collect();
    client.push_response(Ok(response(200, json!({"code":200,"results":entries}))));
}
/// 构造 EasyScholar 官方等级响应。
fn push_easy(client: &MockHttpClient, all: Value) {
    client.push_response(Ok(response(
        200,
        json!({"code":200,"data":{"officialRank":{"all":all}}}),
    )));
}

/// 验证无效配置不发请求、空规则维持输入且密钥脱敏。
#[test]
fn validates_without_requests_and_empty_expression_preserves_input() {
    let db = SharedResearchDb::open_in_memory().unwrap();
    let client = MockHttpClient::default();
    let mut works = vec![work(1, "Journal", &["0028-0836"])];
    works[0].rank_badge = "previous".into();
    let before = works.clone();
    let cfg = RankConfig::default();
    assert!(validate("Q1", &cfg).is_err());
    assert!(screen(&mut works, "Q1", &db, &client, &cfg, &CancelToken::new()).is_err());
    assert_eq!(
        screen(&mut works, " ", &db, &client, &cfg, &CancelToken::new())
            .unwrap()
            .kept,
        1
    );
    assert_eq!(works, before);
    assert!(client.recorded_requests().is_empty());
    let debug = format!("{:?}", config("auto"));
    assert!(!debug.contains(SCI) && !debug.contains(EASY));
}

/// 使用指定渠道配置执行期刊等级筛查。
fn screen_with_provider(
    works: &mut Vec<ResearchWork>,
    rule: &str,
    db: &SharedResearchDb,
    client: &dyn HttpClient,
    provider: &str,
) -> Result<RankReport, ResearchError> {
    screen(
        works,
        rule,
        db,
        client,
        &config(provider),
        &CancelToken::new(),
    )
}

/// 构造含重复期刊及无期刊信息的批量文献。
fn batch_works() -> Vec<ResearchWork> {
    let mut works: Vec<_> = (1..=25)
        .map(|i| work(i, &format!("Journal {i}"), &[&format!("1000-{i:04}")]))
        .collect();
    works.push(work(26, "Journal 1 Alternate", &["1000 0001"]));
    works.push(work(27, "", &[]));
    works
}

/// 核对 SciGreat 分批去重、缓存和未知等级。
#[test]
fn scigreat_batches_deduplicate_cache_and_separate_unknown() {
    let dir = tempfile::tempdir().unwrap();
    let db = SharedResearchDb::open(dir.path()).unwrap();
    let client = MockHttpClient::default();
    let rows = batch_rows();
    push_sci(&client, &rows[..20]);
    push_sci(&client, &rows[20..]);
    let mut works = batch_works();
    let report = screen_with_provider(&mut works, "JCR Q1", &db, &client, "scigreat").unwrap();
    assert_eq!(
        (report.total, report.kept, report.unmatched, report.unknown),
        (27, 2, 23, 2)
    );
    assert_eq!(report.providers, ["scigreat"]);
    assert_eq!(
        works.iter().map(|w| w.id.as_str()).collect::<Vec<_>>(),
        ["W1", "W26"]
    );
    assert_eq!(works[0].rank_badge, "中科院1区 Top / JCR Q1 / IF 56.1");
    assert_batches(&client);
    drop(db);
    let db = SharedResearchDb::open(dir.path()).unwrap();
    let mut works = batch_works();
    let report = screen_with_provider(&mut works, "JCR Q1", &db, &client, "scigreat").unwrap();
    assert_eq!(report.providers, ["cache"]);
    assert_eq!((report.kept, report.unknown), (2, 2));
    assert_eq!(client.recorded_requests().len(), 2);
}

/// 首刊达标、末刊未命中，其余期刊明确不达标。
fn batch_rows() -> Vec<Value> {
    (1..=25)
        .map(|i| {
            if i == 25 {
                Value::Null
            } else {
                json!({
                    "issn": format!("1000-{i:04}"),
                    "jcr": if i == 1 { "Q1" } else { "Q3" },
                    "cas": "1区", "cas_top": "Top", "imf": 56.1
                })
            }
        })
        .collect()
}

/// 核对批次大小、期刊别名及查询请求头。
fn assert_batches(client: &MockHttpClient) {
    let requests = client.recorded_requests();
    let batches: Vec<Value> = requests
        .iter()
        .map(|r| serde_json::from_slice(r.body.as_ref().unwrap()).unwrap())
        .collect();
    assert_eq!(
        batches
            .iter()
            .map(|b| b.as_array().unwrap().len())
            .collect::<Vec<_>>(),
        [20, 5]
    );
    assert_eq!(batches[0][0]["issn"], json!(["1000-0001"]));
    assert!(batches[0][0]["journal"].as_array().unwrap().len() == 2);
    assert!(requests.iter().all(|r| r.method == HttpMethod::Post
        && r.url == "https://open.scigreat.com/api/v1/getrank"
        && r.timeout_ms == 20_000));
    assert_eq!(
        requests[0].headers["Authorization"],
        format!("Bearer {SCI}")
    );
}

/// 核验备用评级渠道及刊名编码。
#[test]
fn scigreat_failure_falls_back_to_easyscholar_with_encoded_name() {
    let db = SharedResearchDb::open_in_memory().unwrap();
    let client = MockHttpClient::default();
    push_fallback_responses(&client);
    let mut works = vec![
        work(1, "计算机学报 & AI", &[]),
        work(2, "Other", &[]),
        work(3, "No ranks", &[]),
    ];
    let result = screen_with_provider(&mut works, "北大核心 & EI", &db, &client, "auto").unwrap();
    assert_eq!((result.kept, result.unmatched, result.unknown), (1, 1, 1));
    assert_eq!(result.providers, ["easyscholar"]);
    assert!(!format!("{result:?}").contains(SCI));
    assert_eq!(works[0].rank_badge, "中科院1区 / EI / 北大核心 / CSCD");
    assert_fallback_requests(&client);
}

/// 准备主渠道失败和备用渠道返回的等级响应。
fn push_fallback_responses(client: &MockHttpClient) {
    client.push_response(Err(NetError::HttpStatus {
        status: 403,
        retry_after_secs: None,
        body_snippet: SCI.into(),
    }));
    push_easy(
        client,
        json!({"pku":"北大核心","cssci":"否","cscd":"是","sciUp":"计算机科学1区","sciUpTop":"否","eii":"EI"}),
    );
    push_easy(client, json!({"pku":"否","cssci":"是"}));
    push_easy(client, json!({"pku":"否","cssci":"否"}));
}

/// 核对降级查询次数、刊名编码和授权参数。
fn assert_fallback_requests(client: &MockHttpClient) {
    let requests = client.recorded_requests();
    assert_eq!(requests.len(), 4);
    assert!(
        requests[1]
            .url
            .contains("publicationName=%E8%AE%A1%E7%AE%97%E6%9C%BA%E5%AD%A6%E6%8A%A5%20%26%20AI")
    );
    assert!(requests[1].url.contains(&format!("secretKey={EASY}")));
}

/// 验证渠道优先级、失败不缓存及等级徽章脱敏。
#[test]
fn configured_priority_and_failed_lookup_do_not_poison_cache() {
    let db = SharedResearchDb::open_in_memory().unwrap();
    let client = MockHttpClient::default();
    assert_configured_priority(&db, &client);
    let mut works = vec![work(1, "Priority Journal", &["0028-0836"])];
    assert_failed_lookup(&mut works, &db, &client);
    push_sci(&client, &[json!({"jcr":"Q1","istic":SCI,"echo":SCI})]);
    assert_eq!(
        screen_with_provider(&mut works, "Q1", &db, &client, "scigreat").unwrap().kept,
        1
    );
    assert!(!works[0].rank_badge.contains(SCI));
    assert_eq!(client.recorded_requests().len(), 3);
}

/// 验证按配置优先使用备用渠道，命中后停止查询。
fn assert_configured_priority(db: &SharedResearchDb, client: &MockHttpClient) {
    push_easy(client, json!({"sci":"Q1","sciif":5.0}));
    let mut works = vec![work(1, "Priority Journal", &["0028-0836"])];
    let report = screen_with_provider(
        &mut works,
        "Q1",
        db,
        client,
        "easyscholar,scigreat,easyscholar",
    )
    .unwrap();
    assert_eq!(report.providers, ["easyscholar"]);
    assert_eq!(client.recorded_requests().len(), 1);
}

/// 验证等级查询失败后文献不变且错误脱敏。
fn assert_failed_lookup(
    works: &mut Vec<ResearchWork>,
    db: &SharedResearchDb,
    client: &MockHttpClient,
) {
    client.push_response(Err(NetError::Transport(format!("URL contains {SCI}"))));
    let before = works.clone();
    let error = screen_with_provider(works, "Q1", db, client, "scigreat")
        .unwrap_err()
        .to_string();
    assert!(!error.contains(SCI));
    assert_eq!(*works, before);
}

#[path = "quality_screen/lock_probe.rs"]
mod lock_probe;

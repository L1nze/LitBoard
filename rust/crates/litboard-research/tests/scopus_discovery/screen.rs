//! Scopus 显式选择经过现有质量筛查与调研库写入路径。

use super::*;
use litboard_research::{discovery_live::Screen, quality::RankConfig};

/// 验证Scopus期刊ISSN传入共享等级筛查并保留达标文献。
#[test]
fn scopus_journal_issn_participates_in_shared_screening() {
    let http = MockHttpClient::default();
    let ranks = MockHttpClient::default();
    fixture_responses(&http, &ranks);
    let cfg = RankConfig {
        provider: "scigreat".into(),
        scigreat_key: "mock-quality-key".into(),
        easyscholar_key: String::new(),
    };
    let c = client(&http).with_rank_service(cfg, Arc::new(ranks.clone()));
    let db = SharedResearchDb::open_in_memory().unwrap();
    let screen = Screen {
        journal_rank: "JCR Q1".into(),
        abstracts: true,
        ..Default::default()
    };
    let result = c
        .screened_search(&db, &query(), &screen, false, &CancelToken::new())
        .unwrap();
    assert_eq!(result.quality.unwrap().kept, 1);
    assert_eq!(
        result.report.candidates[0].found_in,
        [DiscoverySource::Scopus]
    );
    let work = &result.report.candidates[0].work;
    assert_eq!(work.id, "scopus:2-s2.0-1");
    assert!(work.rank_badge.contains("JCR Q1"));
    assert_rank_batch(&ranks);
}

/// 准备Scopus题录及相应期刊等级响应。
fn fixture_responses(http: &MockHttpClient, ranks: &MockHttpClient) {
    let mut second = row(2);
    second["prism:publicationName"] = json!("Second Journal");
    second["prism:issn"] = json!("1122-3344");
    second.as_object_mut().unwrap().remove("prism:eIssn");
    results(http, vec![row(1), second]);
    push(
        ranks,
        200,
        json!({"code":200,"results":[{"data":{"issn":"1234-5678","jcr":"Q1"}},{"data":{"issn":"1122-3344","jcr":"Q3"}}]}),
    );
}

/// 核对筛查请求中各期刊的ISSN列表。
fn assert_rank_batch(ranks: &MockHttpClient) {
    let requests = ranks.recorded_requests();
    let batch: Value = serde_json::from_slice(requests[0].body.as_ref().unwrap()).unwrap();
    assert_eq!(batch[0]["issn"], json!(["1234-5678", "8765-432X"]));
    assert_eq!(batch[1]["issn"], json!(["1122-3344"]));
}

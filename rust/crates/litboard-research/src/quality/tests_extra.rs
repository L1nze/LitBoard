//! 渠道降级、部分响应和身份边界的额外回归。

use super::*;

/// 构造来自不同期刊的两篇调研文献。
fn two_works() -> Vec<ResearchWork> {
    let mut second = work();
    second.id = "W2".into();
    second.source_name = "Second Journal".into();
    second.issns = vec!["1234-5678".into()];
    vec![work(), second]
}

/// 验证批量等级乱序响应按回显查询条件匹配。
#[test]
fn reordered_response_is_matched_by_query_echo() {
    let db = SharedResearchDb::open_in_memory().unwrap();
    let client = MockHttpClient::default();
    let clock = MockClock::new(1000);
    let pacer = new_pacer();
    client.push_response(Ok(response(
        200,
        json!({"code":200,"results":[
            {"query":{"issn":"12345678"},"data":{"jcr":"Q3"}},
            {"query":{"issn":["0028-0836"],"journal":"Sample Journal"},"data":{"jcr":"Q1"}}
        ]}),
    )));
    let mut works = two_works();
    let report = run(&mut works, &db, &client, &clock, &pacer).unwrap();
    assert_eq!((report.kept, report.unmatched, report.unknown), (1, 1, 0));
    assert_eq!(works[0].id, "W1");
}

/// 构造主备期刊等级查询渠道的自动配置。
fn dual_config() -> RankConfig {
    RankConfig {
        provider: "auto".into(),
        scigreat_key: "synthetic-scigreat-key".into(),
        easyscholar_key: "synthetic-easy-key".into(),
    }
}

/// 验证主渠道配额耗尽且备用未命中时不缓存主渠道失败。
#[test]
fn daily_quota_and_backup_miss_do_not_create_primary_negative_cache() {
    let db = SharedResearchDb::open_in_memory().unwrap();
    let client = MockHttpClient::default();
    let clock = MockClock::new(1000);
    let cancel = CancelToken::new();
    let pacer = new_pacer();
    let ctx = RequestContext {
        client: &client,
        cancel: &cancel,
        clock: &clock,
        throttle: &pacer,
    };
    push_quota_and_backup_miss(&client);
    let report = screen_with_context(&mut vec![work()], "Q1", &db, &dual_config(), &ctx).unwrap();
    assert_eq!((report.unknown, report.unmatched), (1, 0));
    assert_eq!(report.providers, ["easyscholar"]);
    assert_eq!(client.recorded_requests().len(), 2);
    client.push_response(Ok(sci_response(json!({"jcr":"Q1"}))));
    assert_eq!(
        screen_with_context(&mut vec![work()], "Q1", &db, &dual_config(), &ctx)
            .unwrap()
            .kept,
        1
    );
    assert_eq!(client.recorded_requests().len(), 3);
}

/// 主渠道配额耗尽，备用渠道正常响应但未命中。
fn push_quota_and_backup_miss(client: &MockHttpClient) {
    client.push_response(Ok(response(
        429,
        json!({"code":429,"status":"daily_limit_exceeded"}),
    )));
    client.push_response(Ok(response(
        200,
        json!({"code":200,"data":{"officialRank":{"all":{}}}}),
    )));
}

/// 验证批量响应缺项不写入未命中缓存。
#[test]
fn incomplete_batch_is_not_cached_as_provider_miss() {
    let db = SharedResearchDb::open_in_memory().unwrap();
    let client = MockHttpClient::default();
    let clock = MockClock::new(1000);
    let pacer = new_pacer();
    client.push_response(Ok(response(
        200,
        json!({"code":200,"results":[
            {"query":{"issn":["0028-0836"]},"data":{"jcr":"Q1"}}
        ]}),
    )));
    let mut works = two_works();
    let report = run(&mut works, &db, &client, &clock, &pacer).unwrap();
    assert_eq!((report.kept, report.unknown), (1, 1));
    assert_eq!(report.warnings.len(), 1);
    client.push_response(Ok(sci_response(json!({"jcr":"Q1"}))));
    let mut works = two_works();
    assert_eq!(
        run(&mut works, &db, &client, &clock, &pacer).unwrap().kept,
        2
    );
    let request = client.recorded_requests().pop().unwrap();
    let body: Value = serde_json::from_slice(request.body.as_ref().unwrap()).unwrap();
    assert_eq!(body.as_array().unwrap().len(), 1);
    assert_eq!(body[0]["issn"], json!(["1234-5678"]));
}

/// 验证同名异ISSN期刊分组、编号规范化及CCF等级。
#[test]
fn distinct_issns_with_same_title_are_not_coalesced() {
    let mut works = two_works();
    works[1].source_name = works[0].source_name.clone();
    let mut duplicate = works[1].clone();
    duplicate.id = "W3".into();
    duplicate.issns.push("1111-2222".into());
    works.push(duplicate);
    let groups = refs::group_works(&works);
    assert_eq!(groups.len(), 2);
    assert_eq!(groups[1].works, [1, 2]);
    assert_eq!(groups[1].reference.issns, ["1234-5678", "1111-2222"]);
    for invalid in ["123-45678", "１２３４-５６７Ｘ", "abcd1234", "1234-56x8"] {
        assert!(refs::normalize_issn(invalid).is_none());
    }
    assert_eq!(
        refs::normalize_issn("1234 567x").as_deref(),
        Some("1234-567X")
    );
    let cn = Rank {
        matched: true,
        ccf: "T1".into(),
        ..Default::default()
    };
    for expr in ["CCF T1", "CCF T1-T2", "CCF:T1", "CCF T3-T1"] {
        assert!(parse_rule(expr).unwrap().unwrap().matches(&cn));
    }
    assert!(!parse_rule("CCF T2").unwrap().unwrap().matches(&cn));
}

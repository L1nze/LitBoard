//! 用模拟来源和临时调研库验证按论点找证据。

use super::*;

/// 构造有真实来源标识的测试摘要。
fn study(id: &str, title: &str, text: &str) -> ResearchWork {
    ResearchWork {
        id: id.to_owned(), doi: format!("10.1234/{id}").to_ascii_lowercase(),
        title: title.to_owned(), abstract_text: text.to_owned(), year: Some(2025),
        evidence_providers: litboard_research::EvidenceProviders {
            abstract_provider: Some("crossref".into()), snippet_provider: None,
        }, ..Default::default()
    }
}

/// 有方向相反的同题名论文时不能串用证据。
#[test]
fn evidence_keeps_doi_identity_source_and_polarity() {
    let db = Arc::new(SharedResearchDb::open_in_memory().unwrap());
    let http = MockHttpClient::default();
    let cancel = CancelToken::new();
    let claim = "Treatment reduces battery degradation";
    let title = "Battery degradation experiment";
    let rows = [study("W1", title, "Introduction. Treatment reduces battery degradation."),
        study("W2", title, "Treatment increases battery degradation."), study("W3", claim, "")];
    db.with_db_mut(|d| d.upsert_works(&rows)).unwrap();
    let reg = registry(&http, db, &cancel);
    let args = json!({"claims":["处理可减轻电池衰减"],"claimsEn":[claim],"remoteClaimBudget":0});
    let out = execute(&reg, "find_literature", args, &cancel).unwrap();
    assert!(http.recorded_requests().is_empty());
    let hits = out["claims"][0]["candidates"].as_array().unwrap();
    assert_eq!(hits.len(), 3);
    assert_eq!(hits[0]["doi"], "10.1234/w1");
    assert_eq!(hits[0]["evidence"]["text"], "Treatment reduces battery degradation.");
    assert_eq!(hits[0]["evidence"]["provider"], "crossref");
    assert_eq!(hits[0]["evidence"]["verdict"], "supports");
    assert_eq!(hits[1]["evidence"]["polarityMismatch"], true);
    assert_eq!(hits[1]["evidence"]["verdict"], "partial");
    assert_eq!(hits[2]["evidence"]["source"], "title");
    assert_eq!(hits[2]["evidence"]["verdict"], "none");
}

/// 限制联网论点数，回报失败，不能把失败称为没证据。
#[test]
fn remote_budget_failures_and_body_are_bounded() {
    let db = Arc::new(SharedResearchDb::open_in_memory().unwrap());
    let http = MockHttpClient::default();
    let cancel = CancelToken::new();
    let reg = registry(&http, db, &cancel);
    let args = json!({"text":"First study. Second claim.","sources":["crossref"],"remoteClaimBudget":1});
    let out = execute(&reg, "find_literature", args, &cancel).unwrap();
    assert_eq!(out["claimCount"], 2);
    assert_eq!(out["remoteClaimsSkipped"], 1);
    assert_eq!(out["routeFailures"].as_array().unwrap().len(), 1);
    assert_eq!(out["claims"][1]["status"], "not_found");
    assert_eq!(http.recorded_requests().len(), 1);
    assert!(!http.recorded_requests()[0].url.contains("search.semantic"));
    assert!(http.recorded_requests()[0].timeout_ms <= 5000);
    assert!(http.recorded_requests()[0].timeout_ms > 0);
    assert!(execute(&reg, "find_literature", json!({"claims":["a"],"claimsEn":["x","b"]}), &cancel).is_err());
    assert_eq!(http.recorded_requests().len(), 1);
}

/// 大量命中也必须返回完整 JSON，不能对偏后的论点谎报零命中。
#[test]
fn results_have_a_fair_character_budget() {
    let db = Arc::new(SharedResearchDb::open_in_memory().unwrap());
    let http = MockHttpClient::default();
    let cancel = CancelToken::new();
    let claim = "控制温度可以降低电池衰减";
    let rows: Vec<_> = (1..=12).map(|i| study(&format!("W{i}"), &"长标题".repeat(140), &format!("{claim}。"))).collect();
    db.with_db_mut(|d| d.upsert_works(&rows)).unwrap();
    let reg = registry(&http, db, &cancel);
    let args = json!({"claims":vec![claim; 8],"perClaim":10,"remoteClaimBudget":0});
    let out = execute(&reg,"find_literature",args,&cancel).unwrap();
    assert!(out.to_string().chars().count() <= 12000);
    assert!(out["omittedCandidates"].as_u64().unwrap() > 0);
    for item in out["claims"].as_array().unwrap() {
        assert_eq!(item["status"], "supported");
        assert_eq!(item["candidates"][0]["evidence"]["text"],format!("{claim}。"));
    }
}

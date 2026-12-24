//! 中文原生来源的官方请求、题录落库和可操作失败指引。
use super::*;

/// 构造含多来源实例的 PubScholar 模拟题录。
fn pubscholar_record()->Value{
    json!({"mainTitle":"共享出版论文标题","originalIds":["pubscholar:sample/native"],"publicationDate":"2024-04-05","descriptions":["<p>共享摘要原文</p>"],"authors":[{"fullName":"Synthetic author"}],
        "instances":[{"collectedFrom":{"key":"other"},"alternateIdentifiers":[{"scheme":"DOI","value":"10.1000/wrong"}],"urls":["https://example.invalid/wrong.pdf"]},
        {"collectedFrom":{"key":"openaire____::5b0a44e9440d46c9597500f1bbfd2643"},"accessRight":{"code":"OPEN"},"alternateIdentifiers":[{"scheme":"DOI","value":"10.1000/pubscholar"}],"urls":["https://pubscholar.cn/articles/sample","https://example.invalid/right.pdf"]}]})
}

/// 验证 PubScholar 数据集筛选、落库及失败回执。
#[test]
fn pubscholar_official_shared_dataset_and_failure_receipt(){
    let (h,http)=Harness::mock(false);
    push(&http,json!({"header":{"numFound":1},"results":[pubscholar_record()]}));
    let out=h.call("search_pubscholar",json!({"query":"共享期刊","limit":5})).unwrap();
    assert_eq!(out["ok"],true);let w=h.persisted(&out).remove(0);
    assert_eq!(w.doi,"10.1000/pubscholar");assert_eq!(w.abstract_text,"共享摘要原文");assert_eq!(w.oa_url,"https://example.invalid/right.pdf");
    assert!(w.extra_ids.iter().any(|e|e.kind=="pubscholar" && e.value=="sample%2Fnative"));
    let requests=http.recorded_requests();let url=&requests[0].url;
    assert!(url.starts_with(OPENAIRE));assert!(url.contains("filter=collectedFrom.key%3Aopenaire____%3A%3A5b0a44e9440d46c9597500f1bbfd2643"));
    assert!(url.contains("page_size=5"));assert!(!url.contains(OA_KEY));
    push(&http,json!({"header":{"numFound":1},"results":[]}));
    let failed=h.call("search_pubscholar",json!({"query":"坏响应"})).unwrap();
    assert_eq!(failed["ok"],false);assert_eq!(failed["retrySources"],json!(["pubscholar"]));assert_eq!(h.count(),1);
    assert!(h.call("search_pubscholar",json!({"query":" ","limit":5})).is_err());assert_eq!(http.recorded_requests().len(),2);
}

/// 验证万方授权订阅接口、落库及拒绝请求时脱敏。
#[test]
fn wanfang_authorized_subscription_and_failure_no_leak(){
    const FLAG:&str="LITBOARD_ACCEPTANCE_WF_CHILD";
    if std::env::var_os(FLAG).is_none(){
        let status=std::process::Command::new(std::env::current_exe().unwrap()).args(["--exact","native::wanfang_authorized_subscription_and_failure_no_leak"])
            .env(FLAG,"1").env("WFDATA_COLLECTIONS","OpenPeriodicalChi").env("WFDATA_APP_KEY","SYNTHETIC_ENV_KEY").status().unwrap();
        assert!(status.success());return;
    }
    let (h,http)=Harness::mock(false);
    push(&http,json!({"numFound":1,"documents":[{"resourceType":"Periodical","fields":{"Id":"dbch202004054","Title":["万方验收题录"],"Creator":["模拟作者"],"Abstract":["完整万方摘要"],"DOI":"10.1000/wanfang","PublishDate":"2024-04-10","PeriodicalTitle":"模拟期刊"}}]}));
    let out=h.call("search_wanfang",json!({"query":"轴承诊断","limit":5})).unwrap();
    let w=h.persisted(&out).remove(0);assert_eq!(w.doi,"10.1000/wanfang");assert_eq!(w.abstract_text,"完整万方摘要");
    assert!(w.extra_ids.iter().any(|e|e.kind=="wanfang" && e.value=="periodical_dbch202004054"));
    let requests=http.recorded_requests();let req=&requests[0];
    assert_eq!(req.url,"https://api.wfdata.com/openwanfang/getQuery");assert_eq!(req.method,litboard_net::HttpMethod::Post);
    assert_eq!(req.headers.get("X-App-Key").map(String::as_str),Some(WF_KEY));
    let body:Value=serde_json::from_slice(req.body.as_ref().unwrap()).unwrap();assert_eq!(body,json!({"collections":["OpenPeriodicalChi"],"query":"轴承诊断","rows":5}));
    http.push_response(Ok(response(403,json!({"error":WF_KEY}))));
    let rejected=h.call("search_wanfang",json!({"query":"拒绝请求"})).unwrap();
    assert_eq!(rejected["ok"],false);assert_eq!(rejected["retrySources"],json!(["wanfang"]));assert!(!rejected.to_string().contains(WF_KEY));
    assert_eq!(h.count(),1);assert_eq!(http.recorded_requests().len(),2);
}

/// 验证知网默认仅人工访问，注入题录可筛选并落库。
#[test]
fn cnki_default_is_manual_only_while_injected_records_really_persist(){
    let (h,http)=Harness::mock(false);
    let manual=h.call("search_cnki",json!({"query":"电池诊断"})).unwrap();
    assert_eq!(manual["ok"],false);assert_eq!(manual["count"],0);assert_eq!(manual["retrySources"],json!(["cnki"]));
    assert!(manual["routes"][0]["browserUrl"].as_str().unwrap().starts_with(CNKI));assert!(manual.to_string().contains("人工"));
    assert!(http.recorded_requests().is_empty());assert_eq!(h.count(),0);
    let http=MockHttpClient::default();let transport=Arc::new(http.clone());
    let client=discovery(transport.clone(),false).with_cn_endpoints(OPENAIRE.into(),"https://test.invalid/cnki".into(),WANFANG.into());
    let h=Harness::new(client,transport);
    push(&http,json!({"records":[{"title":"硕士题录","dbname":"CMFD2024","filename":"D123.NH","authors":["模拟作者"],"source":"模拟大学","date":"2024-06-05","snippet":"列表预览"},{"title":"博士题录","dbname":"CDFD","filename":"D456.NH","date":"2024"}]}));
    let out=h.call("search_cnki",json!({"query":"电池诊断","documentType":"master"})).unwrap();
    assert_eq!(out["count"],1);let w=h.persisted(&out).remove(0);assert_eq!(w.work_type,"master-thesis");
    assert!(w.extra_ids.iter().any(|e|e.kind=="cnki" && e.value=="CMFD.D123"));assert_eq!(w.snippet,"列表预览");
    assert!(w.abstract_text.is_empty());assert_eq!(w.evidence_providers.snippet_provider.as_deref(),Some("cnki"));
    push(&http,json!({"captcha":true}));let blocked=h.call("search_cnki",json!({"query":"验证码"})).unwrap();
    assert_eq!(blocked["ok"],false);assert_eq!(h.count(),1);assert_eq!(http.recorded_requests().len(),2);
    assert_eq!(blocked["routes"][0]["status"],"verification_required");
    assert_eq!(blocked["routes"][0]["coverage"]["pagesScanned"],Value::Null);
}

/// 人工检索失败不能记作证据未命中。
#[test]
fn chinese_manual_route_keeps_claim_incomplete(){
    let (h,http)=Harness::mock(false);
    let args = json!({"query":"城市绿地","sources":["cnki"]});
    let out = h.call("search_papers",args).unwrap();
    let route = &out["routes"][0];
    assert_eq!(route["status"],"manual_required");
    assert_eq!(route["browserContinuation"],true);
    assert!(route["note"].as_str().unwrap().contains("继续导入"));
    assert_eq!(route["coverage"]["fetched"],Value::Null);
    let out = h.call("find_literature",json!({"claims":["城市绿地"],"sources":["cnki"],"remote_claim_budget":1})).unwrap();
    assert_eq!(out["claims"][0]["status"],"incomplete");
    assert_eq!(out["providerStats"]["cnki"]["failed"],1);
    assert!(http.recorded_requests().is_empty());
}

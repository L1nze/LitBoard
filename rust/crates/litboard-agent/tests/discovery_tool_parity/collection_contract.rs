//! 核对旧参数兼容、来源覆盖、原文出处和工具回执上限。

use super::*;
use litboard_net::NetError;
use litboard_research::{AuthorEntry, EvidenceProviders, ExtId};

/// 传入 JSON 桩回复并保留 HTTP 状态。
fn reply(http: &MockHttpClient, status: u16, value: Value) {
    http.push_response(Ok(HttpResponse {status,headers:Default::default(),body:value.to_string().into_bytes()}));
}

/// 用转义字符、原生编号和大量列表检验实际 JSON 预算。
#[test]
fn work_detail_keeps_legacy_fields_and_fits_tool_budget() {
    let cancel = CancelToken::new();
    let db = Arc::new(SharedResearchDb::open_in_memory().unwrap());
    let work = ResearchWork {
        id:"local:details".into(), doi:"10.1000/details".into(), title:"标题".repeat(500),
        page_url:"https://example.invalid/details".into(), oa_url:"https://example.invalid/open.pdf".into(),
        source_name:"期刊示例".into(), work_type:"article".into(), abstract_text:"原\"文\n".repeat(1000), snippet:"具体片段".into(),
        extra_ids:vec![ExtId {kind:"cnki".into(),value:"CJFQ.EXAMPLE".into()}], authors:vec![AuthorEntry{name:"作者".repeat(200),orcid:None};100],
        refs:vec!["W789".into();1000], keywords: vec!["关键词".repeat(700);80],
        evidence_providers:EvidenceProviders{abstract_provider:Some("crossref".into()),snippet_provider:Some("cnki".into())},
        ..Default::default()
    };
    db.with_db_mut(|db|db.upsert_works(&[work])).unwrap();
    let reg = registry(&MockHttpClient::default(),db,&cancel);
    let result = execute(&reg,"get_research_work",json!({"workId":"local:details"}),&cancel).unwrap();
    assert_eq!(result["workId"],"local:details");
    assert_eq!(result["source"],"期刊示例");
    assert_eq!(result["type"],"article");
    assert!(result["abstract"].as_str().unwrap().chars().count() <= 2000);
    assert_eq!(result["abstractProvider"],"crossref");
    assert_eq!(result["snippet"],json!({"provider":"cnki","source":"snippet","text":"具体片段","textOmittedChars":0}));
    assert_eq!(result["cnkiId"],"CJFQ.EXAMPLE");
    assert_eq!(result["pageUrl"],"https://example.invalid/details");
    assert!(result["abstractOmittedChars"].as_u64().unwrap() > 0);
    assert!(result.to_string().chars().count() <= 11_500);
}

/// 精确无结果返回旧信号，网络失败与非法标识明确失败。
#[test]
fn exact_miss_is_distinct_from_errors() {
    let cancel = CancelToken::new();
    let http = MockHttpClient::default();
    let db = Arc::new(SharedResearchDb::open_in_memory().unwrap());
    let reg = registry(&http, db, &cancel);
    for query in ["W123", "10.1000/missing", "精确论文标题"] {
        if query == "精确论文标题" {
            reply(&http,200,json!({"results":[{"id":"W77","title":"Unrelated title"}]}));
        } else { reply(&http,404,json!({})); }
        if query.starts_with("10.") { reply(&http,404,json!({})); }
        let out = execute(&reg,"get_work",json!({"query":query}),&cancel).unwrap();
        assert_eq!(out["found"],false);
        assert!(out["note"].as_str().unwrap().contains("search_papers"));
    }
    http.push_response(Err(NetError::Transport("synthetic fail".into())));
    reply(&http,404,json!({}));
    assert!(execute(&reg,"get_work",json!({"query":"10.1000/failure"}),&cancel).is_err());
    assert!(execute(&reg,"get_work",json!({"query":"10.invalid"}),&cancel).is_err());
    cancel.cancel();
    assert!(execute(&reg,"get_work",json!({"query":"W2"}),&cancel).is_err());
}

/// 真实返回数、上游总数及展示省略独立统计。
#[test]
fn search_keeps_independent_route_coverage_with_bounded_snippets() {
    let cancel = CancelToken::new();
    let http = MockHttpClient::default();
    let db = Arc::new(SharedResearchDb::open_in_memory().unwrap());
    let reg = registry(&http,db,&cancel);
    let rows = (1..=25).map(|n|json!({"paperId":format!("s2-{n}"),"title":"长标题".repeat(100),
        "venue":"长刊名".repeat(60),"abstract":"摘要".repeat(300),"tldr":{"text":"原文片段".repeat(300)}})).collect::<Vec<_>>();
    reply(&http,200,json!({"total":80,"next":25,"data":rows}));
    reply(&http,503,json!({}));
    let out = execute(&reg,"search_papers",json!({"query":"coverage","sources":["semanticscholar","crossref"],"limit":25}),&cancel).unwrap();
    assert_eq!(out["partial"],true);
    let route = &out["routes"][0];
    assert_eq!(route["coverage"],json!({"fetched":25,"pagesScanned":1,"recordsScanned":25,"upstreamTotal":80,"exhausted":false}));
    assert_eq!(route["returned"],25);
    assert_eq!(route["stored"],25);
    assert_eq!(route["shown"],out["count"]);
    assert_eq!(route["omitted"],out["omitted"]);
    assert_eq!(route["truncated"],true);
    assert!(out["omitted"].as_u64().unwrap()>0);
    assert_eq!(out["routes"][1]["status"],"failed");
    assert!(out["routes"][1]["coverage"]["recordsScanned"].is_null());
    assert_eq!(out["works"][0]["snippet"]["provider"],"semanticscholar");
    assert!(out["works"][0]["snippet"]["textOmittedChars"].as_u64().unwrap()>0);
    assert!(out.to_string().chars().count() <= 11_500);
}

/// 验证实体别名和开放 PDF 筛选均进入实际请求。
#[test]
fn old_aliases_reach_selected_services() {
    let defs = litboard_agent::research_tool_definitions();
    let get = |name| &defs.iter().find(|d| d.name==name).unwrap().parameters;
    assert_eq!(get("autocomplete_entity")["properties"]["entity"]["type"],"string");
    assert_eq!(get("search_semanticscholar")["properties"]["openAccessOnly"]["type"],"boolean");
    let cancel = CancelToken::new();
    let http = MockHttpClient::default();
    let db = Arc::new(SharedResearchDb::open_in_memory().unwrap());
    let reg = registry(&http,db,&cancel);
    reply(&http,200,json!({"results":[{"id":"https://openalex.org/I123","display_name":"Synthetic School"}]}));
    let entity = execute(&reg,"autocomplete_entity",json!({"entity":"institutions","query":"Synthetic"}),&cancel).unwrap();
    assert_eq!(entity["results"][0]["name"],"Synthetic School");
    assert_eq!(entity["entityType"],"institutions");
    reply(&http,200,json!({"total":2,"data":[{"paperId":"a","title":"Closed"},
        {"paperId":"b","title":"Open","openAccessPdf":{"url":"https://example.invalid/open.pdf"}}]}));
    let oa = execute(&reg,"search_semanticscholar",json!({"query":"synthetic","openAccessOnly":true}),&cancel).unwrap();
    assert_eq!(oa["count"],1);
    assert_eq!(oa["works"][0]["title"],"Open");
    assert!(http.recorded_requests()[0].url.contains("/autocomplete/institutions"));
    assert!(http.recorded_requests()[1].url.ends_with("&openAccessPdf="));
}

/// 论点回执分别注明来源失败、范围和来源片段。
#[test]
fn claim_evidence_retains_source_coverage_and_excerpt() {
    let cancel = CancelToken::new();
    let http = MockHttpClient::default();
    let db = Arc::new(SharedResearchDb::open_in_memory().unwrap());
    let reg = registry(&http,db,&cancel);
    let claim = "Treatment reduces battery degradation";
    reply(&http,200,json!({"total":50,"next":1,"data":[{"paperId":"fixture","title":"Battery study",
        "tldr":{"text":format!("{claim}.")}}]}));
    reply(&http,503,json!({}));
    let args = json!({"claims":[claim],"sources":["semanticscholar","crossref"]});
    let out = execute(&reg,"find_literature",args,&cancel).unwrap();
    let row = &out["claims"][0];
    assert_eq!(row["routes"][1]["coverage"]["upstreamTotal"],50);
    assert_eq!(row["routes"][1]["truncated"],true);
    assert_eq!(row["routes"][2]["status"],"failed");
    assert_eq!(out["providerStats"]["crossref"]["failed"],1);
    assert_eq!(row["candidates"][0]["evidence"]["source"],"snippet");
    assert_eq!(row["candidates"][0]["evidence"]["provider"],"semanticscholar");
    assert_eq!(row["candidates"][0]["evidence"]["text"],format!("{claim}."));
}

/// DOI 归并仍允许用已登记的 OpenAlex 原号回读。
#[test]
fn detail_resolves_openalex_alias_after_doi_merge() {
    let cancel = CancelToken::new();
    let db = Arc::new(SharedResearchDb::open_in_memory().unwrap());
    let row = |id: &str| ResearchWork {id:id.into(),doi:"10.1000/same".into(),title:"Alias".into(), ..Default::default()};
    db.with_db_mut(|db|db.upsert_works(&[row("local:first"),row("W777")])).unwrap();
    let reg = registry(&MockHttpClient::default(),db,&cancel);
    let result = execute(&reg,"get_research_work",json!({"workId":"https://openalex.org/W777"}),&cancel).unwrap();
    assert_eq!(result["workId"],"local:first");
}

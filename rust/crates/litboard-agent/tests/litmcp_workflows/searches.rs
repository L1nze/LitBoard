//! OpenAlex 的实际模型入口、参数过滤、错误和持久化验收。
use super::*;

/// 验证五类实体自动补全及失败时保持调研库只读。
#[test]
fn autocomplete_all_five_entities_and_failure_remain_read_only(){
    let (h,http)=Harness::mock(false);
    for (kind,id) in [("authors","A123"),("sources","S123"),("institutions","I123"),("publishers","P123"),("funders","F123")]{
        push(&http,json!({"results":[{"id":format!("https://openalex.org/{id}"),"display_name":"Synthetic entity","hint":"example"}]}));
        let out=h.call("autocomplete",json!({"entity_type":kind,"query":"synthetic entity"})).unwrap();
        assert_eq!(out["results"][0]["id"],id);assert_eq!(out["results"][0]["entityType"],kind);
        let requests=http.recorded_requests();let last=requests.last().unwrap();
        assert!(last.url.starts_with(&format!("https://api.openalex.org/autocomplete/{kind}?q=synthetic%20entity")));
        assert!(last.url.contains(OA_KEY));
    }
    assert_eq!(h.count(),0);
    assert!(h.call("autocomplete",json!({"entity_type":"invalid","query":"q"})).is_err());
    assert_eq!(http.recorded_requests().len(),5);
    http.push_response(Ok(response(403,json!({"error":OA_KEY}))));
    let error=h.call("autocomplete",json!({"entity_type":"authors","query":"q"})).unwrap_err().to_string();
    assert!(error.contains("403"));assert!(!error.contains(OA_KEY));assert_eq!(h.count(),0);
}

/// 验证关键词检索支持仅过滤条件并持久化 DOI 合并身份。
#[test]
fn keyword_accepts_filters_only_and_persists_final_doi_identity(){
    let (h,http)=Harness::mock(false);
    h.db.with_db_mut(|db|db.upsert_works(&[ResearchWork{id:"local:existing".into(),title:"Existing synthetic article".into(),doi:"10.1000/a".into(),..Default::default()}]).unwrap());
    push(&http,results(vec![oa("W101","New synthetic article","10.1000/a")]));
    let out=h.call("search_keyword",json!({"author_id":"A123|A124","publication_year":"2022-2025","cited_by_count":">12","page":2})).unwrap();
    assert_eq!(out["ok"],true);assert_eq!(out["count"],1);assert_eq!(h.count(),1);
    let row=h.persisted(&out).remove(0);assert_eq!(row.doi,"10.1000/a");assert_eq!(row.abstract_text,"Evidence text");
    assert_stored_file(&h.dir());
    let request=&http.recorded_requests()[0];
    assert!(request.url.contains("authorships.author.id%3AA123%7CA124"));assert!(request.url.contains("publication_year%3A2022-2025"));
    assert!(request.url.contains("cited_by_count%3A%3E12"));assert!(request.url.contains("page=2"));assert!(!request.url.contains("&search="));
    push(&http,results(vec![oa("W102","Another synthetic article","10.1000/b")]));
    h.call("search_keyword",json!({"query":"beam AND \"fusion\""})).unwrap();
    assert!(http.recorded_requests()[1].url.contains("publication_year%3A%3E2021"));
    assert!(http.recorded_requests()[1].url.contains("search=beam%20AND%20%22fusion%22"));
    assert_eq!(h.count(),2);
}

/// 验证采集题录可供本地查询及真实主张证据检索。
#[test]
fn collected_metadata_flows_into_local_sql_and_real_claim_evidence(){
    let (h,http)=Harness::mock(false);
    let claim="Temperature control reduces cell degradation";
    let mut work=oa("W601","Temperature control experiment","10.1000/local");
    work["abstract_inverted_index"]=json!({"Temperature":[0],"control":[1],"reduces":[2],"cell":[3],"degradation.":[4]});
    push(&http,results(vec![work]));h.call("search_keyword",json!({"query":"cell degradation"})).unwrap();
    let sql=h.call("library_query",json!({"sql":"SELECT id,doi FROM works ORDER BY id"})).unwrap();
    assert_eq!(sql["returned"],1);assert!(sql.to_string().contains("W601"));
    let local=h.call("find_literature",json!({"claims":[claim],"remote_claim_budget":0})).unwrap();
    assert_eq!(local["claims"][0]["candidates"][0]["workId"],"W601");assert_eq!(http.recorded_requests().len(),1);
    push(&http,json!({"message":{"items":[{"title":["Independent cell life experiment"],"DOI":"10.1000/remote","abstract":"Temperature control reduces cell degradation."}]}}));
    let online=h.call("find_literature",json!({"claims":[claim],"remote_claim_budget":1,"sources":["crossref"]})).unwrap();
    let remote=online["claims"][0]["candidates"].as_array().unwrap().iter().find(|item|item["doi"]=="10.1000/remote").unwrap();
    assert_eq!(remote["evidence"]["verdict"],"supports");assert_eq!(remote["evidence"]["provider"],"crossref");
    assert_eq!(h.stored(remote["workId"].as_str().unwrap()).doi,"10.1000/remote");assert_eq!(h.count(),2);
    assert_eq!(http.recorded_requests().len(),2);
}

/// 验证非法检索过滤条件及请求失败时不落库。
#[test]
fn keyword_rejects_bad_filter_and_reports_http_failure_without_storage(){
    let (h,http)=Harness::mock(false);
    for args in [json!({"query":"q","page":0}),json!({"query":"q","author_id":"S1"}),json!({"query":"q","source_country_code":"China"}),json!({"query":"q","publication_year":"2025-2020"})]{
        assert!(h.call("search_keyword",args).is_err());
    }
    assert!(http.recorded_requests().is_empty());
    http.push_response(Ok(response(400,json!({"error":OA_KEY}))));
    let message=h.call("search_keyword",json!({"query":"q"})).unwrap_err().to_string();
    assert!(message.contains("400"));assert!(!message.contains(OA_KEY));
    push(&http,results(vec![]));let out=h.call("search_keyword",json!({"query":"not found"})).unwrap();
    assert_eq!(out["ok"],true);assert_eq!(out["count"],0);assert_eq!(h.count(),0);
}

/// 验证语义检索须获本轮权限且仅访问语义端点。
#[test]
fn semantic_requires_round_capability_and_hits_only_semantic_endpoint(){
    let (denied,http)=Harness::mock(false);
    assert!(denied.call("search_semantic",json!({"query":"natural language meaning"})).is_err());
    assert!(http.recorded_requests().is_empty());assert_eq!(denied.count(),0);
    let (h,http)=Harness::mock(true);
    push(&http,results(vec![oa("W203","Semantic synthetic paper","10.1000/s")]));
    let out=h.call("search_semantic",json!({"query":"natural language meaning","publication_year":"","source_country_code":"CN"})).unwrap();
    assert_eq!(h.persisted(&out)[0].id,"W203");assert_eq!(h.count(),1);
    let url=&http.recorded_requests()[0].url;
    assert!(url.contains("search.semantic=natural%20language%20meaning"));assert!(url.contains("source.country_code%3Acn"));
    assert!(!url.contains("publication_year"));assert!(url.contains("per_page=50"));
    http.push_response(Ok(response(429,json!({"error":OA_KEY}))));
    let message=h.call("search_semantic",json!({"query":"rate limited"})).unwrap_err().to_string();
    assert!(message.contains("429"));assert!(!message.contains(OA_KEY));
    assert_eq!(http.recorded_requests().len(),2);assert_eq!(h.count(),1);
}

/// 验证混合标识批次拒绝错误身份，整批失败时无新增题录。
#[test]
fn search_ids_mixed_batch_rejects_wrong_identity_and_failed_batch_is_atomic(){
    let (h,http)=Harness::mock(false);
    push(&http,results(vec![oa("W301","Unique alpha","10.1000/a"),oa("W999","Unrequested","10.1000/wrong")]));
    push(&http,results(vec![oa("W302","Unique beta","10.1000/b"),oa("W998","Wrong DOI","10.1000/other")]));
    let out=h.call("search_ids",json!({"query":"W301,https://openalex.org/W301,doi:10.1000/B,W303"})).unwrap();
    assert_eq!(h.count(),2);assert_eq!(h.persisted(&out).iter().map(|w|w.id.as_str()).collect::<Vec<_>>(),vec!["W301","W302"]);
    let requests=http.recorded_requests();assert_eq!(requests.len(),2);
    assert!(requests[0].url.contains("openalex_id%3AW301%7CW303"));assert!(requests[1].url.contains("doi%3A10.1000%2Fb"));
    assert!(h.call("search_ids",json!({"query":"W400,not a valid id"})).is_err());assert_eq!(http.recorded_requests().len(),2);
    push(&http,results(vec![oa("W400","Unsaved after failed batch","10.1000/fail")]));
    http.push_response(Ok(response(503,json!({}))));
    assert!(h.call("search_ids",json!({"query":"W400,10.1000/next"})).is_err());
    assert_eq!(h.count(),2);
}

/// 验证中文检索题名摘要及国别过滤和弱匹配回退。
#[test]
fn chinese_uses_title_abstract_cn_filter_and_explicit_weak_fallback(){
    let (h,http)=Harness::mock(false);
    let alpha=oa("W501","锂电池第一篇","10.1000/a");let beta=oa("W502","锂电池第二篇","10.1000/b");
    push(&http,results(vec![alpha.clone()]));push(&http,results(vec![alpha,beta]));
    let result=h.call("search_chinese",json!({"query":"锂电池","cited_by_count":">5"})).unwrap();
    assert_eq!(h.persisted(&result).len(),2);assert_eq!(h.count(),2);
    let requests=http.recorded_requests();assert_eq!(requests.len(),2);
    assert!(requests[0].url.contains("title.search%3A"));assert!(requests[1].url.contains("abstract.search%3A"));
    assert!(requests.iter().all(|r|r.url.contains("source.country_code%3Acn") && !r.url.contains("publication_year")));
    push(&http,results(vec![]));push(&http,results(vec![]));push(&http,results(vec![oa("W503","模糊命中第三篇","10.1000/c")]));
    let fallback=h.call("search_chinese",json!({"query":"模型"})).unwrap();assert_eq!(h.persisted(&fallback)[0].id,"W503");
    assert!(http.recorded_requests()[4].url.contains("&search="));
    push(&http,results(vec![oa("W504","第二页记录","10.1000/d")]));
    let page=h.call("search_chinese",json!({"query":"模型","page":2})).unwrap();assert_eq!(h.persisted(&page)[0].id,"W504");
    assert!(http.recorded_requests()[5].url.contains("page=2"));
    http.push_response(Ok(response(400,json!({}))));assert!(h.call("search_chinese",json!({"query":"错误"})).is_err());
    assert_eq!(http.recorded_requests().len(),7);assert_eq!(h.count(),4);
}

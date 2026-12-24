//! 强制通过真实搜索 handler 的可选正文获取，验证 FTS 和摘要续读。
use super::*;
use litboard_pdf_sys::{SamplePageSpec,build_sample_pdf};
use litboard_research::{WorkQuery,acquisition::PdfAccess};

const PDF:&str="https://repository.example/acceptance.pdf";

/// 验证三种检索按请求获取 PDF 并落库可检索正文。
#[test]
fn all_three_searches_fetch_requested_pdf_and_store_searchable_text(){
    for (name,query) in [("search_keyword","synthetic"),("search_semantic","synthetic idea"),("search_ids","W801")]{
        let http=MockHttpClient::default();let pdf_http=MockHttpClient::default();let transport=Arc::new(http.clone());
        let client=discovery(transport.clone(),true).with_pdf_fetch(Arc::new(pdf_http.clone()),PdfAccess::default());
        let h=Harness::new(client,transport);
        let mut work=oa("W801","Acceptance full text","10.1000/full");
        work["best_oa_location"]=json!({"pdf_url":PDF});work["open_access"]=json!({"is_oa":true});
        push(&http,results(vec![work]));
        let pdf=build_sample_pdf("Mock PDF",&[SamplePageSpec::new(600.,800.,&["Independent fulltext evidence"] )],&[]);
        pdf_http.push_response(Ok(HttpResponse{status:200,headers:Default::default(),body:pdf}));
        let output=h.call_with_mode(name,json!({"query":query,"fetch_fulltext":true,"fulltext_limit":1}),PermissionMode::Full,&mut ApprovalLedger::default()).unwrap();
        assert_eq!(output["fulltextAdded"],1,"{name}: {output}");assert_eq!(output["works"][0]["fulltextFetch"],"saved");
        let db=ResearchDb::open(&h.dir()).unwrap();
        let q=WorkQuery{q:"Independent fulltext evidence".into(),..Default::default()};
        assert_eq!(db.query_works(&q).unwrap().works[0].id,"W801");
        let detail=h.call("summarize_paper",json!({"work_id":"W801","offset":0,"length":120})).unwrap();
        assert_eq!(detail["abstract_only"],false);assert!(detail["text"].as_str().unwrap().contains("Independent fulltext evidence"));
        assert_eq!(http.recorded_requests().len(),1);assert_eq!(pdf_http.recorded_requests().len(),1);
        assert_eq!(pdf_http.recorded_requests()[0].url,PDF);
    }
}

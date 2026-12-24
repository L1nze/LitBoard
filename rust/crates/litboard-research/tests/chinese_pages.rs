//! 三站公开结果、验证、失败和主动继续的离线回归。
use litboard_research::{DiscoverySource::*, DiscoveryQuery, LiveDiscoveryClient, ResearchError, chinese_page::ChineseIssue};
use litboard_net::{CancelToken, MockHttpClient, HttpResponse, NetError};
use std::sync::Arc;

const CNKI: &str = r#"<div id="ModuleSearchResult"><div class="pagerTitleCell">共找到 1,204 条结果</div>
<table class="result-table-list"><tr><td class="name"><a class="fz14" href="/kcms2/article/abstract?v=list">城市绿地研究</a></td>
<td class="author"><a class="KnowledgeNetLink">刘莹</a></td><td class="source">上海农业科技</td><td class="date">2026-11-26</td>
<td class="data">期刊</td><td><a data-dbname="CJFD2026" data-filename="SLYK202606033">收藏</a></td></tr></table>
<a id="PageNext">下一页</a></div>"#;
const VIP: &str = r#"<div class="search-main">共找到 1 篇文章<div class="search-result-list"><div class="full-list">
<dl><dt><a href="/Qikan/Article/Detail?id=A42">城市绿地</a></dt><dd class="author"><a>刘莹</a></dd>
<dd class="from">《园林》</dd><dd class="vol">2024 年</dd><dd class="abstract">摘要：初步研究</dd></dl></div></div></div>"#;
const WF: &str = r#"<div class="total-number">找到 2 条文献</div><div class="normal-list"><div class="title-area">
<span class="title">绿地分析</span><span class="title-id-hidden" style="display:none">thesis_A12</span></div>
<div class="author-area"><span class="essay-type">硕士</span><span class="authors">王明</span>
<div class="org"><span>示例大学</span><span>2024年</span></div></div><div class="abstract-area">摘要：2001年的结果</div></div>"#;

/// 绑定来源和公开查询条件。
fn query(source:litboard_research::DiscoverySource) -> DiscoveryQuery {
    DiscoveryQuery { query:"城市绿地".into(), sources:vec![source], per_source:5, year_from:None, year_to:None }
}

/// 详情列表只提取可见的作者和来源链接。
#[test]
fn cnki_detail_list_preserves_author_and_venue() {
    let html = r#"<dl class="result-detail-list"><dd>
        <a class="fz14" href="/kcms2/article/abstract?v=list">城市绿地研究</a>
        <div class="authorinfo"><a href="/author/1">刘莹</a><a href="/institution/3">研究所</a>
        <a href="/author/1">刘莹</a><a hidden href="/author/2">未显示</a><a href="/author/4">王明</a></div>
        <div class="baseinfo"><a href="/other">其他</a><a href="/knavi/detail/SLYK">上海农业科技</a></div>
        <a data-dbname="CJFD2026" data-filename="SLYK202606033">收藏</a></dd></dl>"#;
    let client = LiveDiscoveryClient::new(Arc::new(MockHttpClient::default()));
    let report = client.import_chinese_page(&query(Cnki), html, &CancelToken::new()).unwrap();
    let work = &report.candidates[0].work;
    assert_eq!(work.extra_ids[0].value, "CJFQ.SLYK202606033");
    assert_eq!(work.authors.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(), ["刘莹", "王明"]);
    assert_eq!(work.source_name, "上海农业科技");
}

/// 公开检索和人工续读沿用有效年份及文献类型。
#[test]
fn wanfang_manual_years_follow_original_query() {
    let client = LiveDiscoveryClient::new(Arc::new(MockHttpClient::default())).with_document_type(Some("master"));
    let cancel = CancelToken::new();
    for (term, from, to, expected) in [
        ("城市  绿地", Some(2020), Some(2024), true),
        ("soil AND water", Some(2020), Some(2024), false),
        ("城市绿地", Some(2024), None, false),
        ("城市绿地", Some(2025), Some(2022), false),
    ] {
        let q = DiscoveryQuery { query:term.into(), year_from:from, year_to:to, ..query(Wanfang) };
        let report = client.import_chinese_page(&q, WF, &cancel).unwrap();
        let url = report.statuses[0].browser_url.as_deref().unwrap();
        assert_eq!(url.contains("Date%3A"), expected, "{url}");
        assert!(url.starts_with("https://s.wanfangdata.com.cn/paper?q=") && url.contains("&facet="));
        if expected { assert!(url.contains("%29%20Date%3A2020-2024&facet=")); }
    }
}

/// 提交三站的公开结果并核对证据与原生编号。
#[test]
fn manual_pages_preserve_native_ids_and_partial_coverage() {
    let http = MockHttpClient::default();
    let client = LiveDiscoveryClient::new(Arc::new(http.clone()));
    for (source,html,id,year,total) in [(Cnki,CNKI,"CJFQ.SLYK202606033",2026,1204), (Cqvip,VIP,"A42",2024,1), (Wanfang,WF,"thesis_A12",2024,2)] {
        let report = client.import_chinese_page(&query(source),html,&CancelToken::new()).unwrap();
        let w = &report.candidates[0].work;
        assert_eq!(w.extra_ids[0].value,id);
        assert_eq!(w.year,Some(year));
        assert_eq!(w.authors.len(),1);
        assert!(w.abstract_text.is_empty());
        assert!(w.page_url.starts_with("https://"));
        let c = &report.statuses[0].coverage;
        assert_eq!((c.pages_scanned,c.records_scanned,c.upstream_total,c.exhausted),(Some(1),Some(1),Some(total),Some(total==1)));
    }
    assert!(http.recorded_requests().is_empty());
}

/// 验证遮罩、伪造链接、取消和空壳均无法导入。
#[test]
fn invalid_pages_and_cancellation_leave_no_candidates() {
    let client = LiveDiscoveryClient::new(Arc::new(MockHttpClient::default()));
    let cancel = CancelToken::new();
    let gate = format!("<div role='dialog'>请先登录</div>{CNKI}");
    assert!(matches!(client.import_chinese_page(&query(Cnki),&gate,&cancel),Err(ResearchError::ChineseSource {kind:ChineseIssue::Verification,..})));
    let forged = VIP.replace("/Qikan/", "https://qikan.cqvip.com.example.invalid/Qikan/");
    assert!(client.import_chinese_page(&query(Cqvip),&forged,&cancel).is_err());
    assert!(client.import_chinese_page(&query(Wanfang),"<div class='normal-list'></div>",&cancel).is_err());
    let zero = client.import_chinese_page(&query(Wanfang),"<div class='no-result'>没有检索到数据</div>",&cancel).unwrap();
    assert_eq!(zero.statuses[0].outcome(),"empty");
    cancel.cancel();
    assert!(client.import_chinese_page(&query(Cnki),CNKI,&cancel).is_err());
}

/// 无密钥公开路径只能发送无凭据的 GET，区分网络与验证。
#[test]
fn public_wanfang_page_and_failure_states() {
    let http = MockHttpClient::default();
    let client = LiveDiscoveryClient::new(Arc::new(http.clone())).with_document_type(Some("doctoral"));
    let cancel = CancelToken::new();
    for (html,state) in [(WF,"scan_limit"), ("<div class='geetest_panel'></div>","verification_required")] {
        http.push_response(Ok(HttpResponse {status:200,headers:Default::default(),body:html.as_bytes().to_vec()}));
        let report = client.search(&query(Wanfang),&cancel).unwrap();
        assert_eq!(report.statuses[0].outcome(),state);
    }
    for (error,state) in [(NetError::Timeout(1),"timeout"), (NetError::Transport("private".into()),"failed")] {
        http.push_response(Err(error));
        let report = client.search(&query(Wanfang),&cancel).unwrap();
        assert_eq!(report.statuses[0].outcome(),state);
        assert!(!report.statuses[0].error.as_ref().unwrap().contains("private"));
    }
    assert!(http.recorded_requests().iter().all(|r| !r.headers.contains_key("X-App-Key") && r.body.is_none()));
}

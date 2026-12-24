//! 共享 PDF 候选获取仅使用单跳内存 HTTP 桩。
use litboard_net::{CancelToken, HttpClient, HttpMethod, HttpRequest, HttpResponse, MockHttpClient, NetError, SseStream};
use litboard_research::{ResearchWork, acquisition::{PdfAccess, acquire_pdf}};
use serde_json::json;

/// 构造模拟下载使用的PDF字节。
fn pdf() -> Vec<u8> { b"%PDF-1.7\nsynthetic PDF bytes\n%%EOF\n".to_vec() }
/// 按状态码和正文构造HTTP响应。
fn response(status: u16, body: impl Into<Vec<u8>>) -> HttpResponse { HttpResponse { status, headers: Default::default(), body: body.into() } }
/// 构造带目标地址的HTTP重定向响应。
fn redirect(url: &str) -> HttpResponse {
    let mut result = response(302, Vec::new());
    result.headers.insert("Location".into(), url.into());
    result
}
/// 向模拟客户端加入JSON成功响应。
fn push_json(http: &MockHttpClient, value: serde_json::Value) { http.push_response(Ok(response(200, value.to_string()))); }
/// 构造含文献ID、DOI和标题的样本。
fn work() -> ResearchWork { ResearchWork { id: "W123456".into(), doi: "10.1234/test".into(), title: "Synthetic work".into(), ..Default::default() } }

/// 验证直链或arXiv下载成功时跳过其余来源。
#[test]
fn direct_and_arxiv_do_not_query_other_sources() {
    for (work, source) in [
        (ResearchWork { oa_url: "https://publisher.example/article.pdf".into(), ..work() }, "oa"),
        (ResearchWork { doi: "10.48550/arxiv.2401.12345".into(), ..work() }, "arxiv"),
        (ResearchWork { oa_url: "https://example.cn/open/download.pdf".into(), ..Default::default() }, "oa"),
    ] {
        let http = MockHttpClient::default();
        http.push_response(Ok(response(200, pdf())));
        let result = acquire_pdf(&http, &work, &PdfAccess::default(), &CancelToken::new()).unwrap();
        assert_eq!(result.source, source);
        assert_eq!(result.bytes, pdf());
        let requests = http.recorded_requests();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].method, HttpMethod::Get);
        assert_eq!(requests[0].headers["Accept"], "application/pdf");
        if source == "arxiv" { assert_eq!(requests[0].url, "https://arxiv.org/pdf/2401.12345"); }
    }
}

/// 验证OpenAlex尝试多个地址并跳过已失败直链。
#[test]
fn openalex_tries_multiple_locations_and_deduplicates_failed_oa() {
    let http = MockHttpClient::default();
    let first = "https://publisher.example/first.pdf";
    let second = "https://repository.example/second.pdf";
    let third = "https://repository.example/third.pdf";
    http.push_response(Ok(response(200, "login form")));
    push_json(&http, json!({"id":"https://openalex.org/W123456","doi":"https://doi.org/10.1234/test","best_oa_location":{"pdf_url":first},"primary_location":{"pdf_url":second},"locations":[{"pdf_url":second},{"pdf_url":third}]}));
    http.push_response(Ok(response(200, "%PDF-false")));
    http.push_response(Ok(response(200, pdf())));
    let access = PdfAccess { openalex_key: "openalex-test-key".into(), openalex_email: "synthetic@example.org".into(), ..Default::default() };
    let result = acquire_pdf(&http, &ResearchWork { oa_url: first.into(), ..work() }, &access, &CancelToken::new()).unwrap();
    assert_eq!(result.source, "openalex");
    let seen = http.recorded_requests();
    assert_eq!(seen.len(), 4);
    assert!(seen[1].url.contains("api_key=openalex-test-key"));
    assert_eq!(seen[1].headers["Accept"], "application/json");
    assert_eq!(seen[2].url, second);
    assert_eq!(seen[3].url, third);
}

/// 验证DOI冲突时跳过候选并使用Crossref下载。
#[test]
fn conflicting_doi_is_rejected_and_crossref_pdf_is_used() {
    let http = MockHttpClient::default();
    push_json(&http, json!({"id":"W123456","doi":"10.1234/wrong","best_oa_location":{"pdf_url":"https://wrong.example/file.pdf"}}));
    push_json(&http, json!({"message":{"DOI":"10.1234/TEST","link":[{"URL":"https://crossref-copy.example/article","content-type":"application/pdf"}]}}));
    http.push_response(Ok(response(200, pdf())));
    let result = acquire_pdf(&http, &work(), &PdfAccess::default(), &CancelToken::new()).unwrap();
    assert_eq!(result.source, "crossref");
    let seen = http.recorded_requests();
    assert_eq!(seen.len(), 3);
    assert!(!seen.iter().any(|r| r.url.contains("wrong.example")));
    assert_eq!(seen[2].url, "https://crossref-copy.example/article");
}

/// 验证S2跳转不传递密钥且拒绝私网PDF地址。
#[test]
fn s2_redirect_does_not_forward_key_and_candidate_rejects_private_redirect() {
    let http = MockHttpClient::default();
    push_json(&http, json!({}));
    push_json(&http, json!({"message":{}}));
    http.push_response(Ok(redirect("https://metadata.example/s2")));
    push_json(&http, json!({"externalIds":{"DOI":"10.1234/test","ArXiv":"2401.00001"},"openAccessPdf":{"url":"https://publisher.example/file.pdf"}}));
    http.push_response(Ok(redirect("https://127.0.0.1/private.pdf")));
    http.push_response(Ok(response(200, pdf())));
    let access = PdfAccess { s2_api_key: "synthetic-s2-key".into(), ..Default::default() };
    let result = acquire_pdf(&http, &work(), &access, &CancelToken::new()).unwrap();
    assert_eq!(result.source, "arxiv");
    let seen = http.recorded_requests();
    assert_eq!(seen[2].headers["x-api-key"], "synthetic-s2-key");
    assert!(seen.iter().enumerate().all(|(i, r)| i == 2 || !r.headers.contains_key("x-api-key")));
    assert!(!seen.iter().any(|r| r.url.contains("127.0.0.1")));
}

/// 验证带邮箱查询Unpaywall并从其地址下载PDF。
#[test]
fn unpaywall_requires_email_and_uses_its_pdf_locations() {
    let http = MockHttpClient::default();
    push_json(&http, json!({}));
    push_json(&http, json!({"message":{}}));
    push_json(&http, json!({}));
    push_json(&http, json!({"doi":"10.1234/test","best_oa_location":{"url_for_pdf":"https://unpaywall-copy.example/file.pdf"}}));
    http.push_response(Ok(response(200, pdf())));
    let access = PdfAccess { openalex_email: "synthetic@example.org".into(), ..Default::default() };
    let result = acquire_pdf(&http, &work(), &access, &CancelToken::new()).unwrap();
    assert_eq!(result.source, "unpaywall");
    let seen = http.recorded_requests();
    assert!(seen[3].url.contains("api.unpaywall.org/v2/"));
    assert!(seen[3].url.contains("email=synthetic%40example.org"));
    assert!(!seen[4].url.contains("email="));
}

/// 验证DOI落地页相对链接解析及无邮箱跳过查询。
#[test]
fn doi_landing_resolves_relative_meta_and_skips_unconfigured_unpaywall() {
    let http = MockHttpClient::default();
    push_json(&http, json!({}));
    push_json(&http, json!({"message":{}}));
    push_json(&http, json!({}));
    http.push_response(Ok(redirect("https://publisher.example/works/abc")));
    http.push_response(Ok(response(200, "<head><!-- <meta name='citation_pdf_url' content='https://wrong.example/x.pdf'> --><META content='../pdf/article.pdf?x=1&amp;y=2' NAME='citation_pdf_url'></head>")));
    http.push_response(Ok(response(200, pdf())));
    let result = acquire_pdf(&http, &work(), &PdfAccess::default(), &CancelToken::new()).unwrap();
    assert_eq!(result.source, "doi_landing");
    let seen = http.recorded_requests();
    assert!(!seen.iter().any(|r| r.url.contains("unpaywall") || r.url.contains("wrong.example")));
    assert_eq!(seen[3].headers["Accept"], "text/html");
    assert_eq!(seen[4].headers["Accept"], "text/html");
    assert_eq!(seen[5].url, "https://publisher.example/pdf/article.pdf?x=1&y=2");
}

/// 验证Elsevier带授权请求并拦截跨域密钥回显。
#[test]
fn elsevier_requires_configured_access_and_rejects_cross_origin_key_echo() {
    let http = MockHttpClient::default();
    push_json(&http, json!({}));
    push_json(&http, json!({"message":{}}));
    push_json(&http, json!({}));
    let test_key = "synthetic-elsevier-key";
    http.push_response(Ok(redirect(&format!("https://other.example/file?apiKey={test_key}"))));
    http.push_response(Ok(response(403, "subscription or CAPTCHA")));
    let access = PdfAccess { elsevier_api_key: test_key.into(), ..Default::default() };
    let result = acquire_pdf(&http, &ResearchWork { doi: "10.1016/test".into(), ..work() }, &access, &CancelToken::new());
    let error = result.unwrap_err().to_string();
    assert!(!error.contains(test_key));
    let seen = http.recorded_requests();
    assert!(seen[3].url.starts_with("https://api.elsevier.com/content/article/doi/"));
    assert_eq!(seen[3].headers["X-ELS-APIKey"], test_key);
    assert!(!seen.iter().enumerate().any(|(i, request)| i != 3 && request.headers.contains_key("X-ELS-APIKey")));
    assert_eq!(seen[3].headers["Accept"], "application/pdf");
    assert!(!seen.iter().any(|r| r.url.contains("other.example")));
}

/// 验证付费、私网地址及仅标题文献无法下载。
#[test]
fn paid_private_and_unidentified_title_are_not_requested() {
    for bad in ["https://content.openalex.org/works/W1.pdf", "https://192.168.1.2/test.pdf"] {
        let http = MockHttpClient::default();
        let work = ResearchWork { title: "same title".into(), oa_url: bad.into(), ..Default::default() };
        assert!(acquire_pdf(&http, &work, &PdfAccess::default(), &CancelToken::new()).is_err());
        assert!(http.recorded_requests().is_empty());
    }
    let http = MockHttpClient::default();
    http.push_response(Ok(redirect("https://content.openalex.org/works/W1.pdf")));
    let work = ResearchWork { oa_url: "https://publisher.example/test.pdf".into(), ..Default::default() };
    assert!(acquire_pdf(&http, &work, &PdfAccess::default(), &CancelToken::new()).is_err());
    assert_eq!(http.recorded_requests().len(), 1);
}

struct CancellingClient;
impl HttpClient for CancellingClient {
    /// 模拟取消下载后返回有效PDF。
    fn send(&self, _: &HttpRequest, cancel: &CancelToken) -> Result<HttpResponse, NetError> {
        cancel.cancel();
        Ok(response(200, pdf()))
    }
    /// 禁止PDF下载测试发起流式请求。
    fn send_stream(&self, _: &HttpRequest, _: &CancelToken) -> Result<SseStream, NetError> { unreachable!() }
}

/// 验证下载取消后拒绝迟到的有效PDF。
#[test]
fn cancellation_rejects_late_valid_pdf() {
    let cancel = CancelToken::new();
    let work = ResearchWork { oa_url: "https://publisher.example/test.pdf".into(), ..work() };
    let err = acquire_pdf(&CancellingClient, &work, &PdfAccess::default(), &cancel).unwrap_err();
    assert!(err.to_string().contains("取消"));
}

/// 验证Elsevier跳转公共CDN时移除密钥请求头。
#[test]
fn authorized_elsevier_pdf_redirect_strips_header_on_public_cdn() {
    let http = MockHttpClient::default();
    push_json(&http, json!({}));
    push_json(&http, json!({"message":{}}));
    push_json(&http, json!({}));
    http.push_response(Ok(redirect("https://public-cdn.example/file.pdf")));
    http.push_response(Ok(response(200, pdf())));
    let access = PdfAccess { elsevier_api_key: "synthetic-elsevier-key".into(), ..Default::default() };
    let result = acquire_pdf(&http, &ResearchWork { doi: "10.1016/test".into(), ..work() }, &access, &CancelToken::new()).unwrap();
    assert_eq!(result.source, "elsevier");
    let seen = http.recorded_requests();
    assert_eq!(seen[3].headers["X-ELS-APIKey"], access.elsevier_api_key);
    assert!(!seen[4].headers.contains_key("X-ELS-APIKey"));
}

struct LoopingClient(std::sync::atomic::AtomicUsize);
impl HttpClient for LoopingClient {
    /// 记录请求次数并返回指向原地址的重定向。
    fn send(&self, req: &HttpRequest, _: &CancelToken) -> Result<HttpResponse, NetError> {
        self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Ok(redirect(&req.url))
    }
    /// 禁止循环重定向测试发起流式请求。
    fn send_stream(&self, _: &HttpRequest, _: &CancelToken) -> Result<SseStream, NetError> { unreachable!() }
}

/// 验证循环重定向受全局请求次数上限约束。
#[test]
fn repeated_redirects_share_global_request_budget() {
    let client = LoopingClient(std::sync::atomic::AtomicUsize::new(0));
    let work = ResearchWork { oa_url: "https://publisher.example/test.pdf".into(), ..work() };
    let access = PdfAccess { openalex_email: "synthetic@example.org".into(), ..Default::default() };
    let result = acquire_pdf(&client, &work, &access, &CancelToken::new());
    assert!(result.is_err());
    assert!(client.0.load(std::sync::atomic::Ordering::Relaxed) <= 32);
}

#[path = "acquisition/pmc.rs"]
mod pmc;

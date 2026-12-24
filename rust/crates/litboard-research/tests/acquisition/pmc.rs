//! PubMed 归档号解析及官方 PMC PDF 候选安全回归。
use super::*;
use litboard_research::ExtId;

const ARTICLE: &str = "https://pmc.ncbi.nlm.nih.gov/articles/PMC123456/";
const PDF_URL: &str = "https://pmc.ncbi.nlm.nih.gov/articles/PMC123456/pdf/article.pdf";

/// 按扩展标识构造PMC文献样本。
fn pmc_work(ids: &[(&str, &str)]) -> ResearchWork {
    ResearchWork { extra_ids: ids.iter().map(|(kind, value)| ExtId { kind: (*kind).into(), value: (*value).into() }).collect(), ..Default::default() }
}

/// 验证PMCID定位官方文章并按元数据下载PDF。
#[test]
fn pmcid_uses_official_article_meta_pdf_and_actual_body() {
    let http = MockHttpClient::default();
    let html = format!("<head><meta name='citation_pmcid' content='PMC123456'><meta name='citation_pdf_url' content='{PDF_URL}'></head>");
    http.push_response(Ok(response(200, html)));
    http.push_response(Ok(response(200, pdf())));
    let work = pmc_work(&[("pmcid", "PMC123456"), ("pmc_url", ARTICLE)]);
    let result = acquire_pdf(&http, &work, &PdfAccess::default(), &CancelToken::new()).unwrap();
    assert_eq!(result.source, "pmc");
    let seen = http.recorded_requests();
    assert_eq!(seen.len(), 2);
    assert_eq!(seen[0].url, ARTICLE);
    assert_eq!(seen[0].headers["Accept"], "text/html");
    assert_eq!(seen[1].url, PDF_URL);
    assert_eq!(seen[1].headers["Accept"], "application/pdf");
}

/// 验证旧版PMC网址转换为新域名并解析PDF链接。
#[test]
fn legacy_official_pmc_url_is_resolved_to_current_host_and_anchor() {
    let http = MockHttpClient::default();
    http.push_response(Ok(response(200, "<body><a href='/articles/PMC123456/pdf/article.pdf'>PDF</a></body>")));
    http.push_response(Ok(response(200, pdf())));
    let work = pmc_work(&[("pmc_url", "https://www.ncbi.nlm.nih.gov/pmc/articles/PMC123456/")]);
    assert_eq!(acquire_pdf(&http, &work, &PdfAccess::default(), &CancelToken::new()).unwrap().source, "pmc");
    assert_eq!(http.recorded_requests()[0].url, ARTICLE);
}

/// 验证PMC缺少PDF时下载失败或尝试其他来源。
#[test]
fn absent_pmc_pdf_does_not_claim_access_and_can_continue_other_sources() {
    let http = MockHttpClient::default();
    http.push_response(Ok(response(200, "<html>Sign in to view full text</html>")));
    let mut work = pmc_work(&[("pmcid", "PMC123456")]);
    assert!(acquire_pdf(&http, &work, &PdfAccess::default(), &CancelToken::new()).is_err());
    assert_eq!(http.recorded_requests().len(), 1);
    work.doi = "10.1234/test".into();
    let http = MockHttpClient::default();
    http.push_response(Ok(response(403, "login required")));
    push_json(&http, json!({"doi":"10.1234/test","best_oa_location":{"pdf_url":"https://repository.example/public.pdf"}}));
    http.push_response(Ok(response(200, pdf())));
    assert_eq!(acquire_pdf(&http, &work, &PdfAccess::default(), &CancelToken::new()).unwrap().source, "openalex");
}

/// 验证PMC标识非法或冲突时不发起请求。
#[test]
fn malformed_or_conflicting_pmc_identity_starts_no_request() {
    let invalid_sets = [
        vec![("pmcid", "PMC123/../../other")],
        vec![("pmc_url", "https://wrong.example/articles/PMC123456/")],
        vec![("pmcid", "PMC123456"), ("pmc_url", "https://pmc.ncbi.nlm.nih.gov/articles/PMC999999/")],
    ];
    for ids in invalid_sets {
        let http = MockHttpClient::default();
        assert!(acquire_pdf(&http, &pmc_work(&ids), &PdfAccess::default(), &CancelToken::new()).is_err());
        assert!(http.recorded_requests().is_empty());
    }
}

/// 验证PMC的PDF链接及跳转限于同一官方文章。
#[test]
fn pmc_meta_link_and_redirect_must_stay_on_the_same_official_article() {
    for invalid in ["https://wrong.example/articles/PMC123456/pdf/other.pdf", "https://pmc.ncbi.nlm.nih.gov/articles/PMC999999/pdf/other.pdf"] {
        let http = MockHttpClient::default();
        http.push_response(Ok(response(200, format!("<head><meta name='citation_pdf_url' content='{invalid}'></head>"))));
        let work = pmc_work(&[("pmcid", "PMC123456")]);
        assert!(acquire_pdf(&http, &work, &PdfAccess::default(), &CancelToken::new()).is_err());
        assert_eq!(http.recorded_requests().len(), 1);
        let http = MockHttpClient::default();
        http.push_response(Ok(response(200, format!("<head><meta name='citation_pdf_url' content='{PDF_URL}'></head>"))));
        http.push_response(Ok(redirect(invalid)));
        assert!(acquire_pdf(&http, &work, &PdfAccess::default(), &CancelToken::new()).is_err());
        assert_eq!(http.recorded_requests().len(), 2);
    }
}

/// 验证PMC文章元数据标识不一致时跳过PDF下载。
#[test]
fn mismatching_pmc_article_metadata_does_not_download_pdf() {
    let http = MockHttpClient::default();
    http.push_response(Ok(response(200, format!("<head><meta name='citation_pmcid' content='PMC999999'><meta name='citation_pdf_url' content='{PDF_URL}'></head>"))));
    let result = acquire_pdf(&http, &pmc_work(&[("pmcid", "PMC123456")]), &PdfAccess::default(), &CancelToken::new());
    assert!(result.is_err());
    assert_eq!(http.recorded_requests().len(), 1);
}

/// 验证有效PMCID能忽略不可信网址并访问官方站点。
#[test]
fn valid_pmcid_constructs_official_url_even_if_raw_url_is_untrusted() {
    let http = MockHttpClient::default();
    http.push_response(Ok(response(200, format!("<head><meta name='citation_pdf_url' content='{PDF_URL}'></head>"))));
    http.push_response(Ok(response(200, pdf())));
    let work = pmc_work(&[("pmcid", "PMC123456"), ("pmc_url", "https://wrong.example/articles/PMC123456/")]);
    let result = acquire_pdf(&http, &work, &PdfAccess::default(), &CancelToken::new()).unwrap();
    assert_eq!(result.source, "pmc");
    assert!(http.recorded_requests().iter().all(|request| request.url.starts_with("https://pmc.ncbi.nlm.nih.gov/")));
}

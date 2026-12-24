//! PDF 候选各来源解析，使用 DOI 或可靠原生编号而非模糊题名。
use super::{AcquiredPdf, http::{Acquisition, RequestScope, resolve_location}, landing::citation_pdf_url};
use crate::{ResearchWork, discovery_cn::encode_query, normalize_doi, openalex_work_id};
use litboard_net::parse_url;

#[derive(Default)]
pub(super) struct WorkIdentity {
    doi: String,
    openalex: String,
    arxiv: String,
    s2: String,
    pmid: String,
}

impl WorkIdentity {
    /// 从题录提取可用于获取 PDF 的跨库文献编号。
    pub fn from_work(work: &ResearchWork) -> Self {
        let mut identity = Self { doi: normalize_doi(&work.doi), openalex: openalex_work_id(&work.id), ..Default::default() };
        for field in &work.extra_ids {
            match field.kind.as_str() {
                "openalex" if identity.openalex.is_empty() => identity.openalex = openalex_work_id(&field.value),
                "arxiv" => identity.arxiv = arxiv_id(&field.value),
                "doi" if identity.doi.is_empty() => identity.doi = normalize_doi(&field.value),
                "s2" => identity.s2 = field.value.clone(),
                "pmid" => identity.pmid = field.value.clone(),
                _ => {}
            }
        }
        if identity.arxiv.is_empty() {
            identity.arxiv = [&work.id, &identity.doi, &work.page_url].iter().map(|value| arxiv_id(value)).find(|id| !id.is_empty()).unwrap_or_default();
        }
        if identity.s2.is_empty() && let Some(id) = work.id.strip_prefix("s2:") { identity.s2 = id.into(); }
        if identity.pmid.is_empty() && let Some(id) = work.id.strip_prefix("pmid:") { identity.pmid = id.into(); }
        identity
    }

    /// 核对新 DOI 与现有身份并补齐缺失编号。
    fn accept_doi(&mut self, raw: Option<&str>) -> bool {
        let doi = normalize_doi(raw.unwrap_or_default());
        if doi.is_empty() { return true; }
        if !self.doi.is_empty() && self.doi != doi { return false; }
        self.doi = doi;
        true
    }
}

/// 从编号、地址或 DOI 解析有效预印本编号。
fn arxiv_id(raw: &str) -> String {
    let lower = raw.trim().to_ascii_lowercase();
    let candidate = lower.strip_prefix("arxiv:").or_else(|| lower.strip_prefix("10.48550/arxiv."))
        .or_else(|| lower.strip_prefix("https://arxiv.org/abs/")).or_else(|| lower.strip_prefix("https://arxiv.org/pdf/"))
        .unwrap_or(&lower);
    let candidate = candidate.trim_end_matches(".pdf");
    let core = candidate.rsplit_once('v').filter(|(_, v)| !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit())).map_or(candidate, |(id, _)| id);
    let modern = core.split_once('.').is_some_and(|(year, number)| year.len() == 4 && (4..=5).contains(&number.len()) && year.bytes().chain(number.bytes()).all(|b| b.is_ascii_digit()));
    let legacy = core.split_once('/').is_some_and(|(archive, number)| !archive.is_empty() && archive.bytes().all(|b| b.is_ascii_alphabetic() || b == b'-' || b == b'.') && number.len() == 7 && number.bytes().all(|b| b.is_ascii_digit()));
    if modern || legacy { candidate.to_owned() } else { String::new() }
}

/// 优先尝试已登记的开放地址和预印本 PDF。
pub(super) fn stored_and_arxiv(ctx: &mut Acquisition<'_>, work: &ResearchWork, identity: &WorkIdentity) -> Option<AcquiredPdf> {
    if !work.oa_url.is_empty() && !super::pmc::is_pmc_address(&work.oa_url) && let Some(pdf) = ctx.pdf("oa", &work.oa_url) { return Some(pdf); }
    if likely_pdf(&work.page_url) && !super::pmc::is_pmc_address(&work.page_url) && let Some(pdf) = ctx.pdf("recorded_pdf", &work.page_url) { return Some(pdf); }
    try_arxiv(ctx, &identity.arxiv)
}

/// 按预印本编号请求 arXiv 的 PDF。
fn try_arxiv(ctx: &mut Acquisition<'_>, id: &str) -> Option<AcquiredPdf> {
    if id.is_empty() { return None; }
    ctx.pdf("arxiv", &format!("https://arxiv.org/pdf/{id}"))
}

/// 核对 OpenAlex 文献身份并尝试开放 PDF。
pub(super) fn openalex(ctx: &mut Acquisition<'_>, id: &mut WorkIdentity) -> Option<AcquiredPdf> {
    let query = if !id.openalex.is_empty() { id.openalex.clone() } else if !id.doi.is_empty() { format!("https://doi.org/{}", encode_query(&id.doi)) } else { return None };
    let mut url = format!("https://api.openalex.org/works/{query}?select=id,doi,best_oa_location,primary_location,locations,open_access");
    if !ctx.access.openalex_email.is_empty() { url.push_str(&format!("&mailto={}", encode_query(&ctx.access.openalex_email))); }
    if !ctx.access.openalex_key.is_empty() { url.push_str(&format!("&api_key={}", encode_query(&ctx.access.openalex_key))); }
    let value = ctx.json("openalex", &url, RequestScope::Public)?;
    let oa = openalex_work_id(value["id"].as_str().unwrap_or_default());
    if (!id.openalex.is_empty() && !oa.is_empty() && oa != id.openalex) || !id.accept_doi(value["doi"].as_str()) {
        ctx.note("openalex", "文献身份不一致"); return None;
    }
    let mut urls = Vec::new();
    for key in ["best_oa_location", "primary_location"] { push_url(&mut urls, value[key]["pdf_url"].as_str()); }
    if let Some(locations) = value["locations"].as_array() {
        for location in locations.iter().take(20) { push_url(&mut urls, location["pdf_url"].as_str()); }
    }
    let oa_url = value["open_access"]["oa_url"].as_str().filter(|u| likely_pdf(u));
    push_url(&mut urls, oa_url);
    let pdf = try_urls(ctx, "openalex", urls);
    if pdf.is_some() { return pdf; }
    if id.arxiv.is_empty() { id.arxiv = arxiv_id(&id.doi); }
    try_arxiv(ctx, &id.arxiv)
}

/// 从 Crossref 同篇题录提取并尝试 PDF 链接。
pub(super) fn crossref(ctx: &mut Acquisition<'_>, id: &mut WorkIdentity) -> Option<AcquiredPdf> {
    if id.doi.is_empty() { return None; }
    let url = format!("https://api.crossref.org/works/{}", encode_query(&id.doi));
    let value = ctx.json("crossref", &url, RequestScope::Public)?;
    let message = &value["message"];
    if !id.accept_doi(message["DOI"].as_str()) { ctx.note("crossref", "DOI 不一致"); return None; }
    let mut urls = Vec::new();
    if let Some(links) = message["link"].as_array() {
        for link in links.iter().take(20) {
            let url = link["URL"].as_str().or_else(|| link["url"].as_str());
            let mime = link["content-type"].as_str().or_else(|| link["contentType"].as_str()).unwrap_or_default().to_ascii_lowercase();
            if mime.contains("application/pdf") || url.is_some_and(likely_pdf) { push_url(&mut urls, url); }
        }
    }
    try_urls(ctx, "crossref", urls)
}

/// 核对语义学者文献身份并获取开放 PDF。
pub(super) fn semantic_scholar(ctx: &mut Acquisition<'_>, id: &mut WorkIdentity) -> Option<AcquiredPdf> {
    let target = if !id.doi.is_empty() { format!("DOI:{}", id.doi) }
        else if !id.arxiv.is_empty() { format!("ARXIV:{}", id.arxiv) }
        else if !id.pmid.is_empty() { format!("PMID:{}", id.pmid) }
        else if !id.s2.is_empty() { id.s2.clone() } else { return None };
    let url = format!("https://api.semanticscholar.org/graph/v1/paper/{}?fields=externalIds,openAccessPdf,paperId", encode_query(&target));
    let value = ctx.json("semanticscholar", &url, RequestScope::SemanticScholar)?;
    let ext = &value["externalIds"];
    let arxiv = arxiv_id(ext["ArXiv"].as_str().unwrap_or_default());
    let paper_id = value["paperId"].as_str().unwrap_or_default();
    let pmid = ext["PubMed"].as_str().unwrap_or_default();
    if (!id.arxiv.is_empty() && !arxiv.is_empty() && id.arxiv != arxiv)
        || (!id.s2.is_empty() && !paper_id.is_empty() && id.s2 != paper_id)
        || (!id.pmid.is_empty() && !pmid.is_empty() && id.pmid != pmid)
        || !id.accept_doi(ext["DOI"].as_str()) {
        ctx.note("semanticscholar", "文献身份不一致"); return None;
    }
    if let Some(url) = value["openAccessPdf"]["url"].as_str() && let Some(pdf) = ctx.pdf("semanticscholar", url) { return Some(pdf); }
    if id.arxiv.is_empty() { id.arxiv = arxiv; }
    try_arxiv(ctx, &id.arxiv)
}

/// 从 Unpaywall 查询同一 DOI 的开放 PDF。
pub(super) fn unpaywall(ctx: &mut Acquisition<'_>, id: &mut WorkIdentity) -> Option<AcquiredPdf> {
    if id.doi.is_empty() || ctx.access.openalex_email.trim().is_empty() { return None; }
    let url = format!("https://api.unpaywall.org/v2/{}?email={}", encode_query(&id.doi), encode_query(&ctx.access.openalex_email));
    let value = ctx.json("unpaywall", &url, RequestScope::Public)?;
    if !id.accept_doi(value["doi"].as_str()) { ctx.note("unpaywall", "DOI 不一致"); return None; }
    let mut urls = Vec::new();
    push_url(&mut urls, value["best_oa_location"]["url_for_pdf"].as_str());
    if let Some(locations) = value["oa_locations"].as_array() {
        for loc in locations.iter().take(20) { push_url(&mut urls, loc["url_for_pdf"].as_str()); }
    }
    try_urls(ctx, "unpaywall", urls)
}

/// 凭授权密钥请求 Elsevier 论文 PDF。
pub(super) fn elsevier(ctx: &mut Acquisition<'_>, id: &mut WorkIdentity) -> Option<AcquiredPdf> {
    if !id.doi.starts_with("10.1016/") || ctx.access.elsevier_api_key.trim().is_empty() { return None; }
    let url = format!("https://api.elsevier.com/content/article/doi/{}?httpAccept=application%2Fpdf", encode_query(&id.doi));
    ctx.pdf_scoped("elsevier", &url, RequestScope::Elsevier)
}

/// 依次从 DOI 和已登记详情页查找 PDF。
pub(super) fn landing(ctx: &mut Acquisition<'_>, work: &ResearchWork, id: &WorkIdentity) -> Option<AcquiredPdf> {
    if !id.doi.is_empty() {
        let url = format!("https://doi.org/{}", encode_query(&id.doi));
        if let Some(pdf) = landing_pdf(ctx, "doi_landing", &url) { return Some(pdf); }
    }
    if work.page_url.is_empty() || likely_pdf(&work.page_url) || super::pmc::is_pmc_address(&work.page_url) { return None; }
    landing_pdf(ctx, "recorded_landing", &work.page_url)
}

/// 解析实际落地页声明的 PDF 地址并尝试获取。
fn landing_pdf(ctx: &mut Acquisition<'_>, source: &str, url: &str) -> Option<AcquiredPdf> {
    let (html, base) = ctx.html(source, url)?;
    let raw = citation_pdf_url(&html)?;
    let pdf_url = resolve_location(&base, &raw).ok()?;
    ctx.pdf(source, &pdf_url)
}

/// 根据地址路径和查询参数识别疑似 PDF 链接。
fn likely_pdf(url: &str) -> bool {
    parse_url(url).is_ok_and(|parsed| {
        let path = parsed.path_lower();
        path.ends_with(".pdf") || path.contains("/pdf/") || path.ends_with("/pdf")
            || parsed.path_and_query.to_ascii_lowercase().contains("format=pdf")
    })
}

/// 添加非空且未重复的候选链接。
fn push_url(urls: &mut Vec<String>, url: Option<&str>) {
    if let Some(url) = url.filter(|u| !u.is_empty()) && !urls.iter().any(|u| u == url) { urls.push(url.to_owned()); }
}

/// 限量尝试各 PDF 候选直至首次成功。
fn try_urls(ctx: &mut Acquisition<'_>, source: &str, urls: Vec<String>) -> Option<AcquiredPdf> {
    if urls.is_empty() { ctx.note(source, "无 PDF 候选"); }
    urls.iter().take(6).find_map(|url| ctx.pdf(source, url))
}

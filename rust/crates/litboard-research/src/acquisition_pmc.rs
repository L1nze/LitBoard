//! PMC 仅按 PubMed 记录的有效归档号构造官方文章及 PDF 候选。
use super::{AcquiredPdf, http::{Acquisition, RequestScope, resolve_location}, landing::{citation_pdf_url, meta_content, pdf_anchor_urls}};
use crate::{ResearchWork, normalize_doi};
use litboard_net::{ParsedUrl, parse_url};

const HOST: &str = "pmc.ncbi.nlm.nih.gov";

/// 按已知 PMCID 获取同一文章的公开 PDF。
pub(super) fn acquire(ctx: &mut Acquisition<'_>, work: &ResearchWork) -> Option<AcquiredPdf> {
    let id = match work_pmcid(work) {
        Ok(id) => id?,
        Err(error) => { ctx.note("pmc", &error); return None; }
    };
    let url = format!("https://{HOST}/articles/{id}/");
    let scope = RequestScope::Pmc(&id);
    let (html, base) = ctx.html_scoped("pmc", &url, scope)?;
    if !matches_metadata(&html, &id, &work.doi) { ctx.note("pmc", "文章元数据与已知身份不一致"); return None; }
    let mut links = citation_pdf_url(&html).into_iter().collect::<Vec<_>>();
    links.extend(pdf_anchor_urls(&html));
    for link in links.iter().take(16) {
        let Ok(url) = resolve_location(&base, link) else { continue };
        if !parse_url(&url).is_ok_and(|url| matches_article(&url, &id) && is_pdf_path(&url, &id)) { continue; }
        if let Some(pdf) = ctx.pdf_scoped("pmc", &url, scope) { return Some(pdf); }
    }
    ctx.note("pmc", "未获得同一 PMC 文章的公开 PDF");
    None
}

/// 同一归档号的官方根地址和 PDF 路径才允许逐跳访问。
pub(super) fn matches_article(url: &ParsedUrl, id: &str) -> bool {
    if url.scheme != "https" || url.host != HOST || url.port.is_some_and(|p| p != 443) { return false; }
    let path = url.path_lower();
    let root = format!("/articles/{}", id.to_ascii_lowercase());
    path == root || is_pdf_path(url, id)
}

/// 判断路径是否为同一 PMC 文章的 PDF 路径。
fn is_pdf_path(url: &ParsedUrl, id: &str) -> bool {
    let path = url.path_lower();
    let root = format!("/articles/{}/pdf", id.to_ascii_lowercase());
    let instance = format!("/articles/instance/{}/pdf", &id[3..]);
    is_route(&path, &root) || is_route(&path, &instance)
}

/// 判断路径是否等于或隶属指定路由。
fn is_route(path: &str, root: &str) -> bool {
    path == root || path.strip_prefix(root).is_some_and(|rest| rest.starts_with('/'))
}

/// 从题录登记的编号或地址提取无冲突 PMCID。
pub(super) fn work_pmcid(work: &ResearchWork) -> Result<Option<String>, String> {
    let mut id = None;
    for field in &work.extra_ids {
        let candidate = match field.kind.as_str() {
            "pmcid" => Some(valid_pmcid(&field.value).ok_or("无效 PMCID")?),
            "pmc_url" => pmcid_from_url(&field.value),
            _ => None,
        };
        if let Some(candidate) = candidate {
            if id.as_ref().is_some_and(|known| known != &candidate) { return Err("调研记录含相互冲突的 PMCID".into()); }
            id = Some(candidate);
        }
    }
    if id.is_none() {
        let mut recorded = [&work.oa_url, &work.page_url].into_iter().filter_map(|url| pmcid_from_url(url));
        id = recorded.next();
        if recorded.any(|candidate| id.as_ref() != Some(&candidate)) { return Err("登记的 PMC 地址身份冲突".into()); }
    }
    Ok(id)
}

/// 校验并统一 PMC 归档号格式。
fn valid_pmcid(raw: &str) -> Option<String> {
    let id = raw.trim().to_ascii_uppercase();
    let digits = id.strip_prefix("PMC")?;
    (!digits.is_empty() && digits.len() <= 12 && digits.bytes().all(|b| b.is_ascii_digit()) && digits.bytes().any(|b| b != b'0')).then_some(id)
}

/// 识别新旧 PMC 官方地址。
pub(super) fn is_pmc_address(raw: &str) -> bool {
    parse_url(raw).is_ok_and(|url| url.host == HOST || (url.host == "www.ncbi.nlm.nih.gov" && url.path_lower().starts_with("/pmc/articles/")))
}

/// 从有效 PMC 文章地址提取归档号。
pub(super) fn pmcid_from_url(raw: &str) -> Option<String> {
    let url = parse_url(raw).ok()?;
    if url.scheme != "https" || url.port.is_some_and(|p| p != 443) { return None; }
    let path = url.path_lower();
    let prefix = match url.host.as_str() {
        HOST => "/articles/",
        "www.ncbi.nlm.nih.gov" => "/pmc/articles/",
        _ => return None,
    };
    // 登记 URL 只提供身份，不直接访问输入地址。
    let path = path.strip_prefix(prefix)?;
    if let Some(instance) = path.strip_prefix("instance/") { return valid_pmcid(&format!("PMC{}", instance.split('/').next()?)); }
    valid_pmcid(path.split('/').next()?)
}

/// 核对页面声明的 PMCID 与 DOI。
fn matches_metadata(html: &str, id: &str, doi: &str) -> bool {
    if let Some(value) = meta_content(html, "citation_pmcid") && valid_pmcid(&value).as_deref() != Some(id) { return false; }
    let doi = normalize_doi(doi);
    if !doi.is_empty() && let Some(value) = meta_content(html, "citation_doi") && normalize_doi(&value) != doi { return false; }
    true
}

//! 依据可靠文献身份逐路获取合法 PDF，复用宿主安全 HTTP 客户端。
#[path = "acquisition_http.rs"]
mod http;
#[path = "acquisition_sources.rs"]
mod sources;
#[path = "acquisition_landing.rs"]
mod landing;
#[path = "acquisition_pmc.rs"]
mod pmc;

use crate::{ResearchError, ResearchWork};
use litboard_net::{CancelToken, HttpClient};
use http::Acquisition;
use sources::WorkIdentity;

/// 只有宿主配置的凭据可用于对应官方解析服务，默认不启用凭据服务。
#[derive(Clone, Default)]
pub struct PdfAccess {
    /// OpenAlex polite pool 与 Unpaywall 的联络邮箱。
    pub openalex_email: String,
    /// OpenAlex 元数据 API Key。
    pub openalex_key: String,
    /// Semantic Scholar 元数据 API Key。
    pub s2_api_key: String,
    /// 已授权的 Elsevier Article Retrieval API Key。
    pub elsevier_api_key: String,
    /// 仅供显式本机测试允许回环 URL。
    pub allow_loopback: bool,
}

/// 已通过大小、PDF 头尾及 HTTP 状态检查的候选内容。
#[derive(Debug)]
pub struct AcquiredPdf {
    /// PDF 文件字节。
    pub bytes: Vec<u8>,
    /// 实际成功的候选来源。
    pub source: String,
}

/// 按存储链接和可靠身份解析候选，逐源失败后继续。
///
/// 生产 `client` 必须使用 `LiveHttpClient::for_downloads` 或等价安全单跳实现，
/// 将原始 3xx/Location 交还此模块复核，并校验真实 DNS/连接地址。
/// 仅显式测试允许回环。
pub fn acquire_pdf(client: &dyn HttpClient, work: &ResearchWork, access: &PdfAccess, cancel: &CancelToken) -> Result<AcquiredPdf, ResearchError> {
    let mut ctx = Acquisition::new(client, access, cancel, pmc::work_pmcid(work));
    let mut identity = WorkIdentity::from_work(work);
    if let Some(pdf) = sources::stored_and_arxiv(&mut ctx, work, &identity) { return Ok(pdf); }
    if let Some(pdf) = pmc::acquire(&mut ctx, work) { return Ok(pdf); }
    for route in [sources::openalex, sources::crossref, sources::semantic_scholar, sources::unpaywall, sources::elsevier] {
        ctx.check()?;
        if let Some(pdf) = route(&mut ctx, &mut identity) { return Ok(pdf); }
    }
    ctx.check()?;
    if let Some(pdf) = sources::landing(&mut ctx, work, &identity) { return Ok(pdf); }
    ctx.check()?;
    Err(ctx.failure())
}

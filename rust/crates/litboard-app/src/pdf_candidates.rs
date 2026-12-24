//! 主库与浏览器扩展共享按文献身份逐源下载的实现。真实请求只允许公网 HTTPS，逐跳复查。

use super::{DownloadedPdf, EnrichHttpClient, MAX_OA_PDF_BYTES, store_received_pdf};
use litboard_model::PaperSnapshot;
use litboard_net::{CancelToken, HttpClient, HttpRequest, HttpResponse, LiveHttpClient, NetError,
    SafeHttpConfig, SseStream, UrlPolicy, validate_url};
use litboard_research::{ExtId, ResearchWork, acquisition::{PdfAccess, acquire_pdf}, openalex_work_id};
use std::path::Path;
use std::sync::Arc;

#[cfg(test)]
#[path = "pdf_candidates_identity_tests.rs"]
mod identity_tests;

/// 真实文件和元数据走同一套逐跳校验；回环桩只替换元数据。
struct Transport {
    client: LiveHttpClient,
    simulated: Option<Arc<dyn EnrichHttpClient>>,
}

impl HttpClient for Transport {
    /// 显式回环模式绝不向公网发送测试请求。
    fn send(&self, request: &HttpRequest, cancel: &CancelToken) -> Result<HttpResponse, NetError> {
        cancel.check()?;
        let Some(metadata) = &self.simulated else { return self.client.send(request, cancel) };
        let target = validate_url(&request.url, UrlPolicy::HttpsOrLocalhost)?;
        if target.host == "127.0.0.1" { return self.client.send(request, cancel); }
        if !request.headers.get("Accept").is_some_and(|a| a == "application/json") {
            return Err(NetError::BlockedHost(target.host));
        }
        let headers: Vec<_> = request.headers.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        let (status, body) = metadata.get_text(&request.url, &headers).map_err(NetError::Transport)?;
        Ok(HttpResponse { status, headers: Default::default(), body: body.into_bytes() })
    }

    /// PDF 获取没有流式对话。
    fn send_stream(&self, _: &HttpRequest, _: &CancelToken) -> Result<SseStream, NetError> {
        Err(NetError::Transport("不支持流式请求".into()))
    }
}

/// 将主库的已知来源标识还原为下载候选。
fn identity(paper: &PaperSnapshot) -> ResearchWork {
    let mut work = ResearchWork {
        id: openalex_work_id(&paper.openalex_id), doi: paper.doi.clone(), title:paper.title.clone(),
        page_url:paper.url.clone(), oa_url:paper.oa_url.clone(), ..Default::default()
    };
    for key in &paper.research_ids {
        if work.id.is_empty() { work.id = openalex_work_id(key); }
        if let Some((kind, value)) = key.split_once(':') && matches!(kind, "pmid" | "s2" | "arxiv" | "pmcid") {
            let value = litboard_research::normalize::normalize_ext_value(kind, value);
            if !value.is_empty() { work.extra_ids.push(ExtId { kind:kind.into(), value }); }
        }
    }
    work
}

/// 已知标识优先，只有手动请求才按精确标题回退。
pub(crate) fn download(paper: &PaperSnapshot, dir: &Path, access: &PdfAccess,
    mock: Option<Arc<dyn EnrichHttpClient>>, cancel: &CancelToken, by_title: bool) -> Result<DownloadedPdf, String> {
    let policy = if access.allow_loopback { UrlPolicy::HttpsOrLocalhost } else { UrlPolicy::PublicHttpsOnly };
    let client = LiveHttpClient::new(SafeHttpConfig { url_policy: policy, max_bytes:MAX_OA_PDF_BYTES,
        max_retries:0, ..Default::default() }).with_manual_redirects();
    let http = Arc::new(Transport { client, simulated:mock });
    let mut work = identity(paper);
    if by_title && work.oa_url.is_empty() && work.doi.is_empty() && work.id.is_empty()
        && work.extra_ids.is_empty() && work.page_url.is_empty() && paper.title.chars().count() >= 8 {
        let lookup = litboard_research::LiveDiscoveryClient::new(http.clone())
            .with_service_keys(&access.openalex_key, &access.s2_api_key, &access.elsevier_api_key);
        work = lookup.resolve_work(&paper.title,cancel).map_err(|e|e.to_string())?
            .ok_or("没有找到题名完全匹配的文献，请补充 DOI")?;
    }
    let pdf = acquire_pdf(http.as_ref(), &work, access, cancel).map_err(|e| e.to_string())?;
    cancel.check().map_err(|e| e.to_string())?;
    if pdf.bytes.len() > MAX_OA_PDF_BYTES { return Err("下载文件超过 64 MiB".into()); }
    let mut saved = store_received_pdf(paper,dir,&pdf.bytes)?;
    saved.source = pdf.source;
    Ok(saved)
}

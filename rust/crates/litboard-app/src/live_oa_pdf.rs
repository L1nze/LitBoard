//! 开放获取 PDF 一键下载（`d-fetch-pdf`）：经 OpenAlex / Semantic Scholar 解析 OA 链接、SSRF 防护与 `%PDF-` 校验后落盘。

use crate::live_enrich_http::{EnrichCredentials, EnrichHttpClient, percent_encode};
use litboard_bridge::{clean_doi, is_valid_pdf_bytes};
use litboard_model::PaperSnapshot;
use litboard_net::{UrlPolicy, validate_url};
use litboard_research::{normalize_openalex_work, normalize_s2_work};
use serde_json::Value;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// 单篇开放获取 PDF 下载体积上限（64 MiB）。
pub const MAX_OA_PDF_BYTES: usize = 64 * 1024 * 1024;

/// 已下载并校验通过的本地 PDF 附件信息。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DownloadedPdf {
    /// 文献 ID。
    pub paper_id: String,
    /// 规范文件名。
    pub file_name: String,
    /// 本地磁盘保存路径。
    pub path: PathBuf,
    /// 字节大小。
    pub bytes_len: usize,
}

/// 通过文献既有 `oa_url`、OpenAlex 或 Semantic Scholar 解析开放获取 PDF 链接。
pub fn resolve_oa_pdf_url(
    client: &dyn EnrichHttpClient,
    paper: &PaperSnapshot,
    creds: &EnrichCredentials,
) -> Result<String, String> {
    if !paper.oa_url.trim().is_empty() {
        return Ok(paper.oa_url.trim().to_owned());
    }
    let doi = clean_doi(&paper.doi);
    if let Some(url) = query_openalex_oa(client, &doi, &paper.title, creds) {
        return Ok(url);
    }
    if !doi.is_empty()
        && let Some(url) = query_s2_oa(client, &doi, creds)
    {
        return Ok(url);
    }
    Err("未找到该文献的开放获取 PDF 直链（需有效 DOI 或 OA 源）".into())
}

/// 经 `litboard-net::validate_url` 防 SSRF 校验并流式下载 PDF 字节，校验 `%PDF-` 魔数与大小上限。
pub fn download_oa_pdf_bytes(
    url: &str,
    policy: UrlPolicy,
    max_bytes: usize,
) -> Result<Vec<u8>, String> {
    let parsed = validate_url(url, policy).map_err(|e| format!("PDF 链接被安全策略拦截：{e}"))?;
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(10))
        .timeout_read(Duration::from_secs(30))
        .user_agent("LitBoard/0.2 (https://litboard.local; mailto:litboard@local)")
        .build();
    let resp = agent
        .get(&parsed.raw)
        .set("Accept", "application/pdf,*/*;q=0.8")
        .call()
        .map_err(|e| format!("下载 PDF 失败：{e}"))?;
    let mut reader = resp.into_reader().take((max_bytes + 1) as u64);
    let mut buf = Vec::new();
    reader.read_to_end(&mut buf).map_err(|e| format!("读取 PDF 响应流失败：{e}"))?;
    if buf.len() > max_bytes {
        return Err(format!("PDF 文件超出大小上限（{} MiB）", max_bytes / (1024 * 1024)));
    }
    if !is_valid_pdf_bytes(&buf) {
        return Err("下载内容不是有效 PDF（缺少 %PDF- 魔数头，可能为登录页或 HTML）".into());
    }
    Ok(buf)
}

/// 解析 OA 链接、校验并下载 PDF 到文献库附件目录，返回落盘路径元数据。
pub fn fetch_and_save_oa_pdf(
    client: &dyn EnrichHttpClient,
    paper: &PaperSnapshot,
    creds: &EnrichCredentials,
    pdf_dir: &Path,
    policy: UrlPolicy,
) -> Result<DownloadedPdf, String> {
    let url = resolve_oa_pdf_url(client, paper, creds)?;
    let bytes = download_oa_pdf_bytes(&url, policy, MAX_OA_PDF_BYTES)?;
    fs::create_dir_all(pdf_dir).map_err(|e| format!("创建附件目录失败：{e}"))?;
    let file_name = safe_pdf_file_name(paper);
    let target = pdf_dir.join(&file_name);
    fs::write(&target, &bytes).map_err(|e| format!("保存 PDF 附件失败：{e}"))?;
    Ok(DownloadedPdf {
        paper_id: paper.id.as_str().to_owned(),
        file_name,
        path: target,
        bytes_len: bytes.len(),
    })
}

/// 从 OpenAlex 检索文献开放获取 PDF 链接（支持 polite pool 邮箱与 API Key）。
fn query_openalex_oa(
    client: &dyn EnrichHttpClient,
    doi: &str,
    title: &str,
    creds: &EnrichCredentials,
) -> Option<String> {
    let base = if !doi.is_empty() {
        format!("https://api.openalex.org/works/https://doi.org/{}", percent_encode(doi))
    } else if !title.trim().is_empty() {
        format!("https://api.openalex.org/works?search={}&per-page=1", percent_encode(title.trim()))
    } else {
        return None;
    };
    let url = creds.append_openalex_params(&base);
    let (200, body) = client.get_text(&url, &[]).ok()? else { return None };
    let val: Value = serde_json::from_str(&body).ok()?;
    let item = if doi.is_empty() { val.pointer("/results/0")? } else { &val };
    let work = normalize_openalex_work(item);
    (!work.oa_url.trim().is_empty()).then_some(work.oa_url)
}

/// 从 Semantic Scholar 检索开放获取 PDF 链接（支持 `x-api-key`）。
fn query_s2_oa(
    client: &dyn EnrichHttpClient,
    doi: &str,
    creds: &EnrichCredentials,
) -> Option<String> {
    let url = format!(
        "https://api.semanticscholar.org/graph/v1/paper/DOI:{}?fields=openAccessPdf,title",
        percent_encode(doi)
    );
    let hdrs = creds.s2_headers();
    let (200, body) = client.get_text(&url, &hdrs).ok()? else { return None };
    let val: Value = serde_json::from_str(&body).ok()?;
    let work = normalize_s2_work(&val);
    (!work.oa_url.trim().is_empty()).then_some(work.oa_url)
}

/// 按文献 ID 与 citekey 构造安全本地 PDF 文件名。
fn safe_pdf_file_name(paper: &PaperSnapshot) -> String {
    let stem: String = paper
        .id
        .as_str()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' })
        .collect();
    format!("oa_{stem}.pdf")
}

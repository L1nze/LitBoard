//! 开放获取 PDF 来源解析与受管落盘，主库和扩展共用同一套规则。

#[path = "pdf_candidates.rs"]
mod candidates;
pub(crate) use candidates::download;
use crate::live_enrich_http::EnrichHttpClient;
use litboard_bridge::is_valid_pdf_bytes;
use litboard_model::PaperSnapshot;
use litboard_net::{UrlPolicy, validate_url};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use crate::live_update::guarded_http;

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
    /// 下载内容的 SHA-256。
    pub fingerprint: String,
    /// 实际成功的获取渠道。
    pub source: String,
}

/// 经 `litboard-net::validate_url` 防 SSRF 校验并流式下载 PDF 字节，校验 `%PDF-` 魔数与大小上限。
pub fn download_oa_pdf_bytes(
    url: &str,
    policy: UrlPolicy,
    max_bytes: usize,
) -> Result<Vec<u8>, String> {
    let parsed = validate_url(url, policy).map_err(|e| format!("PDF 链接被安全策略拦截：{e}"))?;
    let local = policy == UrlPolicy::HttpsOrLocalhost && parsed.host == "127.0.0.1";
    guarded_http::target(url, local)?;
    let agent = guarded_http::client(local, 30);
    let resp = agent
        .get(&parsed.raw)
        .set("Accept", "application/pdf,*/*;q=0.8")
        .call()
        .map_err(|e| format!("下载 PDF 失败：{e}"))?;
    if resp.status() != 200 { return Err("下载地址没有直接返回 PDF".into()); }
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

/// 桥接与手动下载共用指纹命名及防覆盖策略。
pub(crate) fn store_received_pdf(paper: &PaperSnapshot, pdf_dir: &Path, bytes: &[u8]) -> Result<DownloadedPdf, String> {
    let dir = pdf_dir.join(crate::pdf_direct_import::sanitize_item_dir_name(paper.id.as_str()));
    fs::create_dir_all(&dir).map_err(|e| format!("创建附件目录失败：{e}"))?;
    let file_name = safe_pdf_file_name(paper);
    let fingerprint = crate::pdf_direct_import::sha256_hex(bytes);
    let target = crate::pdf_direct_import::store_document_bytes(&dir, "pdf", &fingerprint, bytes)?;
    Ok(DownloadedPdf {
        paper_id: paper.id.as_str().to_owned(),
        file_name,
        path: target,
        bytes_len: bytes.len(), fingerprint, source: "browser".into(),
    })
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

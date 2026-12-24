//! OA PDF 安全下载工具与写入命令注册（`download_pdfs` / `add_pdfs_to_folder`）。

use crate::error::AgentError;
use crate::session_types::sanitize_file_stem;
use crate::tools::ToolRegistry;
use litboard_net::{CancelToken, HttpClient, HttpRequest, UrlPolicy, validate_url};
use std::fs;
use std::path::{Path, PathBuf};

/// 单份 OA PDF 下载体积上限（80 MiB）。
const MAX_PDF_BYTES: usize = 80 * 1024 * 1024;

/// 已下载并通过 `%PDF-` 魔数校验的本地 PDF 描述。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DownloadedPdf {
    /// 落盘绝对路径。
    pub path: PathBuf,
    /// 文件名。
    pub file_name: String,
    /// 文件字节数。
    pub size: usize,
}

/// 在 `ToolRegistry` 上注册 `download_pdfs` 与 `add_pdfs_to_folder` 写入命令（均需权限审批）。
pub fn register_download_tools(reg: &mut ToolRegistry) {
    reg.register_write_command(
        "download_pdfs",
        "按 workIds 下载到当前会话附件，或按明确 paperId 安全挂接主库（经领域命令与审批执行）",
        "library:download-pdfs",
        true,
    );
    reg.register_write_command(
        "download_pdf",
        "兼容 LitMCP：逗号分隔 work_ids 下载到当前会话，禁止自动写项目目录（需审批）",
        "library:download-pdfs",
        true,
    );
    reg.register_write_command(
        "add_pdfs_to_folder",
        "经独立审批将已登记会话 PDF 收入主库，或为既有文献新增文件夹归属",
        "library:add-pdfs-to-folder",
        true,
    );
}

/// 通过 `HttpClient` 安全下载单份 OA PDF：强制 `PublicHttpsOnly`（或显式允许回环测试）、体积上限与 `%PDF-` 魔数检验。
pub fn fetch_oa_pdf(
    http: &dyn HttpClient,
    url: &str,
    dest_dir: &Path,
    title_hint: &str,
    allow_loopback: bool,
    cancel: &CancelToken,
) -> Result<DownloadedPdf, AgentError> {
    let policy = if allow_loopback { UrlPolicy::HttpsOrLocalhost } else { UrlPolicy::PublicHttpsOnly };
    validate_url(url, policy)?;
    let mut req = HttpRequest::get(url);
    req.headers.insert("Accept".into(), "application/pdf,*/*".into());
    req.headers.insert("User-Agent".into(), "LitBoard-Rust/0.2".into());
    let resp = http.send(&req, cancel)?;
    cancel.check()?;
    if !(200..300).contains(&resp.status) {
        return Err(AgentError::InvalidInput(format!("PDF 下载 HTTP {}", resp.status)));
    }
    save_downloaded_pdf(dest_dir, title_hint, &resp.body, cancel)
}

/// 校验体积与 PDF 魔数。
fn validate_pdf_response(bytes: &[u8]) -> Result<(), AgentError> {
    if bytes.len() > MAX_PDF_BYTES {
        return Err(AgentError::InvalidInput(format!("PDF 超过 80 MiB 上限（{} 字节）", bytes.len())));
    }
    if !bytes.starts_with(b"%PDF-") {
        return Err(AgentError::InvalidInput("目标链接返回的不是有效 PDF（可能是 HTML 登录/付费墙页）".into()));
    }
    Ok(())
}

/// 写入已获取的 PDF，写入前后复核取消并清理取消后的临时文件。
pub fn save_downloaded_pdf(dest_dir: &Path, title_hint: &str, bytes: &[u8], cancel: &CancelToken) -> Result<DownloadedPdf, AgentError> {
    cancel.check()?;
    validate_pdf_response(bytes)?;
    fs::create_dir_all(dest_dir)?;
    let stem = sanitize_file_stem(title_hint, 60);
    let file_name = pick_unique_pdf_name(dest_dir, &stem);
    let path = dest_dir.join(&file_name);
    fs::write(&path, bytes)?;
    if let Err(err) = cancel.check() {
        let _ = fs::remove_file(&path);
        return Err(err.into());
    }
    Ok(DownloadedPdf { path, file_name, size: bytes.len() })
}

/// 生成不重名的 `.pdf` 文件名。
fn pick_unique_pdf_name(dir: &Path, stem: &str) -> String {
    let first = format!("{stem}.pdf");
    if !dir.join(&first).exists() {
        return first;
    }
    for n in 2..1000 {
        let name = format!("{stem}_{n}.pdf");
        if !dir.join(&name).exists() {
            return name;
        }
    }
    format!("{stem}_999.pdf")
}

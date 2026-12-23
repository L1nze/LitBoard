//! PaddleOCR 模型资产检查、SSRF 防护纯 Rust HTTP 下载器与原子落盘（对齐 `<configDir>/ocr/paddle/{det,rec}.tar`）。

use crate::OcrError;
use litboard_net::{UrlPolicy, validate_url};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

/// 单个模型包最大下载体积上限（256 MiB）。
const MAX_MODEL_TAR_BYTES: usize = 256 * 1024 * 1024;

/// 单个 OCR 模型资产规格。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OcrModelSpec {
    /// 本地文件名。
    pub file_name: &'static str,
    /// 官方默认下载地址。
    pub url: &'static str,
}

/// PP-OCRv5 mobile 默认模型清单（与 `electron/ipc/ocr.js` 完全同源）。
pub const OCR_MODEL_SPECS: [OcrModelSpec; 2] = [
    OcrModelSpec {
        file_name: "det.tar",
        url: "https://paddle-model-ecology.bj.bcebos.com/paddlex/official_inference_model/paddle3.0.0/PP-OCRv5_mobile_det_onnx_infer.tar",
    },
    OcrModelSpec {
        file_name: "rec.tar",
        url: "https://paddle-model-ecology.bj.bcebos.com/paddlex/official_inference_model/paddle3.0.0/PP-OCRv5_mobile_rec_onnx_infer.tar",
    },
];

/// 模型就绪状态（对齐 `ocr:status` 返回结构）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrDataStatus {
    /// 所有必需模型是否就绪。
    pub ready: bool,
    /// 模型所在目录路径。
    pub dir: PathBuf,
    /// 缺失的模型文件名列表。
    pub missing: Vec<String>,
}

/// 单个模型下载完成后的进度通知（对齐 `ocr:data-progress`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelDownloadProgress {
    /// 已就绪的模型文件名。
    pub name: String,
    /// 已写入字节数。
    pub bytes: usize,
}

/// 下载流式分块进度回调签名 `(file_name, received_bytes, total_bytes)`。
pub type StreamProgressCallback = Arc<dyn Fn(&str, usize, Option<usize>) + Send + Sync>;

/// 可注入的模型下载器 trait，隔离网络层并支持离线测试。
pub trait ModelDownloader {
    /// 下载指定规格的模型字节流。
    fn download(&self, spec: &OcrModelSpec) -> Result<Vec<u8>, OcrError>;
}

/// 纯 Rust `ureq` 模型下载器（带防 SSRF 校验、体积上限保护与流式进度回调）。
pub struct HttpModelDownloader {
    policy: UrlPolicy,
    timeout_secs: u64,
    on_chunk: Option<StreamProgressCallback>,
}

impl Default for HttpModelDownloader {
    fn default() -> Self {
        Self::new()
    }
}

impl HttpModelDownloader {
    /// 创建默认公网 HTTPS 模型下载器。
    pub fn new() -> Self {
        Self {
            policy: UrlPolicy::PublicHttpsOnly,
            timeout_secs: 180,
            on_chunk: None,
        }
    }

    /// 配置 URL 安全策略（默认 `PublicHttpsOnly`，集成测试可设为 `HttpsOrLocalhost`）。
    pub fn with_url_policy(mut self, policy: UrlPolicy) -> Self {
        self.policy = policy;
        self
    }

    /// 注册流式下载进度回调。
    pub fn with_progress_callback(mut self, cb: StreamProgressCallback) -> Self {
        self.on_chunk = Some(cb);
        self
    }

    /// 下载任意经过安全策略校验的 URL 并返回完整字节。
    pub fn download_url(&self, name: &str, url: &str) -> Result<Vec<u8>, OcrError> {
        let parsed = validate_url(url, self.policy).map_err(|e| OcrError::DownloadFailed {
            name: name.to_owned(),
            reason: format!("URL 被安全策略拦截：{e}"),
        })?;
        let req = if OCR_MODEL_SPECS.iter().any(|spec| spec.url == url) {
            litboard_net::builtin_request("GET", url, self.timeout_secs)
                .map_err(|reason| OcrError::DownloadFailed { name: name.into(), reason })?
        } else {
            ureq::AgentBuilder::new().redirects(0).resolver(public_resolver(self.policy))
                .timeout_connect(Duration::from_secs(15)).timeout_read(Duration::from_secs(self.timeout_secs))
                .user_agent("LitBoard-OCR/0.2").build().get(&parsed.raw)
        };
        let resp = req.call().map_err(|e| OcrError::DownloadFailed {
            name: name.to_owned(),
            reason: e.to_string(),
        })?;
        if resp.status() != 200 { return Err(OcrError::DownloadFailed {
            name: name.to_owned(), reason: format!("HTTP {}",resp.status()),
        }); }
        let total = resp.header("content-length").and_then(|s| s.parse::<usize>().ok());
        read_bounded_stream(name, resp.into_reader(), total, self.on_chunk.as_ref())
    }
}

impl ModelDownloader for HttpModelDownloader {
    fn download(&self, spec: &OcrModelSpec) -> Result<Vec<u8>, OcrError> {
        self.download_url(spec.file_name, spec.url)
    }
}

/// 分块读取响应体、上报实时字节进度并限制体积上限。
fn read_bounded_stream(
    name: &str,
    mut reader: impl Read,
    total: Option<usize>,
    on_chunk: Option<&StreamProgressCallback>,
) -> Result<Vec<u8>, OcrError> {
    let mut out = Vec::with_capacity(total.unwrap_or(0).min(16 * 1024 * 1024));
    let mut chunk = [0u8; 64 * 1024];
    loop {
        let n = reader.read(&mut chunk).map_err(|e| OcrError::DownloadFailed {
            name: name.to_owned(),
            reason: format!("读取响应流失败：{e}"),
        })?;
        if n == 0 {
            break;
        }
        if out.len() + n > MAX_MODEL_TAR_BYTES {
            return Err(OcrError::DownloadFailed {
                name: name.to_owned(),
                reason: "模型体积超出 256 MiB 安全上限".into(),
            });
        }
        out.extend_from_slice(&chunk[..n]);
        if let Some(cb) = on_chunk {
            cb(name, out.len(), total);
        }
    }
    Ok(out)
}

/// 检查模型目录内所需文件是否齐全（零下载复用已安装 Electron 版模型）。
pub fn check_model_status(model_dir: &Path) -> OcrDataStatus {
    let mut missing = Vec::new();
    for spec in OCR_MODEL_SPECS {
        let path = model_dir.join(spec.file_name);
        let ok = fs::metadata(&path).map(|m| m.is_file() && m.len() > 0).unwrap_or(false);
        if !ok {
            missing.push(spec.file_name.to_owned());
        }
    }
    OcrDataStatus { ready: missing.is_empty(), dir: model_dir.to_path_buf(), missing }
}

/// 原子安装缺失的模型文件。
pub fn ensure_model_files<D, F>(
    model_dir: &Path,
    downloader: &D,
    mut on_progress: F,
) -> Result<OcrDataStatus, OcrError>
where
    D: ModelDownloader,
    F: FnMut(ModelDownloadProgress),
{
    fs::create_dir_all(model_dir).map_err(|e| OcrError::Io(e.to_string()))?;
    for spec in OCR_MODEL_SPECS {
        let target = model_dir.join(spec.file_name);
        if fs::metadata(&target).map(|m| m.is_file() && m.len() > 0).unwrap_or(false) {
            continue;
        }
        let bytes = downloader.download(&spec)?;
        if bytes.is_empty() || bytes.len() > MAX_MODEL_TAR_BYTES {
            return Err(OcrError::DownloadFailed { name: spec.file_name.into(), reason: "模型包长度无效".into() });
        }
        use std::io::Write;
        let mut temp = tempfile::NamedTempFile::new_in(model_dir).map_err(|e| OcrError::Io(e.to_string()))?;
        temp.write_all(&bytes).map_err(|e| OcrError::Io(e.to_string()))?;
        temp.persist(&target).map_err(|e| OcrError::Io(e.to_string()))?;
        on_progress(ModelDownloadProgress { name: spec.file_name.to_owned(), bytes: bytes.len() });
    }
    Ok(check_model_status(model_dir))
}

/// 在实际连接时拒绝 DNS 返回的内网地址。
fn public_resolver(policy: UrlPolicy) -> impl Fn(&str) -> std::io::Result<Vec<std::net::SocketAddr>> {
    use std::net::ToSocketAddrs;
    move |addr| {
        let ips: Vec<_> = addr.to_socket_addrs()?.collect();
        let local = policy == UrlPolicy::HttpsOrLocalhost
            && addr.rsplit_once(':').is_some_and(|(host, _)| matches!(host, "localhost" | "127.0.0.1" | "[::1]"));
        if ips.is_empty() || ips.iter().any(|a| !(litboard_net::is_public_ip(a.ip()) || local && a.ip().is_loopback())) {
            return Err(std::io::Error::other("拒绝非公网模型地址"));
        }
        Ok(ips)
    }
}

//! 隔离 PDFium 子进程二进制帧协议：JSON 头与原始二进制负载分离传输，避免 Base64 膨胀。

use crate::types::{
    PdfMetadata, RawOutlineItem, RawPageInfo, RawPdfAnnotation, RawTextLine,
};
use crate::{PageLinks, PdfSysError};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::io::{self, Read, Write};

const MAX_HEADER_BYTES: usize = 16 * 1024 * 1024;
const MAX_BLOB_BYTES: usize = 256 * 1024 * 1024;

/// 发往隔离 PDFium 子进程的请求。
#[derive(Debug, Serialize, Deserialize)]
pub(crate) enum WorkerRequest {
    /// 校验 PDFium 可用性并返回动态库路径。
    Ping,
    /// 打开随帧附带的 PDF 二进制字节流。
    Open,
    /// 关闭并释放子进程中的文档句柄。
    Close { doc_id: u64 },
    /// 批量读取文档全部页面尺寸。
    PageSizes { doc_id: u64 },
    /// 读取指定页几何边界与旋转角。
    PageInfo { doc_id: u64, page: usize },
    /// 读取指定页链接集合。
    PageLinks { doc_id: u64, page: usize },
    /// 提取指定页字符级行与四边形。
    PageTextLines { doc_id: u64, page: usize },
    /// 将指定页光栅化为 RGBA 像素（像素随二进制块返回）。
    RenderPage { doc_id: u64, page: usize, scale: f64, rotation: u16 },
    /// 读取文档全部内嵌批注。
    ReadAnnotations { doc_id: u64 },
    /// 按需读取单页调研正文及可选原始版面。
    TextRead { doc_id: u64, page: usize, layout: bool },
    /// 读取单页外部网页超链接。
    TextLinkUris { doc_id: u64, page: usize },
}

/// 隔离 PDFium 子进程返回的响应。
#[derive(Debug, Serialize, Deserialize)]
pub(crate) enum WorkerResponse {
    /// 探活成功并返回动态库路径。
    Pong { path: String },
    /// 打开成功并返回句柄及基础元数据。
    Opened {
        doc_id: u64,
        page_count: usize,
        metadata: PdfMetadata,
        outline: Vec<RawOutlineItem>,
    },
    /// 无负载成功确认。
    Ok,
    /// 全部页面尺寸列表。
    PageSizes(Vec<[f64; 4]>),
    /// 单页几何信息。
    PageInfo(RawPageInfo),
    /// 单页链接信息。
    PageLinks(PageLinks),
    /// 单页文本行列表。
    TextLines(Vec<RawTextLine>),
    /// 渲染结果尺寸（RGBA 字节在帧二进制块中）。
    Pixmap { width: u32, height: u32 },
    /// 内嵌批注列表。
    Annotations(Vec<RawPdfAnnotation>),
    /// 单页调研正文及可选版面行。
    TextRead { text: String, lines: Vec<RawTextLine> },
    /// 单页外部超链接列表。
    LinkUris(Vec<String>),
    /// 可预期业务错误。
    Err(WorkerError),
}

/// 可跨进程序列化的 PDF 错误。
#[derive(Debug, Serialize, Deserialize)]
pub(crate) enum WorkerError {
    /// 无效或损坏的 PDF。
    InvalidPdf(String),
    /// 需要密码。
    PasswordRequired,
    /// 文档句柄已关闭。
    ClosedDocument(u64),
    /// 页码越界。
    PageOutOfBounds { index: usize, total: usize },
    /// 底层 PDFium 缺失或不可用。
    Unavailable(String),
}

impl WorkerError {
    /// 将本地错误编码为子进程协议错误。
    pub(crate) fn from_sys(err: PdfSysError) -> Self {
        match err {
            PdfSysError::InvalidPdf(msg) => Self::InvalidPdf(msg),
            PdfSysError::PasswordRequired => Self::PasswordRequired,
            PdfSysError::ClosedDocument(id) => Self::ClosedDocument(id),
            PdfSysError::PageOutOfBounds { index, total } => Self::PageOutOfBounds { index, total },
            PdfSysError::WriteFailed(msg) | PdfSysError::WorkerCrashed(msg) => Self::InvalidPdf(msg),
        }
    }

    /// 将子进程协议错误还原为底层统一错误。
    pub(crate) fn into_sys(self) -> PdfSysError {
        match self {
            Self::InvalidPdf(msg) | Self::Unavailable(msg) => PdfSysError::InvalidPdf(msg),
            Self::PasswordRequired => PdfSysError::PasswordRequired,
            Self::ClosedDocument(id) => PdfSysError::ClosedDocument(id),
            Self::PageOutOfBounds { index, total } => PdfSysError::PageOutOfBounds { index, total },
        }
    }
}

/// 写入 `[u32 header_len][json][u32 blob_len][blob]` 二进制帧。
pub(crate) fn write_frame(
    writer: &mut impl Write,
    header: &impl Serialize,
    blob: &[u8],
) -> io::Result<()> {
    let json = serde_json::to_vec(header)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    if json.len() > MAX_HEADER_BYTES || blob.len() > MAX_BLOB_BYTES {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "worker frame exceeds limit"));
    }
    writer.write_all(&(json.len() as u32).to_be_bytes())?;
    writer.write_all(&json)?;
    writer.write_all(&(blob.len() as u32).to_be_bytes())?;
    if !blob.is_empty() {
        writer.write_all(blob)?;
    }
    writer.flush()
}

/// 读取并校验长度上限的二进制帧。
pub(crate) fn read_frame<T: DeserializeOwned>(reader: &mut impl Read) -> io::Result<(T, Vec<u8>)> {
    let header_len = read_u32(reader)? as usize;
    if header_len == 0 || header_len > MAX_HEADER_BYTES {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "invalid worker header length"));
    }
    let mut header_buf = vec![0u8; header_len];
    reader.read_exact(&mut header_buf)?;
    let header = serde_json::from_slice(&header_buf)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    let blob_len = read_u32(reader)? as usize;
    if blob_len > MAX_BLOB_BYTES {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "invalid worker blob length"));
    }
    let mut blob = vec![0u8; blob_len];
    if blob_len > 0 {
        reader.read_exact(&mut blob)?;
    }
    Ok((header, blob))
}

/// 读取大端 32 位帧长度前缀。
fn read_u32(reader: &mut impl Read) -> io::Result<u32> {
    let mut buf = [0u8; 4];
    reader.read_exact(&mut buf)?;
    Ok(u32::from_be_bytes(buf))
}

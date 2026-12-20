//! PDF 多页 PNG 截图导出：对齐 LitPdf.renderPagesToPng 的 1 基页码、倍率限幅与单页容错语义。

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use litboard_reader_core::{PageBitmap, ReaderDocument, ReaderError, RenderOptions};
use std::collections::HashSet;

/// 默认离屏 PNG 导出倍率。
pub const DEFAULT_PNG_EXPORT_SCALE: f64 = 1.6;

/// 单页 PNG 导出成功载荷。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PngPageImage {
    /// 1 基页码。
    pub page: usize,
    /// 文档总页数。
    pub page_count: usize,
    /// PNG 宽度（px）。
    pub width: u32,
    /// PNG 高度（px）。
    pub height: u32,
    /// 标准 PNG 字节流。
    pub png_bytes: Vec<u8>,
    /// `data:image/png;base64,...` 编码串。
    pub data_url: String,
}

/// 批量导出中的单页结果项（成功或错误二选一，单页失败不中断整批）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PngExportItem {
    /// 1 基页码。
    pub page: usize,
    /// 导出成功时的图像载荷。
    pub image: Option<PngPageImage>,
    /// 导出失败时的错误描述。
    pub error: Option<String>,
}

/// 将指定 1 基页渲染并编码为 PNG。
pub fn render_page_to_png<D: ReaderDocument>(
    doc: &D,
    page_number: usize,
    scale: f64,
) -> Result<PngPageImage, ReaderError> {
    let page_num = page_number.max(1);
    let total = doc.page_count();
    if page_num > total {
        return Err(ReaderError::PageOutOfBounds {
            index: page_num - 1,
            total,
        });
    }
    let zoom = clamp_export_scale(scale);
    let bitmap = doc.render_page(
        page_num - 1,
        RenderOptions {
            scale: zoom,
            rotation: 0,
            device_pixel_ratio: 1.0,
            requested_pixel_ratio: Some(1.0),
            ..Default::default()
        },
    )?;
    let png_bytes = encode_rgba_to_png(&bitmap)?;
    let data_url = format!("data:image/png;base64,{}", STANDARD.encode(&png_bytes));
    Ok(PngPageImage {
        page: page_num,
        page_count: total,
        width: bitmap.width,
        height: bitmap.height,
        png_bytes,
        data_url,
    })
}

/// 批量导出多个 1 基页为 PNG（自动去重、跳过 0 页、单页失败独立记录错误）。
pub fn render_pages_to_png<D: ReaderDocument>(
    doc: &D,
    pages: &[usize],
    scale: f64,
) -> Vec<PngExportItem> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for &raw_page in pages {
        if raw_page == 0 || !seen.insert(raw_page) {
            continue;
        }
        match render_page_to_png(doc, raw_page, scale) {
            Ok(img) => out.push(PngExportItem {
                page: raw_page,
                image: Some(img),
                error: None,
            }),
            Err(err) => out.push(PngExportItem {
                page: raw_page,
                image: None,
                error: Some(err.to_string()),
            }),
        }
    }
    out
}

/// 将 `PageBitmap` 的 RGBA8888 数据无损编码为 PNG 字节流。
pub fn encode_rgba_to_png(bitmap: &PageBitmap) -> Result<Vec<u8>, ReaderError> {
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, bitmap.width, bitmap.height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder
            .write_header()
            .map_err(|e| ReaderError::Io(e.to_string()))?;
        writer
            .write_image_data(&bitmap.rgba)
            .map_err(|e| ReaderError::Io(e.to_string()))?;
    }
    Ok(out)
}

/// 将导出倍率限制在 `[0.5, 3.0]`，非法值回落 1.6。
fn clamp_export_scale(scale: f64) -> f64 {
    if scale.is_finite() && scale > 0.0 {
        scale.clamp(0.5, 3.0)
    } else {
        DEFAULT_PNG_EXPORT_SCALE
    }
}

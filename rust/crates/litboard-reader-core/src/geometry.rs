//! 文本几何、矩形合并与页位图定义，严格维护逐字 quad 与像素上限契约。

use crate::ReaderError;
use serde::{Deserialize, Serialize};

/// 默认单页光栅像素上限（约 24M 像素，对齐旧版 25165824）。
pub const DEFAULT_MAX_CANVAS_PIXELS: u64 = 25_165_824;

/// 单个文本视觉行项，保持空串占位与逐字 quad 严格对齐。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TextItem {
    /// 行文本内容（允许为空串作为占位槽位）。
    pub text: String,
    /// 逐字四边形坐标（每字符 8 个浮点，顺序 x0,y0..x3,y3）。
    pub quads: Vec<f32>,
    /// 逐字字号数组（长度与字符数一致或为空）。
    #[serde(default)]
    pub sizes: Vec<f32>,
    /// 行包围盒 `[x0, y0, x1, y1]`。
    pub bbox: [f64; 4],
    /// 行尾是否换视觉行。
    pub has_eol: bool,
    /// 字体名。
    #[serde(default)]
    pub font: String,
}

impl TextItem {
    /// 创建文本项并强校验 `text.chars().count() == quads.len() / 8`。
    pub fn new(
        text: impl Into<String>,
        quads: Vec<f32>,
        sizes: Vec<f32>,
        bbox: [f64; 4],
        has_eol: bool,
        font: impl Into<String>,
    ) -> Result<Self, ReaderError> {
        let text = text.into();
        let chars = text.chars().count();
        if quads.len() != chars * 8 {
            return Err(ReaderError::InvalidTextGeometry {
                chars,
                quads_len: quads.len(),
            });
        }
        Ok(Self {
            text,
            quads,
            sizes,
            bbox,
            has_eol,
            font: font.into(),
        })
    }

    /// 创建空串占位项，确保与文本层下标一一对应。
    pub fn empty_placeholder() -> Self {
        Self {
            text: String::new(),
            quads: Vec::new(),
            sizes: Vec::new(),
            bbox: [0.0; 4],
            has_eol: false,
            font: String::new(),
        }
    }

    /// 校验当前文本项的逐字 quad 不变量。
    pub fn validate(&self) -> Result<(), ReaderError> {
        let chars = self.text.chars().count();
        if self.quads.len() != chars * 8 {
            return Err(ReaderError::InvalidTextGeometry {
                chars,
                quads_len: self.quads.len(),
            });
        }
        Ok(())
    }

    /// 计算字符区间 `[start, end)` 的最小外接矩形。
    pub fn fragment_rect(&self, start: usize, end: usize) -> Option<[f64; 4]> {
        let chars = self.text.chars().count();
        let lo = start.min(chars);
        let hi = end.min(chars);
        if hi <= lo || self.quads.len() != chars * 8 {
            return None;
        }
        let mut rect = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
        for idx in lo..hi {
            let base = idx * 8;
            for k in (0..8).step_by(2) {
                let x = f64::from(self.quads[base + k]);
                let y = f64::from(self.quads[base + k + 1]);
                rect[0] = rect[0].min(x);
                rect[1] = rect[1].min(y);
                rect[2] = rect[2].max(x);
                rect[3] = rect[3].max(y);
            }
        }
        if rect[2] > rect[0] && rect[3] > rect[1] {
            Some(rect)
        } else {
            None
        }
    }
}

/// 单页文本几何集合。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TextGeometry {
    /// 0 基页索引。
    pub page_index: usize,
    /// 页面物理边界 `[x0, y0, x1, y1]`。
    pub bounds: [f64; 4],
    /// 按阅读视觉行排列的文本项（含空串占位）。
    pub items: Vec<TextItem>,
}

impl TextGeometry {
    /// 创建空白页文本几何。
    pub fn new(page_index: usize, bounds: [f64; 4]) -> Self {
        Self {
            page_index,
            bounds,
            items: Vec::new(),
        }
    }

    /// 追加空串占位槽位。
    pub fn push_placeholder(&mut self) {
        self.items.push(TextItem::empty_placeholder());
    }

    /// 校验并追加一个文本项。
    pub fn push_item(&mut self, item: TextItem) -> Result<(), ReaderError> {
        item.validate()?;
        self.items.push(item);
        Ok(())
    }

    /// 校验整页所有文本项的几何不变量。
    pub fn validate(&self) -> Result<(), ReaderError> {
        for item in &self.items {
            item.validate()?;
        }
        Ok(())
    }

    /// 拼接整页纯文本。
    pub fn plain_text(&self) -> String {
        let mut out = String::new();
        for (idx, item) in self.items.iter().enumerate() {
            if item.text.is_empty() {
                continue;
            }
            if !out.is_empty() {
                let prev_eol = idx > 0 && self.items[idx - 1].has_eol;
                out.push(if prev_eol { '\n' } else { ' ' });
            }
            out.push_str(&item.text);
        }
        out
    }
}

/// 页面光栅化选项，支持设备像素对齐、离屏倍率与像素上限保护。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RenderOptions {
    /// 逻辑缩放倍率。
    pub scale: f64,
    /// 顺时针旋转角度（0/90/180/270）。
    pub rotation: u16,
    /// 当前显示器设备像素比。
    pub device_pixel_ratio: f64,
    /// 显式离屏倍率（优先于 device_pixel_ratio）。
    pub requested_pixel_ratio: Option<f64>,
    /// 最大允许位图像素总数。
    pub max_canvas_pixels: u64,
}

impl Default for RenderOptions {
    fn default() -> Self {
        Self {
            scale: 1.0,
            rotation: 0,
            device_pixel_ratio: 1.0,
            requested_pixel_ratio: None,
            max_canvas_pixels: DEFAULT_MAX_CANVAS_PIXELS,
        }
    }
}

/// 计算受像素上限保护的光栅像素比，默认严格对齐设备像素。
pub fn compute_pixel_ratio(
    viewport_width: f64,
    viewport_height: f64,
    device_pixel_ratio: f64,
    requested_pixel_ratio: Option<f64>,
    max_canvas_pixels: u64,
) -> f64 {
    let preferred = match requested_pixel_ratio {
        Some(v) if v.is_finite() && v > 0.0 => v,
        _ => {
            if device_pixel_ratio.is_finite() && device_pixel_ratio > 1.0 {
                device_pixel_ratio
            } else {
                1.0
            }
        }
    };
    let cap = max_canvas_pixels.max(1) as f64;
    let area = (viewport_width * viewport_height).max(1.0);
    let max_ratio = (cap / area).sqrt();
    preferred.min(max_ratio).max(1.0)
}

/// 页面光栅化输出的 RGBA 位图。
#[derive(Debug, Clone, PartialEq)]
pub struct PageBitmap {
    /// 位图物理像素宽度。
    pub width: u32,
    /// 位图物理像素高度。
    pub height: u32,
    /// RGBA8888 像素缓冲。
    pub rgba: Vec<u8>,
    /// 实际使用的像素比。
    pub pixel_ratio: f64,
    /// 实际应用的顺时针旋转角度。
    pub rotation: u16,
}

impl PageBitmap {
    /// 构造位图并校验缓冲区长度。
    pub fn new(
        width: u32,
        height: u32,
        rgba: Vec<u8>,
        pixel_ratio: f64,
        rotation: u16,
    ) -> Result<Self, ReaderError> {
        let expected = (width as usize)
            .saturating_mul(height as usize)
            .saturating_mul(4);
        if rgba.len() != expected {
            return Err(ReaderError::InvalidBitmapBuffer {
                expected,
                actual: rgba.len(),
            });
        }
        Ok(Self {
            width,
            height,
            rgba,
            pixel_ratio,
            rotation,
        })
    }
}

/// 仅合并同行且水平相邻的矩形。
pub fn merge_rects(rects: &[[f64; 4]]) -> Vec<[f64; 4]> {
    let mut sorted = rects.to_vec();
    sorted.sort_by(|a, b| a[1].total_cmp(&b[1]).then_with(|| a[0].total_cmp(&b[0])));
    let mut out: Vec<[f64; 4]> = Vec::new();
    for rect in sorted {
        if let Some(prev) = out.last_mut() {
            let overlap = prev[3].min(rect[3]) - prev[1].max(rect[1]);
            let min_h = (prev[3] - prev[1]).min(rect[3] - rect[1]);
            if overlap >= min_h * 0.6 && rect[0] <= prev[2] + 3.0 && prev[0] <= rect[2] + 3.0 {
                prev[0] = prev[0].min(rect[0]);
                prev[1] = prev[1].min(rect[1]);
                prev[2] = prev[2].max(rect[2]);
                prev[3] = prev[3].max(rect[3]);
                continue;
            }
        }
        out.push(rect);
    }
    out
}

/// 右栏略高时也不合并跨栏矩形。
#[test]
fn adjacent_requires_both_horizontal_edges() {
    let rects = [[340., 90., 470., 103.], [72., 91., 144., 104.]];
    assert_eq!(merge_rects(&rects), rects);
}

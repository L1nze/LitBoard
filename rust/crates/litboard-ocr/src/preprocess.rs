//! PaddleOCR PP-OCRv5 图像预处理：RGBA 白底合成、DBNet 32 倍数缩放归一化与 Rec 行裁剪缩放。

use crate::OcrError;
use image::{Rgb, RgbImage, imageops};
use litboard_reader_core::PageBitmap;
use ndarray::Array4;

/// DBNet ImageNet 归一化均值（RGB 顺序）。
const DET_MEAN: [f32; 3] = [0.485, 0.456, 0.406];
/// DBNet ImageNet 归一化标准差（RGB 顺序）。
const DET_STD: [f32; 3] = [0.229, 0.224, 0.225];

/// DBNet 检测预处理产物（含 NCHW 张量与缩放后尺寸）。
#[derive(Debug, Clone)]
pub struct DetInputTensor {
    /// 形状 `[1, 3, det_h, det_w]` 的归一化浮点张量。
    pub tensor: Array4<f32>,
    /// 检测输入宽度（32 的整数倍）。
    pub det_w: u32,
    /// 检测输入高度（32 的整数倍）。
    pub det_h: u32,
}

/// 检测框在原图坐标系下的轴对齐外接矩形。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextBox {
    /// 左上角 X（像素，含）。
    pub x0: u32,
    /// 左上角 Y（像素，含）。
    pub y0: u32,
    /// 右下角 X（像素，不含）。
    pub x1: u32,
    /// 右下角 Y（像素，不含）。
    pub y1: u32,
}

impl TextBox {
    /// 返回文本框宽度。
    pub fn width(self) -> u32 {
        self.x1.saturating_sub(self.x0)
    }

    /// 返回文本框高度。
    pub fn height(self) -> u32 {
        self.y1.saturating_sub(self.y0)
    }
}

/// 将 `PageBitmap`（RGBA8888）按白底 alpha 合成转为 `RgbImage`。
pub fn bitmap_to_rgb(bitmap: &PageBitmap) -> Result<RgbImage, OcrError> {
    if bitmap.width == 0 || bitmap.height == 0 {
        return Err(OcrError::Engine("OCR 输入位图尺寸为空".into()));
    }
    let expected = (bitmap.width as usize) * (bitmap.height as usize) * 4;
    if bitmap.rgba.len() != expected {
        return Err(OcrError::Engine("OCR 输入 RGBA 字节长度与宽高不匹配".into()));
    }
    let mut img = RgbImage::new(bitmap.width, bitmap.height);
    for (idx, px) in bitmap.rgba.as_chunks::<4>().0.iter().enumerate() {
        let a = u16::from(px[3]);
        let inv = 255 - a;
        let r = ((u16::from(px[0]) * a + 255 * inv) / 255) as u8;
        let g = ((u16::from(px[1]) * a + 255 * inv) / 255) as u8;
        let b = ((u16::from(px[2]) * a + 255 * inv) / 255) as u8;
        let x = (idx as u32) % bitmap.width;
        let y = (idx as u32) / bitmap.width;
        img.put_pixel(x, y, Rgb([r, g, b]));
    }
    Ok(img)
}

/// 为 DBNet `det` 模型缩放图像（最长边不超过 `max_side_len`，宽高对齐 32 倍数）并做 ImageNet NCHW 归一化。
pub fn prepare_det_input(rgb: &RgbImage, max_side_len: u32) -> DetInputTensor {
    let (w, h) = rgb.dimensions();
    let max_side = w.max(h).max(1);
    let ratio = if max_side > max_side_len {
        max_side_len as f32 / max_side as f32
    } else {
        1.0
    };
    let det_w = round_up_32((w as f32 * ratio).round() as u32);
    let det_h = round_up_32((h as f32 * ratio).round() as u32);
    let resized = if det_w == w && det_h == h {
        rgb.clone()
    } else {
        imageops::resize(rgb, det_w, det_h, imageops::FilterType::Triangle)
    };
    let mut tensor = Array4::<f32>::zeros((1, 3, det_h as usize, det_w as usize));
    for y in 0..det_h {
        for x in 0..det_w {
            let p = resized.get_pixel(x, y).0;
            // PaddleOCR OpenCV 默认 BGR 顺序 + ImageNet 归一化
            let bgr = [p[2] as f32 / 255.0, p[1] as f32 / 255.0, p[0] as f32 / 255.0];
            for c in 0..3 {
                tensor[[0, c, y as usize, x as usize]] = (bgr[c] - DET_MEAN[c]) / DET_STD[c];
            }
        }
    }
    DetInputTensor { tensor, det_w, det_h }
}

/// 为 PP-OCRv5 `rec` 模型裁剪文本框、等比缩放至 `rec_h = 48` 并做 `(px/255 - 0.5) / 0.5` NCHW 归一化。
pub fn prepare_rec_input(rgb: &RgbImage, region: TextBox, rec_h: u32, max_w: u32) -> Array4<f32> {
    let (img_w, img_h) = rgb.dimensions();
    let x0 = region.x0.min(img_w.saturating_sub(1));
    let y0 = region.y0.min(img_h.saturating_sub(1));
    let cw = region.x1.min(img_w).saturating_sub(x0).max(1);
    let ch = region.y1.min(img_h).saturating_sub(y0).max(1);
    let cropped = imageops::crop_imm(rgb, x0, y0, cw, ch).to_image();
    let target_h = rec_h.max(16);
    let scaled_w = ((cw as f32 / ch as f32) * target_h as f32).ceil() as u32;
    let resized_w = scaled_w.clamp(8, max_w.max(320));
    let pad_w = resized_w.max(320);
    let resized = imageops::resize(&cropped, resized_w, target_h, imageops::FilterType::Triangle);
    let mut tensor = Array4::<f32>::zeros((1, 3, target_h as usize, pad_w as usize));
    for y in 0..target_h {
        for x in 0..resized_w {
            let p = resized.get_pixel(x, y).0;
            let bgr = [p[2] as f32 / 255.0, p[1] as f32 / 255.0, p[0] as f32 / 255.0];
            for c in 0..3 {
                tensor[[0, c, y as usize, x as usize]] = (bgr[c] - 0.5) / 0.5;
            }
        }
    }
    tensor
}

/// 将尺寸向上对齐到 32 的倍数（最小 32）。
fn round_up_32(v: u32) -> u32 {
    v.max(32).div_ceil(32) * 32
}

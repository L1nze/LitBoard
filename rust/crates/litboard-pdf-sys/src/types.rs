//! PDF 后端原始数据结构定义，隔离底层字节/坐标模型与上层领域模型。

use serde::{Deserialize, Serialize};

/// 后端实现元信息。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BackendInfo {
    /// 后端名称。
    pub name: &'static str,
    /// 后端许可证。
    pub license: &'static str,
    /// 是否使用原生 C/FFI。
    pub uses_ffi: bool,
}

/// PDF 基础元数据。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PdfMetadata {
    /// 文档标题。
    pub title: String,
    /// 文档作者。
    pub author: String,
    /// 文档主题（部分出版商在此嵌入期刊与 DOI）。
    #[serde(default)]
    pub subject: String,
    /// 文档关键词。
    #[serde(default)]
    pub keywords: String,
}

/// 原始目录条目。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RawOutlineItem {
    /// 标题。
    pub title: String,
    /// 目标 0 基页索引。
    pub page: Option<usize>,
    /// 子条目。
    pub children: Vec<RawOutlineItem>,
}

/// 单页物理边界与坐标变换。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RawPageInfo {
    /// MuPDF/页面边界 `[x0, y0, x1, y1]`（单位 pt）。
    pub bounds: [f64; 4],
    /// PDF 到设备空间的基础仿射矩阵 `[a, b, c, d, e, f]`。
    pub transform: [f64; 6],
    /// 页面自身旋转角度（0/90/180/270）。
    pub rotate: u16,
}

/// 底层提取的单行文本与逐字 quad。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RawTextLine {
    /// 行文本。
    pub text: String,
    /// 逐字四边形坐标（每字符 8 个浮点）。
    pub quads: Vec<f32>,
    /// 逐字字号。
    pub sizes: Vec<f32>,
    /// 行包围盒 `[x0, y0, x1, y1]`。
    pub bbox: [f64; 4],
    /// 字体名。
    pub font: String,
}

/// 原始光栅像素缓冲。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawPixmap {
    /// 像素宽度。
    pub width: u32,
    /// 像素高度。
    pub height: u32,
    /// RGBA8888 字节数组。
    pub rgba: Vec<u8>,
}

/// 原始 PDF 批注类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RawPdfAnnotationKind {
    /// 高亮（`/Highlight`）。
    Highlight,
    /// 下划线（`/Underline` 或 `/Squiggly`）。
    Underline,
    /// 便签（`/Text`）。
    Note,
    /// 手写墨迹（`/Ink`）。
    Ink,
    /// 截图区域（`/Square` + `/Subj (LitBoardSnapshot)`）。
    Snapshot,
}

/// 底层 PDF 内嵌批注记录。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RawPdfAnnotation {
    /// 批注唯一名（对应 PDF `/NM`）。
    pub id: String,
    /// 批注类型。
    pub kind: RawPdfAnnotationKind,
    /// 十六进制颜色串。
    pub color: String,
    /// 0 基页索引。
    pub page_index: usize,
    /// PDF 坐标矩形列表 `[x0, y0, x1, y1]`。
    pub rects: Vec<[f64; 4]>,
    /// 手写批注轨迹点列。
    pub points: Option<Vec<[f64; 2]>>,
    /// 批注内容（对应 PDF `/Contents`）。
    pub comment: String,
    /// 批注作者（对应 PDF `/T`）。
    pub author: String,
}

/// 批注写回选项。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WriteAnnotationsOptions {
    /// 是否跳过手写和截图批注（对齐旧 MuPDF.js 仅写高亮/下划线/便签的模式）。
    pub skip_ink_and_snapshot: bool,
}

/// 批注增量写回结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WriteAnnotationsResult {
    /// 增量追加后的完整 PDF 字节流。
    pub bytes: Vec<u8>,
    /// 本次新写入批注数量。
    pub written: usize,
    /// 跳过（重复或不支持）的批注数量。
    pub skipped: usize,
}

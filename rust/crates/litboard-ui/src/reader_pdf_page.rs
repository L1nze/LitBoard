//! 阅读画布的可点击区域与附件限定的截图数据。

use cpui::Bitmap;
use std::sync::Arc;

/// 受管截图的引用及登记指纹。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReaderImageSource {
    /// 绑定当前批注。
    pub annotation_id: String,
    /// 登记路径。
    pub path: String,
    /// 同步哈希。
    pub hash: Option<String>,
    /// 同步长度。
    pub size: Option<i64>,
}

/// 位图对应页的原始坐标和交互数据。
#[derive(Debug, Clone, PartialEq)]
pub struct ReaderPdfPage {
    /// 未旋转的页面边界。
    pub bounds: [f64; 4],
    /// 页面自身旋转。
    pub rotation: u16,
    /// 可点击链接。
    pub links: Arc<[ReaderPdfLink]>,
    /// 当前方向下的截图。
    pub images: Vec<(ReaderImageSource, Bitmap)>,
}

/// 页内链接区域与明确动作。
#[derive(Debug, Clone, PartialEq)]
pub struct ReaderPdfLink {
    /// PDF 左下原点矩形。
    pub rect: [f64; 4],
    /// 本地页或网页。
    pub target: ReaderLinkTarget,
}

/// PDF 链接目标。
#[derive(Debug, Clone, PartialEq)]
pub enum ReaderLinkTarget {
    /// 零基页与可选定位点。
    Page(usize, [Option<f64>; 2]),
    /// 网页地址。
    Web(String),
}

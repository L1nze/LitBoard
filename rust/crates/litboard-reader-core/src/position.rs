//! 阅读位置与目录大纲定义，兼容 PDF 页码缩放与 EPUB CFI/章节/主题配置。

use serde::{Deserialize, Serialize};

/// EPUB 允许的字号档位。
pub const EPUB_FONT_SIZES: [u16; 3] = [16, 19, 23];

/// EPUB 阅读主题。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EpubTheme {
    /// 浅色主题。
    #[default]
    Light,
    /// 护眼纸色主题。
    Sepia,
    /// 深色主题。
    Dark,
}

impl EpubTheme {
    /// 循环切换下一档或上一档主题。
    pub fn step(self, delta: isize) -> Self {
        let all = [Self::Light, Self::Sepia, Self::Dark];
        let idx = all.iter().position(|t| *t == self).unwrap_or(0) as isize;
        let next = (idx + delta).rem_euclid(all.len() as isize) as usize;
        all[next]
    }
}

/// PDF 阅读位置（1 基页码、缩放倍率与旋转角度）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PdfPosition {
    /// 1 基物理页码。
    pub page: u32,
    /// 缩放倍率。
    pub scale: f64,
    /// 顺时针旋转角度（0/90/180/270）。
    #[serde(default)]
    pub rotation: u16,
}

impl PdfPosition {
    /// 构造并规范化 PDF 阅读位置。
    pub fn new(page: u32, scale: f64, rotation: u16) -> Self {
        let norm_scale = if scale.is_finite() && scale > 0.0 {
            scale
        } else {
            1.0
        };
        Self {
            page: page.max(1),
            scale: norm_scale,
            rotation: (rotation / 90 * 90) % 360,
        }
    }
}

/// EPUB 阅读位置（CFI、章节索引、字号与主题）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EpubPosition {
    /// EPUB CFI 定位串。
    #[serde(default)]
    pub cfi: String,
    /// 0 基 spine 章节索引。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chapter_index: Option<usize>,
    /// 章节相对路径。
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub href: String,
    /// 阅读字号（像素）。
    #[serde(default = "default_epub_font_size")]
    pub font_size: u16,
    /// 阅读主题。
    #[serde(default)]
    pub theme: EpubTheme,
}

/// 默认 EPUB 字号。
fn default_epub_font_size() -> u16 {
    EPUB_FONT_SIZES[0]
}

impl EpubPosition {
    /// 规范化 EPUB 阅读位置，非法字号回落到默认档。
    pub fn normalized(mut self) -> Self {
        if !EPUB_FONT_SIZES.contains(&self.font_size) {
            self.font_size = EPUB_FONT_SIZES[0];
        }
        self
    }

    /// 步进调整字号并回绕。
    pub fn step_font_size(current: u16, delta: isize) -> u16 {
        let idx = EPUB_FONT_SIZES
            .iter()
            .position(|&s| s == current)
            .unwrap_or(0) as isize;
        let next = (idx + delta).rem_euclid(EPUB_FONT_SIZES.len() as isize) as usize;
        EPUB_FONT_SIZES[next]
    }
}

/// 统一阅读位置枚举，覆盖 PDF 与 EPUB。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum ReadPosition {
    /// PDF 页码与缩放位置。
    Pdf(PdfPosition),
    /// EPUB CFI 与章节位置。
    Epub(EpubPosition),
}

/// 文档目录树节点。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OutlineNode {
    /// 章节标题。
    pub title: String,
    /// 目标 0 基页码或章节索引（若可解析）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<usize>,
    /// EPUB 目录链接或内部目标。
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub href: String,
    /// 子目录节点列表。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<OutlineNode>,
}

/// 展平后的目录条目。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FlatOutlineItem {
    /// 显示标题（空标题回落为占位文本）。
    pub label: String,
    /// 关联链接。
    pub href: String,
    /// 0 基页码或章节索引。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<usize>,
    /// 目录层级深度（0 基）。
    pub depth: usize,
}

/// 将目录树按最大深度展平，防止异常深层或环状嵌套。
pub fn flatten_outline(nodes: &[OutlineNode], max_depth: usize) -> Vec<FlatOutlineItem> {
    let mut out = Vec::new();
    walk_outline(nodes, 0, max_depth, &mut out);
    out
}

/// 递归遍历目录节点并写入展平结果。
fn walk_outline(
    nodes: &[OutlineNode],
    depth: usize,
    max_depth: usize,
    out: &mut Vec<FlatOutlineItem>,
) {
    if depth > max_depth {
        return;
    }
    for node in nodes {
        let trimmed = node.title.trim();
        let label = if trimmed.is_empty() {
            "（无标题章节）".to_owned()
        } else {
            trimmed.to_owned()
        };
        out.push(FlatOutlineItem {
            label,
            href: node.href.clone(),
            page: node.page,
            depth,
        });
        if !node.children.is_empty() {
            walk_outline(&node.children, depth + 1, max_depth, out);
        }
    }
}

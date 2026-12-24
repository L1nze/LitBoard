//! PDF 结构化目录大纲展平与低分辨率缩略图渲染辅助模块。

use crate::PdfDocument;
use litboard_pdf_sys::PdfBackend;
use litboard_reader_core::{OutlineNode, PageBitmap, ReaderDocument, ReaderError, RenderOptions};

impl<B: PdfBackend> PdfDocument<B> {
    /// 查阅指定页的可点击区域。
    pub fn page_links(&self, page: usize) -> Result<litboard_pdf_sys::PageLinks, ReaderError> {
        self.backend.page_links(self.handle.id, page).map_err(crate::map_sys_err)
    }
}

impl PdfDocument<litboard_pdf_sys::AutoPdfBackend> {
    /// 批量读取页面尺寸，失败时逐页回退。
    pub fn page_layout_bounds(&self) -> Vec<[f64; 4]> {
        let count = self.page_count().max(1);
        if let Some(bounds) = self.backend.page_sizes(self.handle.id).filter(|v| v.len() == count) {
            return bounds;
        }
        (0..count).map(|page| self.viewport(page, 1.0, 0)
            .map(|v| [0.0, 0.0, v.width, v.height]).unwrap_or([0.0, 0.0, 595.0, 842.0])).collect()
    }
}

/// 带层级深度的扁平 PDF 大纲条目（支持点击直达 0 基目标页）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutlineItem {
    /// 章节标题文本。
    pub title: String,
    /// 目标 0 基页码索引（无跳转目标时为 `None`）。
    pub page_index: Option<usize>,
    /// 大纲层级深度（根级为 `0`）。
    pub depth: usize,
}

/// 将嵌套 `OutlineNode` 树按最大深度限制展平为 0 基 `OutlineItem` 列表。
pub(crate) fn flatten_outline_items(nodes: &[OutlineNode], one_based_pages: bool, page_count: usize) -> Vec<OutlineItem> {
    let mut out = Vec::new();
    walk_nodes(nodes, 0, one_based_pages, page_count, &mut out);
    out
}

/// 递归遍历大纲节点并统一归一化为 0 基 `page_index`（上限 16 层防止畸形 PDF 环路）。
fn walk_nodes(
    nodes: &[OutlineNode], depth: usize, one_based_pages: bool, page_count: usize, out: &mut Vec<OutlineItem>,
) {
    if depth > 16 {
        return;
    }
    for node in nodes {
        let page_index = node.page.and_then(|p| {
            let idx = if one_based_pages { p.checked_sub(1)? } else { p };
            (page_count == 0 || idx < page_count).then_some(idx)
        });
        out.push(OutlineItem { title: node.title.clone(), page_index, depth });
        walk_nodes(&node.children, depth + 1, one_based_pages, page_count, out);
    }
}

/// 将指定 0 基页渲染为宽度不超过 `max_width_px` 的轻量级缩略图位图。
pub(crate) fn render_thumbnail_bitmap<B: PdfBackend>(
    doc: &PdfDocument<B>,
    page_index: usize,
    max_width_px: u32,
) -> Result<PageBitmap, ReaderError> {
    let target_w = f64::from(max_width_px.max(16));
    let vp = doc.viewport(page_index, 1.0, 0)?;
    let scale = (target_w / vp.width.max(1.0)).clamp(0.05, 2.0);
    doc.render_page(
        page_index,
        RenderOptions {
            scale,
            rotation: 0,
            device_pixel_ratio: 1.0,
            requested_pixel_ratio: None,
            max_canvas_pixels: 512_000,
        },
    )
}

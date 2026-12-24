//! 单页交互数据的按需读取、缓存及批注身份校验。

#[path = "reader_pdf_images.rs"]
mod images;

use crate::tools_bridge::LoadedReaderDoc;
use litboard_model::AnnotationSnapshot;
use litboard_pdf_sys::LinkTarget;
use litboard_ui::reader_types::{ReaderAnnotOverlay, ReaderImageSource, ReaderLinkTarget, ReaderPdfLink, ReaderPdfPage, ReaderTabView};
use std::path::Path;
use std::sync::Arc;

/// 仅保留可绘制的几何及截图身份。
pub(crate) fn overlay(a: &AnnotationSnapshot) -> Option<ReaderAnnotOverlay> {
    let points = a.position.points.as_deref().unwrap_or_default();
    if a.position.rects.is_empty() && (a.kind != "ink" || points.is_empty()) { return None; }
    let image = a.image_path.as_ref().filter(|_| matches!(a.kind.as_str(), "snapshot" | "image"))
        .map(|path| ReaderImageSource {
            annotation_id: a.id.clone(), path: path.clone(), hash: a.cloud_hash.clone(), size: a.cloud_size.flatten(),
        });
    Some(ReaderAnnotOverlay {
        kind: a.kind.clone(), color_hex: u32::from_str_radix(a.color.trim().trim_start_matches('#'), 16).unwrap_or(0xffd400),
        rects: a.position.rects.clone(), points: points.into(), image,
    })
}

/// 仅准备该页上已登记的截图。
pub(crate) fn sources(tab: &ReaderTabView, page: usize) -> Vec<ReaderImageSource> {
    tab.page_ann_overlays_map.get(&page).into_iter().flatten()
        .filter_map(|ann| ann.image.clone()).take(32).collect()
}

/// 构造与页位图相同方向的交互数据。
pub(crate) fn page(doc: &LoadedReaderDoc, index: usize, rotation: u16, root: Option<&Path>, sources: &[ReaderImageSource]) -> Option<ReaderPdfPage> {
    let LoadedReaderDoc::Pdf(pdf, _) = doc else { return None };
    let raw = pdf.page_links(index).ok()?;
    let links = raw.links.into_iter().map(|link| {
        let target = match link.target {
            LinkTarget::Page(index, xy) => ReaderLinkTarget::Page(index, xy),
            LinkTarget::Web(url) => ReaderLinkTarget::Web(url),
        };
        ReaderPdfLink { rect: link.rect, target }
    }).collect();
    let images = root.map_or_else(Vec::new, |r| images::load(r, sources, (rotation + raw.rotation) % 360));
    Some(ReaderPdfPage { bounds: raw.bounds, rotation: raw.rotation, links, images })
}

/// 复用同步渲染页，淘汰已离屏的页面。
pub(crate) fn sync_pages(tab: &mut ReaderTabView, doc: &LoadedReaderDoc, root: Option<&Path>) {
    prune(tab);
    for &index in tab.page_bitmaps.keys() {
        if tab.pdf_pages.contains_key(&index) { continue; }
        let data = page(doc, index, tab.rotation_deg, root, &sources(tab, index));
        if let Some(data) = data { tab.pdf_pages.insert(index, Arc::new(data)); }
    }
}

/// 只保留位图缓存内的页面。
pub(crate) fn prune(tab: &mut ReaderTabView) {
    tab.pdf_pages.retain(|p, _| tab.page_bitmaps.contains_key(p));
}

/// 批注变更时只刷新已缓存页的截图。
pub(crate) fn refresh_images(tab: &mut ReaderTabView, old: &std::collections::BTreeMap<usize, Vec<ReaderAnnotOverlay>>, root: Option<&Path>) {
    let Some(root) = root else { return };
    for (&index, data) in &mut tab.pdf_pages {
        let previous = old.get(&index).into_iter().flatten().filter_map(|a| a.image.as_ref());
        let current = tab.page_ann_overlays_map.get(&index).into_iter().flatten().filter_map(|a| a.image.as_ref());
        if previous.eq(current) { continue; }
        let sources: Vec<_> = tab.page_ann_overlays_map.get(&index).into_iter().flatten().filter_map(|a| a.image.clone()).take(32).collect();
        let data = Arc::make_mut(data);
        data.images = images::load(root, &sources, (tab.rotation_deg + data.rotation) % 360);
    }
}

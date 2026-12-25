//! 阅读器只接受页面内定位与明确点击的网页链接。

use crate::dict::{extract_array, extract_box, extract_pdf_string, find_dict_value, parse_refs};
use crate::parser::{ParsedPdf, PdfObject};
use pdfium_render::prelude::*;
use serde::{Deserialize, Serialize};

const MAX_LINKS: usize = 4096;

/// 当前页的原始边界、固有旋转和链接区域。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PageLinks {
    /// 未旋转的 PDF 坐标边界。
    pub bounds: [f64; 4],
    /// PDF 页自带的顺时针角度。
    pub rotation: u16,
    /// 当前页的可交互区域。
    pub links: Vec<PageLink>,
}

/// PDF 链接与目标。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PageLink {
    /// 原始页面上的矩形。
    pub rect: [f64; 4],
    /// 允许的目标。
    pub target: LinkTarget,
}

/// 链接处理只返回数据。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum LinkTarget {
    /// 零基页码和可选的页内坐标。
    Page(usize, [Option<f64>; 2]),
    /// 绝对 HTTP 或 HTTPS 地址。
    Web(String),
}

/// 限制网页协议、主机和危险字符。
pub fn safe_web_url(uri: &str) -> bool {
    if uri.len() > 8192 || uri.chars().any(|c| c.is_whitespace() || c.is_control() || "\\\"'`<>".contains(c)) {
        return false;
    }
    let Some((scheme, rest)) = uri.split_once("://") else { return false };
    if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") { return false; }
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let (host, port) = host.rsplit_once(':').map_or((host, None), |(h, p)| (h, Some(p)));
    if port.is_some_and(|p| p.parse::<u16>().is_err()) || host.len() > 253 { return false; }
    host.split('.').all(|label| {
        !label.is_empty() && label.len() <= 63 && !label.starts_with('-') && !label.ends_with('-')
            && label.chars().all(|c| c.is_alphanumeric() || c == '-')
    })
}

/// 丢弃空区域及无效目标。
fn validated(rect: [f64; 4], target: LinkTarget, total: usize) -> Option<PageLink> {
    let [x, y, a, b] = rect;
    if !rect.iter().all(|v| v.is_finite()) || x == a || y == b { return None; }
    match &target {
        LinkTarget::Page(page, xy) if *page < total && xy.iter().flatten().all(|v| v.is_finite()) => (),
        LinkTarget::Web(uri) if safe_web_url(uri) => (),
        _ => return None,
    }
    Some(PageLink { rect: [x.min(a), y.min(b), x.max(a), y.max(b)], target })
}

/// 转换 PDFium 页面原始坐标。
fn bounds(rect: PdfRect) -> [f64; 4] {
    [rect.left(), rect.bottom(), rect.right(), rect.top()].map(|n| f64::from(n.value))
}

/// 读取页内目的地和可选定位点。
fn destination(dest: &PdfDestination<'_>) -> Option<LinkTarget> {
    use PdfDestinationViewSettings::*;
    let page = usize::try_from(dest.page_index().ok()?).ok()?;
    let (x, y) = match dest.view_settings().unwrap_or(Unknown) {
        SpecificCoordinatesAndZoom(x, y, _) => (x, y),
        FitPageHorizontallyToWindow(y) | FitBoundsHorizontallyToWindow(y) => (None, y),
        FitPageVerticallyToWindow(x) | FitBoundsVerticallyToWindow(x) => (x, None),
        FitPageToRectangle(r) => (Some(r.left()), Some(r.top())),
        _ => (None, None),
    };
    Some(LinkTarget::Page(page, [x, y].map(|v| v.map(|n| f64::from(n.value)))))
}

/// 只读取本地跳转和网页动作。
fn target(link: &PdfLink<'_>) -> Option<LinkTarget> {
    let Some(action) = link.action() else { return destination(&link.destination()?) };
    if let Some(uri) = action.as_uri_action() { return Some(LinkTarget::Web(uri.uri().ok()?)); }
    destination(&action.as_local_destination_action()?.destination().ok()?)
}

/// 获取原始裁剪框和页内旋转。
pub(crate) fn page_geometry(page: &PdfPage<'_>) -> ([f64; 4], u16) {
    let rotation = page.rotation().map_or(0, |r| r.as_degrees() as u16);
    let bounds = page.boundaries().bounding().map(|b| bounds(b.bounds)).unwrap_or_else(|_| {
        let (w, h) = (f64::from(page.width().value), f64::from(page.height().value));
        if rotation % 180 == 90 { [0., 0., h, w] } else { [0., 0., w, h] }
    });
    (bounds, rotation)
}

/// 使用 PDFium 解析命名目标和裁剪框。
pub(crate) fn native(page: &PdfPage<'_>, total: usize) -> PageLinks {
    let (bounds, rotation) = page_geometry(page);
    let links = page.links().iter().take(MAX_LINKS).filter_map(|link| {
        validated(self::bounds(link.rect().ok()?), target(&link)?, total)
    }).collect();
    PageLinks { bounds, rotation, links }
}

/// 降级后端只接受显式的页面引用。
pub(crate) fn builtin(doc: &ParsedPdf, index: usize) -> Option<PageLinks> {
    let page = doc.pages.get(index)?;
    let dict = &doc.objects.get(&page.obj_num)?.dict;
    let refs = extract_array(dict, "/Annots").map(parse_refs).unwrap_or_default();
    let links = refs.into_iter().take(MAX_LINKS).filter_map(|id| {
        let annotation = &doc.objects.get(&id)?.dict;
        if name(annotation, "/Subtype")? != "Link" { return None; }
        let rect = extract_box(annotation, "/Rect")?;
        validated(rect, builtin_target(doc, annotation)?, doc.pages.len())
    }).collect();
    Some(PageLinks { bounds: page.info.bounds, rotation: page.info.rotate, links })
}

/// 读取字典名称，保留精确类型匹配。
fn name<'a>(dict: &'a str, key: &str) -> Option<&'a str> {
    let rest = find_dict_value(dict, key)?.trim_start().strip_prefix('/')?;
    let end = rest.find(|c: char| c.is_ascii_whitespace() || "/[]<>()".contains(c)).unwrap_or(rest.len());
    Some(&rest[..end])
}

/// 解析直接动作或独立动作对象。
fn builtin_target(doc: &ParsedPdf, dict: &str) -> Option<LinkTarget> {
    let Some(action) = find_dict_value(dict, "/A") else {
        return explicit_destination(doc, extract_array(dict, "/Dest")?);
    };
    let action = action.trim_start();
    let action = if action.starts_with("<<") { action } else { &referenced(doc, action)?.dict };
    match name(action, "/S")? {
        "URI" => {
            let (_, next) = action.split_once("/URI")?;
            let value = if next.trim_start().starts_with(['(', '<']) { action } else { next };
            Some(LinkTarget::Web(extract_pdf_string(value, "/URI")?))
        }
        "GoTo" => explicit_destination(doc, extract_array(action, "/D")?),
        _ => None,
    }
}

/// 仅接受紧跟键名的间接引用。
fn referenced<'a>(doc: &'a ParsedPdf, value: &str) -> Option<&'a PdfObject> {
    let mut parts = value.split_whitespace();
    let id = parts.next()?.parse().ok()?;
    if parts.next()? != "0" || parts.next()? != "R" { return None; }
    doc.objects.get(&id)
}

/// 提取常见 XYZ 和适配模式的坐标。
fn explicit_destination(doc: &ParsedPdf, value: &str) -> Option<LinkTarget> {
    let mut parts = value.split_whitespace();
    let id = parts.next()?.parse::<u32>().ok()?;
    if parts.next()? != "0" || parts.next()? != "R" { return None; }
    let page = doc.pages.iter().position(|p| p.obj_num == id)?;
    let mode = parts.next()?;
    let mut number = || parts.next()?.parse().ok();
    let xy = match mode {
        "/XYZ" => [number(), number()],
        "/FitH" | "/FitBH" => [None, number()],
        "/FitV" | "/FitBV" => [number(), None],
        "/FitR" => { let left = number(); number(); number(); [left, number()] }
        "/Fit" | "/FitB" => [None, None],
        _ => return None,
    };
    Some(LinkTarget::Page(page, xy))
}

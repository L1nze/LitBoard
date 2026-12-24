//! 仅将已授权的指定 PDF 实体页渲染到内存。

use crate::error::AgentError;
use crate::messages::MessageMedia;
use crate::session_store::SessionStore;
use crate::session_tools::reference_attachment;
use crate::tools::{ReadResult, ReadView, ToolRegistry, approve_image};
use base64::{Engine, engine::general_purpose::STANDARD};
use litboard_net::CancelToken;
use litboard_protocol::{PaperSnapshot, WorkspaceSnapshot};
use litboard_reader_core::{ReaderDocument, RenderOptions};
use litboard_reader_pdf::{PdfDocument, encode_rgba_to_png};
use serde_json::{Value, json};
use std::fs::File;
use std::io::Read;
use std::path::{Component, Path, Prefix};
use std::sync::Arc;

const MAX_EDGE: u32 = 1280;
const MAX_PIXELS: u64 = MAX_EDGE as u64 * MAX_EDGE as u64;
const MAX_PAGES: usize = 4;
const MAX_PDF_BYTES: u64 = 256 * 1024 * 1024;

/// 注册正式库的 PDF 视觉工具。
pub(super) fn register(registry: &mut ToolRegistry, workspace: Arc<WorkspaceSnapshot>) {
    registry.register_paged_read("render_pdf_pages", "视觉阅读正式库 PDF 指定物理页", true, move |args, ctx, view| {
        view.require_vision()?;
        let id = required_string(args, "paperId")?;
        let paper = workspace.papers.iter().find(|p| p.deleted_at.is_none() && p.id.as_str() == id)
            .ok_or_else(|| AgentError::NotFound("未找到正式库文献".into()))?;
        let (attachment, path) = paper_pdf(paper, optional_id(args)?)?;
        approve_image("render_pdf_pages", ctx)?;
        let result = json!({"source":id,"paperId":id,"sessionId":ctx.session_id,"attachmentId":attachment});
        render(path, args, ctx.cancel, view, result)
    });
}

/// 注册当前会话的 PDF 视觉工具。
pub(crate) fn register_session(registry: &mut ToolRegistry, store: SessionStore) {
    registry.register_paged_read("render_session_pdf_pages", "视觉阅读当前会话 PDF 指定物理页", true, move |args, ctx, view| {
        view.require_vision()?;
        let (attachment, path) = reference_attachment(&store, ctx.session_id, args)?;
        approve_image("render_session_pdf_pages", ctx)?;
        let result = json!({"source":attachment.rel_path,"file":attachment.rel_path,
            "sessionId":ctx.session_id,"attachmentId":attachment.id});
        render(&path, args, ctx.cancel, view, result)
    });
}

/// 根据附件身份定位登记的本地 PDF。
fn paper_pdf<'a>(paper: &'a PaperSnapshot, id: Option<&str>) -> Result<(String, &'a Path), AgentError> {
    let is_pdf = |a: &&litboard_protocol::AttachmentSnapshot| a.kind.eq_ignore_ascii_case("pdf")
        || Path::new(&a.path).extension().is_some_and(|ext| ext.eq_ignore_ascii_case("pdf"));
    let primary = paper.attachments.iter().find(is_pdf);
    let legacy_id = format!("att_{}", paper.id.as_str());
    let attachment = match id {
        Some(id) if primary.is_none() && id == legacy_id => None,
        Some(id) => Some(paper.attachments.iter().filter(is_pdf).find(|a| a.id.as_str() == id)
            .ok_or_else(|| AgentError::NotFound("指定 PDF 附件不属于该文献".into()))?),
        None => primary,
    };
    let (attachment, path) = attachment.map_or((legacy_id, paper.pdf_path.as_str()), |a| (a.id.as_str().into(), a.path.as_str()));
    let path = Path::new(path);
    let network = matches!(path.components().next(), Some(Component::Prefix(prefix)) if matches!(prefix.kind(), Prefix::UNC(_, _) | Prefix::VerbatimUNC(_, _) | Prefix::DeviceNS(_)));
    if !path.is_absolute() || network { return Err(AgentError::InvalidInput("该附件没有已登记的本地 PDF 路径".into())); }
    Ok((attachment, path))
}

/// 解析工具的可选附件 ID。
pub(crate) fn optional_id(args: &Value) -> Result<Option<&str>, AgentError> {
    match args.get("attachmentId") {
        None | Some(Value::Null) => Ok(None),
        Some(_) => required_string(args, "attachmentId").map(Some),
    }
}

/// 检查必填字符串参数。
pub(crate) fn required_string<'a>(args: &'a Value, key: &str) -> Result<&'a str, AgentError> {
    args[key].as_str().map(str::trim).filter(|s| !s.is_empty())
        .ok_or_else(|| AgentError::InvalidInput(format!("缺少有效参数 {key}")))
}

/// 逐块读取受限文件且响应取消。
pub(crate) fn read_bounded(path: &Path, max: u64, cancel: &CancelToken) -> Result<Vec<u8>, AgentError> {
    cancel.check()?;
    let acceptable = |meta: &std::fs::Metadata| meta.is_file() && meta.len() <= max;
    let too_large = || AgentError::InvalidInput(format!("附件不是普通文件或超过 {} MiB", max / 1024 / 1024));
    if !acceptable(&path.metadata()?) { return Err(too_large()); }
    let mut file = File::open(path)?;
    if !acceptable(&file.metadata()?) { return Err(too_large()); }
    let mut bytes = Vec::new();
    let mut block = [0; 64 * 1024];
    loop {
        cancel.check()?;
        let read = file.read(&mut block)?;
        if read == 0 { break; }
        if bytes.len() as u64 + read as u64 > max { return Err(too_large()); }
        bytes.extend_from_slice(&block[..read]);
    }
    Ok(bytes)
}

/// 按请求顺序生成尺寸受限的 PNG 和独立回执。
fn render(path: &Path, args: &Value, cancel: &CancelToken, view: &ReadView<'_>, result: Value) -> Result<ReadResult, AgentError> {
    let pages = requested_pages(args)?;
    let bytes = read_bounded(path, MAX_PDF_BYTES, cancel)?;
    if !bytes.starts_with(b"%PDF-") { return Err(AgentError::InvalidInput("目标不是有效 PDF".into())); }
    let doc = PdfDocument::open(&bytes).map_err(|_| AgentError::InvalidInput("无法打开该 PDF".into()))?;
    if doc.missing_pdfium_notice().is_some() { return Err(AgentError::InvalidInput("当前缺少 PDFium，不能渲染真实页面，请使用正文读取".into())); }
    let scale = args["scale"].as_f64().unwrap_or(1.25).clamp(0.5, 2.0);
    render_batch(&doc, pages, scale, view, cancel, result)
}

/// 汇总有界图像和逐页失败回执。
fn render_batch(doc: &PdfDocument, pages: Vec<usize>, scale: f64, view: &ReadView<'_>, cancel: &CancelToken,
    mut result: Value) -> Result<ReadResult, AgentError> {
    let mut remaining = view.image_bytes;
    let (mut media, mut images, mut failures, mut rendered) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for page in pages {
        cancel.check()?;
        if media.len() >= view.image_slots {
            failures.push(json!({"page":page,"error":"本批图像已达到数量上限"}));
            continue;
        }
        match render_page(doc, page, scale, remaining, cancel)? {
            Ok(png) => {
                remaining -= png.bytes.len();
                media.push(image_media("image/png", &image_label(&result, Some(page)), &png.bytes));
                images.push(json!({"page":page,"width":png.width,"height":png.height,"mime":"image/png","byteSize":png.bytes.len()}));
                rendered.push(page);
            }
            Err(error) => failures.push(json!({"page":page,"error":error})),
        }
    }
    cancel.check()?;
    result.as_object_mut().expect("PDF 回执对象").extend(json!({"ok":!media.is_empty(),"pageCount":doc.page_count(),
        "totalPages":doc.page_count(),"renderedCount":media.len(),"renderedPages":rendered,"images":images,"failures":failures})
        .as_object().expect("PDF 结果对象").clone());
    Ok(ReadResult { data: result, media })
}

/// 按物理页验证并保序去重。
fn requested_pages(args: &Value) -> Result<Vec<usize>, AgentError> {
    let invalid = || AgentError::InvalidInput("请提供 1 基物理页码，一次最多 4 页".into());
    let mut pages = Vec::new();
    if let Some(raw) = args.get("pages") {
        let raw = raw.as_array().filter(|p| !p.is_empty() && p.len() <= MAX_PAGES).ok_or_else(invalid)?;
        for value in raw {
            let page = parse_page(value).ok_or_else(invalid)?;
            if !pages.contains(&page) { pages.push(page); }
        }
    } else {
        pages.push(args.get("page").and_then(parse_page).ok_or_else(invalid)?);
    }
    Ok(pages)
}

/// 把 JSON 整数转为有效页码。
fn parse_page(value: &Value) -> Option<usize> {
    usize::try_from(value.as_u64()?).ok().filter(|&page| page > 0)
}

struct RenderedPng { bytes: Vec<u8>, width: u32, height: u32 }

/// 在编码前验证尺寸并报告每页失败。
fn render_page(doc: &PdfDocument, page: usize, scale: f64, remaining: usize, cancel: &CancelToken)
    -> Result<Result<RenderedPng, &'static str>, AgentError> {
    if page > doc.page_count() { return Ok(Err("页码超出文档范围")); }
    if remaining == 0 { return Ok(Err("本批图像已达到大小上限")); }
    let Ok(view) = doc.viewport(page - 1, 1.0, 0) else { return Ok(Err("无法读取页面尺寸")); };
    let edge = view.width.max(view.height);
    if !edge.is_finite() || edge <= 0.0 { return Ok(Err("页面尺寸无效")); }
    let scale = scale.min(f64::from(MAX_EDGE) / edge);
    let options = RenderOptions { scale, requested_pixel_ratio: Some(1.0), max_canvas_pixels: MAX_PIXELS, ..Default::default() };
    let Ok(bitmap) = doc.render_page(page - 1, options) else { return Ok(Err("页面光栅化失败")); };
    cancel.check()?;
    if bitmap.width.max(bitmap.height) > MAX_EDGE { return Ok(Err("页面超出像素上限")); }
    let Ok(png) = encode_rgba_to_png(&bitmap) else { return Ok(Err("PNG 编码失败")); };
    cancel.check()?;
    if png.len() > remaining { return Ok(Err("本批图像已达到大小上限")); }
    Ok(Ok(RenderedPng { bytes: png, width: bitmap.width, height: bitmap.height }))
}

/// 以相邻文字块标识每张图的附件与页码。
pub(crate) fn image_label(source: &Value, page: Option<usize>) -> String {
    let page = page.map_or_else(String::new, |page| format!("，物理页 {page}"));
    format!("工具图像，会话 {}，来源 {}，附件 {}{page}",
        source["sessionId"].as_str().unwrap_or_default(), source["source"].as_str().unwrap_or_default(),
        source["attachmentId"].as_str().unwrap_or_default())
}

/// 只在媒体字段编码图片字节。
pub(crate) fn image_media(mime: &str, label: &str, bytes: &[u8]) -> MessageMedia {
    MessageMedia { mime: mime.into(), data_base64: STANDARD.encode(bytes), label: label.into() }
}

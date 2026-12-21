//! 阅读器外部能力服务：划词翻译、OCR 引擎、阅读进度持久化与旋转/底色位图变换。

#[path = "reader_vlm.rs"]
pub mod vlm;

pub use vlm::{crop_pdf_region_to_png, recognize_formula_vlm, translate_with_settings, translator_provider_label};

use crate::tools_bridge::LoadedReaderDoc;
use cpui::Bitmap;
use litboard_model::{AnnotationSnapshot, PaperSnapshot, WorkspaceSnapshot};
use litboard_ocr::{OcrEngine, OcrError, OcrFulltextPayload};
use litboard_protocol::AnnotationPositionSnapshot;
use litboard_reader_core::{AnnotationKind, AnnotationPosition, PageBitmap, ReaderAnnotation, ReaderDocument, RenderOptions};
use litboard_search::{FulltextEntry, FulltextStore};
use litboard_types::PaperId;
use litboard_ui::PaperAnnotationView;
use litboard_ui::reader_types::{ReaderAnnotOverlay, ReaderPaperTheme};
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;

/// 持久化到 `litboard.sqlite` `settings` 表的单篇阅读进度记录（`readpos:<paper_id>`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedReadPos {
    /// 0 基页码索引。
    pub page: usize,
    /// 缩放百分比（50–250）。
    pub zoom: u16,
    /// 最后更新时间（Unix 毫秒）。
    pub updated_at: i64,
}

/// 生成文献对应的 `readpos:<paper_id>` 键名。
pub fn readpos_key(paper_id: &PaperId) -> String { format!("readpos:{}", paper_id.as_str()) }

/// 读取指定文献的阅读进度（优先从 `<library_dir>/litboard.sqlite` `settings` 表读取）。
pub fn load_readpos(library_dir: Option<&Path>, fallback: &HashMap<String, SavedReadPos>, paper_id: &PaperId) -> Option<SavedReadPos> {
    let key = readpos_key(paper_id);
    if let Some(dir) = library_dir {
        let sqlite = dir.join("litboard.sqlite");
        if sqlite.is_file() && let Ok(conn) = Connection::open(&sqlite) {
            let raw: Option<String> = conn.query_row("SELECT value FROM settings WHERE key = ?1", [&key], |r| r.get(0)).ok();
            if let Some(json) = raw && let Ok(parsed) = serde_json::from_str::<SavedReadPos>(&json) { return Some(parsed); }
        }
    }
    fallback.get(&key).cloned()
}

/// 持久化指定文献的阅读进度到 `litboard.sqlite` `settings` 表（并同步内存回退表）。
pub fn save_readpos(library_dir: Option<&Path>, fallback: &mut HashMap<String, SavedReadPos>, paper_id: &PaperId, page: usize, zoom: u16, updated_at: i64) {
    let key = readpos_key(paper_id);
    let entry = SavedReadPos { page, zoom: zoom.clamp(50, 300), updated_at };
    fallback.insert(key.clone(), entry.clone());
    let Some(dir) = library_dir else { return };
    if let Ok(conn) = Connection::open(dir.join("litboard.sqlite")) && let Ok(json) = serde_json::to_string(&entry) {
        let _ = conn.execute("CREATE TABLE IF NOT EXISTS settings(key TEXT PRIMARY KEY, value TEXT NOT NULL)", []);
        let _ = conn.execute("INSERT INTO settings(key, value) VALUES(?1, ?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value", params![key, json]);
    }
}

/// 检测 PDF 前 3 页是否均缺少有效文本层（字符数 < 12），判定为疑似扫描件。
pub fn detect_scanned_no_text(doc: &LoadedReaderDoc) -> bool {
    let LoadedReaderDoc::Pdf(pdf, _) = doc else { return false };
    let count = pdf.page_count();
    count > 0 && (0..count.min(3)).all(|i| pdf.page_plain_text(i).map(|t| t.trim().chars().count() < 12).unwrap_or(true))
}

/// 划词翻译请求载荷（支持免费接口与 API Key 接口）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TranslateRequest {
    /// 待翻译源文本。
    pub text: String,
    /// 目标语言代码（如 `zh-CN` / `en`）。
    pub target_lang: String,
    /// 可选 API Key（留空则走免费翻译接口）。
    pub api_key: String,
}

/// 可注入测试替身的纯 Rust 翻译客户端抽象。
pub trait TranslateClient: Send + Sync {
    /// 标识是否为默认 `UreqTranslateClient`。
    fn is_default_ureq(&self) -> bool { false }
    /// 执行文本翻译并返回译文或中文错误说明。
    fn translate(&self, req: &TranslateRequest) -> Result<String, String>;
}

/// 基于 `ureq` 的默认纯 Rust 翻译客户端（支持免费接口与 API Key 接口）。
#[derive(Debug, Default)]
pub struct UreqTranslateClient {
    /// 可选覆盖 API Key 模式的端点地址。
    pub api_endpoint: Option<String>,
}

impl TranslateClient for UreqTranslateClient {
    fn is_default_ureq(&self) -> bool { self.api_endpoint.is_none() }
    fn translate(&self, req: &TranslateRequest) -> Result<String, String> {
        let text = req.text.trim();
        if text.is_empty() { return Err("待翻译文本为空".into()); }
        let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(6)).build();
        if !req.api_key.trim().is_empty() {
            let url = self.api_endpoint.as_deref().unwrap_or("https://api.openai.com/v1/chat/completions");
            return call_api_key_translate(&agent, url, text, &req.target_lang, req.api_key.trim());
        }
        call_free_translate(&agent, text, &req.target_lang)
    }
}

/// 通过 `ureq` 调用免费 MyMemory 接口完成划词翻译。
fn call_free_translate(agent: &ureq::Agent, text: &str, target_lang: &str) -> Result<String, String> {
    let pair = if target_lang.starts_with("en") { "zh-CN|en" } else { "en|zh-CN" };
    let resp = agent.get("https://api.mymemory.translated.net/get").query("q", text).query("langpair", pair)
        .call().map_err(|e| format!("免费翻译请求失败：{e}"))?;
    let body: Value = resp.into_json().map_err(|e| format!("译文 JSON 解析失败：{e}"))?;
    body.pointer("/responseData/translatedText").and_then(Value::as_str).map(str::trim)
        .filter(|s| !s.is_empty()).map(str::to_owned).ok_or_else(|| "免费翻译接口未返回有效译文".into())
}

/// 通过 `ureq` 使用 API Key 调用兼容翻译/LLM 接口。
fn call_api_key_translate(agent: &ureq::Agent, url: &str, text: &str, target_lang: &str, api_key: &str) -> Result<String, String> {
    let payload = serde_json::json!({
        "model": "gpt-4o-mini",
        "messages": [
            {"role": "system", "content": format!("Translate concisely into {target_lang}. Return translation only.")},
            {"role": "user", "content": text}
        ]
    });
    let resp = agent.post(url).set("Authorization", &format!("Bearer {api_key}"))
        .send_json(payload).map_err(|e| format!("API 翻译请求失败：{e}"))?;
    let body: Value = resp.into_json().map_err(|e| format!("API 译文解析失败：{e}"))?;
    body.pointer("/choices/0/message/content").and_then(Value::as_str).map(str::trim)
        .filter(|s| !s.is_empty()).map(str::to_owned).ok_or_else(|| "API 翻译接口未返回内容".into())
}

/// 默认纯 Rust 本地 OCR 回退引擎。
#[derive(Debug, Default)]
pub struct FallbackOcrEngine;

impl OcrEngine for FallbackOcrEngine {
    fn predict_page(&self, bitmap: &PageBitmap) -> Result<String, OcrError> {
        let dark = bitmap.rgba.as_chunks::<4>().0.iter().filter(|p| p[0] < 220 || p[1] < 220 || p[2] < 220).count();
        Ok(format!("[OCR {}×{} 像素 · 墨迹像素 {}]", bitmap.width, bitmap.height, dark))
    }
}

/// 将 `litboard-ocr` 产出的 `OcrFulltextPayload` 写入 `FulltextStore` 并返回索引页数。
pub fn write_ocr_payload_to_store(store: &FulltextStore, payload: &OcrFulltextPayload, updated_at: i64) -> Result<usize, OcrError> {
    let entry = FulltextEntry {
        paper_id: payload.identity.paper_id.as_str().to_owned(), attachment_id: payload.identity.attachment_id.as_str().to_owned(),
        fingerprint: payload.identity.fingerprint.clone(), method: payload.method.clone(), pages: payload.pages.clone(), updated_at,
    };
    store.put(&entry).map_err(|e| OcrError::Writeback(e.to_string()))
}

/// 构造待落盘的领域批注快照（优先保存 PDFium 真实划词多行矩形坐标）。
#[allow(clippy::too_many_arguments)]
pub(crate) fn build_annotation_snapshot(
    paper: &PaperSnapshot, page_index: usize, kind: &str, color_hex: u32,
    text: &str, comment: &str, rects: Vec<[f64; 4]>, now: i64, seq: u64,
) -> AnnotationSnapshot {
    let att_id = paper.attachments.first().map(|a| a.id.as_str().to_owned()).unwrap_or_else(|| format!("att_{}", paper.id.as_str()));
    let norm_kind = match kind { "underline" | "note" => kind, _ => "highlight" };
    let final_rects = if rects.is_empty() { vec![[72.0, 120.0, 480.0, 140.0]] } else { rects };
    AnnotationSnapshot {
        id: format!("ann_{now}_{seq}"), attachment_id: att_id, source_library_id: None,
        zotero_key: None, kind: norm_kind.to_owned(), color: format!("#{color_hex:06x}"),
        text: text.to_owned(), comment: comment.trim().to_owned(),
        position: AnnotationPositionSnapshot { page_index: Some(page_index as i64), rects: final_rects, cfi: None, text_anchor: None, points: None },
        tags: Vec::new(), image_path: None, cloud_name: None, cloud_hash: None,
        cloud_size: None, source_status: None, created_at: now, updated_at: now,
    }
}

/// 将领域批注转换为 `litboard-reader-pdf` 写回契约结构。
pub(crate) fn to_reader_annotation(a: &AnnotationSnapshot) -> ReaderAnnotation {
    let kind = match a.kind.as_str() { "underline" => AnnotationKind::Underline, "note" => AnnotationKind::Note, _ => AnnotationKind::Highlight };
    ReaderAnnotation {
        id: a.id.clone(), kind, color: a.color.clone(), attachment_id: a.attachment_id.clone(),
        tags: a.tags.clone(), text: a.text.clone(), comment: a.comment.clone(),
        position: AnnotationPosition {
            page_index: a.position.page_index.and_then(|i| usize::try_from(i).ok()),
            rects: a.position.rects.clone(), cfi: a.position.cfi.clone(), text_anchor: None, points: a.position.points.clone(),
        },
        created_at: a.created_at, updated_at: a.updated_at, image_path: a.image_path.clone(),
        source_library_id: a.source_library_id.clone(), zotero_key: None, source_status: a.source_status.clone(),
    }
}

/// 投影指定文献的全部批注供阅读器工作台展示。
pub(crate) fn project_annotations_for_paper(ws: &WorkspaceSnapshot, paper_id: &PaperId) -> Vec<PaperAnnotationView> {
    ws.papers.iter().find(|p| &p.id == paper_id).map(project_paper_annotations).unwrap_or_default()
}

/// 投影单篇文献在指定 0 基页上的批注叠加绘制矩形列表。
pub(crate) fn project_page_ann_overlays(paper: &PaperSnapshot, page_index: usize) -> Vec<ReaderAnnotOverlay> {
    paper.pdf_annotations.iter().filter(|a| a.position.page_index == Some(page_index as i64) && !a.position.rects.is_empty())
        .map(|a| ReaderAnnotOverlay { kind: a.kind.clone(), color_hex: u32::from_str_radix(a.color.trim().trim_start_matches('#'), 16).unwrap_or(0xffd400), rects: a.position.rects.clone() }).collect()
}

/// 按页号分组投影单篇文献全部批注叠加几何（供连续多页滚动画布直接绘制）。
pub(crate) fn project_all_page_ann_overlays(paper: &PaperSnapshot) -> std::collections::BTreeMap<usize, Vec<ReaderAnnotOverlay>> {
    let mut map: std::collections::BTreeMap<usize, Vec<ReaderAnnotOverlay>> = std::collections::BTreeMap::new();
    for a in &paper.pdf_annotations {
        if let Some(p) = a.position.page_index.and_then(|i| usize::try_from(i).ok()) && !a.position.rects.is_empty() {
            map.entry(p).or_default().push(ReaderAnnotOverlay { kind: a.kind.clone(), color_hex: u32::from_str_radix(a.color.trim().trim_start_matches('#'), 16).unwrap_or(0xffd400), rects: a.position.rects.clone() });
        }
    }
    map
}

/// 将光栅化页位图写入 LRU 缓存并淘汰超出上限（默认 8 页）的最旧离屏页。
pub(crate) fn lru_put_page_bitmap(bitmaps: &mut std::collections::BTreeMap<usize, Bitmap>, lru: &mut Vec<usize>, page: usize, bmp: Bitmap, max_pages: usize) {
    bitmaps.insert(page, bmp);
    if let Some(pos) = lru.iter().position(|&p| p == page) { lru.remove(pos); }
    lru.push(page);
    while bitmaps.len() > max_pages && !lru.is_empty() {
        let victim = lru.remove(0);
        if victim != page { bitmaps.remove(&victim); }
    }
}

/// 投影单篇文献上的全部批注条目。
pub(crate) fn project_paper_annotations(p: &PaperSnapshot) -> Vec<PaperAnnotationView> {
    p.pdf_annotations.iter().map(|a| PaperAnnotationView {
        id: a.id.clone(), kind: a.kind.clone(), color_hex: u32::from_str_radix(a.color.trim().trim_start_matches('#'), 16).unwrap_or(0xffd400),
        page_label: a.position.page_index.map(|i| format!("第 {} 页", i + 1)).unwrap_or_else(|| "EPUB".into()), text: a.text.clone(), comment: a.comment.clone(),
    }).collect()
}

/// 纯安全 Rust 顺时针旋转 RGBA8 位图（0° / 90° / 180° / 270°）。
pub fn rotate_rgba(rgba: &[u8], w: u32, h: u32, deg: u16) -> (u32, u32, Vec<u8>) {
    let ((wu, hu), angle) = ((w as usize, h as usize), deg % 360);
    if angle == 0 || wu == 0 || hu == 0 || rgba.len() < wu * hu * 4 { return (w, h, rgba.to_vec()); }
    let (ow, oh) = if angle == 90 || angle == 270 { (hu, wu) } else { (wu, hu) };
    let mut out = vec![0u8; ow * oh * 4];
    for y in 0..hu {
        for x in 0..wu {
            let (nx, ny) = match angle { 90 => (hu - 1 - y, x), 180 => (wu - 1 - x, hu - 1 - y), 270 => (y, wu - 1 - x), _ => (x, y) };
            let (s, d) = ((y * wu + x) * 4, (ny * ow + nx) * 4);
            out[d..d + 4].copy_from_slice(&rgba[s..s + 4]);
        }
    }
    (ow as u32, oh as u32, out)
}

/// 对 RGBA8 页面像素施加护眼羊皮纸或夜间柔和反相滤镜。
pub fn apply_paper_theme_rgba(rgba: &mut [u8], theme: ReaderPaperTheme) {
    match theme {
        ReaderPaperTheme::Original => {}
        ReaderPaperTheme::Sepia => for px in rgba.as_chunks_mut::<4>().0 { (px[0], px[1], px[2]) = (((u16::from(px[0]) * 246) / 255) as u8, ((u16::from(px[1]) * 236) / 255) as u8, ((u16::from(px[2]) * 210) / 255) as u8); },
        ReaderPaperTheme::NightInvert => for px in rgba.as_chunks_mut::<4>().0 { (px[0], px[1], px[2]) = (30 + ((u16::from(255 - px[0]) * 196) / 255) as u8, 32 + ((u16::from(255 - px[1]) * 196) / 255) as u8, 38 + ((u16::from(255 - px[2]) * 194) / 255) as u8); },
    }
}

/// 计算贴合当前阅读视口宽度的缩放百分比（对齐 PDF.js 96/72 CSS 基准，范围 50%–300%）。
pub fn compute_fit_width_zoom(viewport_w_px: u16, page_bounds: [f64; 4], spread_two_page: bool) -> u16 {
    if viewport_w_px < 200 { return 125; }
    let base_css_w = (page_bounds[2] - page_bounds[0]).clamp(320.0, 1000.0) * (96.0 / 72.0);
    let vp = f64::from(viewport_w_px);
    let avail = if spread_two_page { ((vp - 64.0) * 0.5).max(240.0) } else { (vp - 40.0).max(240.0) };
    ((avail / base_css_w) * 100.0).round().clamp(50.0, 300.0) as u16
}

/// 按缩放、显示器 DPR、旋转角度与阅读底色渲染并转换指定页为 `cpui::Bitmap`（1:1 原生 HiDPI 像素）。
pub fn render_doc_styled_bitmap_dpr(doc: &LoadedReaderDoc, page_index: usize, zoom_pct: u16, dpr_x100: u16, rotation_deg: u16, theme: ReaderPaperTheme) -> Option<Bitmap> {
    let raw = render_doc_raw_bitmap_dpr(doc, page_index, zoom_pct, dpr_x100).ok()?;
    if rotation_deg.is_multiple_of(360) && theme == ReaderPaperTheme::Original { return Bitmap::from_rgba(raw.width, raw.height, raw.rgba); }
    let (ow, oh, mut pixels) = rotate_rgba(&raw.rgba, raw.width, raw.height, rotation_deg);
    apply_paper_theme_rgba(&mut pixels, theme);
    Bitmap::from_rgba(ow, oh, pixels)
}

/// 按默认 1.5x HiDPI 渲染并转换指定页为 `cpui::Bitmap`（兼容旧调用方）。
pub fn render_doc_styled_bitmap(doc: &LoadedReaderDoc, page_index: usize, zoom_pct: u16, rotation_deg: u16, theme: ReaderPaperTheme) -> Option<Bitmap> { render_doc_styled_bitmap_dpr(doc, page_index, zoom_pct, 150, rotation_deg, theme) }

/// 光栅化 PDF 指定页并转换为 `cpui::Bitmap`（默认 0° 原色 1.5x HiDPI）。
pub fn render_doc_cpui_bitmap(doc: &LoadedReaderDoc, page_index: usize, zoom_pct: u16) -> Option<Bitmap> { render_doc_styled_bitmap_dpr(doc, page_index, zoom_pct, 150, 0, ReaderPaperTheme::Original) }

/// 按指定缩放与显示器倍率（×100）光栅化 PDF 页（96/72 CSS 基准，1:1 物理像素清晰无模糊）。
pub fn render_doc_raw_bitmap_dpr(doc: &LoadedReaderDoc, page_index: usize, zoom_pct: u16, dpr_x100: u16) -> Result<PageBitmap, OcrError> {
    match doc {
        LoadedReaderDoc::Pdf(pdf, _) => {
            let scale = (f64::from(zoom_pct.clamp(50, 300)) / 100.0) * (96.0 / 72.0);
            let dpr = (f64::from(dpr_x100.clamp(100, 250)) / 100.0).max(1.0);
            pdf.render_page(page_index, RenderOptions { scale, device_pixel_ratio: dpr, max_canvas_pixels: 10_000_000, ..RenderOptions::default() }).map_err(|e| OcrError::Engine(e.to_string()))
        }
        LoadedReaderDoc::Epub(_) => PageBitmap::new(64, 64, vec![255u8; 64 * 64 * 4], 1.0, 0).map_err(|e| OcrError::Engine(e.to_string())),
    }
}

/// 光栅化 PDF 指定页为 `litboard_reader_core::PageBitmap`（供 OCR 与 VLM 裁剪复用）。
pub fn render_doc_raw_bitmap(doc: &LoadedReaderDoc, page_index: usize, zoom_pct: u16) -> Result<PageBitmap, OcrError> { render_doc_raw_bitmap_dpr(doc, page_index, zoom_pct, 150) }

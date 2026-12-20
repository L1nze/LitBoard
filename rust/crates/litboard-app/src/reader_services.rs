//! 阅读器外部能力服务：纯 Rust `ureq` 翻译客户端（可注入 Mock）、OCR 引擎与 PDF 位图渲染桥接。

#[path = "reader_vlm.rs"]
pub mod vlm;

pub use vlm::{
    crop_pdf_region_to_png, recognize_formula_vlm, translate_with_settings,
    translator_provider_label,
};

use crate::tools_bridge::LoadedReaderDoc;
use cpui::Bitmap;
use litboard_model::{AnnotationSnapshot, PaperSnapshot, WorkspaceSnapshot};
use litboard_ocr::{OcrEngine, OcrError, OcrFulltextPayload};
use litboard_protocol::AnnotationPositionSnapshot;
use litboard_reader_core::{
    AnnotationKind, AnnotationPosition, PageBitmap, ReaderAnnotation, ReaderDocument, RenderOptions,
};
use litboard_search::{FulltextEntry, FulltextStore};
use litboard_types::PaperId;
use litboard_ui::PaperAnnotationView;
use litboard_ui::reader_types::ReaderAnnotOverlay;
use serde_json::Value;
use std::time::Duration;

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
    /// 标识是否为默认 `UreqTranslateClient`（用于区分测试注入的自定义桩与设置中心默认链路）。
    fn is_default_ureq(&self) -> bool {
        false
    }

    /// 执行文本翻译并返回译文或中文错误说明。
    fn translate(&self, req: &TranslateRequest) -> Result<String, String>;
}

/// 基于 `ureq` 的默认纯 Rust 翻译客户端（支持免费接口与 API Key 接口）。
#[derive(Debug, Default)]
pub struct UreqTranslateClient {
    /// 可选覆盖 API Key 模式的端点地址（默认 OpenAI 兼容接口）。
    pub api_endpoint: Option<String>,
}

impl TranslateClient for UreqTranslateClient {
    fn is_default_ureq(&self) -> bool {
        self.api_endpoint.is_none()
    }

    fn translate(&self, req: &TranslateRequest) -> Result<String, String> {
        let text = req.text.trim();
        if text.is_empty() {
            return Err("待翻译文本为空".into());
        }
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
    let resp = agent
        .get("https://api.mymemory.translated.net/get")
        .query("q", text)
        .query("langpair", pair)
        .call()
        .map_err(|e| format!("免费翻译请求失败：{e}"))?;
    let body: Value = resp.into_json().map_err(|e| format!("译文 JSON 解析失败：{e}"))?;
    body.pointer("/responseData/translatedText")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .ok_or_else(|| "免费翻译接口未返回有效译文".into())
}

/// 通过 `ureq` 使用 API Key 调用兼容翻译/LLM 接口。
fn call_api_key_translate(
    agent: &ureq::Agent,
    url: &str,
    text: &str,
    target_lang: &str,
    api_key: &str,
) -> Result<String, String> {
    let payload = serde_json::json!({
        "model": "gpt-4o-mini",
        "messages": [
            {"role": "system", "content": format!("Translate concisely into {target_lang}. Return translation only.")},
            {"role": "user", "content": text}
        ]
    });
    let resp = agent
        .post(url)
        .set("Authorization", &format!("Bearer {api_key}"))
        .send_json(payload)
        .map_err(|e| format!("API 翻译请求失败：{e}"))?;
    let body: Value = resp.into_json().map_err(|e| format!("API 译文解析失败：{e}"))?;
    body.pointer("/choices/0/message/content")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .ok_or_else(|| "API 翻译接口未返回内容".into())
}

/// 默认纯 Rust 本地 OCR 回退引擎（离线保底提取，真实部署或测试可通过 `set_ocr_engine` 注入）。
#[derive(Debug, Default)]
pub struct FallbackOcrEngine;

impl OcrEngine for FallbackOcrEngine {
    fn predict_page(&self, bitmap: &PageBitmap) -> Result<String, OcrError> {
        let dark_pixels = bitmap
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|px| px[0] < 220 || px[1] < 220 || px[2] < 220)
            .count();
        Ok(format!("[OCR {}×{} 像素 · 墨迹像素 {}]", bitmap.width, bitmap.height, dark_pixels))
    }
}

/// 将 `litboard-ocr` 产出的 `OcrFulltextPayload` 写入 `FulltextStore` 并返回索引页数。
pub fn write_ocr_payload_to_store(
    store: &FulltextStore,
    payload: &OcrFulltextPayload,
    updated_at: i64,
) -> Result<usize, OcrError> {
    let entry = FulltextEntry {
        paper_id: payload.identity.paper_id.as_str().to_owned(),
        attachment_id: payload.identity.attachment_id.as_str().to_owned(),
        fingerprint: payload.identity.fingerprint.clone(),
        method: payload.method.clone(),
        pages: payload.pages.clone(),
        updated_at,
    };
    store.put(&entry).map_err(|e| OcrError::Writeback(e.to_string()))
}

/// 构造待落盘的领域批注快照（优先保存 PDFium 真实划词多行矩形坐标）。
#[allow(clippy::too_many_arguments)]
pub(crate) fn build_annotation_snapshot(
    paper: &PaperSnapshot,
    page_index: usize,
    kind: &str,
    color_hex: u32,
    text: &str,
    comment: &str,
    rects: Vec<[f64; 4]>,
    now: i64,
    seq: u64,
) -> AnnotationSnapshot {
    let att_id = paper.attachments.first().map(|a| a.id.as_str().to_owned())
        .unwrap_or_else(|| format!("att_{}", paper.id.as_str()));
    let norm_kind = match kind { "underline" | "note" => kind, _ => "highlight" };
    let final_rects = if rects.is_empty() { vec![[72.0, 120.0, 480.0, 140.0]] } else { rects };
    AnnotationSnapshot {
        id: format!("ann_{now}_{seq}"), attachment_id: att_id, source_library_id: None,
        zotero_key: None, kind: norm_kind.to_owned(), color: format!("#{color_hex:06x}"),
        text: text.to_owned(), comment: comment.trim().to_owned(),
        position: AnnotationPositionSnapshot {
            page_index: Some(page_index as i64), rects: final_rects,
            cfi: None, text_anchor: None, points: None,
        },
        tags: Vec::new(), image_path: None, cloud_name: None, cloud_hash: None,
        cloud_size: None, source_status: None, created_at: now, updated_at: now,
    }
}

/// 将领域批注转换为 `litboard-reader-pdf` 写回契约结构。
pub(crate) fn to_reader_annotation(a: &AnnotationSnapshot) -> ReaderAnnotation {
    let kind = match a.kind.as_str() {
        "underline" => AnnotationKind::Underline,
        "note" => AnnotationKind::Note,
        _ => AnnotationKind::Highlight,
    };
    ReaderAnnotation {
        id: a.id.clone(), kind, color: a.color.clone(), attachment_id: a.attachment_id.clone(),
        tags: a.tags.clone(), text: a.text.clone(), comment: a.comment.clone(),
        position: AnnotationPosition {
            page_index: a.position.page_index.and_then(|i| usize::try_from(i).ok()),
            rects: a.position.rects.clone(), cfi: a.position.cfi.clone(),
            text_anchor: None, points: a.position.points.clone(),
        },
        created_at: a.created_at, updated_at: a.updated_at,
        image_path: a.image_path.clone(), source_library_id: a.source_library_id.clone(),
        zotero_key: None, source_status: a.source_status.clone(),
    }
}

/// 投影指定文献的全部批注供阅读器工作台展示。
pub(crate) fn project_annotations_for_paper(
    ws: &WorkspaceSnapshot,
    paper_id: &PaperId,
) -> Vec<PaperAnnotationView> {
    let Some(p) = ws.papers.iter().find(|p| &p.id == paper_id) else { return Vec::new() };
    project_paper_annotations(p)
}

/// 投影单篇文献在指定 0 基页上的批注叠加绘制矩形列表。
pub(crate) fn project_page_ann_overlays(paper: &PaperSnapshot, page_index: usize) -> Vec<ReaderAnnotOverlay> {
    paper.pdf_annotations.iter()
        .filter(|a| a.position.page_index == Some(page_index as i64) && !a.position.rects.is_empty())
        .map(|a| {
            let hex = u32::from_str_radix(a.color.trim().trim_start_matches('#'), 16).unwrap_or(0xffd400);
            ReaderAnnotOverlay { kind: a.kind.clone(), color_hex: hex, rects: a.position.rects.clone() }
        })
        .collect()
}

/// 投影单篇文献上的全部批注条目。
pub(crate) fn project_paper_annotations(p: &PaperSnapshot) -> Vec<PaperAnnotationView> {
    p.pdf_annotations.iter().map(|a| {
        let hex = u32::from_str_radix(a.color.trim().trim_start_matches('#'), 16).unwrap_or(0xffd400);
        PaperAnnotationView {
            id: a.id.clone(), kind: a.kind.clone(), color_hex: hex,
            page_label: a.position.page_index.map(|i| format!("第 {} 页", i + 1)).unwrap_or_else(|| "EPUB".into()),
            text: a.text.clone(), comment: a.comment.clone(),
        }
    }).collect()
}

/// 光栅化 PDF 指定页并转换为 `cpui::Bitmap`（以 1.5× 清晰度光栅供交互式阅读器绘制）。
pub fn render_doc_cpui_bitmap(
    doc: &LoadedReaderDoc,
    page_index: usize,
    zoom_pct: u16,
) -> Option<Bitmap> {
    let raw = render_doc_raw_bitmap(doc, page_index, zoom_pct).ok()?;
    Bitmap::from_rgba(raw.width, raw.height, raw.rgba)
}

/// 光栅化 PDF 指定页为 `litboard_reader_core::PageBitmap`（供 CPUI 与 OCR 共用）。
pub fn render_doc_raw_bitmap(
    doc: &LoadedReaderDoc,
    page_index: usize,
    zoom_pct: u16,
) -> Result<PageBitmap, OcrError> {
    match doc {
        LoadedReaderDoc::Pdf(pdf, _) => {
            let scale = (f64::from(zoom_pct.clamp(50, 250)) / 100.0).max(0.5);
            let opts = RenderOptions { scale, device_pixel_ratio: 1.5, ..RenderOptions::default() };
            pdf.render_page(page_index, opts).map_err(|e| OcrError::Engine(e.to_string()))
        }
        LoadedReaderDoc::Epub(_) => {
            PageBitmap::new(64, 64, vec![255u8; 64 * 64 * 4], 1.0, 0)
                .map_err(|e| OcrError::Engine(e.to_string()))
        }
    }
}

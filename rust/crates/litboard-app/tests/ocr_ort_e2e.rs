//! `litboard-app` ORT + PaddleOCR PP-OCRv5 端到端测试（离线桥接/FTS5 索引 + `#[ignore]` 真实模型实跑）。

#![forbid(unsafe_code)]

use cpui::{App, Context, Offscreen, Ui};
use litboard_app::ocr_ort_bridge::{
    FulltextStoreWriteback, OcrModelDownloadState, OcrOrtBridge, create_default_ocr_engine,
};
use litboard_ocr::{
    HttpModelDownloader, ModelDownloader, OcrAttachmentIdentity, OcrCancelToken, OcrEngine,
    OcrError, OcrIndexWriteback, OcrJobRequest, OcrModelSpec, OcrService, PaddleOrtOcrEngine,
    run_ocr_batch,
};
use litboard_reader_core::PageBitmap;
use litboard_search::{FulltextSearchOptions, FulltextStore};
use litboard_types::{AttachmentId, PaperId};
use litboard_ui::litboard_light_theme;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

fn temp_dir(tag: &str) -> PathBuf {
    let ns = SystemTime::now().duration_since(UNIX_EPOCH).expect("time").as_nanos();
    let dir = std::env::temp_dir().join(format!("litboard-ocr-{tag}-{ns}"));
    std::fs::create_dir_all(&dir).expect("mkdir");
    dir
}

struct OfflineModelDl;
impl ModelDownloader for OfflineModelDl {
    fn download(&self, spec: &OcrModelSpec) -> Result<Vec<u8>, OcrError> {
        Ok(format!("offline-model-{}", spec.file_name).into_bytes())
    }
}

struct StubTextEngine;
impl OcrEngine for StubTextEngine {
    fn predict_page(&self, bitmap: &PageBitmap) -> Result<String, OcrError> {
        Ok(format!("LitBoard 文献看板 Rust 页宽 {}", bitmap.width))
    }
}

/// 离线端到端验证：`OcrOrtBridge` 异步模型补齐、默认引擎工厂、FTS5 回写检索、1 基进度与取消令牌。
#[test]
fn ocr_ort_bridge_offline_download_fts5_writeback_and_cancel() {
    let tmp = temp_dir("bridge");
    let waker = Arc::new(Mutex::new(None));
    let bridge = OcrOrtBridge::new(&tmp, waker);
    assert!(!bridge.data_status().ready);

    bridge.start_model_download_with(Arc::new(OfflineModelDl)).join().unwrap();
    assert!(matches!(bridge.download_state(), OcrModelDownloadState::Ready(st) if st.ready));
    let _default_engine = create_default_ocr_engine(&tmp);

    let store = Arc::new(Mutex::new(FulltextStore::open_in_memory().unwrap()));
    let wb = Arc::new(FulltextStoreWriteback::new(Arc::clone(&store)));
    let identity = OcrAttachmentIdentity::new(
        PaperId::new("p_scan_1").unwrap(),
        AttachmentId::new("att_pdf_1").unwrap(),
        "sha256_scan",
    );
    let svc = OcrService::new(&tmp);
    let progress = Arc::new(Mutex::new(Vec::new()));
    let p_ref = Arc::clone(&progress);
    let handle = svc
        .spawn_ocr_pages(
            OcrJobRequest {
                identity,
                page_indexes: vec![0, 1],
                total_document_pages: 2,
                existing_pages: vec![String::new(); 2],
            },
            Arc::new(StubTextEngine),
            |idx| {
                let w = 120 + idx as u32 * 10;
                PageBitmap::new(w, 60, vec![255; (w as usize) * 60 * 4], 1.0, 0)
                    .map_err(|e| OcrError::Engine(e.to_string()))
            },
            move |p| p_ref.lock().unwrap().push((p.done, p.total, p.page)),
            Some(wb),
        )
        .unwrap();
    let batch = handle.join().unwrap();
    assert!(!batch.cancelled);
    assert_eq!(*progress.lock().unwrap(), vec![(1, 2, 1), (2, 2, 2)]);

    let res = store.lock().unwrap().search("文献看板", FulltextSearchOptions::default()).unwrap();
    assert_eq!(res.hits.len(), 1);
    assert_eq!(res.hits[0].paper_id, "p_scan_1");

    let cancel = OcrCancelToken::new();
    cancel.cancel();
    let aborted = run_ocr_batch(
        batch.identity,
        &[0, 1],
        &StubTextEngine,
        |_| PageBitmap::new(10, 10, vec![255; 400], 1.0, 0).map_err(|e| OcrError::Engine(e.to_string())),
        |_| {},
        &cancel,
    );
    assert!(aborted.cancelled);
    assert!(aborted.pages.is_empty());
    let _ = std::fs::remove_dir_all(&tmp);
}

/// 用于真实 PP-OCRv5 端到端实测的极简 CPUI 白底黑字渲染画布。
struct TextRenderApp {
    line1: &'static str,
    line2: &'static str,
}

impl App for TextRenderApp {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        ui.column()
            .fill()
            .p(36)
            .gap(24)
            .bg(cpui::Color::hex(0xffffff))
            .children(|ui| {
                ui.text(self.line1).text_size(34).font_bold().text_color(cpui::Color::hex(0x111111));
                ui.text(self.line2).text_size(30).text_color(cpui::Color::hex(0x111111));
            });
    }
}

/// 将 CPUI 离屏渲染的 `0xAARRGGBB` 帧缓冲转换为 `PageBitmap`（RGBA8888）。
fn render_text_page_bitmap(line1: &'static str, line2: &'static str) -> PageBitmap {
    let mut target = Offscreen::new(900.0, 260.0, 1.0).expect("offscreen");
    let mut ctx = Context::new(litboard_light_theme());
    let mut app = TextRenderApp { line1, line2 };
    ctx.frame(&mut target, &mut app);
    ctx.frame(&mut target, &mut app);
    let snap = target.snapshot();
    let mut rgba = Vec::with_capacity(snap.pixels.len() * 4);
    for &p in &snap.pixels {
        rgba.push(((p >> 16) & 0xff) as u8);
        rgba.push(((p >> 8) & 0xff) as u8);
        rgba.push((p & 0xff) as u8);
        rgba.push(((p >> 24) & 0xff) as u8);
    }
    PageBitmap::new(snap.width, snap.height, rgba, 1.0, 0).expect("bitmap")
}

/// 真实下载并使用 PaddleOCR PP-OCRv5 Mobile ONNX 模型识别渲染中英文文本并写入 FTS5 检索。
#[test]
#[ignore = "downloads official PP-OCRv5 ONNX models (~16MB) and runs real ONNX Runtime inference"]
fn real_pp_ocrv5_mobile_onnx_recognizes_chinese_and_english_and_indexes_fts5() {
    let cache_root: PathBuf = std::env::temp_dir().join("litboard-ppocrv5-live-cache");
    let svc = OcrService::new(&cache_root);
    let dl = HttpModelDownloader::new();
    let status = svc
        .ensure_data(&dl, |p| eprintln!("downloaded {} ({} bytes)", p.name, p.bytes))
        .expect("download PP-OCRv5 models");
    assert!(status.ready);

    let bitmap = render_text_page_bitmap("LitBoard 文献看板 Rust 2026", "本地扫描件全文检索测试");
    let engine = PaddleOrtOcrEngine::new(svc.model_dir());
    assert!(!engine.is_loaded());

    let text = engine.predict_page(&bitmap).expect("real PP-OCRv5 inference");
    eprintln!("=== PP-OCRv5 REAL OCR OUTPUT ===\n{text}\n================================");
    assert!(engine.is_loaded());
    assert!(!text.contains("墨迹像素"), "must not be fake pixel placeholder");
    assert!(text.contains("LitBoard") || text.contains("Rust"), "expected English tokens in: {text}");
    assert!(text.contains("文献") || text.contains("看板") || text.contains("扫描"), "expected Chinese tokens in: {text}");

    let store = Arc::new(Mutex::new(FulltextStore::open_in_memory().unwrap()));
    let wb = FulltextStoreWriteback::new(Arc::clone(&store));
    let id = OcrAttachmentIdentity::new(PaperId::new("p_real_ocr").unwrap(), AttachmentId::new("att_real").unwrap(), "fp_real");
    wb.write_ocr_fulltext(&litboard_ocr::OcrFulltextPayload::new(id, vec![text.clone()])).unwrap();

    let hits_en = store.lock().unwrap().search("LitBoard", FulltextSearchOptions::default()).unwrap();
    let hits_zh = store.lock().unwrap().search("文献", FulltextSearchOptions::default()).unwrap();
    assert_eq!(hits_en.hits.len(), 1, "FTS5 should find LitBoard in: {text}");
    assert_eq!(hits_zh.hits.len(), 1, "FTS5 should find 文献 in: {text}");

    engine.release_sessions();
    assert!(!engine.is_loaded());
}

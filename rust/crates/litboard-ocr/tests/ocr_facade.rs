//! OCR 门面集成测试：模型补齐、0 基页索引、1 基进度、冻结附件回写与取消令牌。

use litboard_ocr::{
    ModelDownloader, OcrAttachmentIdentity, OcrCancelToken, OcrEngine, OcrError,
    OcrFulltextPayload, OcrIndexWriteback, OcrJobRequest, OcrModelSpec, OcrService, run_ocr_batch,
};
use litboard_reader_core::PageBitmap;
use litboard_types::{AttachmentId, PaperId};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use tempfile::tempdir;

struct FakeDownloader;
impl ModelDownloader for FakeDownloader {
    fn download(&self, spec: &OcrModelSpec) -> Result<Vec<u8>, OcrError> {
        Ok(format!("model:{}", spec.file_name).into_bytes())
    }
}

struct FakeEngine;
impl OcrEngine for FakeEngine {
    fn predict_page(&self, bitmap: &PageBitmap) -> Result<String, OcrError> {
        if bitmap.width == 1 {
            return Err(OcrError::Engine("blank".to_owned()));
        }
        Ok(format!("OCR-{}x{}", bitmap.width, bitmap.height))
    }
}

struct FakeWriteback(Mutex<Vec<OcrFulltextPayload>>);
impl OcrIndexWriteback for FakeWriteback {
    fn write_ocr_fulltext(&self, payload: &OcrFulltextPayload) -> Result<(), OcrError> {
        self.0.lock().unwrap().push(payload.clone());
        Ok(())
    }
}

#[test]
fn ocr_facade_enforces_zero_based_keys_one_based_progress_and_frozen_writeback() {
    let tmp = tempdir().unwrap();
    let svc = OcrService::new(tmp.path());
    assert!(!svc.data_status().ready);

    let mut downloaded = Vec::new();
    let status = svc
        .ensure_data(&FakeDownloader, |p| downloaded.push(p.name))
        .unwrap();
    assert!(status.ready);
    assert_eq!(downloaded, vec!["det.tar", "rec.tar"]);

    let identity = OcrAttachmentIdentity::new(
        PaperId::new("p1").unwrap(),
        AttachmentId::new("att_scan").unwrap(),
        "fp123",
    );
    let progress_pages = Arc::new(Mutex::new(Vec::new()));
    let progress_clone = Arc::clone(&progress_pages);
    let writeback = Arc::new(FakeWriteback(Mutex::new(Vec::new())));

    let handle = svc
        .spawn_ocr_pages(
            OcrJobRequest {
                identity: identity.clone(),
                page_indexes: vec![0, 2, 1],
                total_document_pages: 3,
                existing_pages: vec![String::new(); 3],
            },
            Arc::new(FakeEngine),
            |idx| {
                let w = if idx == 2 { 1 } else { 10 + idx as u32 };
                PageBitmap::new(w, 10, vec![255; (w as usize) * 40], 1.0, 0)
                    .map_err(|e| OcrError::Engine(e.to_string()))
            },
            move |p| progress_clone.lock().unwrap().push((p.done, p.total, p.page)),
            Some(Arc::clone(&writeback)),
        )
        .unwrap();

    assert_eq!(handle.identity(), &identity);
    let result = handle.join().unwrap();
    assert!(!result.cancelled);
    assert_eq!(result.pages.get(&0).map(String::as_str), Some("OCR-10x10"));
    assert_eq!(result.pages.get(&2).map(String::as_str), Some(""));
    assert_eq!(result.pages.get(&1).map(String::as_str), Some("OCR-11x10"));
    assert_eq!(
        *progress_pages.lock().unwrap(),
        vec![(1, 3, 1), (2, 3, 3), (3, 3, 2)]
    );

    let saved = writeback.0.lock().unwrap();
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].identity, identity);
    assert_eq!(saved[0].method, "ocr");
    assert_eq!(saved[0].pages, vec!["OCR-10x10", "OCR-11x10", ""]);
}

#[test]
fn ocr_cancel_token_stops_remaining_pages_cleanly() {
    let tmp = tempdir().unwrap();
    let svc = OcrService::new(tmp.path());
    svc.ensure_data(&FakeDownloader, |_| {}).unwrap();
    let token = OcrCancelToken::new();
    let seen = AtomicUsize::new(0);
    let identity = OcrAttachmentIdentity::new(
        PaperId::new("p1").unwrap(),
        AttachmentId::new("att1").unwrap(),
        "fp",
    );
    let res = run_ocr_batch(
        identity,
        &[0, 1, 2, 3],
        &FakeEngine,
        |idx| {
            seen.fetch_add(1, Ordering::SeqCst);
            if idx == 1 {
                token.cancel();
            }
            PageBitmap::new(10, 10, vec![255; 400], 1.0, 0)
                .map_err(|e| OcrError::Engine(e.to_string()))
        },
        |_| {},
        &token,
    );
    assert!(res.cancelled);
    assert!(seen.load(Ordering::SeqCst) <= 2);
}

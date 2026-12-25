//! 真实 `litboard-app --pdf-worker` 进程外隔离渲染与文本提取端到端测试。

#![forbid(unsafe_code)]

use litboard_pdf_sys::{
    AutoPdfBackend, PdfBackend, PdfTextSource, PdfWorkerClient, SamplePageSpec, build_sample_pdf,
};
use std::borrow::Cow;
use std::path::PathBuf;

/// 返回指向本 crate 编译产出的 `litboard-app --pdf-worker` 隔离客户端。
fn real_worker_client() -> PdfWorkerClient {
    let exe = PathBuf::from(env!("CARGO_BIN_EXE_litboard-app"));
    PdfWorkerClient::new(exe, vec!["--pdf-worker".into()])
}

/// 生成双页样本 PDF 供跨进程渲染与抽字验证。
fn two_page_sample_pdf() -> Vec<u8> {
    let p1 = SamplePageSpec::new(595.0, 842.0, &["Worker Page One", "DOI 10.1000/test"]);
    let p2 = SamplePageSpec::new(595.0, 842.0, &["Worker Page Two"]);
    build_sample_pdf("Worker Isolation Title", &[p1, p2], &[])
}

/// 验证真实 `litboard-app --pdf-worker` 可完成打开、光栅化、文本与链接读取。
#[test]
fn real_pdf_worker_renders_and_extracts_text() {
    let bytes = two_page_sample_pdf();
    let client = real_worker_client();
    let backend = AutoPdfBackend::with_worker_client(client.clone());
    let doc_id = backend.open_document(&bytes).expect("open via worker");
    assert_eq!(backend.page_count(doc_id).unwrap(), 2);
    let pix = backend.render_page_rgba(doc_id, 0, 1.0, 0).expect("render via worker");
    assert!(pix.width > 0 && pix.height > 0);
    assert_eq!(pix.rgba.len(), (pix.width * pix.height * 4) as usize);
    let lines = backend.page_text_lines(doc_id, 1).expect("page 2 text");
    assert!(lines.iter().any(|l| l.text.contains("Worker Page Two")));
    let _ = backend.page_links(doc_id, 0).expect("page links");
    let _ = backend.read_annotations(doc_id).expect("annotations");
    backend.close_document(doc_id).unwrap();

    let src = PdfTextSource::open_with_worker(client, Cow::Borrowed(&bytes)).expect("text source");
    assert_eq!(src.page_count(), 2);
    let (text, _) = src.read(0, false).expect("read via worker");
    assert!(text.contains("Worker Page One"));
}

/// 验证并发多线程共用同一 `litboard-app --pdf-worker` 稳定串行完成且不崩溃。
#[test]
fn real_pdf_worker_handles_concurrent_render_and_text() {
    let bytes = std::sync::Arc::new(two_page_sample_pdf());
    let client = real_worker_client();
    let backend = AutoPdfBackend::with_worker_client(client.clone());
    let mut handles = Vec::new();
    for tid in 0..4 {
        let b = backend.clone();
        let c = client.clone();
        let data = bytes.clone();
        handles.push(std::thread::spawn(move || {
            let doc_id = b.open_document(&data).expect("concurrent open");
            let pix = b.render_page_rgba(doc_id, tid % 2, 1.0, 0).expect("concurrent render");
            assert!(pix.width > 0);
            b.close_document(doc_id).unwrap();
            let src = PdfTextSource::open_with_worker(c, Cow::Borrowed(&data)).expect("text open");
            let (t, _) = src.read(tid % 2, true).expect("concurrent text");
            assert!(!t.is_empty());
        }));
    }
    for h in handles {
        h.join().expect("worker thread must not panic");
    }
}

//! 隔离 PDFium 子进程崩溃自愈与降级回归测试。

#![forbid(unsafe_code)]

use litboard_pdf_sys::{
    AutoPdfBackend, PdfBackend, PdfTextSource, PdfWorkerClient, SamplePageSpec, build_sample_pdf,
};
use std::borrow::Cow;
use std::path::PathBuf;

/// 构造一个必然立即以访问冲突异常码退出的模拟崩溃子进程命令。
fn crashing_worker_client() -> PdfWorkerClient {
    if cfg!(windows) {
        PdfWorkerClient::new(
            PathBuf::from("cmd"),
            vec!["/C".into(), "exit".into(), "3221225477".into()],
        )
    } else {
        PdfWorkerClient::new(PathBuf::from("sh"), vec!["-c".into(), "exit 139".into()])
    }
}

/// 生成带标题与正文行的最小样本 PDF。
fn sample_pdf_bytes() -> Vec<u8> {
    let page = SamplePageSpec::new(595.0, 842.0, &["Crash Isolation Test", "Second line"]);
    build_sample_pdf("Crash Isolation", &[page], &[])
}

/// 当隔离 PDFium 子进程以 `0xc0000005` 异常退出时，后端必须自动降级且不崩溃。
#[test]
fn crashing_worker_falls_back_cleanly_in_auto_backend() {
    let bytes = sample_pdf_bytes();
    let backend = AutoPdfBackend::with_worker_client(crashing_worker_client());
    assert!(!backend.is_pdfium_active());
    let doc_id = backend.open_document(&bytes).expect("fallback open");
    assert_eq!(backend.page_count(doc_id).unwrap(), 1);
    let pix = backend.render_page_rgba(doc_id, 0, 1.0, 0).expect("fallback render");
    assert!(pix.width > 0 && pix.height > 0);
    let lines = backend.page_text_lines(doc_id, 0).expect("fallback text");
    assert!(lines.iter().any(|l| l.text.contains("Crash Isolation Test")));
    backend.close_document(doc_id).unwrap();
}

/// 当隔离 PDFium 子进程崩溃时，`PdfTextSource` 必须自动回退纯 Rust 解析并完整抽取正文。
#[test]
fn crashing_worker_falls_back_cleanly_in_text_source() {
    let bytes = sample_pdf_bytes();
    let src = PdfTextSource::open_with_worker(crashing_worker_client(), Cow::Borrowed(&bytes))
        .expect("text source fallback");
    assert_eq!(src.page_count(), 1);
    let (text, lines) = src.read(0, true).expect("fallback read");
    assert!(text.contains("Crash Isolation Test"));
    assert!(!lines.is_empty());
}

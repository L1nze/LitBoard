//! 内置纯 Rust PDF 后端集成测试：解析、光栅化、文本几何与批注写回往返。

use litboard_pdf_sys::{
    BuiltinPdfBackend, PdfBackend, RawPdfAnnotation, RawPdfAnnotationKind, SamplePageSpec,
    WriteAnnotationsOptions, build_sample_pdf,
};

#[test]
fn builtin_backend_parses_renders_and_roundtrips_annotations() {
    let pdf = build_sample_pdf(
        "Rust Migration",
        &[
            SamplePageSpec::new(600.0, 800.0, &["Hello PDF", "中文测试"]),
            SamplePageSpec::new(600.0, 800.0, &["Page Two"]),
        ],
        &[("Chapter 1", 0), ("Chapter 2", 1)],
    );
    let backend = BuiltinPdfBackend::new();
    let id = backend.open_document(&pdf).expect("open pdf");
    assert_eq!(backend.page_count(id).unwrap(), 2);
    assert_eq!(backend.metadata(id).unwrap().title, "Rust Migration");
    assert_eq!(backend.outline(id).unwrap().len(), 2);

    let lines = backend.page_text_lines(id, 0).unwrap();
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0].text, "Hello PDF");
    assert_eq!(lines[1].text, "中文测试");
    assert_eq!(lines[1].quads.len(), lines[1].text.chars().count() * 8);

    let pix = backend.render_page_rgba(id, 0, 0.5, 0).unwrap();
    assert_eq!(pix.width, 300);
    assert_eq!(pix.height, 400);
    assert_eq!(pix.rgba.len(), 300 * 400 * 4);
    backend.close_document(id).unwrap();

    let ann = RawPdfAnnotation {
        id: "ann-1".to_owned(),
        kind: RawPdfAnnotationKind::Highlight,
        color: "#ffd400".to_owned(),
        page_index: 0,
        rects: vec![[72.0, 700.0, 200.0, 716.0]],
        points: None,
        comment: "重点".to_owned(),
        author: "LitBoard".to_owned(),
    };
    let written = backend
        .write_annotations(&pdf, std::slice::from_ref(&ann), WriteAnnotationsOptions::default())
        .expect("write");
    assert_eq!(written.written, 1);
    assert_eq!(written.skipped, 0);

    let id2 = backend.open_document(&written.bytes).unwrap();
    let loaded = backend.read_annotations(id2).unwrap();
    assert_eq!(loaded.len(), 1);
    assert_eq!(loaded[0].id, "ann-1");
    assert_eq!(loaded[0].comment, "重点");
    backend.close_document(id2).unwrap();

    let dup = backend
        .write_annotations(&written.bytes, &[ann], WriteAnnotationsOptions::default())
        .unwrap();
    assert_eq!(dup.written, 0);
    assert_eq!(dup.skipped, 1);
}

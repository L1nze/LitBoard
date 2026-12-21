//! PDF 阅读器端到端集成测试：覆盖首页光栅化、像素上限、文本选择、搜索、五类批注写回与 PNG 导出。

use litboard_pdf_sys::{SamplePageSpec, build_sample_pdf};
use litboard_reader_core::{
    AnnotationKind, AnnotationPosition, ReaderAnnotation, ReaderDocument, RenderOptions,
    SearchOptions, TextGeometry, TextItem,
};
use litboard_reader_pdf::{
    OutlineItem, PdfDocument, build_page_search_index, merge_annotations_by_fingerprint,
    run_page_search, select_in_rect,
};

#[test]
fn pdf_render_text_selection_search_annotations_and_png_export_roundtrip() {
    let bytes = build_sample_pdf(
        "Stage 3 Spec",
        &[
            SamplePageSpec::new(
                600.0,
                800.0,
                &["Local-first archi-", "tecture for Rust", "中文全文检索"],
            ),
            SamplePageSpec::new(600.0, 800.0, &["Second page summary"]),
        ],
        &[("Intro", 0), ("Summary", 1)],
    );
    let doc = PdfDocument::open(&bytes).expect("open pdf");
    assert_eq!(doc.page_count(), 2);
    assert_eq!(doc.title(), "Stage 3 Spec");
    assert_eq!(doc.outline().unwrap().len(), 2);

    let bmp = doc
        .render_page(
            0,
            RenderOptions {
                scale: 1.0,
                device_pixel_ratio: 2.0,
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(bmp.width, 1200);
    assert_eq!(bmp.height, 1600);
    assert_eq!(doc.cached_bitmap_count(), 1);

    let capped = doc
        .render_page(
            0,
            RenderOptions {
                scale: 2.0,
                requested_pixel_ratio: Some(4.0),
                max_canvas_pixels: 4_000_000,
                ..Default::default()
            },
        )
        .unwrap();
    assert!((u64::from(capped.width) * u64::from(capped.height)) <= 4_100_000);

    let geom = doc.page_text_geometry(0).unwrap();
    assert!(geom.validate().is_ok());
    let sel = select_in_rect(&geom, [70.0, 50.0, 260.0, 95.0]);
    assert!(sel.text.contains("Local-first"));
    assert!(!sel.pdf_rects.is_empty());

    let hits = doc.search("architecture", SearchOptions::default()).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].page, 1);
    assert_eq!(hits[0].fragments.len(), 2);

    let pngs = doc.export_pages_png(&[1, 2, 1, 99], 1.0);
    assert_eq!(pngs.len(), 3);
    let first_png = pngs[0].image.as_ref().unwrap();
    assert!(first_png.png_bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
    assert!(first_png.data_url.starts_with("data:image/png;base64,"));
    assert!(pngs[2].error.is_some());

    let anns = sample_five_annotations();
    let written = doc.write_annotations(&anns, false).unwrap();
    assert_eq!(written.written, 5);
    assert_eq!(written.skipped, 0);

    let reloaded = PdfDocument::open(&written.bytes).unwrap();
    let loaded = reloaded.annotations().unwrap();
    assert_eq!(loaded.len(), 5);
    let merged = merge_annotations_by_fingerprint(&anns, &loaded);
    assert_eq!(merged.len(), 5);

    // 非 ASCII 6 字节颜色值不得引发 UTF-8 切片 panic
    let mut bad_color = anns[0].clone();
    bad_color.id = "a-utf8-color".into();
    bad_color.color = "黄色".into();
    let written2 = doc.write_annotations(&[bad_color], false).unwrap();
    assert_eq!(written2.written, 1);
}

#[test]
fn empty_placeholder_items_preserve_fragment_item_index_alignment() {
    let mut geom = TextGeometry::new(0, [0.0, 0.0, 600.0, 800.0]);
    geom.push_placeholder();
    geom.push_item(
        TextItem::new(
            "hello",
            vec![0.0; 40],
            vec![12.0; 5],
            [10.0, 10.0, 50.0, 22.0],
            true,
            "F1",
        )
        .unwrap(),
    )
    .unwrap();
    let idx = build_page_search_index(&geom.items);
    let matches = run_page_search(&idx, "hello", SearchOptions::default());
    assert_eq!(matches.len(), 1);
    assert_eq!(matches[0].fragments[0].item_index, 1);
}

/// 构造五类 PDF 批注样本（高亮、下划线、便签、手写、截图）。
fn sample_five_annotations() -> Vec<ReaderAnnotation> {
    let mk = |id: &str, kind: AnnotationKind, pts: Option<Vec<[f64; 2]>>| ReaderAnnotation {
        id: id.to_owned(),
        kind,
        color: "#ffd400".to_owned(),
        attachment_id: "att1".to_owned(),
        tags: vec![],
        text: String::new(),
        comment: id.to_owned(),
        position: AnnotationPosition {
            page_index: Some(0),
            rects: vec![[72.0, 700.0, 180.0, 720.0]],
            cfi: None,
            text_anchor: None,
            points: pts,
        },
        created_at: 1,
        updated_at: 1,
        image_path: None,
        source_library_id: None,
        zotero_key: None,
        source_status: None,
    };
    vec![
        mk("a-hl", AnnotationKind::Highlight, None),
        mk("a-ul", AnnotationKind::Underline, None),
        mk("a-nt", AnnotationKind::Note, None),
        mk("a-ik", AnnotationKind::Ink, Some(vec![[72.0, 700.0], [100.0, 715.0]])),
        mk("a-sn", AnnotationKind::Snapshot, None),
    ]
}

#[test]
fn pdf_outline_items_thumbnails_and_search_options_behave_accurately() {
    let bytes = build_sample_pdf(
        "P1 Outline & Find",
        &[
            SamplePageSpec::new(600.0, 800.0, &["Rust runtime and rusty tools", "RUST engine"]),
            SamplePageSpec::new(600.0, 800.0, &["Rust in page two", "Another Rust hit"]),
        ],
        &[("1. Introduction", 0), ("2. Evaluation", 1)],
    );
    let doc = PdfDocument::open(&bytes).expect("open pdf");

    let items = doc.outline_items();
    assert_eq!(
        items,
        vec![
            OutlineItem { title: "1. Introduction".into(), page_index: Some(0), depth: 0 },
            OutlineItem { title: "2. Evaluation".into(), page_index: Some(1), depth: 0 },
        ]
    );
    let fallback_doc = PdfDocument::open_with_backend(
        &bytes,
        std::sync::Arc::new(litboard_pdf_sys::BuiltinPdfBackend::new()),
    )
    .expect("open builtin pdf");
    assert_eq!(fallback_doc.outline_items(), items, "pdfium and builtin backends must agree on 0-based page_index");

    let thumb = doc.render_thumbnail(0, 120).expect("thumbnail");
    assert!(thumb.width <= 122 && thumb.width >= 118, "unexpected thumb width {}", thumb.width);
    assert!(thumb.height > thumb.width, "portrait aspect ratio preserved: {}x{}", thumb.width, thumb.height);
    assert_eq!(thumb.rgba.len(), (thumb.width * thumb.height * 4) as usize);

    let insensitive = doc.search("rust", SearchOptions { case_sensitive: false, whole_word: false, limit: 20 }).unwrap();
    assert_eq!(insensitive.len(), 5, "all occurrences across both pages");

    let case_only = doc.search("Rust", SearchOptions { case_sensitive: true, whole_word: false, limit: 20 }).unwrap();
    assert_eq!(case_only.len(), 3, "only exact 'Rust' matches");

    let whole_only = doc.search("rust", SearchOptions { case_sensitive: false, whole_word: true, limit: 20 }).unwrap();
    assert_eq!(whole_only.len(), 4, "excludes 'rusty' when whole_word=true");

    let both = doc.search("Rust", SearchOptions { case_sensitive: true, whole_word: true, limit: 2 }).unwrap();
    assert_eq!(both.len(), 2, "limit caps returned matches");

    let zero_cap = doc.search("Rust", SearchOptions { case_sensitive: false, whole_word: false, limit: 0 }).unwrap();
    assert!(zero_cap.is_empty());
}

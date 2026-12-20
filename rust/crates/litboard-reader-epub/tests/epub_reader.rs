//! EPUB 阅读器集成测试：覆盖章节提取、CSS、CFI 三层回退、书内搜索、批注恢复与安全防御。

use litboard_reader_core::{
    AnnotationKind, AnnotationPosition, ReaderAnnotation, ReaderDocument, SearchOptions, TextAnchor,
};
use litboard_reader_epub::{
    EpubDocument, EpubError, ResolutionSource, SampleEpubChapter, ZipSafetyLimits,
    build_raw_zip_for_test, build_sample_epub,
};

#[test]
fn epub_parses_chapters_cfi_fallback_search_and_annotation_recovery() {
    let epub_bytes = build_sample_epub(
        "Rust Craft",
        &[
            SampleEpubChapter::new(
                "chap01",
                "Intro",
                "<p>Welcome to LitBoard.</p>",
                "body{color:#222;}",
            ),
            SampleEpubChapter::new(
                "chap02",
                "Anchors",
                "<p>In practice, Cross-chapter anchors survive reflow. Even on mobile.</p>",
                "",
            ),
        ],
    );
    let doc = EpubDocument::open(&epub_bytes).expect("open epub");
    assert_eq!(doc.title(), "Rust Craft");
    assert_eq!(doc.page_count(), 2);
    assert_eq!(doc.outline().unwrap().len(), 2);
    assert!(!doc.chapters()[0].stylesheets.is_empty());

    let geom = doc.page_text_geometry(1).unwrap();
    assert!(geom.validate().is_ok());

    let hits = doc.search("survive reflow", SearchOptions::default()).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].page_index, 1);
    assert!(hits[0].cfi.is_some());

    let direct = doc.resolve_location(hits[0].cfi.as_deref(), None, None);
    assert_eq!(direct.source, ResolutionSource::Cfi);
    assert_eq!(direct.chapter_index, 1);

    let ann = ReaderAnnotation {
        id: "ann_epub_cfi".to_owned(),
        kind: AnnotationKind::Highlight,
        color: "#ffd400".to_owned(),
        attachment_id: "att_epub_1".to_owned(),
        tags: vec![],
        text: "Cross-chapter anchors survive reflow.".to_owned(),
        comment: String::new(),
        position: AnnotationPosition {
            page_index: None,
            rects: vec![],
            cfi: Some("epubcfi(/6/99[broken]!/99/99:0)".to_owned()),
            text_anchor: Some(TextAnchor {
                exact: "Cross-chapter anchors survive reflow.".to_owned(),
                prefix: "In practice, ".to_owned(),
                suffix: " Even on mobile.".to_owned(),
                offset: None,
            }),
            points: None,
        },
        created_at: 1,
        updated_at: 1,
        image_path: None,
        source_library_id: None,
        zotero_key: None,
        source_status: None,
    };
    let restored = doc.restore_annotations(&[ann]);
    assert_eq!(restored[0].location.source, ResolutionSource::TextAnchor);
    assert_eq!(restored[0].location.chapter_index, 1);

    let fallback = doc.resolve_location(Some("epubcfi(/6/99[bad]!/9:99)"), None, Some(1));
    assert_eq!(fallback.source, ResolutionSource::ChapterFallback);
    assert_eq!(fallback.chapter_index, 1);
}

#[test]
fn epub_rejects_zip_traversal_zip_bomb_and_drm() {
    let bad_path = build_raw_zip_for_test(&[("../evil.txt", b"boom")]);
    assert!(matches!(
        EpubDocument::open(&bad_path),
        Err(EpubError::UnsafePath(_))
    ));

    let big = vec![b'A'; 128 * 1024];
    let bomb = build_raw_zip_for_test(&[("OEBPS/big.xhtml", &big)]);
    let tight = ZipSafetyLimits {
        max_entry_bytes: 32 * 1024,
        ..Default::default()
    };
    assert!(matches!(
        EpubDocument::open_with_limits(&bomb, tight),
        Err(EpubError::ZipBomb(_))
    ));

    let drm = build_raw_zip_for_test(&[(
        "META-INF/encryption.xml",
        b"<encryption><EncryptedData/></encryption>",
    )]);
    assert!(matches!(EpubDocument::open(&drm), Err(EpubError::Encrypted)));

    // 字体混淆与 AES 正文加密混存时仍必须识别为 DRM 加密
    let mixed_drm = build_raw_zip_for_test(&[(
        "META-INF/encryption.xml",
        br#"<encryption>
            <EncryptedData><EncryptionMethod Algorithm="http://www.idpf.org/2008/embedding"/></EncryptedData>
            <EncryptedData><EncryptionMethod Algorithm="http://www.w3.org/2001/04/xmlenc#aes128-cbc"/></EncryptedData>
        </encryption>"#,
    )]);
    assert!(matches!(EpubDocument::open(&mixed_drm), Err(EpubError::Encrypted)));

    // 畸形反转括号 CFI 不得 panic，应安全走兜底链
    let epub_bytes = build_sample_epub("Safe", &[SampleEpubChapter::new("c1", "T", "<p>Body</p>", "")]);
    let doc = EpubDocument::open(&epub_bytes).unwrap();
    let loc = doc.resolve_location(Some("epubcfi(/6/2]bad[!/4/2:0)"), None, Some(0));
    assert_eq!(loc.source, ResolutionSource::ChapterFallback);
}

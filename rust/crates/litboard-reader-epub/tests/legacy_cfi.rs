//! 旧版 EPUB CFI 的节点位置与失效回退。

use litboard_reader_core::TextAnchor;
use litboard_reader_epub::{EpubDocument, ResolutionSource, SampleEpubChapter, build_sample_epub};

/// 旧范围按节点内偏移定位第二段。
#[test]
fn legacy_cfi_uses_node_local_offsets() {
    let bytes = build_sample_epub("Book", &[SampleEpubChapter::new(
        "chapter", "Chapter", "<p>First paragraph.</p><p>Second paragraph.</p>", "",
    )]);
    let doc = EpubDocument::open(&bytes).unwrap();
    let location = doc.resolve_location(Some("epubcfi(/6/2[chapter]!/4/4,/1:1,/1:7)"), None, None);
    assert_eq!(location.source, ResolutionSource::Cfi);
    let range = location.range.unwrap();
    let node = &doc.chapters()[0].text_nodes[range.start_node];
    assert_eq!((node.data.as_str(), range.start_offset, range.end_offset), ("Second paragraph.", 1, 7));
}

/// 失效节点路径按原文锚回退到正确章节。
#[test]
fn invalid_legacy_cfi_uses_cross_chapter_text_anchor() {
    let bytes = build_sample_epub("Book", &[
        SampleEpubChapter::new("first", "One", "<p>First paragraph.</p>", ""),
        SampleEpubChapter::new("second", "Two", "<p>The moved passage.</p>", ""),
    ]);
    let doc = EpubDocument::open(&bytes).unwrap();
    let anchor = TextAnchor { exact: "moved passage".into(), prefix: "The ".into(), suffix: ".".into(), offset: None };
    let location = doc.resolve_location(Some("epubcfi(/6/2[first]!/4/98/1:0)"), Some(&anchor), None);
    assert_eq!((location.chapter_index, location.source), (1, ResolutionSource::TextAnchor));
}

/// 兼容强调节点间的旧引文空白。
#[test]
fn old_text_anchor_spans_inline_nodes() {
    let bytes = build_sample_epub("Book", &[SampleEpubChapter::new(
        "chapter", "Chapter", "<p>Preface.</p><p><em>rare</em> <b>phrase</b> here.</p>", "",
    )]);
    let doc = EpubDocument::open(&bytes).unwrap();
    let anchor = TextAnchor { exact: "rare phrase".into(), prefix: "Preface.".into(), suffix: " here.".into(), offset: None };
    let result = doc.resolve_location(Some("epubcfi(/6/2[chapter]!/4/98/1:0)"), Some(&anchor), None);
    let range = result.range.unwrap();
    assert_eq!(result.source, ResolutionSource::TextAnchor);
    assert_eq!(doc.chapters()[0].text_nodes[range.start_node].data, "rare");
    assert_eq!(doc.chapters()[0].text_nodes[range.end_node].data, "phrase");
}

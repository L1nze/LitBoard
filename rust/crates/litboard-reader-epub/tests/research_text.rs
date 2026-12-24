//! 调研正文独立于阅读文本与坐标，使用动态生成的隔离 EPUB。

use litboard_reader_core::{ReaderDocument, ReaderError, SearchOptions};
use litboard_reader_epub::{EpubDocument, SampleEpubChapter, build_raw_zip_for_test, build_sample_epub};

/// 根据合成章节内容构造并打开测试EPUB。
fn epub(bodies: &[&str]) -> EpubDocument {
    let chapters: Vec<_> = bodies
        .iter()
        .enumerate()
        .map(|(i, body)| SampleEpubChapter::new(&format!("ch{i}"), "Test", body, ""))
        .collect();
    EpubDocument::open(&build_sample_epub("Research fixture", &chapters)).unwrap()
}

/// 验证数学公式及HTML上下标保留原有结构。
#[test]
fn explicit_mathml_and_html_scripts_keep_structure() {
    let doc = epub(&[r#"<p>C<sub>6</sub>H<sub>12</sub>O<sub>6</sub>, m<sup>2</sup>.</p>
        <p><math><mfrac><mrow><mi>a</mi><mo>+</mo><mi>b</mi></mrow><msup><mi>x</mi><mn>2</mn></msup></mfrac></math></p>
        <p><math><msubsup><mi>p</mi><mi>i</mi><mn>2</mn></msubsup><mo>=</mo><msqrt><mi>x</mi></msqrt><mo>+</mo><mroot><mi>y</mi><mn>3</mn></mroot></math></p>
        <p><m:math xmlns:m="http://www.w3.org/1998/Math/MathML"><m:munderover><m:mo>&sum;</m:mo><m:mrow><m:mi>i</m:mi><m:mo>=</m:mo><m:mn>1</m:mn></m:mrow><m:mi>n</m:mi></m:munderover><m:msub><m:mi>&alpha;</m:mi><m:mi>i</m:mi></m:msub></m:math></p>
        <p><math><msup><mrow><mi>x</mi><mo>+</mo><mn>1</mn></mrow><mn>2</mn></msup></math></p>"#]);
    assert_eq!(
        doc.research_page_text(0).unwrap(),
        concat!(
            "C_{6}H_{12}O_{6}, m^{2}.\n",
            "(a+b)/(x^{2})\n",
            "p_{i}^{2}=sqrt(x)+sqrt[3](y)\n",
            "∑_{i=1}^{n}α_{i}\n",
            "(x+1)^{2}"
        )
    );
}

/// 验证优先保留原始TeX且未知公式回退可见文本。
#[test]
fn original_tex_has_priority_and_unknown_math_stays_visible() {
    let doc = epub(&[
        r#"<p>Before <math><semantics><mfrac><mi>a</mi><mi>b</mi></mfrac><annotation encoding="application/x-tex">\frac{a}{b} + \text{two  words}</annotation><annotation encoding="text/plain">ignore this</annotation></semantics></math> after.</p>
        <p><span data-latex="x^{2} &lt; y">rendered duplicate</span></p>
        <p><math><unknown><mi>x</mi><msup><mi>y</mi><mn>3</mn></msup></unknown></math></p>
        <p><math><mfrac><mi>a</mi><mi>b</mi><mi>c</mi></mfrac></math> / <math><mover><mi>x</mi><mo>¯</mo></mover></math></p>"#,
    ]);
    assert_eq!(
        doc.research_page_text(0).unwrap(),
        concat!("Before \\frac{a}{b} + \\text{two  words} after.\n", "x^{2} < y\n", "xy3\n", "abc / x¯")
    );
}

/// 验证表格标题、空单元格、空格及跨度对齐。
#[test]
fn tsv_keeps_headers_empty_cells_spaces_and_spans_aligned() {
    let doc = epub(&[r#"<p>Results</p><table><caption>Table 1</caption>
        <thead><tr><th rowspan="2">Study</th><th colspan="2">Outcomes</th><th rowspan="2">Note</th></tr>
        <tr><th>mean ± SD</th><th>N</th></tr></thead>
        <tbody><tr><td rowspan="2">Group A</td><td>12&nbsp;345</td><td>30</td><td></td></tr>
        <tr><td><math><mfrac><mn>1</mn><mn>2</mn></mfrac></math></td><td/><td>two  words</td></tr></tbody>
        <tfoot><tr><td colspan="4">Total</td></tr></tfoot></table><p>End</p>"#]);
    assert_eq!(
        doc.research_page_text(0).unwrap(),
        concat!(
            "Results\nTable 1\n",
            "Study\tOutcomes\t\tNote\n",
            "\tmean ± SD\tN\t\n",
            "Group A\t12 345\t30\t\n",
            "\t(1)/(2)\t\ttwo  words\n",
            "Total\t\t\t\nEnd"
        )
    );
}

/// 验证零行跨度限于行组且嵌套块不跨出单元格。
#[test]
fn rowspan_zero_stops_at_group_and_nested_blocks_stay_in_their_cell() {
    let doc = epub(&[r#"<table><tbody><tr><td rowspan="0">A</td><td><p>first</p><p>second</p></td></tr>
        <tr><td><table><tr><td>nested</td><td>cell</td></tr></table></td></tr></tbody>
        <tbody><tr><td>B</td><td>1</td></tr><tr><td/><td/></tr></tbody></table>"#]);
    assert_eq!(doc.research_page_text(0).unwrap(), "A\tfirst second\n\tnested cell\nB\t1\n\t");
}

/// 验证调研提取保持阅读正文、坐标、页序及搜索锚点。
#[test]
fn research_text_leaves_plain_text_nodes_geometry_and_page_order_intact() {
    let doc = epub(&["<p>Alpha x<sup>2</sup> beta.</p>", "<p>第二章</p><table><tr><td>A</td><td>B</td></tr></table>"]);
    let before = doc.chapters().to_vec();
    let plain = doc.chapter_plain_texts();
    let geometry = doc.page_text_geometry(0).unwrap();
    let hits = doc.search("beta", SearchOptions::default()).unwrap();
    assert_eq!(doc.research_chapter_texts(), ["Alpha x^{2} beta.", "第二章\nA\tB"]);
    assert_eq!(doc.research_page_text(1).unwrap(), "第二章\nA\tB");
    assert!(matches!(doc.research_page_text(2), Err(ReaderError::PageOutOfBounds { index: 2, total: 2 })));
    assert_eq!(doc.chapters(), before.as_slice());
    assert_eq!(doc.chapter_plain_texts(), plain);
    assert_eq!(doc.page_plain_text(0).unwrap(), "Alpha x2 beta.");
    assert_eq!(doc.page_text_geometry(0).unwrap().items, geometry.items);
    let after = doc.search("beta", SearchOptions::default()).unwrap();
    assert_eq!(after[0].cfi, hits[0].cfi);
    assert_eq!(after[0].text_anchor, hits[0].text_anchor);
}

/// 验证自定义及外部实体未展开且隐藏子树被过滤。
#[test]
fn external_and_custom_entities_and_hidden_subtrees_never_expand() {
    let xml = br#"<?xml version="1.0"?><!DOCTYPE html [<!ENTITY local "DTD_PAYLOAD"><!ENTITY external SYSTEM "file:///fixture-never-read.txt">]>
        <html><head><title>Hidden title</title><style>hidden css</style></head><body>
        <p>&alpha; &#x2212; &#945; &amp; &lt; &local; &external;</p>
        <script>hidden script</script><svg><svg><text>hidden svg nested</text></svg><text>hidden svg tail</text></svg>
        <p>Visible <b>text</b><![CDATA[ & literal]]></p></body></html>"#;
    let bytes = build_raw_zip_for_test(&[
        ("META-INF/container.xml", br#"<container><rootfiles><rootfile full-path="content.opf"/></rootfiles></container>"#),
        ("content.opf", br#"<package><metadata><title>Test</title></metadata><manifest><item id="c" href="ch.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="c"/></spine></package>"#),
        ("ch.xhtml", xml),
    ]);
    let doc = EpubDocument::open(&bytes).unwrap();
    assert_eq!(doc.research_page_text(0).unwrap(), "α − α & < � �\nVisible text & literal");
}

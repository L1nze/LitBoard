//! 纯函数回归：边界结构、恶意跨度及非标准 XHTML。

use super::extract;

/// 验证过宽、重叠及过度膨胀的表格回退原始行。
#[test]
fn wide_and_overlapping_spans_are_explicitly_fallback_rows() {
    let wide =
        extract("<table><tr><th colspan='999999999999999999999999'>Header</th></tr><tr><td>123</td></tr></table>");
    assert!(wide.starts_with("[表格跨度无法可靠展开"));
    assert!(wide.ends_with("[colspan=999999999999999999999999] Header\n123"));
    let overlap =
        extract("<table><tr><td>A</td><td rowspan='2'>B</td></tr><tr><td colspan='2'>C</td><td>D</td></tr></table>");
    assert!(overlap.starts_with("[表格跨度无法可靠展开"));
    assert!(overlap.ends_with("A\t[rowspan=2] B\n[colspan=2] C\tD"));
    let sparse = format!("<table><tr><td colspan='256'>header</td></tr>{}</table>", "<tr><td>x</td></tr>".repeat(1000));
    let text = extract(&sparse);
    assert!(text.starts_with("[表格跨度无法可靠展开"));
    assert!(text.len() < sparse.len());
    assert_eq!(text.lines().filter(|line| *line == "x").count(), 1000);
}

/// 验证深层元素截断后仍保留后续正文且过滤SVG。
#[test]
fn bounded_depth_does_not_hide_the_remainder_or_leak_svg() {
    let xml = format!(
        "<p>Before</p>{}<svg><text>hidden</text></svg>deep{}<p>After</p>",
        "<span>".repeat(5000),
        "</span>".repeat(5000)
    );
    let text = extract(&xml);
    assert!(text.starts_with("Before\n"));
    assert!(text.ends_with("\nAfter"));
    assert!(!text.contains("hidden"));
    assert!(text.len() < 100);
}

/// 验证容错HTML、空标签和未知实体保持阅读顺序。
#[test]
fn tolerant_html_empty_tags_and_unknown_refs_keep_reading_order() {
    assert_eq!(extract("<p>A<br>B & C &unknown; D</p><p>After</p>"), "A\nB & C � D\nAfter");
    assert_eq!(extract("<p>A<img src='local.png'>B</p><p>C</p>"), "AB\nC");
    assert_eq!(extract("<p>A &amp;lt; B &#x3b2;</p>"), "A &lt; B β");
    assert_eq!(extract("<table><thead><tr><th>A<th>B<tbody><tr><td>1<td>2<tr><td>3<td>4</table>"), "A\tB\n1\t2\n3\t4");
    assert_eq!(extract(r#"<span data-tex="a & b &lt; c">duplicate</span>"#), "a & b < c");
}

/// 验证公式结构不明时可见原文及替代文本保留。
#[test]
fn math_without_known_presentation_uses_readable_original_text() {
    assert_eq!(
        extract(
            "<math><semantics><mrow><mi>α</mi><mo>+</mo><mi>β</mi></mrow><annotation encoding='text/plain'>duplicate</annotation></semantics></math>"
        ),
        "α+β"
    );
    assert_eq!(extract("<math><unknown><mi>α</mi><mfrac><mi>a</mi><mi>b</mi></mfrac></unknown></math>"), "αab");
    assert_eq!(
        extract("<math><mfenced open='[' close=']' separators=';'><mi>x</mi><mi>y</mi><mi>z</mi></mfenced></math>"),
        "[x;y;z]"
    );
    assert_eq!(extract("<math><mfrac linethickness='0px'><mi>n</mi><mi>k</mi></mfrac></math>"), "nk");
    assert_eq!(extract("<math><mfrac><mrow/><mi>x</mi></mfrac></math>"), "x");
    assert_eq!(extract("<math alttext='original formula'><unknown/></math>"), "original formula");
    assert_eq!(extract("<math><mi>a</mi><mo>&InvisibleTimes;</mo><mi>b</mi></math>"), "a×b");
}

/// 验证数学排版优先采用语义公式并去除视觉副本。
#[test]
fn generated_html_math_prefers_semantic_annotation_over_visual_copy() {
    let xml = r#"<span class="katex"><span class="katex-mathml"><math><semantics><msup><mi>x</mi><mn>2</mn></msup><annotation encoding="application/x-tex">x^2</annotation></semantics></math></span><span class="katex-html" aria-hidden="true">x2</span></span>"#;
    assert_eq!(extract(xml), "x^2");
    let xml = r#"<mjx-container><mjx-math>rendered duplicate</mjx-math><mjx-assistive-mml><math><mi>α</mi></math></mjx-assistive-mml></mjx-container>"#;
    assert_eq!(extract(xml), "α");
    assert_eq!(extract(r#"<span class="katex"><span class="katex-html">visual only</span></span>"#), "visual only");
}

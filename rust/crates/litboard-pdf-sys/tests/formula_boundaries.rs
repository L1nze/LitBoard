//! 用合成字框区分数学脚标和普通引用，不依赖 PDFium。
use litboard_pdf_sys::{RawTextLine, research_page_text};

/// 构造字号固定、可精确控制基线的视觉词。
fn word(text: &str, left: f32, y: f32, size: f32) -> RawTextLine {
    let mut x = left;
    let mut quads = Vec::new();
    let mut sizes = Vec::new();
    for _ in text.chars() {
        let right = x + size * 0.5;
        quads.extend_from_slice(&[x, y - size, right, y - size, right, y, x, y]);
        sizes.push(size);
        x = right;
    }
    RawTextLine {
        text: text.into(), sizes, quads,
        bbox: [left.into(), (y - size).into(), x.into(), y.into()], font: String::new(),
    }
}

/// 药物剂量与普通引文的脚注须完整保留。
#[test]
fn dose_reference_stays_independent() {
    let output = research_page_text(&[
        word("Dose 10", 20., 60., 10.),
        word("1", 55., 56., 7.),
        word("mg", 63., 60., 10.),
    ]);
    assert!(!output.contains("^{"), "{output}");
    assert!(output.contains("Dose 10") && output.contains("mg"), "{output}");
    assert!(output.split_whitespace().any(|s| s == "1"), "{output}");
    let output = research_page_text(&[
        word("Dose = 10", 20., 60., 10.),
        word("2", 65., 56., 7.),
        word("mg", 73., 60., 10.),
    ]);
    assert!(!output.contains("^{"), "{output}");
    assert!(output.contains("Dose = 10") && output.contains("mg"), "{output}");
    assert!(output.split_whitespace().any(|s| s == "2"), "{output}");
}

/// 单词、组别及方括号引文均不能自动视作幂。
#[test]
fn prose_references_stay_independent() {
    for (base, marker) in [
        ("response", "2"), ("Group A", "3"), ("A", "1"), ("10", "1"),
        ("x", "[12]"), ("x", "1,2"), ("x", "1-3"),
    ] {
        let output = research_page_text(&[
            word(base, 20., 60., 10.),
            word(marker, 20. + 5. * base.chars().count() as f32, 56., 7.),
        ]);
        assert!(!output.contains("^{"), "{output}");
        assert!(output.contains(base) && output.contains(marker), "{output}");
    }
}

/// 保留化学式、双脚标、等式中的多字母变量及常见度数符号。
#[test]
fn mathematical_scripts_are_preserved() {
    let output = research_page_text(&[
        word("x", 20., 60., 10.), word("2", 25., 56., 7.), word("i", 25., 62., 7.),
        word("=", 33., 60., 10.), word("H", 42., 60., 10.), word("2", 47., 62., 7.),
        word("O", 51., 60., 10.),
        word("E = mc", 20., 80., 10.), word("2", 50., 76., 7.),
        word("37", 20., 100., 10.), word("°", 30., 96., 7.),
        word("Ca(OH)", 20., 120., 10.), word("2", 50., 122., 7.),
    ]);
    assert!(output.contains("x_{i}^{2} = H_{2}O"), "{output}");
    assert!(output.contains("E = mc^{2}"), "{output}");
    assert!(output.contains("37°"), "{output}");
    assert!(output.contains("Ca(OH)_{2}"), "{output}");
}

/// 明确等式内的数字幂以及局部孤立变量的幂仍保留。
#[test]
fn variable_and_numeric_powers_are_preserved() {
    let output = research_page_text(&[
        word("x", 20., 60., 10.), word("3", 25., 56., 7.),
        word("p = 10", 20., 80., 10.), word("2", 50., 76., 7.),
    ]);
    assert!(output.contains("x^{3}"), "{output}");
    assert!(output.contains("p = 10^{2}"), "{output}");
}

/// 求和上下限仍由大算符收取。
#[test]
fn sum_limits_are_preserved() {
    let output = research_page_text(&[
        word("∑", 25., 60., 14.), word("n", 27., 49., 7.), word("i=1", 23., 72., 7.),
    ]);
    assert_eq!(output, "∑_{i=1}^{n}");
}

//! 回归双栏正文阅读顺序、数值表格与混合页面的几何边界。
use litboard_pdf_sys::{PdfTextSource, RawTextLine, SamplePageSpec, build_sample_pdf, research_page_text};

/// 构造具备逐字坐标及物理基线的合成文本行。
fn word(text: &str, left: f32, y: f32, size: f32) -> RawTextLine {
    let mut quads = Vec::new();
    let mut x = left;
    for _ in text.chars() {
        let right = x + size * 0.5;
        quads.extend_from_slice(&[x, y - size, right, y - size, right, y, x, y]);
        x = right;
    }
    RawTextLine {
        text: text.into(),
        sizes: vec![size; text.chars().count()],
        quads,
        bbox: [left.into(), (y - size).into(), x.into(), y.into()],
        font: String::new(),
    }
}

/// 比较完整行序，避免只验证首尾而忽略中间的串行或漏行。
fn assert_order(lines: &[RawTextLine], expected: &[&str]) {
    assert_eq!(research_page_text(lines), expected.join("\n"));
}

/// 左右栏基线错开两点，重现 staggered.tsv 的阅读顺序。
#[test]
fn staggered_paragraphs() {
    let mut lines = Vec::new();
    for i in 0..4 {
        let y = 80. + 13. * i as f32;
        lines.push(word(&format!("Left-{i} continues the argument"), 20., y, 10.));
        lines.push(word(&format!("Right-{i} discusses another topic"), 300., y + 2., 10.));
    }
    assert_order(&lines, &[
        "Left-0 continues the argument", "Left-1 continues the argument",
        "Left-2 continues the argument", "Left-3 continues the argument",
        "Right-0 discusses another topic", "Right-1 discusses another topic",
        "Right-2 discusses another topic", "Right-3 discusses another topic",
    ]);
}

/// 同基线段落中右栏缺一行，保留该左栏行并继续按栏输出。
#[test]
fn missing_right_row() {
    let lines = [
        word("Left-0 starts the discussion", 20., 60., 10.),
        word("Left-1 continues the discussion", 20., 73., 10.),
        word("Left-2 ends the discussion", 20., 86., 10.),
        word("Left-3 begins another argument", 20., 99., 10.),
        word("Right-0 is a separate discussion", 300., 60., 10.),
        word("Right-1 develops the argument", 300., 73., 10.),
        word("Right-2 ends the discussion", 300., 99., 10.),
    ];
    assert_order(&lines, &[
        "Left-0 starts the discussion", "Left-1 continues the discussion",
        "Left-2 ends the discussion", "Left-3 begins another argument",
        "Right-0 is a separate discussion", "Right-1 develops the argument",
        "Right-2 ends the discussion",
    ]);
}

/// 左栏缺行，且右栏更早开始、稍晚结束。
#[test]
fn missing_left_row_with_shifted_baselines() {
    let lines = [
        word("Right starts first", 300., 60., 10.),
        word("Left starts next", 20., 62., 10.),
        word("Right continues", 300., 73., 10.),
        word("Right has an extra line", 300., 86., 10.),
        word("Left continues", 20., 88., 10.),
        word("Right has another line", 300., 99., 10.),
        word("Left finishes", 20., 101., 10.),
        word("Right finishes", 300., 112., 10.),
    ];
    assert_order(&lines, &[
        "Left starts next", "Left continues", "Left finishes", "Right starts first",
        "Right continues", "Right has an extra line", "Right has another line", "Right finishes",
    ]);
}

/// 短编号段落不能被数字开头的文本诱导成 TSV。
#[test]
fn numbered_paragraphs() {
    let mut lines = Vec::new();
    for i in 1..=3 {
        let y = 60. + 13. * i as f32;
        lines.push(word(&format!("Left statement {i}"), 20., y, 10.));
        lines.push(word(&format!("{i}. No response"), 300., y, 10.));
    }
    assert_order(&lines, &[
        "Left statement 1", "Left statement 2", "Left statement 3",
        "1. No response", "2. No response", "3. No response",
    ]);
}

/// 数字表格中的内侧、首格、尾格及仅剩一格的行仍按锚点输出。
#[test]
fn stable_table_preserves_empty_cells() {
    let mut lines = Vec::new();
    for (row, cells) in [
        ["Sample", "Capacity", "Cycles"], ["Initial", "", ""], ["A", "12.5", "120"],
        ["B", "", "60"], ["", "103.6", "900"], ["C", "", ""],
        ["D", "6.5", ""], ["E", "17.0", "60"],
    ].iter().enumerate() {
        for (col, text) in cells.iter().enumerate() {
            if !text.is_empty() {
                lines.push(word(text, 20. + col as f32 * 100., 60. + row as f32 * 13., 10.));
            }
        }
    }
    assert_order(&lines, &[
        "Sample\tCapacity\tCycles", "Initial\t\t", "A\t12.5\t120", "B\t\t60", "\t103.6\t900",
        "C\t\t", "D\t6.5\t", "E\t17.0\t60",
    ]);
}

/// 跨越分隔带的标题及正文必须留在两个双栏区段之间。
#[test]
fn mixed_page_with_spanning_rows() {
    let mut lines = Vec::new();
    let heading = "A spanning heading across both columns of the research page";
    lines.push(word(heading, 20., 40., 12.));
    for (section, base) in [("First", 60.), ("Second", 120.)] {
        for i in 0..3 {
            let y = base + 13. * i as f32;
            lines.push(word(&format!("{section} left {i}"), 20., y, 10.));
            lines.push(word(&format!("{section} right {i}"), 300., y + 2., 10.));
        }
        lines.push(word(heading, 20., base + 42., 12.));
    }
    assert_order(&lines, &[
        heading, "First left 0", "First left 1", "First left 2", "First right 0",
        "First right 1", "First right 2", heading, "Second left 0", "Second left 1",
        "Second left 2", "Second right 0", "Second right 1", "Second right 2", heading,
    ]);
}

/// 双栏区段不应跨过中间同位置的数值表格。
#[test]
fn table_between_prose_columns() {
    let mut lines = Vec::new();
    for i in 0..3 {
        let y = 40. + 13. * i as f32;
        lines.push(word(&format!("Left argument {i}"), 20., y, 10.));
        lines.push(word(&format!("Right discussion {i}"), 300., y, 10.));
    }
    for (row, (label, value)) in [("Group", "Dose"), ("A", "12.5"), ("B", "60")].iter().enumerate() {
        let y = 79. + row as f32 * 13.;
        lines.push(word(label, 20., y, 10.));
        lines.push(word(value, 300., y, 10.));
    }
    for i in 0..3 {
        let y = 118. + 13. * i as f32;
        lines.push(word(&format!("Later argument {i}"), 20., y, 10.));
        lines.push(word(&format!("Later discussion {i}"), 300., y, 10.));
    }
    assert_order(&lines, &[
        "Left argument 0", "Left argument 1", "Left argument 2", "Right discussion 0",
        "Right discussion 1", "Right discussion 2", "Group\tDose", "A\t12.5", "B\t60",
        "Later argument 0", "Later argument 1", "Later argument 2", "Later discussion 0",
        "Later discussion 1", "Later discussion 2",
    ]);
}

/// 无稳定列证据时，保留各行原来的纵向顺序。
#[test]
fn isolated_split_rows_are_not_reordered() {
    let lines = [
        word("First left", 20., 40., 10.), word("First right", 300., 42., 10.),
        word("Single wide line spanning the gutter and the whole page of text", 20., 55., 10.),
        word("Next left", 20., 68., 10.), word("Next right", 300., 70., 10.),
    ];
    assert_order(&lines, &[
        "First left", "First right", "Single wide line spanning the gutter and the whole page of text",
        "Next left", "Next right",
    ]);
}

/// 同基线的短区段证据不足以按栏重排，仍保留两段正文各自的行。
#[test]
fn isolated_aligned_prose_stays_on_separate_lines() {
    let lines = [
        word("First left argument", 20., 40., 10.), word("First right argument", 300., 40., 10.),
        word("Next left argument", 20., 53., 10.), word("Next right argument", 300., 53., 10.),
    ];
    assert_order(&lines, &[
        "First left argument", "First right argument", "Next left argument", "Next right argument",
    ]);
}

/// 长连续区段在旧的 160 行边界后仍保持一次完整的左栏输出。
#[test]
fn long_columns_do_not_split_into_chunks() {
    let mut lines = Vec::new();
    let mut expected = Vec::new();
    for (label, x, shift) in [("Left", 20., 0.), ("Right", 300., 2.)] {
        for i in 0..180 {
            let text = format!("{label} argument {i}");
            lines.push(word(&text, x, 40. + 13. * i as f32 + shift, 10.));
            expected.push(text);
        }
    }
    assert_eq!(research_page_text(&lines), expected.join("\n"));
}

/// 用与 staggered.tsv 相同的 Helvetica PDF 文本位置验证正常精读入口。
#[test]
fn staggered_pdf_page_reading_order() {
    let padding = "x".repeat(2400);
    let mut pdf = build_sample_pdf("Staggered", &[SamplePageSpec::new(600., 800., &[&padding])], &[]);
    let start = pdf.windows(7).position(|s| s == b"stream\n").unwrap() + 7;
    let length = pdf[start..].windows(9).position(|s| s == b"endstream").unwrap();
    let mut body = String::new();
    let mut expected = Vec::new();
    for (x, y, label, suffix) in [(30, 730, "Left", "includes an argument = evidence."),
        (310, 728, "Right", "presents an independent argument.")] {
        for i in 0..4 {
            let text = format!("{label}-{i} {suffix}");
            body.push_str(&format!("BT /F1 10 Tf 1 0 0 1 {x} {} Tm ({text}) Tj ET\n", y - 14 * i));
            expected.push(text);
        }
    }
    assert!(body.len() < length);
    pdf[start..start + length - 1].fill(b' ');
    pdf[start..start + body.len()].copy_from_slice(body.as_bytes());
    let source = PdfTextSource::open(&pdf).unwrap();
    assert_eq!(source.page_text(0).unwrap(), expected.join("\n"));
}

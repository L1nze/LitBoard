//! 覆盖畸形嵌套、稀疏矩阵和多字节截断边界。
#![forbid(unsafe_code)]
use super::{MathNode, parse_latex};

/// 对完整及任意字符边界截断的公式进行回归。
#[test]
fn malformed_math() {
    for env in ["align", "cases", "matrix", "pmatrix", "bmatrix", "vmatrix"] {
        let s = format!(r"\begin{{{env}}}文&\中\\🧪&\frac{{α}}{{β}}\end{{{env}}}");
        for (i, _) in s.char_indices() {
            let _ = parse_latex(&s[..i]);
            let _ = crate::math_symbols::extract_math_block(&[&s[..i]], 0);
        }
    }
    for token in ["{", r"\sqrt{", r"\frac", r"\left(", r"\begin{cases}"] {
        let _ = parse_latex(&token.repeat(500));
    }
    let sparse = format!(r"\begin{{matrix}}{}{}", "&".repeat(500), r"\\".repeat(500));
    let MathNode::Matrix { rows, .. } = parse_latex(&sparse) else { panic!("matrix") };
    assert!(rows.len() <= 64 && rows.iter().all(|r| r.len() <= 32));
}

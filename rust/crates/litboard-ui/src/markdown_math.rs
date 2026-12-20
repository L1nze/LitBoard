//! LaTeX 公式 Unicode 数学排印转换与 Markdown 表格解析渲染辅助。

use crate::theme::UiPalette;
use cpui::{FontKind, Ui};

/// 渲染块级 `$$ ... $$` 数学公式卡片（采用 CPUI `FontKind::Math` 居中排印）。
pub(crate) fn render_math_block(ui: &mut Ui<'_>, latex: &str, palette: &UiPalette) {
    let border = ui.theme().border;
    let pretty = format_latex_math(latex);
    ui.column()
        .w_fill()
        .px(10)
        .py(8)
        .items_center()
        .rounded(7)
        .bg(palette.page_bg)
        .border(1, border)
        .font(FontKind::Math)
        .children(|ui| {
            ui.text(pretty).text_size(14).text_color(palette.accent_text);
        });
}

/// 渲染管道语法 Markdown 表格（含表头底色、斑马行与单元格等宽数字）。
pub(crate) fn render_md_table(ui: &mut Ui<'_>, rows: &[Vec<String>], palette: &UiPalette) {
    let Some((header, body)) = rows.split_first() else { return };
    let border = ui.theme().border;
    ui.column()
        .w_fill()
        .rounded(7)
        .bg(palette.page_bg)
        .border(1, border)
        .children(|ui| {
            ui.row().w_fill().min_h(24).px(8).py(5).gap(6).items_center().bg(palette.surface_2).children(|ui| {
                for cell in header {
                    ui.column().w_fill().children(|ui| {
                        ui.text(cell).text_sm().font_semibold().truncate();
                    });
                }
            });
            for (idx, row) in body.iter().enumerate() {
                let bg = if idx.is_multiple_of(2) { palette.page_bg } else { palette.card_bg };
                ui.row().w_fill().min_h(22).px(8).py(4).gap(6).items_center().bg(bg).border(1, border).children(|ui| {
                    for cell in row {
                        ui.column().w_fill().children(|ui| {
                            ui.text(cell).text_sm().tabular_nums(true).truncate();
                        });
                    }
                });
            }
        });
}

/// 判断一行是否为 Markdown 表格行（至少含两个 `|`）。
pub(crate) fn is_table_line(trimmed: &str) -> bool {
    trimmed.starts_with('|') && trimmed.ends_with('|') && trimmed.matches('|').count() >= 2
}

/// 判断一行是否为 Markdown 表格分隔行（如 `| --- | :---: |`）。
pub(crate) fn is_table_sep(trimmed: &str) -> bool {
    is_table_line(trimmed)
        && trimmed.chars().all(|c| matches!(c, '|' | '-' | ':' | ' '))
        && trimmed.contains('-')
}

/// 拆分单行 Markdown 表格单元格文本（清理简单包裹反引号与粗体星号）。
pub(crate) fn split_table_cells(trimmed: &str) -> Vec<String> {
    let inner = trimmed.trim_matches('|');
    inner
        .split('|')
        .map(|s| s.trim().trim_matches('`').trim_matches('*').to_owned())
        .collect()
}

/// 将常见 LaTeX 数学命令、分式与上下标转为可读 Unicode 数学表达式。
pub(crate) fn format_latex_math(raw: &str) -> String {
    let mut out = expand_frac(raw.trim());
    const MAP: [(&str, &str); 32] = [
        ("\\alpha", "α"), ("\\beta", "β"), ("\\gamma", "γ"), ("\\delta", "δ"),
        ("\\epsilon", "ε"), ("\\theta", "θ"), ("\\lambda", "λ"), ("\\mu", "μ"),
        ("\\pi", "π"), ("\\sigma", "σ"), ("\\omega", "ω"), ("\\Delta", "Δ"),
        ("\\Sigma", "Σ"), ("\\Omega", "Ω"), ("\\sum", "∑"), ("\\prod", "∏"),
        ("\\int", "∫"), ("\\infty", "∞"), ("\\partial", "∂"), ("\\nabla", "∇"),
        ("\\sqrt", "√"), ("\\leq", "≤"), ("\\le", "≤"), ("\\geq", "≥"),
        ("\\ge", "≥"), ("\\neq", "≠"), ("\\approx", "≈"), ("\\times", "×"),
        ("\\cdot", "·"), ("\\pm", "±"), ("\\to", "→"), ("\\in", "∈"),
    ];
    for (cmd, sym) in MAP {
        out = out.replace(cmd, sym);
    }
    replace_scripts(&out)
}

/// 将简单 `\frac{a}{b}` 展开为 `(a)/(b)`。
fn expand_frac(input: &str) -> String {
    let mut s = input.to_owned();
    while let Some(pos) = s.find("\\frac{") {
        let rest = &s[pos + 6..];
        let Some(end_a) = rest.find("}{") else { break };
        let after_a = &rest[end_a + 2..];
        let Some(end_b) = after_a.find('}') else { break };
        let num = &rest[..end_a];
        let den = &after_a[..end_b];
        let replacement = format!("({num})/({den})");
        let total_len = 6 + end_a + 2 + end_b + 1;
        s.replace_range(pos..pos + total_len, &replacement);
    }
    s
}

/// 将简单上标 `^2` / `^n` 与下标 `_i` / `_0` 转换为 Unicode 上下标字符。
fn replace_scripts(input: &str) -> String {
    let chars: Vec<char> = input.chars().collect();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < chars.len() {
        if (chars[i] == '^' || chars[i] == '_') && i + 1 < chars.len() {
            let is_sup = chars[i] == '^';
            if let Some(mapped) = map_script_char(chars[i + 1], is_sup) {
                out.push(mapped);
                i += 2;
                continue;
            }
        }
        if chars[i] != '{' && chars[i] != '}' {
            out.push(chars[i]);
        }
        i += 1;
    }
    out
}

/// 映射常见单字符上下标到 Unicode 数学字符。
fn map_script_char(c: char, sup: bool) -> Option<char> {
    if sup {
        match c {
            '0' => Some('⁰'), '1' => Some('¹'), '2' => Some('²'), '3' => Some('³'),
            '4' => Some('⁴'), '5' => Some('⁵'), '6' => Some('⁶'), '7' => Some('⁷'),
            '8' => Some('⁸'), '9' => Some('⁹'), 'n' => Some('ⁿ'), 'i' => Some('ⁱ'),
            '+' => Some('⁺'), '-' => Some('⁻'), _ => None,
        }
    } else {
        match c {
            '0' => Some('₀'), '1' => Some('₁'), '2' => Some('₂'), '3' => Some('₃'),
            '4' => Some('₄'), '5' => Some('₅'), '6' => Some('₆'), '7' => Some('₇'),
            '8' => Some('₈'), '9' => Some('₉'), 'i' => Some('ᵢ'), 'j' => Some('ⱼ'),
            'k' => Some('ₖ'), 'n' => Some('ₙ'), 'x' => Some('ₓ'), _ => None,
        }
    }
}

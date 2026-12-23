//! 二维 LaTeX 数学公式原生 CPUI 排版器与 Markdown 管道表格渲染器。
//! 将 `math_parser::MathNode` 渲染为真正的堆叠分式、上下标、大型算子、根式、重音与矩阵。

use crate::math_parser::{MathNode, MathStyle, parse_latex};
use crate::math_symbols::combining_accent;
use crate::theme::UiPalette;
use cpui::{Color, FontKind, Ui};

/// 渲染块级 `$$ ... $$` / `\[ ... \]` 数学公式卡片（居中二维排印，窄栏自动在算子处优雅折行）。
pub(crate) fn render_math_block(ui: &mut Ui<'_>, latex: &str, palette: &UiPalette) {
    let border = ui.theme().border;
    let color = ui.theme().foreground;
    let ast = parse_latex(latex);
    ui.column()
        .w_fill()
        .px(10)
        .py(9)
        .items_center()
        .rounded(7)
        .bg(palette.page_bg)
        .border(1, border)
        .font(FontKind::Math)
        .children(|ui| {
            render_top_math(ui, &ast, 14.5, true, color);
        });
}

/// 渲染行内 `$ ... $` / `\( ... \)` 二维数学表达式（紧凑嵌入段落流）。
pub(crate) fn render_math_inline(ui: &mut Ui<'_>, latex: &str, color: Color) {
    let ast = parse_latex(latex);
    ui.row().items_center().px(2).font(FontKind::Math).children(|ui| {
        render_math_node(ui, &ast, 12.5, false, color);
    });
}

/// 顶层块级公式支持在超宽时按顶层原子优雅换行，同时保持居中对齐。
fn render_top_math(ui: &mut Ui<'_>, node: &MathNode, size: f32, display: bool, color: Color) {
    if let MathNode::Seq(items) = node {
        ui.flow().w_fill().justify_center().items_center().gap(1).children(|ui| {
            for item in items {
                render_math_node(ui, item, size, display, color);
            }
        });
    } else {
        render_math_node(ui, node, size, display, color);
    }
}

/// 递归将 `MathNode` 渲染为二维 CPUI 数学排版节点。
fn render_math_node(ui: &mut Ui<'_>, node: &MathNode, size: f32, display: bool, color: Color) {
    match node {
        MathNode::Seq(items) => {
            ui.row().items_center().gap(0).children(|ui| {
                for item in items {
                    render_math_node(ui, item, size, display, color);
                }
            });
        }
        MathNode::Ident(s) => {
            ui.text(s).font(FontKind::Math).text_size(size).italic().text_color(color);
        }
        MathNode::Number(s) => {
            ui.text(s).font(FontKind::Math).text_size(size).text_color(color);
        }
        MathNode::Op(s) => {
            ui.row().px(3).items_center().children(|ui| {
                ui.text(s).font(FontKind::Math).text_size(size).text_color(color);
            });
        }
        MathNode::Styled(s, style) => render_styled_text(ui, s, *style, size, color),
        MathNode::Frac { num, den } => render_frac(ui, num, den, size, color),
        MathNode::Script { base, sup, sub } => render_script(ui, base, sup.as_deref(), sub.as_deref(), size, display, color),
        MathNode::BigOp { sym, sup, sub } => render_big_op(ui, sym, sup.as_deref(), sub.as_deref(), size, display, color),
        MathNode::Sqrt { index, body } => render_sqrt(ui, index.as_deref(), body, size, color),
        MathNode::Accent { mark, overline, body } => render_accent(ui, mark, *overline, body, size, color),
        MathNode::Delim { left, right, body } => render_delim(ui, left, right, body, size, display, color),
        MathNode::Matrix { left, right, rows } => render_matrix(ui, left, right, rows, size, color),
    }
}

/// 渲染正体/粗体/黑板粗体/花体数学文本。
fn render_styled_text(ui: &mut Ui<'_>, text: &str, style: MathStyle, size: f32, color: Color) {
    let t = ui.text(text).font(FontKind::Math).text_size(size).text_color(color);
    if style == MathStyle::Bold {
        t.font_bold();
    }
}

/// 渲染上下堆叠分式（分子 + 1.2px 分数线 + 分母）。
fn render_frac(ui: &mut Ui<'_>, num: &MathNode, den: &MathNode, size: f32, color: Color) {
    let sub = (size * 0.84).max(9.5);
    ui.column().items_center().gap(1).px(3).children(|ui| {
        ui.row().px(2).items_center().children(|ui| render_math_node(ui, num, sub, false, color));
        ui.column().w_fill().min_w(14).h(1).bg(color);
        ui.row().px(2).items_center().children(|ui| render_math_node(ui, den, sub, false, color));
    });
}

/// 渲染基底与上下标（支持单独上标、单独下标或双标堆叠）。
fn render_script(
    ui: &mut Ui<'_>,
    base: &MathNode,
    sup: Option<&MathNode>,
    sub: Option<&MathNode>,
    size: f32,
    display: bool,
    color: Color,
) {
    let s_sz = (size * 0.70).max(8.5);
    ui.row().items_center().gap(0).children(|ui| {
        render_math_node(ui, base, size, display, color);
        match (sup, sub) {
            (Some(hi), Some(lo)) => {
                ui.column().gap(0).pl(1).children(|ui| {
                    render_math_node(ui, hi, s_sz, false, color);
                    render_math_node(ui, lo, s_sz, false, color);
                });
            }
            (Some(hi), None) => {
                ui.column().pb((size * 0.44).round()).pl(1).children(|ui| {
                    render_math_node(ui, hi, s_sz, false, color);
                });
            }
            (None, Some(lo)) => {
                ui.column().pt((size * 0.38).round()).pl(1).children(|ui| {
                    render_math_node(ui, lo, s_sz, false, color);
                });
            }
            (None, None) => {}
        }
    });
}

/// 渲染大型算子（块级模式下上下限居中堆叠在算子上下方）。
fn render_big_op(
    ui: &mut Ui<'_>,
    sym: &str,
    sup: Option<&MathNode>,
    sub: Option<&MathNode>,
    size: f32,
    display: bool,
    color: Color,
) {
    let lim_sz = (size * 0.66).max(8.5);
    let op_sz = if sym == "lim" { size } else if display { size * 1.42 } else { size * 1.15 };
    if display {
        ui.column().items_center().gap(0).px(3).children(|ui| {
            if let Some(hi) = sup { render_math_node(ui, hi, lim_sz, false, color); }
            ui.text(sym).font(FontKind::Math).text_size(op_sz).text_color(color);
            if let Some(lo) = sub { render_math_node(ui, lo, lim_sz, false, color); }
        });
    } else {
        let base = MathNode::Styled(sym.to_owned(), MathStyle::Roman);
        render_script(ui, &base, sup, sub, op_sz, false, color);
    }
}

/// 渲染矢量根号与顶部横线（支持 `\sqrt[n]{body}` 根指数，根号高度自适应内容）。
fn render_sqrt(ui: &mut Ui<'_>, index: Option<&MathNode>, body: &MathNode, size: f32, color: Color) {
    ui.row().items_stretch().gap(0).px(1).children(|ui| {
        if let Some(idx) = index {
            ui.column().pb((size * 0.5).round()).children(|ui| {
                render_math_node(ui, idx, (size * 0.65).max(8.5), false, color);
            });
        }
        ui.canvas(10, cpui::Sizing::FILL).paint(|p| {
            let (w, ch) = p.size();
            p.line((0.5, ch * 0.60), (w * 0.30, ch * 0.54), 1.1, color);
            p.line((w * 0.30, ch * 0.54), (w * 0.56, ch * 0.90), 1.4, color);
            p.line((w * 0.56, ch * 0.90), (w, 0.8), 1.2, color);
        });
        ui.column().gap(0).children(|ui| {
            ui.column().w_fill().min_w(10).h(1).bg(color);
            ui.row().px(2).pt(2).items_center().children(|ui| {
                render_math_node(ui, body, (size * 0.94).max(10.0), false, color);
            });
        });
    });
}

/// 渲染顶部重音（单字符优先用 Unicode 组合重音符保持基线一致，长表达式上方叠画）。
fn render_accent(
    ui: &mut Ui<'_>,
    mark: &str,
    overline: bool,
    body: &MathNode,
    size: f32,
    color: Color,
) {
    if !overline
        && let MathNode::Ident(base) = body
        && base.chars().count() == 1
        && let Some(comb) = combining_accent(mark)
    {
        ui.text(format!("{base}{comb}")).font(FontKind::Math).text_size(size).italic().text_color(color);
        return;
    }
    ui.column().items_center().gap(0).children(|ui| {
        if overline {
            ui.column().w_fill().min_w(8).h(1).bg(color);
        } else {
            ui.text(mark).font(FontKind::Math).text_size((size * 0.68).max(8.0)).text_color(color);
        }
        render_math_node(ui, body, size, false, color);
    });
}

/// 渲染自适应高度的成对定界符（`\left( ... \right)`）。
fn render_delim(
    ui: &mut Ui<'_>,
    left: &str,
    right: &str,
    body: &MathNode,
    size: f32,
    display: bool,
    color: Color,
) {
    let delim_sz = if is_tall_node(body) { size * 1.45 } else { size * 1.05 };
    ui.row().items_center().gap(1).children(|ui| {
    if !left.is_empty() { ui.text(left).font(FontKind::Math).text_size(delim_sz).text_color(color); }
    render_math_node(ui, body, size, display, color);
    if !right.is_empty() { ui.text(right).font(FontKind::Math).text_size(delim_sz).text_color(color); }
    });
}

/// 渲染矩阵、方程组与分段函数环境。
fn render_matrix(
    ui: &mut Ui<'_>,
    left: &str, right: &str, rows: &[Vec<MathNode>],
    size: f32,
    color: Color,
) {
    let delim_sz = (size * (rows.len().max(1) as f32 * 0.85)).clamp(size, size * 2.4);
    let cell_sz = (size * 0.90).max(10.0);
    ui.row().items_center().gap(3).children(|ui| {
        if !left.is_empty() {
            ui.text(left).font(FontKind::Math).text_size(delim_sz).text_color(color);
        }
        let cols = rows.iter().map(Vec::len).max().unwrap_or(0);
        ui.row().gap(10).children(|ui| {
            for col in 0..cols {
                ui.column().items_center().gap(3).children(|ui| {
                    for row in rows {
                        if let Some(cell) = row.get(col) { render_math_node(ui, cell, cell_sz, false, color); }
                        else { ui.text(" ").text_size(cell_sz); }
                    }
                });
            }
        });
        if !right.is_empty() {
            ui.text(right).font(FontKind::Math).text_size(delim_sz).text_color(color);
        }
    });
}

/// 判断子树是否包含分式/大型算子/矩阵以自动放大外层定界符。
fn is_tall_node(node: &MathNode) -> bool {
    match node {
        MathNode::Frac { .. } | MathNode::BigOp { .. } | MathNode::Matrix { .. } => true,
        MathNode::Seq(items) => items.iter().any(is_tall_node),
        MathNode::Script { base, .. } | MathNode::Sqrt { body: base, .. } | MathNode::Delim { body: base, .. } => {
            is_tall_node(base)
        }
        _ => false,
    }
}

/// 渲染管道语法 Markdown 表格（支持表头底色、斑马行与单元格内嵌行内 LaTeX 公式）。
pub(crate) fn render_md_table(ui: &mut Ui<'_>, rows: &[Vec<String>], palette: &UiPalette) {
    let Some((header, body)) = rows.split_first() else { return };
    let border = ui.theme().border;
    let fg = ui.theme().foreground;
    ui.column().w_fill().rounded(7).bg(palette.page_bg).border(1, border).children(|ui| {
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
                        if let Some(inner) = cell.strip_prefix('$').and_then(|s| s.strip_suffix('$'))
                            && !inner.is_empty()
                        {
                            render_math_inline(ui, inner, fg);
                        } else {
                            ui.text(cell).text_sm().tabular_nums(true).truncate();
                        }
                    });
                }
            });
        }
    });
}

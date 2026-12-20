//! 原生 CPUI Markdown 渲染器（严格对照 `js/markdown.js` + `js/agentchatrich.js` 实现）。
//! 支持标题、粗斜体、行内代码、删除线、引用块、代码块、列表、任务框、表格与完整二维 LaTeX 公式。

use crate::markdown_math::{render_math_block, render_math_inline, render_md_table};
use crate::math_symbols::{
    InlineSeg, extract_math_block, is_table_line, is_table_sep, split_inline_math,
    split_table_cells,
};
use crate::theme::UiPalette;
use cpui::{Color, IconName, Ui};

/// 解析并声明式渲染 Markdown 文本块（用于阅读笔记预览、独立笔记与 AI 对话流）。
pub(crate) fn render_markdown(ui: &mut Ui<'_>, source: &str, palette: &UiPalette) {
    let lines: Vec<&str> = source.lines().collect();
    let mut i = 0;
    ui.column().w_fill().gap(5).children(|ui| {
        while i < lines.len() {
            let trimmed = lines[i].trim();
            if trimmed.is_empty() {
                i += 1;
                continue;
            }
            if trimmed.starts_with("```") {
                i = render_code_fence(ui, &lines, i, palette);
            } else if let Some(next_i) = try_consume_math_block(ui, &lines, i, palette) {
                i = next_i;
            } else if is_table_line(trimmed) && lines.get(i + 1).is_some_and(|l| is_table_sep(l.trim())) {
                i = consume_table_block(ui, &lines, i, palette);
            } else {
                render_single_line(ui, trimmed, palette);
                i += 1;
            }
        }
    });
}

/// 对照 `js/markdown.js` `mathBlock` 规则消费独立行 `$$...$$`（同行/跨行）与 `\[...\]`；未闭合时不消费。
fn try_consume_math_block(ui: &mut Ui<'_>, lines: &[&str], start: usize, palette: &UiPalette) -> Option<usize> {
    let (body, next_idx) = extract_math_block(lines, start)?;
    render_math_block(ui, &body, palette);
    Some(next_idx)
}

/// 解析并渲染连续 Markdown 管道表格块。
fn consume_table_block(ui: &mut Ui<'_>, lines: &[&str], start: usize, palette: &UiPalette) -> usize {
    let mut rows = vec![split_table_cells(lines[start].trim())];
    let mut idx = start + 2;
    while idx < lines.len() && is_table_line(lines[idx].trim()) {
        rows.push(split_table_cells(lines[idx].trim()));
        idx += 1;
    }
    render_md_table(ui, &rows, palette);
    idx
}

/// 渲染单个非块级 Markdown 行（标题、分隔线、引用、任务、列表或段落）。
fn render_single_line(ui: &mut Ui<'_>, trimmed: &str, palette: &UiPalette) {
    let fg = ui.theme().foreground;
    if trimmed == "---" || trimmed == "***" {
        ui.separator();
    } else if let Some(rest) = trimmed.strip_prefix("### ") {
        ui.text(rest).text_size(13).font_bold().text_color(fg);
    } else if let Some(rest) = trimmed.strip_prefix("## ") {
        ui.text(rest).text_size(14).font_bold().text_color(fg);
    } else if let Some(rest) = trimmed.strip_prefix("# ") {
        ui.text(rest).text_size(15).font_bold().text_color(palette.accent_text);
    } else if let Some(rest) = trimmed.strip_prefix("> ") {
        render_blockquote(ui, rest, palette);
    } else if let Some(rest) = trimmed.strip_prefix("- [x] ").or_else(|| trimmed.strip_prefix("- [X] ")) {
        render_task_item(ui, rest, true, palette);
    } else if let Some(rest) = trimmed.strip_prefix("- [ ] ") {
        render_task_item(ui, rest, false, palette);
    } else if let Some(rest) = trimmed.strip_prefix("- ").or_else(|| trimmed.strip_prefix("* ")) {
        render_bullet_item(ui, rest, palette);
    } else if let Some((num, rest)) = split_ordered_item(trimmed) {
        render_ordered_item(ui, num, rest, palette);
    } else {
        render_inline_line(ui, trimmed, fg, palette);
    }
}

/// 渲染围栏代码块（带可选语言角标与等宽背景卡片）。
fn render_code_fence(ui: &mut Ui<'_>, lines: &[&str], start: usize, palette: &UiPalette) -> usize {
    let lang = lines[start].trim().trim_start_matches('`').trim();
    let mut end = start + 1;
    let mut body = Vec::new();
    while end < lines.len() && !lines[end].trim().starts_with("```") {
        body.push(lines[end]);
        end += 1;
    }
    let border = ui.theme().border;
    ui.column().w_fill().p(8).gap(4).rounded(7).bg(palette.page_bg).border(1, border).children(|ui| {
        if !lang.is_empty() {
            ui.text(lang).text_sm().muted().mono();
        }
        ui.text(body.join("\n")).text_sm().mono();
    });
    if end < lines.len() { end + 1 } else { end }
}

/// 渲染左带强调色竖条的引用块。
fn render_blockquote(ui: &mut Ui<'_>, text: &str, palette: &UiPalette) {
    let accent = ui.theme().accent;
    ui.row().w_fill().gap(8).px(8).py(5).rounded(6).bg(palette.accent_soft).children(|ui| {
        ui.column().w(3).h_fill().rounded(2).bg(accent);
        render_inline_line(ui, text, palette.text_secondary, palette);
    });
}

/// 渲染任务列表勾选条目（`- [x]` / `- [ ]`）。
fn render_task_item(ui: &mut Ui<'_>, text: &str, done: bool, palette: &UiPalette) {
    let icon = if done { IconName::SquareCheck } else { IconName::Circle };
    let color = if done { palette.green_text } else { ui.theme().muted_foreground };
    let fg = if done { ui.theme().muted_foreground } else { ui.theme().foreground };
    ui.row().w_fill().gap(6).items_start().children(|ui| {
        ui.icon(icon).size(13).text_color(color);
        render_inline_line(ui, text, fg, palette);
    });
}

/// 渲染无序列表圆点条目。
fn render_bullet_item(ui: &mut Ui<'_>, text: &str, palette: &UiPalette) {
    ui.row().w_fill().gap(6).items_start().children(|ui| {
        ui.text("•").text_sm().font_bold().text_color(palette.accent_text);
        render_inline_line(ui, text, ui.theme().foreground, palette);
    });
}

/// 渲染有序列表数字条目。
fn render_ordered_item(ui: &mut Ui<'_>, num: &str, text: &str, palette: &UiPalette) {
    ui.row().w_fill().gap(6).items_start().children(|ui| {
        ui.text(format_args!("{num}.")).text_sm().font_semibold().text_color(palette.accent_text).tabular_nums(true);
        render_inline_line(ui, text, ui.theme().foreground, palette);
    });
}

/// 解析有序列表前缀（如 `1. 正文`）。
fn split_ordered_item(trimmed: &str) -> Option<(&str, &str)> {
    let dot = trimmed.find(". ")?;
    let num = &trimmed[..dot];
    (!num.is_empty() && num.chars().all(|c| c.is_ascii_digit())).then_some((num, &trimmed[dot + 2..]))
}

/// 渲染单行内容：含数学公式时用流式布局混排二维公式与正文，否则走原生 `rich_text`。
fn render_inline_line(ui: &mut Ui<'_>, line: &str, base_color: Color, palette: &UiPalette) {
    let segs = split_inline_math(line);
    if segs.iter().all(|s| matches!(s, InlineSeg::Prose(_))) {
        render_inline_rich(ui, line, base_color, palette, true);
        return;
    }
    let mut flow_buf: Vec<InlineSeg<'_>> = Vec::new();
    for seg in segs {
        if let InlineSeg::DisplayMath(body) = seg {
            flush_inline_flow(ui, &flow_buf, base_color, palette);
            flow_buf.clear();
            render_math_block(ui, body, palette);
        } else {
            flow_buf.push(seg);
        }
    }
    flush_inline_flow(ui, &flow_buf, base_color, palette);
}

/// 将连续正文与行内公式片段渲染为自适应换行的 `ui.flow()` 混排行。
fn flush_inline_flow(ui: &mut Ui<'_>, segs: &[InlineSeg<'_>], base_color: Color, palette: &UiPalette) {
    if segs.is_empty() {
        return;
    }
    ui.flow().w_fill().items_center().gap(2).children(|ui| {
        for seg in segs {
            match seg {
                InlineSeg::Prose(text) if !text.is_empty() => {
                    render_inline_rich(ui, text, base_color, palette, false);
                }
                InlineSeg::InlineMath(tex) => render_math_inline(ui, tex, base_color),
                _ => {}
            }
        }
    });
}

/// 使用 CPUI `rich_text` 解析行内 `**粗体**`、`*斜体*`、`` `代码` ``、`~~删除线~~` 与 `[链接](url)`。
fn render_inline_rich(ui: &mut Ui<'_>, line: &str, base_color: Color, palette: &UiPalette, fill: bool) {
    let accent = palette.accent_text;
    let rt = ui
        .rich_text::<()>(|t| {
            let mut rest = line;
            while !rest.is_empty() {
                if let Some((content, after)) = take_delimited(rest, "**") {
                    t.bold(content);
                    rest = after;
                } else if let Some((content, after)) = take_delimited(rest, "`") {
                    t.code(content);
                    rest = after;
                } else if let Some((content, after)) = take_delimited(rest, "~~") {
                    t.text(content).line_through().muted();
                    rest = after;
                } else if let Some((content, after)) = take_delimited(rest, "*") {
                    t.italic(content);
                    rest = after;
                } else if let Some((label, after)) = take_md_link(rest) {
                    t.text(label).text_color(accent).underline();
                    rest = after;
                } else {
                    let next_pos = next_special_offset(rest);
                    t.text(&rest[..next_pos]);
                    rest = &rest[next_pos..];
                }
            }
        })
        .text_sm()
        .text_color(base_color)
        .selectable();
    if fill { rt.w_fill(); }
}

/// 提取成对分隔符包裹的行内片段。
fn take_delimited<'a>(s: &'a str, delim: &str) -> Option<(&'a str, &'a str)> {
    let after_open = s.strip_prefix(delim)?;
    let close = after_open.find(delim)?;
    (close > 0).then(|| (&after_open[..close], &after_open[close + delim.len()..]))
}

/// 提取 `[标签](链接)` 语法中的展示文字。
fn take_md_link(s: &str) -> Option<(&str, &str)> {
    let after_open = s.strip_prefix('[')?;
    let mid = after_open.find("](")?;
    let rest = &after_open[mid + 2..];
    let end = rest.find(')')?;
    Some((&after_open[..mid], &rest[end + 1..]))
}

/// 查找下一个可能触发行内样式的字节偏移（至少前进一个完整 UTF-8 字符）。
fn next_special_offset(s: &str) -> usize {
    let first_len = s.chars().next().map_or(0, char::len_utf8);
    match s[first_len..].find(['*', '`', '~', '[']) {
        Some(idx) => first_len + idx,
        None => s.len(),
    }
}

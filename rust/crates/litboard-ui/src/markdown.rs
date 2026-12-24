//! 原生 CPUI Markdown 渲染器：支持标题、粗斜体、代码、引用、列表、表格、二维 LaTeX 与可点击 `litboard://` 深链。

use crate::ai_state::AgentAction;
use crate::markdown_links::{markdown_link, next_internal};
use crate::markdown_math::{render_math_block, render_math_inline, render_md_table};
use crate::math_symbols::{
    InlineSeg, extract_math_block, is_table_line, is_table_sep, split_inline_math,
    split_table_cells,
};
use crate::state::UiAction;
use crate::theme::UiPalette;
use cpui::{Color, IconName, Ui};
/// 提示旧版正文编辑后会转换格式。
pub(crate) fn legacy_note_notice(ui: &mut Ui<'_>) {
    legacy_note_notice_in(ui, crate::UiLanguage::ZhCn);
}

/// 按界面语言说明旧笔记的格式转换。
pub(crate) fn legacy_note_notice_in(ui: &mut Ui<'_>, language: crate::UiLanguage) {
    ui.text(crate::research_view::t(language, "编辑正文后将保存为 Markdown，并保留原始 HTML。",
        "Editing saves the note as Markdown and keeps the original HTML.")).text_sm().muted();
}

/// 渲染只读内容并处理代码复制。
pub(crate) fn render_markdown(ui: &mut Ui<'_>, source: &str, palette: &UiPalette) {
    let mut ignored = Vec::new();
    render_markdown_interactive(ui, source, palette, &mut ignored);
    for action in ignored {
        if let UiAction::CopyCitation(text) = action { ui.copy_text(text); }
    }
}
/// 渲染交互式 Markdown。
pub(crate) fn render_markdown_interactive(ui: &mut Ui<'_>, source: &str, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let lines: Vec<&str> = source.split_terminator('\n').collect();
    let (mut i, mut excerpt, mut explicit_backlink) = (0, None, false);
    ui.column().w_fill().gap(5).children(|ui| {
        while let Some(line) = lines.get(i) {
            let trimmed = line.trim();
            if trimmed.is_empty() { i += 1; continue; }
            if trimmed.starts_with("<!--lbex ") {
                (excerpt, explicit_backlink) = (Some(trimmed), false);
            } else if trimmed == "<!--/lbex-->" {
                if let Some(marker) = excerpt.take().filter(|_| !explicit_backlink) {
                    render_legacy_backlink(ui, marker, palette, actions);
                }
            } else if let Some((alt, src, _)) = trimmed.strip_prefix('!').and_then(markdown_link) {
                image_card(ui, alt, src, palette);
            } else if trimmed.starts_with("```") { i = render_code_fence(ui, &lines, i, palette, actions); continue;
            } else if let Some(next_i) = try_consume_math_block(ui, &lines, i, palette) {
                i = next_i; continue;
            } else if is_table_line(trimmed) && lines.get(i + 1).is_some_and(|l| is_table_sep(l.trim())) {
                i = consume_table_block(ui, &lines, i, palette); continue;
            } else {
                explicit_backlink |= trimmed.starts_with("[↩") && next_internal(trimmed).is_some();
                render_single_line(ui, trimmed, palette, actions);
            }
            i += 1;
        }
    });
}
/// 消费独立行 `$$...$$` 与 `\[...\]` 块级公式；未闭合时不消费。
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
fn render_single_line(ui: &mut Ui<'_>, trimmed: &str, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let fg = ui.theme().foreground;
    if trimmed == "---" || trimmed == "***" { ui.separator(); }
    else if let Some(rest) = trimmed.strip_prefix("### ") { ui.text(rest).text_size(13).font_bold().text_color(fg).selectable(); }
    else if let Some(rest) = trimmed.strip_prefix("## ") { ui.text(rest).text_size(14).font_bold().text_color(fg).selectable(); }
    else if let Some(rest) = trimmed.strip_prefix("# ") { ui.text(rest).text_size(15).font_bold().text_color(palette.accent_text).selectable(); }
    else if let Some(rest) = trimmed.strip_prefix("> ") { render_blockquote(ui, rest, palette, actions); }
    else if let Some(rest) = trimmed.strip_prefix("- [x] ").or_else(|| trimmed.strip_prefix("- [X] ")) { render_task_item(ui, rest, true, palette, actions); }
    else if let Some(rest) = trimmed.strip_prefix("- [ ] ") { render_task_item(ui, rest, false, palette, actions); }
    else if let Some(rest) = trimmed.strip_prefix("- ").or_else(|| trimmed.strip_prefix("* ")) { render_bullet_item(ui, rest, palette, actions); }
    else if let Some((num, rest)) = split_ordered_item(trimmed) { render_ordered_item(ui, num, rest, palette, actions); }
    else { render_inline_line(ui, trimmed, fg, palette, actions); }
}
/// 渲染围栏代码块（带可选语言角标与等宽背景卡片）。
fn render_code_fence(ui: &mut Ui<'_>, lines: &[&str], start: usize, palette: &UiPalette, actions: &mut Vec<UiAction>) -> usize {
    let lang = lines[start].trim().trim_start_matches('`').trim();
    let (mut end, mut body) = (start + 1, Vec::new());
    let fence = lines[start].trim().len() - lines[start].trim().trim_start_matches('`').len();
    while end < lines.len() && !(lines[end].trim().len() >= fence && lines[end].trim().trim_matches('`').is_empty()) {
        body.push(lines[end]);
        end += 1;
    }
    let mut code = body.join("\n");
    if end < lines.len() && code.ends_with('\r') { code.pop(); }
    let border = ui.theme().border;
    ui.column().w_fill().p(8).gap(4).rounded(7).bg(palette.page_bg).border(1, border).children(|ui| {
        ui.row().w_fill().items_center().children(|ui| {
            ui.text(if lang.is_empty() { "text" } else { lang }).text_sm().muted().mono();
            ui.spacer();
            if ui.button(palette.t("复制代码","Copy code")).small().ghost().icon(IconName::Copy).clicked() {
                actions.push(UiAction::CopyCitation(code.clone()));
            }
        });
        ui.text(code).text_sm().mono().selectable();
    });
    if end < lines.len() { end + 1 } else { end }
}
/// 渲染左带强调色竖条的引用块。
fn render_blockquote(ui: &mut Ui<'_>, text: &str, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let accent = ui.theme().accent;
    ui.row().w_fill().gap(8).px(8).py(5).rounded(6).bg(palette.accent_soft).children(|ui| {
        ui.column().w(3).h_fill().rounded(2).bg(accent);
        render_inline_line(ui, text, palette.text_secondary, palette, actions);
    });
}
/// 渲染任务列表勾选条目（`- [x]` / `- [ ]`）。
fn render_task_item(ui: &mut Ui<'_>, text: &str, done: bool, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let icon = if done { IconName::SquareCheck } else { IconName::Circle };
    let color = if done { palette.green_text } else { ui.theme().muted_foreground };
    let fg = if done { ui.theme().muted_foreground } else { ui.theme().foreground };
    ui.row().w_fill().gap(6).items_start().children(|ui| {
        ui.icon(icon).size(13).text_color(color);
        render_inline_line(ui, text, fg, palette, actions);
    });
}
/// 渲染无序列表圆点条目。
fn render_bullet_item(ui: &mut Ui<'_>, text: &str, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    ui.row().w_fill().gap(6).items_start().children(|ui| {
        ui.text("•").text_sm().font_bold().text_color(palette.accent_text);
        render_inline_line(ui, text, ui.theme().foreground, palette, actions);
    });
}
/// 渲染有序列表数字条目。
fn render_ordered_item(ui: &mut Ui<'_>, num: &str, text: &str, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    ui.row().w_fill().gap(6).items_start().children(|ui| {
        ui.text(format_args!("{num}.")).text_sm().font_semibold().text_color(palette.accent_text).tabular_nums(true);
        render_inline_line(ui, text, ui.theme().foreground, palette, actions);
    });
}
/// 解析有序列表前缀（如 `1. 正文`）。
fn split_ordered_item(trimmed: &str) -> Option<(&str, &str)> {
    let dot = trimmed.find(". ")?;
    let num = &trimmed[..dot];
    (!num.is_empty() && num.chars().all(|c| c.is_ascii_digit())).then_some((num, &trimmed[dot + 2..]))
}

/// 混排单行正文、深链与公式。
fn render_inline_line(ui: &mut Ui<'_>, line: &str, base_color: Color, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    if next_internal(line).is_some() {
        render_line_with_litboard_links(ui, line, base_color, palette, actions);
        return;
    }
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

/// 混排正文与可点击深链。
fn render_line_with_litboard_links(
    ui: &mut Ui<'_>,
    line: &str,
    base_color: Color,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    ui.flow().w_fill().items_center().gap(4).children(|ui| {
        let mut rest = line;
        while !rest.is_empty() {
            if let Some((before, label, url, after)) = next_internal(rest) {
                if !before.is_empty() { render_inline_rich(ui, before, base_color, palette, false); }
                render_backlink_button(ui, label, url, actions);
                rest = after;
            } else {
                render_inline_rich(ui, rest, base_color, palette, false);
                break;
            }
        }
    });
}

/// 渲染紧凑的 `litboard://` 可点击内联跳转按钮。
fn render_backlink_button(ui: &mut Ui<'_>, label: &str, url: &str, actions: &mut Vec<UiAction>) {
    if ui.button(label).outline().small().tooltip(url).clicked() {
        actions.push(UiAction::Agent(AgentAction::JumpToLitboardLink(url.to_owned())));
    }
}

/// 点击时由应用解析完整的旧摘录元数据。
fn render_legacy_backlink(ui: &mut Ui<'_>, marker: &str, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    if ui.button(palette.t("↩ 定位原文", "↩ Go to source")).outline().small().clicked() {
        actions.push(UiAction::Agent(AgentAction::JumpToExcerpt(marker.to_owned())));
    }
}

/// 将连续正文与行内公式片段渲染为自适应换行的 `ui.flow()` 混排行。
fn flush_inline_flow(ui: &mut Ui<'_>, segs: &[InlineSeg<'_>], base_color: Color, palette: &UiPalette) {
    if segs.is_empty() { return; }
    ui.flow().w_fill().items_center().gap(2).children(|ui| {
        for seg in segs {
            match seg {
                InlineSeg::Prose(text) if !text.is_empty() => render_inline_rich(ui, text, base_color, palette, false),
                InlineSeg::InlineMath(tex) => render_math_inline(ui, tex, base_color),
                _ => {}
            }
        }
    });
}

/// 显示正文的基础 Markdown 样式。
fn render_inline_rich(ui: &mut Ui<'_>, line: &str, base_color: Color, palette: &UiPalette, fill: bool) {
    let accent = palette.accent_text;
    let rt = ui.rich_text::<()>(|t| {
        let mut rest = line;
        while !rest.is_empty() {
            if let Some((c, after)) = take_delimited(rest, "**") { t.bold(c); rest = after; }
            else if let Some((c, after)) = take_delimited(rest, "`") { t.code(c); rest = after; }
            else if let Some((c, after)) = take_delimited(rest, "~~") { t.text(c).line_through().muted(); rest = after; }
            else if let Some((c, after)) = take_delimited(rest, "*") { t.italic(c); rest = after; }
            else if let Some((lbl, _, after)) = markdown_link(rest) { t.text(lbl).text_color(accent).underline(); rest = after; }
            else { let n = next_special_offset(rest); t.text(&rest[..n]); rest = &rest[n..]; }
        }
    }).text_sm().text_color(base_color).selectable();
    if fill { rt.w_fill(); }
}

/// 提取成对分隔符包裹的行内片段。
fn take_delimited<'a>(s: &'a str, delim: &str) -> Option<(&'a str, &'a str)> {
    let after_open = s.strip_prefix(delim)?;
    let close = after_open.find(delim)?;
    (close > 0).then(|| (&after_open[..close], &after_open[close + delim.len()..]))
}

/// 查找下一个可能触发行内样式的字节偏移（至少前进一个完整 UTF-8 字符）。
fn next_special_offset(s: &str) -> usize {
    let first_len = s.chars().next().map_or(0, char::len_utf8);
    match s[first_len..].find(['*', '`', '~', '[']) { Some(idx) => first_len + idx, None => s.len() }
}

/// 仅展示图片说明和来源，禁止隐式网络请求。
fn image_card(ui: &mut Ui<'_>, alt: &str, src: &str, palette: &UiPalette) {
    ui.column().w_fill().p(10).rounded(6).bg(palette.accent_soft).children(|ui| {
        ui.text(alt).font_semibold();
        ui.text(src).text_sm().muted().selectable();
    });
}

//! Electron 对齐的 PDF 悬浮划词弹层：五色高亮/下划线/内联批注、异步学术翻译与一键摘录。

use crate::reader_types::{ReaderAction, ReaderTabView, ReaderTranslationSource};
use crate::state::UiAction;
use crate::theme::UiPalette;
use cpui::{Color, Rect, Ui};

const HIGHLIGHT_SWATCHES: [(u32, &str, &str); 5] = [
    (0xffd400, "黄色高亮", "Yellow highlight"),
    (0x4ade80, "绿色高亮", "Green highlight"),
    (0x60a5fa, "蓝色高亮", "Blue highlight"),
    (0xf472b6, "粉色高亮", "Pink highlight"),
    (0xc084fc, "紫色高亮", "Purple highlight"),
];

/// 在视口内显示可滚动的划词弹层。
pub(crate) fn render_selection_popover(ui: &mut Ui<'_>, tab: &mut ReaderTabView, host_rect: Rect, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    if !tab.popover.open || tab.excerpt_text.trim().is_empty() || host_rect.w < 220.0 || host_rect.h < 140.0 { return; }
    let has_tr = !tab.translate_result.is_empty() || !tab.translate_status.is_empty();
    let (left, top, pop_w, max_h) = compute_clamped_popover_frame(host_rect, tab.popover.anchor_vp, tab.popover.note_open, has_tr);
    let border = ui.theme().accent;
    ui.scroll().absolute().left(left).top(top).w(pop_w).max_h(max_h).p(10).gap(6)
        .rounded(10).bg(palette.card_bg).border(1, border).shadow_lg().children(|ui| {
            render_source_header(ui, tab, palette);
            render_action_buttons_row(ui, tab, palette, actions);
            render_colors_and_auto_row(ui, tab, palette, border, actions);
            if tab.popover.note_open { render_inline_note_composer(ui, tab, palette, actions); }
            if tab.translation_request.as_ref().is_none_or(|r| r.source != ReaderTranslationSource::Formula) {
                render_inline_translation_panel(ui, tab, palette, actions);
            }
        });
}

/// 优先选区下方，翻转后仍保留安全边距。
pub(crate) fn compute_clamped_popover_frame(
    host_rect: Rect,
    anchor_vp: [f32; 2],
    note_open: bool,
    has_translation: bool,
) -> (f32, f32, f32, f32) {
    let pop_w = (host_rect.w - 24.0).min(444.0);
    let est_h = (188.0_f32 + if note_open { 112.0 } else { 0.0 } + if has_translation { 154.0 } else { 0.0 })
        .min(host_rect.h - 24.0);
    let left = anchor_vp[0].clamp(12.0, (host_rect.w - pop_w - 12.0).max(12.0));
    let below = anchor_vp[1];
    let top = if below + est_h <= host_rect.h - 12.0 {
        below.max(12.0)
    } else {
        (below - est_h - 32.0).clamp(12.0, (host_rect.h - est_h - 12.0).max(12.0))
    };
    (left, top, pop_w, est_h)
}

/// 渲染选中文本精简预览（1–2 行）与右上角关闭按钮。
fn render_source_header(ui: &mut Ui<'_>, tab: &mut ReaderTabView, palette: &UiPalette) {
    let preview = compact_preview(&tab.excerpt_text, 84);
    ui.row().w_fill().gap(6).items_center().children(|ui| {
        ui.row().w_fill().px(7).py(4).rounded(6).bg(palette.surface_2).children(|ui| {
            ui.text(&preview).text_sm().muted().truncate();
        });
        if ui.button("×").ghost().small().tooltip(palette.t("关闭悬浮栏 (Esc)", "Close selection toolbar (Esc)")).clicked() {
            dismiss_popover(tab);
        }
    });
}

/// 渲染标注、翻译与复制操作。
fn render_action_buttons_row(ui: &mut Ui<'_>, tab: &mut ReaderTabView, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    ui.row().w_fill().flex_wrap().gap(5).items_center().children(|ui| {
        if ui.button(palette.t("高亮", "Highlight")).ghost().small().clicked() {
            emit_annotation_and_close(tab, "highlight", "", actions);
        }
        if ui.button(palette.t("下划线", "Underline")).ghost().small().clicked() {
            emit_annotation_and_close(tab, "underline", "", actions);
        }
        let note = palette.t("批注", "Annotate");
        let note_btn = if tab.popover.note_open { ui.button(note).outline().small() } else { ui.button(note).ghost().small() };
        if note_btn.clicked() {
            tab.popover.note_open = !tab.popover.note_open;
        }
        if ui.button(palette.t("翻译", "Translate")).primary().small().clicked() {
            request_translation(tab, actions);
        }
        if ui.button(palette.t("复制", "Copy")).ghost().small().clicked() {
            actions.push(UiAction::Reader(ReaderAction::CopyText(tab.excerpt_text.clone())));
        }
    });
}

/// 显示高亮色点和自动翻译开关。
fn render_colors_and_auto_row(ui: &mut Ui<'_>, tab: &mut ReaderTabView, palette: &UiPalette, accent: Color, actions: &mut Vec<UiAction>) {
    ui.row().w_fill().gap(6).items_center().children(|ui| {
        for (hex, zh, en) in HIGHLIGHT_SWATCHES {
            let active = tab.annot_color_hex == hex;
            let ring = if active { accent } else { Color::hex(hex) };
            let (_, resp) = ui.row()
                .w(16)
                .h(16)
                .rounded(999)
                .bg(Color::hex(hex))
                .border(if active { 2 } else { 1 }, ring)
                .children_with_response(|_| {});
            ui.tooltip(&resp, palette.t(zh, en));
            if resp.clicked() {
                tab.annot_color_hex = hex;
            }
        }
        ui.spacer();
        let mut auto = tab.auto_translate;
        if ui.checkbox(&mut auto, palette.t("自动翻译", "Auto-translate")).changed() {
            tab.auto_translate = auto;
            actions.push(UiAction::Reader(ReaderAction::ToggleAutoTranslate { tab_id: tab.id.clone(), enabled: auto }));
        }
    });
}

/// 显示批注输入框和保存按钮。
fn render_inline_note_composer(ui: &mut Ui<'_>, tab: &mut ReaderTabView, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    ui.column().w_fill().gap(5).children(|ui| {
        let input = ui.textarea(&mut tab.excerpt_comment).placeholder(palette.t("输入批注内容…", "Write an annotation…")).w_fill().h(62).response();
        tab.pdf_input_focused |= input.focused() || input.lost_focus();
        ui.row().w_fill().gap(6).items_center().children(|ui| {
            ui.spacer();
            if ui.button(palette.t("取消", "Cancel")).ghost().small().clicked() {
                tab.popover.note_open = false;
                tab.excerpt_comment.clear();
            }
            if ui.button(palette.t("保存批注", "Save annotation")).primary().small().clicked() {
                let comment = tab.excerpt_comment.clone();
                tab.excerpt_comment.clear();
                emit_annotation_and_close(tab, "note", &comment, actions);
            }
        });
    });
}

/// 从当前标签页提交翻译。
fn request_translation(tab: &ReaderTabView, actions: &mut Vec<UiAction>) {
    actions.push(UiAction::Reader(ReaderAction::TranslateFrom {
        tab_id: tab.id.clone(), source: ReaderTranslationSource::Popover,
        target_lang: tab.translate_target_lang.clone(), api_key: tab.translate_api_key.clone(),
    }));
}

/// 切换目标语言并立即重译当前选区。
fn translation_header(ui: &mut Ui<'_>, tab: &mut ReaderTabView, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    ui.row().w_fill().gap(6).items_center().children(|ui| {
        let name = tab.translator_provider_label.trim();
        let provider = if name.is_empty() { palette.t("学术翻译", "Academic translation") } else { name };
        ui.text(provider).w_fill().text_sm().font_semibold().text_color(palette.accent_text).truncate();
        let english = tab.translate_target_lang.starts_with("en");
        let label = if english { palette.t("译为中文", "Translate to Chinese") }
            else { palette.t("译为英文", "Translate to English") };
        if ui.button(label).outline().small().clicked() {
            tab.translate_target_lang = if english { "zh-CN" } else { "en" }.into();
            tab.invalidate_translation();
            request_translation(tab, actions);
        }
    });
}

/// 让状态和译文独占可滚动的整行。
fn render_inline_translation_panel(ui: &mut Ui<'_>, tab: &mut ReaderTabView, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    ui.column().w_fill().p(8).gap(5).rounded(8).bg(palette.surface_2).children(|ui| {
        translation_header(ui, tab, palette, actions);
        if !tab.translate_status.is_empty() || !tab.translate_result.is_empty() {
            ui.scroll().w_fill().max_h(100).gap(4).children(|ui| {
                if !tab.translate_status.is_empty() { ui.text(&tab.translate_status).w_fill().text_sm().muted(); }
                if !tab.translate_result.is_empty() { ui.text(&tab.translate_result).w_fill().text_sm(); }
            });
        }
        if !tab.translate_result.is_empty() {
            ui.row().w_fill().flex_wrap().gap(6).items_center().children(|ui| {
                if ui.button(palette.t("复制译文", "Copy translation")).ghost().small().clicked() { actions.push(UiAction::Reader(ReaderAction::CopyText(tab.translate_result.clone()))); }
                if ui.button(palette.t("+ 加入笔记", "+ Add to notes")).outline().small().clicked() {
                    actions.push(UiAction::Reader(ReaderAction::ExcerptToNote {
                        paper_id: tab.paper_id.clone(), text: tab.excerpt_text.clone(), comment: tab.translate_result.clone(), create_new_note: false,
                    }));
                }
            });
        }
    });
}

/// 派发创建批注动作并关闭悬浮弹层、清理蓝选区。
fn emit_annotation_and_close(tab: &mut ReaderTabView, kind: &str, comment: &str, actions: &mut Vec<UiAction>) {
    actions.push(UiAction::Reader(ReaderAction::CreateAnnotation {
        tab_id: tab.id.clone(),
        kind: kind.to_owned(),
        color_hex: tab.annot_color_hex,
        text: tab.excerpt_text.clone(),
        comment: comment.to_owned(),
        write_back_pdf: tab.write_back_pdf,
    }));
}

/// 关闭悬浮弹层并清理当前页面蓝选区。
pub(crate) fn dismiss_popover(tab: &mut ReaderTabView) {
    tab.popover.open = false;
    tab.popover.note_open = false;
    if tab.translation_request.as_ref().is_some_and(|r| r.source == ReaderTranslationSource::Popover) { tab.invalidate_translation(); }
    tab.selection_rects.clear();
}

/// 将选中源文本压缩为单行精简预览并按字符上限截断。
fn compact_preview(raw: &str, max_chars: usize) -> String {
    let flat: String = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out: String = flat.chars().take(max_chars).collect();
    if flat.chars().count() > max_chars {
        out.push('…');
    }
    out
}

/// 大小视口和边缘锚点均保留安全边距。
#[test]
fn frame_stays_inside_viewport() {
    for (w, h) in [(220., 140.), (400., 300.), (760., 670.)] {
        for y in [-20., 36., 290., 700.] {
            for note in [false, true] {
                let (x, top, width, height) = compute_clamped_popover_frame(
                    Rect::new(0., 0., w, h), [800., y], note, true);
                assert!(x >= 12. && top >= 12.);
                assert!(x + width <= w - 12. && top + height <= h - 12.);
            }
        }
    }
}

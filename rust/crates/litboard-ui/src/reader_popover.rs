//! Electron 对齐的 PDF 悬浮划词弹层：五色高亮/下划线/内联批注、异步学术翻译与一键摘录。

use crate::reader_types::{ReaderAction, ReaderTabView};
use crate::state::UiAction;
use crate::theme::UiPalette;
use cpui::{Color, Rect, Ui};

const HIGHLIGHT_SWATCHES: [(u32, &str); 5] = [
    (0xffd400, "黄色高亮"),
    (0x4ade80, "绿色高亮"),
    (0x60a5fa, "蓝色高亮"),
    (0xf472b6, "粉色高亮"),
    (0xc084fc, "紫色高亮"),
];

/// 在 PDF 视口内安全钳位渲染悬浮划词弹层（绝不裁出视口或被右侧栏遮挡）。
pub(crate) fn render_selection_popover(ui: &mut Ui<'_>, tab: &mut ReaderTabView, host_rect: Rect, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    if !tab.popover.open || tab.excerpt_text.trim().is_empty() || host_rect.w < 220.0 || host_rect.h < 140.0 { return; }
    let has_tr = !tab.translate_result.is_empty() || !tab.translate_status.is_empty();
    let (left, top, pop_w, max_h) = compute_clamped_popover_frame(host_rect, tab.popover.anchor_vp, tab.popover.note_open, has_tr);
    let border = ui.theme().accent;
    ui.column().absolute().left(left).top(top).w(pop_w).max_h(max_h).p(10).gap(6)
        .rounded(10).bg(palette.card_bg).border(1, border).shadow_lg().children(|ui| {
            render_source_header(ui, tab, palette);
            render_action_buttons_row(ui, tab, actions);
            render_colors_and_auto_row(ui, tab, border, actions);
            if tab.popover.note_open { render_inline_note_composer(ui, tab, actions); }
            if has_tr { render_inline_translation_panel(ui, tab, palette, actions); }
        });
}

/// 计算并严格钳位弹层位置：优先选区下方，空间不足自动翻转上方，始终留出 12px 视口安全边距。
pub(crate) fn compute_clamped_popover_frame(
    host_rect: Rect,
    anchor_vp: [f32; 2],
    note_open: bool,
    has_translation: bool,
) -> (f32, f32, f32, f32) {
    let pop_w = (host_rect.w - 24.0).clamp(260.0, 444.0);
    let max_h = (host_rect.h - 24.0).clamp(116.0, 360.0);
    let est_h = (112.0_f32 + if note_open { 108.0 } else { 0.0 } + if has_translation { 126.0 } else { 0.0 }).min(max_h);
    let left = anchor_vp[0].clamp(12.0, (host_rect.w - pop_w - 12.0).max(12.0));
    let below = anchor_vp[1];
    let top = if below + est_h <= host_rect.h - 12.0 {
        below.max(12.0)
    } else {
        (below - est_h - 32.0).clamp(12.0, (host_rect.h - est_h - 12.0).max(12.0))
    };
    (left, top, pop_w, max_h)
}

/// 渲染选中文本精简预览（1–2 行）与右上角关闭按钮。
fn render_source_header(ui: &mut Ui<'_>, tab: &mut ReaderTabView, palette: &UiPalette) {
    let preview = compact_preview(&tab.excerpt_text, 84);
    ui.row().w_fill().gap(6).items_center().children(|ui| {
        ui.row().w_fill().px(7).py(4).rounded(6).bg(palette.surface_2).children(|ui| {
            ui.text(&preview).text_sm().muted().truncate();
        });
        if ui.button("×").ghost().small().tooltip("关闭悬浮栏 (Esc)").clicked() {
            dismiss_popover(tab);
        }
    });
}

/// 渲染高亮 / 下划线 / 批注 / 翻译（主按钮）/ 复制快捷动作条。
fn render_action_buttons_row(ui: &mut Ui<'_>, tab: &mut ReaderTabView, actions: &mut Vec<UiAction>) {
    ui.row().w_fill().gap(5).items_center().children(|ui| {
        if ui.button("高亮").ghost().small().clicked() {
            emit_annotation_and_close(tab, "highlight", "", actions);
        }
        if ui.button("下划线").ghost().small().clicked() {
            emit_annotation_and_close(tab, "underline", "", actions);
        }
        let note_btn = if tab.popover.note_open { ui.button("批注").outline().small() } else { ui.button("批注").ghost().small() };
        if note_btn.clicked() {
            tab.popover.note_open = !tab.popover.note_open;
        }
        if ui.button("翻译").primary().small().clicked() {
            actions.push(UiAction::Reader(ReaderAction::TranslateSelection {
                tab_id: tab.id.clone(),
                text: tab.excerpt_text.clone(),
                target_lang: tab.translate_target_lang.clone(),
                api_key: tab.translate_api_key.clone(),
            }));
        }
        if ui.button("复制").ghost().small().clicked() {
            actions.push(UiAction::Reader(ReaderAction::CopyText(tab.excerpt_text.clone())));
        }
    });
}

/// 渲染 5 枚高亮色点、翻译服务商提示与「自动翻译」复选框（同步设置中心）。
fn render_colors_and_auto_row(ui: &mut Ui<'_>, tab: &mut ReaderTabView, accent: Color, actions: &mut Vec<UiAction>) {
    ui.row().w_fill().gap(6).items_center().children(|ui| {
        for (hex, tip) in HIGHLIGHT_SWATCHES {
            let active = tab.annot_color_hex == hex;
            let ring = if active { accent } else { Color::hex(hex) };
            let (_, resp) = ui.row()
                .w(16)
                .h(16)
                .rounded(999)
                .bg(Color::hex(hex))
                .border(if active { 2 } else { 1 }, ring)
                .children_with_response(|_| {});
            ui.tooltip(&resp, tip);
            if resp.clicked() {
                tab.annot_color_hex = hex;
            }
        }
        ui.spacer();
        let mut auto = tab.auto_translate;
        if ui.checkbox(&mut auto, "自动翻译").changed() {
            tab.auto_translate = auto;
            actions.push(UiAction::Reader(ReaderAction::ToggleAutoTranslate { tab_id: tab.id.clone(), enabled: auto }));
        }
    });
}

/// 渲染内联批注输入面板（文本框 + `取消` / `保存批注`）。
fn render_inline_note_composer(ui: &mut Ui<'_>, tab: &mut ReaderTabView, actions: &mut Vec<UiAction>) {
    ui.column().w_fill().gap(5).children(|ui| {
        ui.textarea(&mut tab.excerpt_comment).placeholder("输入批注内容…").w_fill().h(62);
        ui.row().w_fill().gap(6).items_center().children(|ui| {
            ui.spacer();
            if ui.button("取消").ghost().small().clicked() {
                tab.popover.note_open = false;
            }
            if ui.button("保存批注").primary().small().clicked() {
                let comment = tab.excerpt_comment.clone();
                tab.excerpt_comment.clear();
                emit_annotation_and_close(tab, "note", &comment, actions);
            }
        });
    });
}

/// 渲染弹层内嵌学术翻译结果区（显示服务商标签、译文、`复制译文` 与 `+ 加入笔记`）。
fn render_inline_translation_panel(ui: &mut Ui<'_>, tab: &mut ReaderTabView, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let provider = if tab.translator_provider_label.trim().is_empty() { "学术翻译" } else { tab.translator_provider_label.as_str() };
    ui.column().w_fill().p(8).gap(5).rounded(8).bg(palette.surface_2).children(|ui| {
        ui.row().w_fill().gap(6).items_center().children(|ui| {
            ui.text(provider).text_sm().font_semibold().text_color(palette.accent_text);
            if !tab.translate_status.is_empty() { ui.text(&tab.translate_status).text_sm().muted().truncate(); }
        });
        if !tab.translate_result.is_empty() {
            ui.scroll().w_fill().max_h(104).children(|ui| { ui.text(&tab.translate_result).text_sm(); });
            ui.row().w_fill().gap(6).items_center().children(|ui| {
                if ui.button("复制译文").ghost().small().clicked() { actions.push(UiAction::Reader(ReaderAction::CopyText(tab.translate_result.clone()))); }
                if ui.button("+ 加入笔记").outline().small().clicked() {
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
    dismiss_popover(tab);
}

/// 关闭悬浮弹层并清理当前页面蓝选区。
pub(crate) fn dismiss_popover(tab: &mut ReaderTabView) {
    tab.popover.open = false;
    tab.popover.note_open = false;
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

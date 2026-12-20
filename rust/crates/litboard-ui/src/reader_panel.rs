//! 交互式阅读器右侧工作台：批注创建与摘录进笔记（excerpt-mask）、划词翻译浮窗与批注列表。

use crate::reader_types::{ReaderAction, ReaderTabView};
use crate::state::UiAction;
use crate::theme::UiPalette;
use cpui::{Color, IconName, Ui};

const ANNOT_COLORS: [u32; 5] = [0xffd400, 0x34d399, 0x60a5fa, 0xf472b6, 0xc084fc];

/// 渲染阅读器右侧 286px 交互工作台（新建批注/摘录、划词翻译与本篇批注流）。
pub(crate) fn render_reader_workbench(
    ui: &mut Ui<'_>,
    tab: &mut ReaderTabView,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let border = ui.theme().border;
    ui.column().w(286).h_fill().p(10).gap(8).rounded(10).bg(palette.card_bg).border(1, border).children(|ui| {
        ui.scroll().fill().gap(10).children(|ui| {
            render_excerpt_annot_card(ui, tab, palette, actions);
            render_translate_card(ui, tab, palette, actions);
            render_annotations_list_card(ui, tab, palette, actions);
        });
    });
}

/// 渲染「批注与摘录（excerpt-mask）」卡片：新建高亮/下划线/笔记及一键加入笔记。
fn render_excerpt_annot_card(
    ui: &mut Ui<'_>,
    tab: &mut ReaderTabView,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let border = ui.theme().border;
    ui.column().w_fill().p(9).gap(6).rounded(8).bg(palette.surface_2).border(1, border).children(|ui| {
        ui.row().w_fill().items_center().children(|ui| {
            ui.icon(IconName::Highlight).size(13).text_color(palette.accent_text);
            ui.text("批注与一键摘录").text_sm().font_semibold();
        });
        ui.textarea(&mut tab.excerpt_text).placeholder("点击左侧段落或粘贴选区文本…").w_fill().multiline(3);
        ui.text_input(&mut tab.excerpt_comment).placeholder("补充批注评论（可选）…").w_fill().small();
        render_annot_kind_and_colors(ui, tab);
        ui.checkbox(&mut tab.write_back_pdf, "同步写回本地 PDF 批注");
        render_excerpt_buttons(ui, tab, actions);
    });
}

/// 渲染批注类型切换按钮与 5 色高亮色点选择器。
fn render_annot_kind_and_colors(ui: &mut Ui<'_>, tab: &mut ReaderTabView) {
    ui.row().w_fill().gap(4).items_center().children(|ui| {
        for (kind, label) in [("highlight", "高亮"), ("underline", "下划线"), ("note", "笔记")] {
            let active = tab.annot_kind == kind;
            if (if active { ui.button(label).primary().small() } else { ui.button(label).outline().small() }).clicked() {
                tab.annot_kind = kind.to_owned();
            }
        }
        ui.spacer();
        for hex in ANNOT_COLORS {
            let bd = if tab.annot_color_hex == hex { ui.theme().foreground } else { Color::hex(hex) };
            let (_, resp) = ui.row().size(13, 13).rounded(999).bg(Color::hex(hex)).border(1, bd).children_with_response(|_| {});
            if resp.clicked() {
                tab.annot_color_hex = hex;
            }
        }
    });
}

/// 渲染新建批注、追加至主笔记与新建独立笔记操作按钮。
fn render_excerpt_buttons(ui: &mut Ui<'_>, tab: &ReaderTabView, actions: &mut Vec<UiAction>) {
    let empty = tab.excerpt_text.trim().is_empty();
    ui.row().w_fill().gap(4).children(|ui| {
        if ui.button("新建批注").icon(IconName::PenTool).primary().small().disabled(empty).clicked() {
            actions.push(UiAction::Reader(ReaderAction::CreateAnnotation {
                tab_id: tab.id.clone(),
                kind: tab.annot_kind.clone(),
                color_hex: tab.annot_color_hex,
                text: tab.excerpt_text.clone(),
                comment: tab.excerpt_comment.clone(),
                write_back_pdf: tab.write_back_pdf,
            }));
        }
        if ui.button("追加笔记").outline().small().disabled(empty).tooltip("追加摘录到当前文献主笔记").clicked() {
            actions.push(UiAction::Reader(ReaderAction::ExcerptToNote {
                paper_id: tab.paper_id.clone(),
                text: tab.excerpt_text.clone(),
                comment: tab.excerpt_comment.clone(),
                create_new_note: false,
            }));
        }
        if ui.button("新笔记").ghost().small().disabled(empty).tooltip("以本条摘录新建独立关联笔记").clicked() {
            actions.push(UiAction::Reader(ReaderAction::ExcerptToNote {
                paper_id: tab.paper_id.clone(),
                text: tab.excerpt_text.clone(),
                comment: tab.excerpt_comment.clone(),
                create_new_note: true,
            }));
        }
    });
}

/// 渲染「划词翻译浮窗」卡片（支持免费接口与 API Key 接口，译文一键复制/加入笔记）。
fn render_translate_card(
    ui: &mut Ui<'_>,
    tab: &mut ReaderTabView,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let border = ui.theme().border;
    ui.column().w_fill().p(9).gap(6).rounded(8).bg(palette.surface_2).border(1, border).children(|ui| {
        ui.row().w_fill().gap(6).items_center().children(|ui| {
            ui.icon(IconName::Globe).size(13).text_color(palette.accent_text);
            ui.text("划词翻译").text_sm().font_semibold();
            ui.spacer();
            let lang_opts = [("zh-CN".to_owned(), "译为中文"), ("en".to_owned(), "译为英文")];
            ui.select(&mut tab.translate_target_lang, &lang_opts).w(92).small();
        });
        ui.text_input(&mut tab.translate_api_key).placeholder("API Key（留空使用免费翻译接口）").w_fill().small();
        let empty = tab.excerpt_text.trim().is_empty();
        if ui.button("翻译选中文本").icon(IconName::Sparkle).primary().small().w_fill().disabled(empty).clicked() {
            actions.push(UiAction::Reader(ReaderAction::TranslateSelection {
                tab_id: tab.id.clone(),
                text: tab.excerpt_text.clone(),
                target_lang: tab.translate_target_lang.clone(),
                api_key: tab.translate_api_key.clone(),
            }));
        }
        if !tab.translate_status.is_empty() {
            ui.text(&tab.translate_status).text_sm().muted();
        }
        if !tab.translate_result.is_empty() {
            render_translate_result_box(ui, tab, palette, actions);
        }
    });
}

/// 渲染译文展示框与「复制」「加入笔记」快捷按钮。
fn render_translate_result_box(
    ui: &mut Ui<'_>,
    tab: &ReaderTabView,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let border = ui.theme().border;
    ui.column().w_fill().p(8).gap(6).rounded(7).bg(palette.card_bg).border(1, border).children(|ui| {
        ui.text(&tab.translate_result).text_sm();
        ui.row().w_fill().gap(6).justify_end().children(|ui| {
            if ui.button("复制译文").icon(IconName::Copy).ghost().small().clicked() {
                actions.push(UiAction::Reader(ReaderAction::CopyText(tab.translate_result.clone())));
            }
            if ui.button("加入笔记").icon(IconName::Plus).outline().small().clicked() {
                actions.push(UiAction::Reader(ReaderAction::ExcerptToNote {
                    paper_id: tab.paper_id.clone(),
                    text: tab.excerpt_text.clone(),
                    comment: format!("译文：{}", tab.translate_result),
                    create_new_note: false,
                }));
            }
        });
    });
}

/// 渲染当前文献已持久化的批注列表（每条均支持「加入笔记」一键摘录）。
fn render_annotations_list_card(
    ui: &mut Ui<'_>,
    tab: &ReaderTabView,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let border = ui.theme().border;
    ui.text(format_args!("本篇批注 ({})", tab.annotations.len())).text_sm().font_semibold().muted();
    if tab.annotations.is_empty() {
        ui.text("暂无批注，可在上方选中段落后点击「新建批注」。").text_sm().muted();
        return;
    }
    for ann in &tab.annotations {
        ui.column().w_fill().p(8).gap(4).rounded(7).bg(palette.surface_2).border(1, border).children(|ui| {
            ui.row().w_fill().gap(5).items_center().children(|ui| {
                ui.column().size(8, 8).rounded(999).bg(Color::hex(ann.color_hex));
                ui.text(format_args!("{} · {}", ann.page_label, ann.kind)).text_sm().muted();
                ui.spacer();
                if ui.button("加入笔记").ghost().small().clicked() {
                    actions.push(UiAction::Reader(ReaderAction::ExcerptToNote {
                        paper_id: tab.paper_id.clone(),
                        text: ann.text.clone(),
                        comment: ann.comment.clone(),
                        create_new_note: false,
                    }));
                }
            });
            ui.text(&ann.text).text_sm();
            if !ann.comment.is_empty() {
                ui.text(&ann.comment).text_sm().muted();
            }
        });
    }
}

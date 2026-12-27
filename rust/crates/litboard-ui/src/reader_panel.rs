//! 交互式阅读器右侧工作台：框选公式 2D LaTeX 预览、批注创建与摘录、设置打通划词翻译与批注列表。

use crate::markdown::render_markdown;
use crate::reader_panel_notes::{render_embedded_note_panel, render_workbench_annotations_full};
use crate::reader_types::{ReaderAction, ReaderTabView, ReaderTranslationSource};
use crate::state::{UiAction, UiViewState};
use crate::theme::UiPalette;
use cpui::{IconName, Ui};

/// 渲染阅读器右侧完整工作台（含批注全生命周期管理与内嵌多笔记编辑/预览面板）。
pub fn render_reader_workbench_with_notes(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    tab: &mut ReaderTabView,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    ui.column().fill().p(10).gap(8).children(|ui| {
        ui.scroll().fill().gap(10).children(|ui| {
            if !tab.vlm_result.is_empty() || !tab.vlm_status.is_empty() {
                render_vlm_formula_card(ui, tab, palette, actions);
            }
            render_excerpt_annot_card(ui, tab, palette, actions);
            render_translate_card(ui, tab, palette, actions);
            render_workbench_annotations_full(ui, state, tab, palette, actions);
            render_embedded_note_panel(ui, state, tab, palette, actions);
        });
    });
}

/// 显示公式识别结果。
fn render_vlm_formula_card(
    ui: &mut Ui<'_>,
    tab: &mut ReaderTabView,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let border = ui.theme().border;
    ui.column().w_fill().p(9).gap(6).rounded(8).bg(palette.surface_2).border(1, border).children(|ui| {
        ui.row().w_fill().gap(5).items_center().children(|ui| {
            ui.icon(IconName::Sparkle).size(13).text_color(palette.accent_text);
            ui.text(palette.t("公式 / 图表多模态识别", "Formula and figure recognition")).text_sm().font_semibold();
            ui.spacer();
            if ui.button(palette.t("清空", "Clear")).ghost().small().clicked() {
                tab.vlm_result.clear();
                tab.vlm_status.clear();
                tab.invalidate_stale_translation();
            }
        });
        if !tab.vlm_status.is_empty() {
            ui.text(&tab.vlm_status).text_sm().muted();
        }
        if !tab.vlm_result.is_empty() {
            ui.column().w_fill().p(8).rounded(7).bg(palette.card_bg).border(1, border).children(|ui| {
                render_markdown(ui, &tab.vlm_result, palette);
            });
            render_vlm_actions(ui, palette, tab, actions);
        }
    });
}

/// 渲染 VLM 识别结果的复制、送去翻译与追加进笔记快捷按钮。
fn render_vlm_actions(ui: &mut Ui<'_>, palette: &UiPalette, tab: &ReaderTabView, actions: &mut Vec<UiAction>) {
    ui.row().w_fill().gap(4).justify_end().children(|ui| {
        if ui.button(palette.t("复制", "Copy")).icon(IconName::Copy).ghost().small().clicked() {
            actions.push(UiAction::Reader(ReaderAction::CopyText(tab.vlm_result.clone())));
        }
        if ui.button(palette.t("翻译", "Translate")).icon(IconName::Globe).ghost().small().clicked() {
            actions.push(UiAction::Reader(ReaderAction::TranslateFrom {
                tab_id: tab.id.clone(),
                source: ReaderTranslationSource::Formula,
                target_lang: tab.translate_target_lang.clone(),
                api_key: tab.translate_api_key.clone(),
            }));
        }
        if ui.button(palette.t("加入笔记", "Add to notes")).icon(IconName::Plus).outline().small().clicked() {
            actions.push(UiAction::Reader(ReaderAction::ExcerptToNote {
                paper_id: tab.paper_id.clone(),
                text: tab.vlm_result.clone(),
                comment: "框选 VLM 公式/图表识别".into(),
                create_new_note: false,
            }));
        }
    });
}

/// 编辑摘录和批注。
fn render_excerpt_annot_card(
    ui: &mut Ui<'_>,
    tab: &mut ReaderTabView,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    ui.column().w_fill().p(9).gap(6).rounded(8).bg(palette.card_bg).border(1, palette.glass_rim).children(|ui| {
        ui.row().w_fill().gap(5).items_center().children(|ui| {
            ui.icon(IconName::Highlight).size(13).text_color(palette.accent_text);
            ui.text(palette.t("批注与一键摘录", "Annotations and excerpts")).text_sm().font_semibold();
            ui.spacer();
            if !tab.selection_rects.is_empty() {
                let count = tab.selection_rects.len();
                let label = if palette.language == crate::UiLanguage::EnUs {
                    if count == 1 { "region selected" } else { "regions selected" }
                } else { "处选区" };
                ui.text(format_args!("{count} {label}")).text_sm().text_color(palette.accent_text);
            }
        });
        let text = ui.textarea(&mut tab.excerpt_text).placeholder(palette.t("摘录…", "Excerpt…")).w_fill().multiline(3)
            .tooltip(palette.t("在 PDF 划词或手动输入摘录", "Select text in the PDF or type an excerpt")).response();
        let comment = ui.text_input(&mut tab.excerpt_comment).placeholder(palette.t("备注（可选）…", "Comment (optional)…"))
            .w_fill().small().tooltip(palette.t("补充批注评论", "Add an annotation comment")).response();
        tab.pdf_input_focused |= text.focused() || text.lost_focus() || comment.focused() || comment.lost_focus();
        render_annot_kind_and_colors(ui, palette, tab);
        ui.checkbox(&mut tab.write_back_pdf, palette.t("同步写回本地 PDF 批注", "Write changes to the PDF"));
        render_excerpt_buttons(ui, palette, tab, actions);
    });
}

/// 渲染批注类型与颜色选择。
fn render_annot_kind_and_colors(ui: &mut Ui<'_>, palette: &UiPalette, tab: &mut ReaderTabView) {
    ui.row().w_fill().flex_wrap().gap(4).items_center().children(|ui| {
        render_annotation_kinds(ui, palette, tab);
        crate::reader::reader_swatches::render(ui, &mut tab.annot_color_hex, palette, 0x34d399);
    });
}

/// 将三类批注按钮作为一组布局。
fn render_annotation_kinds(ui: &mut Ui<'_>, palette: &UiPalette, tab: &mut ReaderTabView) {
    ui.row().gap(4).items_center().children(|ui| {
        for (kind, label) in [("highlight", palette.t("高亮", "Highlight")), ("underline", palette.t("下划线", "Underline")), ("note", palette.t("笔记", "Note"))] {
            let active = tab.annot_kind == kind;
            if (if active { ui.button(label).primary().small() } else { ui.button(label).ghost().small() }).clicked() {
                tab.annot_kind = kind.to_owned();
            }
        }
    });
}

/// 渲染新建批注、追加至主笔记与新建独立笔记操作按钮。
fn render_excerpt_buttons(ui: &mut Ui<'_>, palette: &UiPalette, tab: &ReaderTabView, actions: &mut Vec<UiAction>) {
    let empty = tab.excerpt_text.trim().is_empty();
    ui.row().w_fill().gap(4).children(|ui| {
        if ui.button(palette.t("新建批注", "Annotate")).icon(IconName::PenTool).primary().small().disabled(empty).clicked() {
            actions.push(UiAction::Reader(ReaderAction::CreateAnnotation {
                tab_id: tab.id.clone(),
                kind: tab.annot_kind.clone(),
                color_hex: tab.annot_color_hex,
                text: tab.excerpt_text.clone(),
                comment: tab.excerpt_comment.clone(),
                write_back_pdf: tab.write_back_pdf,
            }));
        }
        if ui.button(palette.t("追加笔记", "Append")).outline().small().disabled(empty).tooltip(palette.t("追加摘录到当前文献主笔记", "Append this excerpt to the current note")).clicked() {
            actions.push(UiAction::Reader(ReaderAction::ExcerptToNote {
                paper_id: tab.paper_id.clone(), text: tab.excerpt_text.clone(),
                comment: tab.excerpt_comment.clone(),
                create_new_note: false,
            }));
        }
        if ui.button(palette.t("新笔记", "New note")).ghost().small().disabled(empty).tooltip(palette.t("以本条摘录新建独立关联笔记", "Create a linked note from this excerpt")).clicked() {
            actions.push(UiAction::Reader(ReaderAction::ExcerptToNote {
                paper_id: tab.paper_id.clone(), text: tab.excerpt_text.clone(),
                comment: tab.excerpt_comment.clone(),
                create_new_note: true,
            }));
        }
    });
}

/// 翻译选区并同步自动翻译设置。
fn render_translate_card(
    ui: &mut Ui<'_>,
    tab: &mut ReaderTabView,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let border = ui.theme().border;
    let provider_tag = if tab.translator_provider_label.is_empty() { palette.t("设置中心默认", "Default").to_owned() }
        else { tab.translator_provider_label.clone() };
    let prev_auto = tab.auto_translate;
    ui.column().w_fill().p(9).gap(6).rounded(8).bg(palette.surface_2).border(1, border).children(|ui| {
        translation_language(ui, tab, palette, provider_tag);
        tab.invalidate_stale_translation();
        ui.checkbox(&mut tab.auto_translate, palette.t("自动翻译", "Auto-translate"))
            .tooltip(palette.t("划词后自动翻译，偏好对所有阅读标签生效", "Translate selected text automatically in all reader tabs"));
        translate_button(ui, tab, palette, actions);
        if !tab.translate_status.is_empty() {
            ui.scroll().w_fill().max_h(100).children(|ui| { ui.text(&tab.translate_status).w_fill().text_sm().muted(); });
        }
        if !tab.translate_result.is_empty() {
            render_translate_result_box(ui, tab, palette, actions);
        }
    });
    if tab.auto_translate != prev_auto {
        actions.push(UiAction::Reader(ReaderAction::ToggleAutoTranslate {
            tab_id: tab.id.clone(),
            enabled: tab.auto_translate,
        }));
    }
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
        ui.text(&tab.translate_result).w_fill().text_sm();
        ui.row().w_fill().gap(6).justify_end().children(|ui| {
            if ui.button(palette.t("复制译文", "Copy translation")).icon(IconName::Copy).ghost().small().clicked() {
                actions.push(UiAction::Reader(ReaderAction::CopyText(tab.translate_result.clone())));
            }
            if ui.button(palette.t("加入笔记", "Add to notes")).icon(IconName::Plus).outline().small().clicked() {
                actions.push(UiAction::Reader(ReaderAction::ExcerptToNote {
                    paper_id: tab.paper_id.clone(),
                    text: tab.translation_text().to_owned(),
                    comment: format!("译文：{}", tab.translate_result),
                    create_new_note: false,
                }));
            }
        });
    });
}

/// 切换目标语言。
fn translation_language(ui: &mut Ui<'_>, tab: &mut ReaderTabView, palette: &UiPalette, provider_tag: String) {
    ui.row().w_fill().gap(5).items_center().children(|ui| {
        ui.icon(IconName::Globe).size(13).text_color(palette.accent_text);
        ui.text(palette.t("划词翻译", "Translation")).text_sm().font_semibold();
        ui.row().px(5).py(1).rounded(999).bg(palette.accent_soft).children(|ui| {
            ui.text(provider_tag).text_sm().text_color(palette.accent_text);
        });
        ui.spacer();
        let lang_opts = [("zh-CN".to_owned(), palette.t("中文", "ZH")), ("en".to_owned(), palette.t("英文", "EN"))];
        let language = ui.select(&mut tab.translate_target_lang, &lang_opts).w(66).small().response();
        tab.pdf_input_focused |= language.focused() || language.lost_focus();
    });
}

/// 发送当前选区翻译请求。
fn translate_button(ui: &mut Ui<'_>, tab: &ReaderTabView, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let empty = tab.excerpt_text.trim().is_empty();
    if ui.button(palette.t("翻译选中文本", "Translate selection")).icon(IconName::Sparkle).primary().small().w_fill().disabled(empty).clicked() {
        actions.push(UiAction::Reader(ReaderAction::TranslateFrom {
            tab_id: tab.id.clone(),
            source: ReaderTranslationSource::Excerpt,
            target_lang: tab.translate_target_lang.clone(),
            api_key: tab.translate_api_key.clone(),
        }));
    }
}

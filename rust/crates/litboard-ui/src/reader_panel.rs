//! 交互式阅读器右侧工作台：框选公式 2D LaTeX 预览、批注创建与摘录、设置打通划词翻译与批注列表。

use crate::markdown::render_markdown;
use crate::reader_types::{ReaderAction, ReaderTabView};
use crate::state::UiAction;
use crate::theme::UiPalette;
use cpui::{Color, IconName, Ui};

const ANNOT_COLORS: [u32; 5] = [0xffd400, 0x34d399, 0x60a5fa, 0xf472b6, 0xc084fc];

/// 渲染阅读器右侧 294px 交互工作台（框选识公式预览、批注/摘录、设置中心划词翻译与批注流）。
pub(crate) fn render_reader_workbench(
    ui: &mut Ui<'_>,
    tab: &mut ReaderTabView,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let border = ui.theme().border;
    ui.column().w(294).h_fill().p(10).gap(8).rounded(10).bg(palette.card_bg).border(1, border).children(|ui| {
        ui.scroll().fill().gap(10).children(|ui| {
            if !tab.vlm_result.is_empty() || !tab.vlm_status.is_empty() {
                render_vlm_formula_card(ui, tab, palette, actions);
            }
            render_excerpt_annot_card(ui, tab, palette, actions);
            render_translate_card(ui, tab, palette, actions);
            render_annotations_list_card(ui, tab, palette, actions);
        });
    });
}

/// 渲染「框选公式 / 图表多模态识别」结果卡片（原生 2D LaTeX 公式渲染 + 复制/翻译/入笔记）。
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
            ui.text("公式 / 图表多模态识别").text_sm().font_semibold();
            ui.spacer();
            if ui.button("清空").ghost().small().clicked() {
                tab.vlm_result.clear();
                tab.vlm_status.clear();
            }
        });
        if !tab.vlm_status.is_empty() {
            ui.text(&tab.vlm_status).text_sm().muted();
        }
        if !tab.vlm_result.is_empty() {
            ui.column().w_fill().p(8).rounded(7).bg(palette.card_bg).border(1, border).children(|ui| {
                render_markdown(ui, &tab.vlm_result, palette);
            });
            render_vlm_actions(ui, tab, actions);
        }
    });
}

/// 渲染 VLM 识别结果的复制、送去翻译与追加进笔记快捷按钮。
fn render_vlm_actions(ui: &mut Ui<'_>, tab: &ReaderTabView, actions: &mut Vec<UiAction>) {
    ui.row().w_fill().gap(4).justify_end().children(|ui| {
        if ui.button("复制").icon(IconName::Copy).ghost().small().clicked() {
            actions.push(UiAction::Reader(ReaderAction::CopyText(tab.vlm_result.clone())));
        }
        if ui.button("翻译").icon(IconName::Globe).ghost().small().clicked() {
            actions.push(UiAction::Reader(ReaderAction::TranslateSelection {
                tab_id: tab.id.clone(),
                text: tab.vlm_result.clone(),
                target_lang: tab.translate_target_lang.clone(),
                api_key: tab.translate_api_key.clone(),
            }));
        }
        if ui.button("加入笔记").icon(IconName::Plus).outline().small().clicked() {
            actions.push(UiAction::Reader(ReaderAction::ExcerptToNote {
                paper_id: tab.paper_id.clone(),
                text: tab.vlm_result.clone(),
                comment: "框选 VLM 公式/图表识别".into(),
                create_new_note: false,
            }));
        }
    });
}

/// 渲染「批注与摘录」卡片：实时承接页面鼠标划词结果，新建高亮/下划线/笔记或加入笔记。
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
            ui.spacer();
            if !tab.selection_rects.is_empty() {
                ui.text(format_args!("{} 处选区", tab.selection_rects.len())).text_sm().text_color(palette.accent_text);
            }
        });
        ui.textarea(&mut tab.excerpt_text).placeholder("在左侧 PDF 页面拖动划词，或手动输入摘录…").w_fill().multiline(3);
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

/// 渲染设置中心打通的「划词翻译」卡片（自动展示服务商配置、支持快捷切语种与划词自动翻译）。
fn render_translate_card(
    ui: &mut Ui<'_>,
    tab: &mut ReaderTabView,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let border = ui.theme().border;
    let provider_tag = if tab.translator_provider_label.is_empty() {
        "设置中心默认".to_owned()
    } else {
        tab.translator_provider_label.clone()
    };
    let prev_auto = tab.auto_translate;
    ui.column().w_fill().p(9).gap(6).rounded(8).bg(palette.surface_2).border(1, border).children(|ui| {
        ui.row().w_fill().gap(5).items_center().children(|ui| {
            ui.icon(IconName::Globe).size(13).text_color(palette.accent_text);
            ui.text("划词翻译").text_sm().font_semibold();
            ui.row().px(5).py(1).rounded(999).bg(palette.accent_soft).children(|ui| {
                ui.text(provider_tag).text_sm().text_color(palette.accent_text);
            });
            ui.spacer();
            let lang_opts = [("zh-CN".to_owned(), "中文"), ("en".to_owned(), "英文")];
            ui.select(&mut tab.translate_target_lang, &lang_opts).w(66).small();
        });
        ui.checkbox(&mut tab.auto_translate, "划词后自动翻译（同步设置中心）");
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

/// 渲染当前文献已持久化的批注列表（支持整篇生成笔记、导出 Word 与单条加入笔记）。
fn render_annotations_list_card(ui: &mut Ui<'_>, tab: &ReaderTabView, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let border = ui.theme().border;
    ui.row().w_fill().gap(4).items_center().children(|ui| {
        ui.text(format_args!("本篇批注 ({})", tab.annotations.len())).text_sm().font_semibold().muted();
        ui.spacer();
        if ui.button("整篇生成笔记").outline().small().disabled(tab.annotations.is_empty()).tooltip("汇总全部批注生成一篇笔记").clicked() {
            actions.push(UiAction::Reader(ReaderAction::AllAnnotationsToNote { tab_id: tab.id.clone() }));
        }
        if ui.button("导出 Word").ghost().small().tooltip("将本篇笔记与批注导出为 .docx").clicked() {
            actions.push(UiAction::Reader(ReaderAction::RequestExportNoteDocx { tab_id: tab.id.clone() }));
        }
    });
    if tab.annotations.is_empty() {
        ui.text("暂无批注，可在左侧 PDF 划词后点击「新建批注」。").text_sm().muted();
        return;
    }
    for ann in &tab.annotations {
        render_single_annotation_card(ui, tab, ann, palette, border, actions);
    }
}

/// 渲染单条批注卡片（色点、页码/类型、一键加入笔记按钮与正文/评论）。
fn render_single_annotation_card(
    ui: &mut Ui<'_>, tab: &ReaderTabView, ann: &crate::state_types::PaperAnnotationView,
    palette: &UiPalette, border: Color, actions: &mut Vec<UiAction>,
) {
    ui.column().w_fill().p(8).gap(4).rounded(7).bg(palette.surface_2).border(1, border).children(|ui| {
        ui.row().w_fill().gap(5).items_center().children(|ui| {
            ui.column().size(8, 8).rounded(999).bg(Color::hex(ann.color_hex));
            ui.text(format_args!("{} · {}", ann.page_label, ann.kind)).text_sm().muted();
            ui.spacer();
            if ui.button("加入笔记").ghost().small().clicked() {
                actions.push(UiAction::Reader(ReaderAction::ExcerptToNote {
                    paper_id: tab.paper_id.clone(), text: ann.text.clone(), comment: ann.comment.clone(), create_new_note: false,
                }));
            }
        });
        ui.text(&ann.text).text_sm();
        if !ann.comment.is_empty() { ui.text(&ann.comment).text_sm().muted(); }
    });
}

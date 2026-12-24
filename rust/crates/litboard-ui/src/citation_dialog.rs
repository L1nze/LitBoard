//! 引用弹窗展示所选文献的 CSL 与固定格式结果。

use crate::citation_style_picker::{StylePicker, push, show_status};
use crate::dialogs::sync_dialog_flag;
use crate::integration_state::{CslAction, CslTarget};
use crate::{UiAction, UiPalette, UiViewState};
use cpui::{IconName, Ui};
use litboard_types::PaperId;

/// 打开或关闭引用弹窗并请求预览。
pub(super) fn render_cite_dialog(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    ui.key("overlay-cite-dialog", |ui| {
        sync_dialog_flag(ui, "cite-paper", state.cite_dialog_open);
        ui.dialog("cite-paper").title("生成学术引用").children(|ui| {
            ui.column().w(480).gap(10).children(|ui| {
                render_body(ui, state, palette, actions);
                ui.row().w_fill().justify_end().children(|ui| {
                    if ui.button("关闭").primary().small().clicked() {
                        ui.close_dialog("cite-paper");
                        state.cite_dialog_open = false;
                    }
                });
            });
        });
        if ui.dialog_dismissed("cite-paper") { state.cite_dialog_open = false; }
        if !state.cite_dialog_open { state.integrations.citation.paper_id = None; }
    });
}

/// 按当前文献显示可复制的样式输出。
fn render_body(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let Some(id) = state.focused_paper().map(|paper| paper.id.clone()) else {
        ui.text("请先在文献列表中选中一篇文献。").muted();
        return;
    };
    let preview = &mut state.integrations.citation;
    StylePicker {
        selected: &preview.style_key, custom: &state.integrations.custom_csl_styles, online_id: &mut preview.online_id,
    }.render(ui, CslTarget::Citation, palette.language, actions);
    let preview = &state.integrations.citation;
    if preview.paper_id.as_ref() != Some(&id) {
        push(actions, CslTarget::Citation, CslAction::Preview);
        ui.text("正在生成引用…").muted();
        return;
    }
    show_status(ui, palette, &preview.status);
    ui.scroll().w_fill().max_h(300).gap(6).children(|ui| {
        if !preview.bibliography.is_empty() {
            render_entry(ui, palette, "所选 CSL 样式", &preview.bibliography, || {
                push(actions, CslTarget::Citation, CslAction::Copy(id.clone()));
            });
        }
        render_fixed(ui, state, palette, actions, &id);
    });
}

/// 显示原有快捷格式与 BibTeX。
fn render_fixed(ui: &mut Ui<'_>, state: &UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>, id: &PaperId) {
    for (label, style, text) in &state.citation_previews {
        render_entry(ui, palette, label, text, || {
            actions.push(UiAction::CopyFormattedCitation(id.clone(), *style));
        });
    }
}

/// 显示纯文本与对应的复制按钮。
fn render_entry(ui: &mut Ui<'_>, palette: &UiPalette, label: &str, text: &str, copy: impl FnOnce()) {
    ui.column().w_fill().p(8).gap(4).rounded(8).bg(palette.surface_2).children(|ui| {
        ui.row().w_fill().items_center().children(|ui| {
            ui.text(label).text_sm().font_semibold().text_color(palette.accent_text);
            ui.spacer();
            if ui.button("复制").icon(IconName::Copy).ghost().small().clicked() { copy(); }
        });
        ui.text(text).text_sm();
    });
}

//! 详情抽屉、设置弹窗、删除确认与退出保护弹窗渲染。

use crate::state::{UiAction, UiViewState};
use crate::theme::{UiAppearance, UiLanguage};
use cpui::{Ui, t};

/// 渲染右侧文献详情抽屉（须在 `children()` 之后读取 `dialog_dismissed`）。
pub(crate) fn render_detail_drawer(ui: &mut Ui<'_>, state: &mut UiViewState, actions: &mut Vec<UiAction>) {
    sync_dialog_flag(ui, "detail", state.detail_drawer_open);
    let paper = state.selected_paper().cloned();
    ui.drawer("detail").title(t!("detail-title")).w(380).children(|ui| {
        match paper {
            None => { ui.text(t!("detail-empty")).muted(); }
            Some(p) => render_paper_details(ui, &p, actions),
        }
    });
    if ui.dialog_dismissed("detail") {
        state.detail_drawer_open = false;
        actions.push(UiAction::ToggleDetailDrawer(false));
    }
}

/// 渲染单篇文献的元数据、标签、摘要与操作按钮。
pub(crate) fn render_paper_details(
    ui: &mut Ui<'_>,
    paper: &crate::state::PaperRowView,
    actions: &mut Vec<UiAction>,
) {
    ui.column().gap(10).children(|ui| {
        ui.heading(&paper.title);
        ui.text(format_args!("{}: {}", t!("detail-authors"), paper.authors)).muted();
        ui.text(format_args!("{}: {}", t!("detail-venue"), paper.venue)).muted();
        if !paper.doi.is_empty() {
            ui.text(format_args!("{}: {}", t!("detail-doi"), paper.doi)).mono();
        }
        if !paper.tags.is_empty() {
            ui.text(format_args!("{}: {}", t!("detail-tags"), paper.tags.join(" · "))).muted();
        }
        ui.text(&paper.abstract_text);
        ui.row().gap(8).children(|ui| {
            if ui.button(t!("btn-copy-cite")).small().clicked() {
                actions.push(UiAction::CopyCitation(paper.citekey.clone()));
            }
            if ui.button(t!("btn-delete")).small().danger().clicked() {
                ui.open_dialog("confirm-delete");
            }
        });
    });
}

/// 渲染设置弹窗、删除确认框与未保存退出确认框。
pub(crate) fn render_dialogs(ui: &mut Ui<'_>, state: &mut UiViewState, actions: &mut Vec<UiAction>) {
    render_settings_dialog(ui, state, actions);
    render_delete_alert(ui, state, actions);
    render_close_alert(ui, state, actions);
}

/// 渲染设置页弹窗（须在 `children()` 之后读取 `dialog_dismissed`）。
fn render_settings_dialog(ui: &mut Ui<'_>, state: &mut UiViewState, actions: &mut Vec<UiAction>) {
    sync_dialog_flag(ui, "settings", state.settings_open);
    ui.dialog("settings").title(t!("settings-title")).children(|ui| {
        render_settings_body(ui, state, actions);
    });
    if ui.dialog_dismissed("settings") {
        state.settings_open = false;
        actions.push(UiAction::CloseSettings);
    }
}

/// 渲染设置页内部控件。
fn render_settings_body(ui: &mut Ui<'_>, state: &mut UiViewState, actions: &mut Vec<UiAction>) {
    ui.column().gap(14).w(420).children(|ui| {
        render_theme_and_lang(ui, state, actions);
        ui.text(format_args!("{}: {}", t!("settings-credentials"), state.credential_backend)).muted();
        ui.row().gap(8).items_center().children(|ui| {
            ui.text(format_args!("{}: {}", t!("settings-update-status"), state.update_status_text)).muted();
            if ui.button(t!("btn-check-update")).small().clicked() {
                actions.push(UiAction::CheckUpdates);
            }
        });
        if ui.button(t!("btn-close")).small().clicked() {
            ui.close_dialog("settings");
            state.settings_open = false;
            actions.push(UiAction::CloseSettings);
        }
    });
}

/// 渲染设置弹窗中的外观与语言切换器。
fn render_theme_and_lang(ui: &mut Ui<'_>, state: &UiViewState, actions: &mut Vec<UiAction>) {
    let mut app_idx = state.appearance.as_index();
    ui.text(t!("settings-appearance")).muted();
    if ui.segmented(&mut app_idx).small().children(|g| {
        g.item(0, t!("theme-system"));
        g.item(1, t!("theme-light"));
        g.item(2, t!("theme-dark"));
    }) {
        actions.push(UiAction::SetAppearance(UiAppearance::from_index(app_idx)));
    }
    let mut lang_idx = state.language.as_index();
    ui.text(t!("settings-language")).muted();
    if ui.segmented(&mut lang_idx).small().children(|g| {
        g.item(0, "简体中文");
        g.item(1, "English");
    }) {
        actions.push(UiAction::SetLanguage(UiLanguage::from_index(lang_idx)));
    }
}

/// 渲染删除文献二次确认弹窗。
fn render_delete_alert(ui: &mut Ui<'_>, state: &UiViewState, actions: &mut Vec<UiAction>) {
    let target = state.selected_paper().cloned();
    let title = target.as_ref().map(|p| p.title.as_str()).unwrap_or("");
    let confirmed = ui
        .alert_dialog("confirm-delete", t!("dialog-delete-title"))
        .description(t!("dialog-delete-body", title = title))
        .confirm(t!("btn-delete"))
        .danger()
        .confirmed();
    if confirmed && let Some(paper) = target {
        actions.push(UiAction::ConfirmDeletePaper(paper.id));
    }
}

/// 渲染未保存修改关闭确认弹窗（须在 `confirmed()` 之后读取 `dialog_dismissed`）。
fn render_close_alert(ui: &mut Ui<'_>, state: &mut UiViewState, actions: &mut Vec<UiAction>) {
    sync_dialog_flag(ui, "confirm-close", state.close_confirm_open);
    let confirmed = ui
        .alert_dialog("confirm-close", t!("dialog-close-title"))
        .description(t!("dialog-close-body"))
        .confirm(t!("dialog-close-confirm"))
        .danger()
        .confirmed();
    if confirmed {
        state.close_confirm_open = false;
        actions.push(UiAction::ConfirmQuit);
    } else if ui.dialog_dismissed("confirm-close") {
        state.close_confirm_open = false;
        actions.push(UiAction::CancelQuit);
    }
}

/// 将状态布尔值同步到 CPUI 命名对话框开关。
fn sync_dialog_flag(ui: &mut Ui<'_>, key: &str, open: bool) {
    if open && !ui.is_dialog_open(key) {
        ui.open_dialog(key);
    } else if !open && ui.is_dialog_open(key) {
        ui.close_dialog(key);
    }
}

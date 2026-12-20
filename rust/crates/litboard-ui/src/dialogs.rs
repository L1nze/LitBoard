//! 模态抽屉、设置弹窗、删除确认与退出保护弹窗渲染。
//! 所有浮层均经 `ui.key(...)` 隔离独立 ID 作用域，根除 CPUI 0.4.1 Overlay 序号漂移缺陷。

use crate::dialogs_extra::render_tool_dialogs;
use crate::state::{PaperRowView, UiAction, UiViewState};
use crate::theme::{ThemePreset, UiAppearance, UiLanguage, UiPalette};
use cpui::{IconName, Ui, t};

/// 渲染快速详情抽屉（独立 `ui.key` 作用域，避免淡出帧干扰其它弹窗 Overlay ID）。
pub(crate) fn render_detail_drawer(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    ui.key("overlay-detail-drawer", |ui| {
        sync_dialog_flag(ui, "detail", state.detail_drawer_open);
        let paper = state.selected_paper().cloned();
        ui.drawer("detail").title(t!("detail-title")).w(440).children(|ui| match paper {
            None => {
                ui.text(t!("detail-empty")).muted();
            }
            Some(p) => render_drawer_paper_card(ui, &p, palette, actions),
        });
        if ui.dialog_dismissed("detail") {
            state.detail_drawer_open = false;
            actions.push(UiAction::ToggleDetailDrawer(false));
        }
    });
}

/// 渲染快速详情抽屉内的文献概览卡片与快捷操作按钮。
fn render_drawer_paper_card(
    ui: &mut Ui<'_>,
    paper: &PaperRowView,
    palette: &UiPalette,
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
        ui.column().w_fill().p(8).rounded(7).bg(palette.surface_2).children(|ui| {
            let abs = if paper.abstract_text.is_empty() { "暂无摘要" } else { &paper.abstract_text };
            ui.text(abs).text_sm();
        });
        ui.row().gap(8).children(|ui| {
            if ui.button("打开阅读").icon(IconName::FileOpen).primary().small().clicked() {
                ui.close_dialog("detail");
                actions.push(UiAction::ToggleDetailDrawer(false));
                actions.push(UiAction::OpenPaperReader(paper.id.clone()));
            }
            if ui.button(t!("btn-copy-cite")).icon(IconName::Copy).outline().small().clicked() {
                actions.push(UiAction::CopyCitation(paper.citekey.clone()));
            }
            if ui.button(t!("btn-delete")).icon(IconName::Trash).small().danger().clicked() {
                ui.open_dialog("confirm-delete");
            }
        });
    });
}

/// 渲染全部弹窗（均按独立 `ui.key` 作用域隔离，确保 Escape 与遮罩点击稳定命中）。
pub(crate) fn render_dialogs(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    render_settings_dialog(ui, state, palette, actions);
    render_tool_dialogs(ui, state, palette, actions);
    render_delete_alert(ui, state, actions);
    render_close_alert(ui, state, actions);
}

/// 渲染设置页弹窗（策展主题预设卡片、外观、语言、凭据与更新状态）。
fn render_settings_dialog(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    ui.key("overlay-settings-dialog", |ui| {
        sync_dialog_flag(ui, "settings", state.settings_open);
        ui.dialog("settings").title(t!("settings-title")).children(|ui| {
            render_settings_body(ui, state, palette, actions);
        });
        if ui.dialog_dismissed("settings") {
            state.settings_open = false;
            actions.push(UiAction::CloseSettings);
        }
    });
}

/// 渲染设置弹窗内部主体。
fn render_settings_body(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    ui.column().gap(12).w(460).children(|ui| {
        render_theme_preset_grid(ui, state, palette, actions);
        ui.separator();
        render_appearance_and_lang(ui, state, actions);
        ui.separator();
        ui.text(format_args!("{}: {}", t!("settings-credentials"), state.credential_backend)).text_sm().muted();
        ui.row().gap(8).items_center().children(|ui| {
            ui.text(format_args!("{}: {}", t!("settings-update-status"), state.update_status_text)).text_sm().muted();
            ui.spacer();
            if ui.button(t!("btn-check-update")).icon(IconName::Refresh).outline().small().clicked() {
                actions.push(UiAction::CheckUpdates);
            }
        });
        ui.row().w_fill().justify_end().children(|ui| {
            if ui.button(t!("btn-close")).primary().small().clicked() {
                ui.close_dialog("settings");
                state.settings_open = false;
                actions.push(UiAction::CloseSettings);
            }
        });
    });
}

/// 渲染四套策展风格预设选择卡片。
fn render_theme_preset_grid(
    ui: &mut Ui<'_>,
    state: &UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    ui.text("策展风格预设").text_sm().font_semibold();
    ui.flow().w_fill().gap(8).children(|ui| {
        for preset in ThemePreset::ALL {
            let active = state.theme_preset == preset;
            let border = if active { ui.theme().accent } else { ui.theme().border };
            let bg = if active { palette.accent_soft } else { palette.surface_2 };
            ui.column().w(220).p(8).gap(4).rounded(8).bg(bg).border(1, border).children(|ui| {
                ui.row().w_fill().items_center().children(|ui| {
                    ui.text(preset.label()).font_semibold();
                    ui.spacer();
                    if active {
                        ui.text("当前").text_sm().text_color(palette.accent_text);
                    } else if ui.button("应用").ghost().small().clicked() {
                        actions.push(UiAction::SetThemePreset(preset));
                    }
                });
                ui.text(preset.subtitle()).text_sm().muted();
            });
        }
    });
}

/// 渲染外观模式与界面语言分段开关。
fn render_appearance_and_lang(ui: &mut Ui<'_>, state: &UiViewState, actions: &mut Vec<UiAction>) {
    ui.row().w_fill().gap(12).items_center().children(|ui| {
        ui.column().gap(4).children(|ui| {
            let mut app_idx = state.appearance.as_index();
            ui.text(t!("settings-appearance")).text_sm().muted();
            if ui.segmented(&mut app_idx).small().children(|g| {
                g.item(0, t!("theme-system"));
                g.item(1, t!("theme-light"));
                g.item(2, t!("theme-dark"));
            }) {
                actions.push(UiAction::SetAppearance(UiAppearance::from_index(app_idx)));
            }
        });
        ui.column().gap(4).children(|ui| {
            let mut lang_idx = state.language.as_index();
            ui.text(t!("settings-language")).text_sm().muted();
            if ui.segmented(&mut lang_idx).small().children(|g| {
                g.item(0, "简体中文");
                g.item(1, "English");
            }) {
                actions.push(UiAction::SetLanguage(UiLanguage::from_index(lang_idx)));
            }
        });
    });
}

/// 渲染删除文献二次确认弹窗（独立 `ui.key` 作用域）。
fn render_delete_alert(ui: &mut Ui<'_>, state: &UiViewState, actions: &mut Vec<UiAction>) {
    ui.key("overlay-delete-alert", |ui| {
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
    });
}

/// 渲染未保存修改关闭确认弹窗（独立 `ui.key` 作用域）。
fn render_close_alert(ui: &mut Ui<'_>, state: &mut UiViewState, actions: &mut Vec<UiAction>) {
    ui.key("overlay-close-alert", |ui| {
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
    });
}

/// 将状态布尔值同步到 CPUI 命名对话框开关。
pub(crate) fn sync_dialog_flag(ui: &mut Ui<'_>, key: &str, open: bool) {
    if open && !ui.is_dialog_open(key) {
        ui.open_dialog(key);
    } else if !open && ui.is_dialog_open(key) {
        ui.close_dialog(key);
    }
}

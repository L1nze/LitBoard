//! 4 分组设置中心主壳（左导航 + 右可滚动卡片区 + 即时保存状态栏）及复用表单组件。

use crate::dialogs::sync_dialog_flag;
use crate::settings_integrations_tab::render_integrations_tab;
use crate::settings_actions::SettingsAction;
use crate::settings_state::SettingsTab;
use crate::settings_tabs::{render_cloud_tab, render_prefs_tab, render_storage_tab};
use crate::state::{UiAction, UiViewState};
use crate::theme::UiPalette;
use cpui::{IconName, Side, Ui};

/// 渲染独立 `ui.key` 隔离的 4 分组设置中心弹窗（宽幅现代学术仪表盘布局）。
pub(crate) fn render_settings_dialog(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    ui.key("overlay-settings-dialog", |ui| {
        sync_dialog_flag(ui, "settings", state.settings_open);
        ui.sheet("settings")
            .title("设置")
            .description("数据位置、云同步、外部集成、AI 服务商与界面偏好")
            .side(Side::Right)
            .size(880)
            .children(|ui| render_settings_shell(ui, state, palette, actions));
        if ui.dialog_dismissed("settings") {
            state.settings_open = false;
            actions.push(UiAction::Settings(SettingsAction::SaveNow));
            actions.push(UiAction::CloseSettings);
        }
    });
}

/// 渲染设置主壳：左侧 4 分组导航 + 右侧滚动区 + 底部状态与关闭栏。
fn render_settings_shell(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    ui.column().fill().gap(10).children(|ui| {
        ui.row().fill().gap(12).children(|ui| {
            render_settings_nav(ui, state, palette);
            render_settings_content(ui, state, palette, actions);
        });
        ui.separator();
        render_settings_footer(ui, state, palette, actions);
    });
}

/// 渲染左侧 4 大分组导航栏。
fn render_settings_nav(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette) {
    let border = ui.theme().border;
    ui.column()
        .w(142)
        .h_fill()
        .p(6)
        .gap(4)
        .rounded(8)
        .bg(palette.surface_2)
        .border(1, border)
        .children(|ui| {
            for (tab, label, icon) in [
                (SettingsTab::Storage, "数据与备份", IconName::Folder),
                (SettingsTab::Cloud, "云同步", IconName::Sync),
                (SettingsTab::Integrations, "集成与服务", IconName::Package),
                (SettingsTab::Prefs, "偏好", IconName::Settings),
            ] {
                let active = state.settings.active_tab == tab;
                let btn = if active {
                    ui.button(label).icon(icon).primary().small().w_fill()
                } else {
                    ui.button(label).icon(icon).ghost().small().w_fill()
                };
                if btn.clicked() {
                    state.settings.active_tab = tab;
                }
            }
        });
}

/// 渲染右侧可滚动分组内容区域。
fn render_settings_content(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    ui.scroll().fill().children(|ui| {
        ui.column().w_fill().gap(12).pr(8).children(|ui| match state.settings.active_tab {
            SettingsTab::Storage => render_storage_tab(ui, state, palette, actions),
            SettingsTab::Cloud => render_cloud_tab(ui, state, palette, actions),
            SettingsTab::Integrations => render_integrations_tab(ui, state, palette, actions),
            SettingsTab::Prefs => render_prefs_tab(ui, state, palette, actions),
        });
    });
}

/// 渲染底部即时保存提示与关闭按钮。
fn render_settings_footer(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    ui.row().w_fill().gap(8).items_center().children(|ui| {
        if !state.settings.save_status.is_empty() {
            ui.text(&state.settings.save_status).text_sm().text_color(palette.green_text);
        } else {
            ui.text("改动即时保存，关闭窗口也会保存；需要立即同步请到「云同步」。").text_sm().muted();
        }
        ui.spacer();
        if ui.button("立即保存").outline().small().clicked() {
            actions.push(UiAction::Settings(SettingsAction::SaveNow));
        }
        if ui.button("关闭").primary().small().clicked() {
            ui.close_dialog("settings");
            state.settings_open = false;
            actions.push(UiAction::Settings(SettingsAction::SaveNow));
            actions.push(UiAction::CloseSettings);
        }
    });
}

/// 渲染标准设置分组卡片外壳。
pub(crate) fn settings_card(
    ui: &mut Ui<'_>,
    title: &str,
    palette: &UiPalette,
    body: impl FnOnce(&mut Ui<'_>),
) {
    let border = ui.theme().border;
    ui.column()
        .w_fill()
        .p(12)
        .gap(8)
        .rounded(8)
        .bg(palette.card_bg)
        .border(1, border)
        .children(|ui| {
            ui.text(title).font_semibold();
            body(ui);
        });
}

/// 渲染带标签的单行文本输入，变更时触发即时保存。
pub(crate) fn setting_text_field(
    ui: &mut Ui<'_>,
    label: &str,
    value: &mut String,
    placeholder: &str,
    actions: &mut Vec<UiAction>,
) {
    ui.column().w_fill().gap(3).children(|ui| {
        ui.text(label).text_sm().muted();
        if ui.text_input(value).placeholder(placeholder).w_fill().small().changed() {
            actions.push(UiAction::Settings(SettingsAction::SaveNow));
        }
    });
}

/// 渲染密文凭据输入框（已保存时提示留空保持原值）。
pub(crate) fn setting_secret_field(
    ui: &mut Ui<'_>,
    label: &str,
    draft: &mut String,
    saved: bool,
    actions: &mut Vec<UiAction>,
) {
    ui.column().w_fill().gap(3).children(|ui| {
        let tag = if saved { "已加密保存" } else { "未配置" };
        ui.row().w_fill().items_center().children(|ui| {
            ui.text(label).text_sm().muted();
            ui.spacer();
            ui.text(tag).text_sm().muted();
        });
        let ph = if saved { "已保存（留空则保持原值）" } else { "输入新密钥后即时安全保存" };
        if ui.text_input(draft).password().revealable().placeholder(ph).w_fill().small().changed() {
            actions.push(UiAction::Settings(SettingsAction::SaveNow));
        }
    });
}

/// 渲染带说明文字的复选框行。
pub(crate) fn setting_check_row(
    ui: &mut Ui<'_>,
    checked: &mut bool,
    title: &str,
    desc: &str,
    actions: &mut Vec<UiAction>,
) {
    ui.column().w_fill().gap(2).children(|ui| {
        if ui.checkbox(checked, title).changed() {
            actions.push(UiAction::Settings(SettingsAction::SaveNow));
        }
        if !desc.is_empty() {
            ui.text(desc).text_sm().muted();
        }
    });
}

/// 渲染行内状态提示文案（非空时展示）。
pub(crate) fn inline_status(ui: &mut Ui<'_>, text: &str, palette: &UiPalette) {
    if !text.is_empty() {
        ui.text(text).text_sm().text_color(palette.accent_text);
    }
}

//! 4 分组设置中心居中紧凑浮层（顶部 4 栏分段导航 + 自适应滚动卡片区 + 固定底栏）。

use crate::research_view::t;
use crate::dialogs::sync_dialog_flag;
use crate::settings_actions::{SecretField, SettingsAction};
use crate::settings_integrations_tab::render_integrations_tab;
use crate::settings_state::SettingsTab;
use crate::settings_tabs::{render_cloud_tab, render_prefs_tab, render_storage_tab};
use crate::state::{UiAction, UiViewState};
use crate::theme::UiPalette;
use cpui::Ui;

/// 渲染设置对话框。
pub(crate) fn render_settings_dialog(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    ui.key("overlay-settings-dialog", |ui| {
        sync_dialog_flag(ui, "settings", state.settings_open);
        ui.dialog("settings")
            .title(t(state.language, "设置", "Settings"))
            .children(|ui| render_settings_shell(ui, state, palette, actions));
        if ui.dialog_dismissed("settings") {
            state.settings_open = false;
            actions.push(UiAction::CloseSettings);
        }
    });
}

/// 渲染设置主体：顶部 4 分组分段切换 + 限高滚动卡片区 + 底部状态与关闭栏。
fn render_settings_shell(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    ui.column().w_fill().gap(10).children(|ui| {
        render_settings_tab_bar(ui, state);
        render_settings_content(ui, state, palette, actions);
        ui.separator();
        render_settings_footer(ui, state, palette, actions);
    });
}

/// 渲染顶部全宽 4 分组优雅分段导航条。
fn render_settings_tab_bar(ui: &mut Ui<'_>, state: &mut UiViewState) {
    let mut idx = match state.settings.active_tab {
        SettingsTab::Storage => 0usize,
        SettingsTab::Cloud => 1,
        SettingsTab::Integrations => 2,
        SettingsTab::Prefs => 3,
    };
    if ui.segmented(&mut idx).w_fill().small().children(|g| {
        g.item(0, t(state.language, "数据管理", "Data management"));
        g.item(1, t(state.language, "云同步", "Cloud sync"));
        g.item(2, t(state.language, "集成与服务", "Integrations"));
        g.item(3, t(state.language, "偏好", "Preferences"));
    }) {
        state.settings.active_tab = match idx {
            1 => SettingsTab::Cloud,
            2 => SettingsTab::Integrations,
            3 => SettingsTab::Prefs,
            _ => SettingsTab::Storage,
        };
    }
}

/// 渲染自适应高度的滚动内容区（短页紧凑贴合，长页在 440px 内平滑滚动）。
fn render_settings_content(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    ui.scroll().w_fill().max_h(440).children(|ui| {
        ui.column().w_fill().gap(10).pr(4).children(|ui| match state.settings.active_tab {
            SettingsTab::Storage => render_storage_tab(ui, state, palette, actions),
            SettingsTab::Cloud => render_cloud_tab(ui, state, palette, actions),
            SettingsTab::Integrations => render_integrations_tab(ui, state, palette, actions),
            SettingsTab::Prefs => render_prefs_tab(ui, state, palette, actions),
        });
    });
}

/// 渲染底部即时保存状态与关闭按钮。
fn render_settings_footer(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    ui.row().w_fill().gap(8).items_center().children(|ui| {
        if !state.settings.save_status.is_empty() {
            let label = match state.settings.save_status.as_str() {
                "设置已自动保存" => palette.t("设置已自动保存", "Settings saved"),
                other => other,
            };
            ui.text(label).text_sm().text_color(palette.green_text);
        } else {
            ui.text(t(state.language, "改动即时自动保存", "Changes save automatically")).text_sm().muted();
        }
        ui.spacer();
        if ui.button(t(state.language, "关闭", "Close")).primary().small().clicked() {
            ui.close_dialog("settings");
            state.settings_open = false;
            actions.push(UiAction::CloseSettings);
        }
    });
}

/// 渲染标准紧凑设置分组卡片外壳。
pub(crate) fn settings_card(
    ui: &mut Ui<'_>,
    title: &str,
    palette: &UiPalette,
    body: impl FnOnce(&mut Ui<'_>),
) {
    let border = ui.theme().border;
    ui.column()
        .w_fill()
        .p(10)
        .gap(7)
        .rounded(8)
        .bg(palette.card_bg)
        .border(1, border)
        .children(|ui| {
            ui.text(title).text_sm().font_semibold();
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

/// 空框显示保存后的首尾提示，复制只传递凭据标识。
pub(crate) fn setting_secret_field(
    ui: &mut Ui<'_>, label: &str, draft: &mut String, field: SecretField,
    hints: &std::collections::BTreeMap<SecretField, String>, palette: &UiPalette, actions: &mut Vec<UiAction>,
) {
    let hint = hints.get(&field);
    ui.key(("credential", &field), |ui| {
        ui.column().w_fill().gap(3).children(|ui| {
            ui.row().w_fill().items_center().children(|ui| {
                ui.text(label).text_sm().muted();
                ui.spacer();
                ui.text(if hint.is_some() { palette.t("已保存", "Saved") } else { palette.t("未配置", "Not configured") }).text_sm().muted();
            });
            ui.row().w_fill().gap(4).items_center().children(|ui| {
                let placeholder = hint.map(String::as_str).unwrap_or(palette.t("输入后回车或移开焦点保存", "Press Enter or leave the field to save"));
                let input = ui.text_input(draft).password().revealable().placeholder(placeholder).w_fill().small().response();
                if !draft.trim().is_empty() && (input.lost_focus() || input.submitted()) {
                    actions.push(UiAction::Settings(SettingsAction::SaveNow));
                }
                let copy = if palette.language == crate::UiLanguage::EnUs { format!("Copy {label}") } else { format!("复制{label}") };
                if ui.button(&copy).icon(cpui::IconName::Copy).icon_only().small().ghost()
                    .disabled(hint.is_none()).tooltip(palette.t("复制已保存的完整凭据", "Copy the full saved credential")).clicked() {
                    actions.push(UiAction::Settings(SettingsAction::CopySecret(field.clone())));
                }
            });
        });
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

/// 渲染定宽左标签 + 右控件的垂直对齐表单行。
pub(crate) fn aligned_row(ui: &mut Ui<'_>, label: &str, control: impl FnOnce(&mut Ui<'_>)) {
    ui.row().w_fill().gap(10).items_center().children(|ui| {
        ui.row().w(122).children(|ui| {
            ui.text(label).text_sm().muted();
        });
        control(ui);
    });
}

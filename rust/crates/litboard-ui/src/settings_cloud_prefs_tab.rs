//! 设置中心「云同步」与「偏好」两个分组的卡片表单渲染。

use crate::research_view::t;
use crate::settings_actions::{SecretField, SettingsAction};
use crate::settings_dialog::{
    aligned_row, inline_status, setting_check_row, setting_secret_field, setting_text_field,
    settings_card,
};
use crate::state::{UiAction, UiViewState};
use crate::theme::{ThemePreset, UiAppearance, UiPalette};
use cpui::{IconName, Ui};
#[path = "settings_tab_windows.rs"]
mod tab_windows;

/// 渲染「云同步」分组（WebDAV 配置 + 云端恢复与冲突对照）。
pub(crate) fn render_cloud_tab(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    render_webdav_config_card(ui, state, palette, actions);
    render_remote_recovery_card(ui, state, palette, actions);
}

/// 编辑同步设置并测试连接。
fn render_webdav_config_card(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    settings_card(ui, palette.t("WebDAV 云同步", "WebDAV sync"), palette, |ui| {
        setting_text_field(ui, palette.t("WebDAV 地址", "WebDAV URL"), &mut state.settings.webdav_url, "https://dav.jianguoyun.com/dav/", actions);
        ui.row().w_fill().gap(8).children(|ui| {
            ui.column().w_fill().children(|ui| {
                setting_text_field(ui, palette.t("账号", "Account"), &mut state.settings.webdav_user, palette.t("邮箱或用户名", "Email or username"), actions);
            });
            ui.column().w_fill().children(|ui| {
                setting_secret_field(ui, palette.t("应用密码", "App password"), &mut state.settings.webdav_password_draft, SecretField::WebDav, &state.settings.secret_hints, palette, actions);
            });
        });
        setting_text_field(ui, palette.t("LitBoard 同步目录", "LitBoard sync folder"), &mut state.settings.webdav_folder, "LitBoard", actions);
        webdav_limits(ui, state, palette, actions);
        inline_status(ui, &state.settings.webdav_test_status, palette);
        setting_check_row(ui, &mut state.settings.auto_sync, palette.t("内容变化时自动同步", "Sync automatically"), palette.t("编辑后自动写入并定期核对；关闭后仅手动同步。", "Sync after edits and check regularly. Turn off for manual sync."), actions);
        ui.row().w_fill().gap(8).items_center().children(|ui| {
            if ui.button(palette.t("立即同步", "Sync now")).icon(IconName::Sync).primary().small().clicked() {
                actions.push(UiAction::Settings(SettingsAction::RunSyncNow));
            }
            if (state.settings.sync_running || state.sync_dialogs.resume_pending) && ui.button(palette.t("停止同步", "Stop sync")).danger().small().clicked() {
                actions.push(UiAction::Settings(SettingsAction::StopSync));
            }
        });
    });
}

/// 渲染云端只读核验、恢复、对比与整理云端操作卡片。
fn render_remote_recovery_card(
    ui: &mut Ui<'_>,
    state: &UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    settings_card(ui, palette.t("云端恢复与冲突对照", "Restore and compare"), palette, |ui| {
        ui.text(palette.t("对比可逐项处理冲突。跳过会保留两端内容，可在此继续处理。", "Compare versions to resolve conflicts. Skipped conflicts keep both versions and can be reopened here.")).text_sm().muted();
        ui.flow().w_fill().gap(6).children(|ui| {
            if ui.button(palette.t("查看云端内容", "Inspect cloud data")).outline().small().clicked() {
                actions.push(UiAction::Settings(SettingsAction::InspectRemote));
            }
            if ui.button(palette.t("从云端恢复…", "Restore…")).outline().small().clicked() {
                actions.push(UiAction::Settings(SettingsAction::PrepareRemoteRestore));
            }
            if ui.button(palette.t("对比与处理冲突…", "Compare and resolve…")).primary().small().clicked() {
                actions.push(UiAction::Settings(SettingsAction::PrepareRemoteMerge));
            }
            if ui.button(palette.t("以本机为准整理云端…", "Mirror local data…")).outline().small().clicked() {
                actions.push(UiAction::Settings(SettingsAction::PrepareRemoteMirror));
            }
        });
        inline_status(ui, &state.settings.remote_status, palette);
    });
}

/// 渲染「偏好」分组（多套亮暗主题、外观、语言、快捷键自定义与字体缩放）。
pub(crate) fn render_prefs_tab(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    render_theme_and_lang_card(ui, state, palette, actions);
    tab_windows::render(ui, &mut state.settings, palette, actions);
    render_shortcuts_prefs_card(ui, state, palette, actions);
    render_font_and_system_card(ui, state, palette, actions);
}

/// 渲染快捷键设置。
fn render_shortcuts_prefs_card(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    settings_card(ui, t(state.language, "快捷键自定义", "Keyboard shortcuts"), palette, |ui| {
        ui.text(palette.t("使用 + 连接修饰键与按键（如 Ctrl+Shift+P），留空保存后恢复默认。", "Join keys with +. Leave blank to reset on save.")).text_sm().muted();
        ui.row().w_fill().gap(8).children(|ui| {
            ui.column().w_fill().children(|ui| {
                setting_text_field(ui, palette.t("仅搜索有 PDF 附件", "Only papers with PDFs"), &mut state.settings.shortcut_pdf_only, "Ctrl+Shift+P", actions);
            });
            ui.column().w_fill().children(|ui| {
                setting_text_field(ui, palette.t("按 bibkey 检索", "Find by BibTeX key"), &mut state.settings.shortcut_bibkey, "Ctrl+Shift+B", actions);
            });
        });
        ui.row().w_fill().justify_end().children(|ui| {
            if ui.button(palette.t("恢复默认快捷键", "Reset shortcuts")).outline().small().clicked() {
                state.settings.shortcut_pdf_only = "Ctrl+Shift+P".into();
                state.settings.shortcut_bibkey = "Ctrl+Shift+B".into();
                actions.push(UiAction::Settings(SettingsAction::SaveNow));
            }
        });
    });
}

/// 渲染主题与语言设置。
fn render_theme_and_lang_card(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    settings_card(ui, t(state.language, "界面与外观", "Appearance"), palette, |ui| {
        theme_controls(ui, state, actions);
        language_controls(ui, state, actions);
        let mut reduced = state.settings.reduce_motion;
        if ui.checkbox(&mut reduced, palette.t("减少动态效果", "Reduce motion")).changed() {
            actions.push(UiAction::Settings(SettingsAction::SetReduceMotion(reduced)));
        }
    });
}

/// 显示字体与系统状态。
fn render_font_and_system_card(
    ui: &mut Ui<'_>,
    state: &UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    settings_card(ui, palette.t("字体缩放与系统状态", "Font size and system"), palette, |ui| {
        let cur = state.settings.font_scale_pct;
        font_size(ui, cur, palette, actions);
        ui.separator();
        ui.text(format_args!("{} · {}", palette.t("凭据保护后端", "Credential store"), state.credential_backend)).text_sm().muted();
        ui.row().w_fill().gap(8).items_center().children(|ui| {
            ui.text(format_args!("{} · {}", palette.t("应用版本", "Version"), state.update_status_text)).text_sm().muted();
            ui.spacer();
            if ui.button(palette.t("检查更新", "Check for updates")).icon(IconName::Refresh).outline().small().clicked() {
                actions.push(UiAction::CheckUpdates);
            }
        });
    });
}

/// 切换外观和语言。
fn language_controls(ui: &mut Ui<'_>, state: &mut UiViewState, actions: &mut Vec<UiAction>) {
    let mut app_idx = state.appearance.as_index();
    aligned_row(ui, t(state.language, "明暗外观", "Appearance"), |ui| {
        if ui.segmented(&mut app_idx).small().children(|g| {
            g.item(0, t(state.language, "跟随系统", "System"));
            g.item(1, t(state.language, "浅色", "Light"));
            g.item(2, t(state.language, "深色", "Dark"));
        }) {
            actions.push(UiAction::SetAppearance(UiAppearance::from_index(app_idx)));
        }
    });
    let langs = [
        ("auto".to_owned(), t(state.language, "跟随系统 (Auto)", "System default")),
        ("zh-CN".to_owned(), "简体中文"),
        ("en-US".to_owned(), "English"),
    ];
    aligned_row(ui, t(state.language, "界面语言 / Language", "Language"), |ui| {
        if ui.select(&mut state.settings.language_id, &langs).w(240).small().changed() {
            actions.push(UiAction::Settings(SettingsAction::SelectLanguageId(state.settings.language_id.clone())));
        }
    });
}

/// 选择主题。
fn theme_controls(ui: &mut Ui<'_>, state: &mut UiViewState, actions: &mut Vec<UiAction>) {
    let language = state.language;
    let themes = std::iter::once(("auto".to_owned(), t(language, "跟随系统 (Auto)", "System default")))
        .chain(ThemePreset::PREFERENCES.map(|preset| (preset.theme_id().to_owned(), preset.display_name(language))))
        .collect::<Vec<_>>();
    let mut selection = state.settings.theme_id.clone();
    aligned_row(ui, t(state.language, "界面主题风格", "Theme"), |ui| {
        if ui.select(&mut selection, &themes).w(240).small().changed() {
            actions.push(UiAction::Settings(SettingsAction::SelectThemeId(selection)));
        }
    });
}

/// 设置同步频率并测试登录。
fn webdav_limits(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let pacings = [
        ("free".to_owned(), palette.t("坚果云免费版（600次/30分）", "Jianguoyun Free (600/30 min)")),
        ("pro".to_owned(), palette.t("坚果云专业版（1500次/30分）", "Jianguoyun Pro (1500/30 min)")),
        ("unlimited".to_owned(), palette.t("通用 WebDAV（不限速）", "WebDAV (unlimited)")),
    ];
    ui.row().w_fill().gap(8).items_center().children(|ui| {
        ui.text(palette.t("限流档位", "Rate limit")).text_sm().muted();
        if ui.select(&mut state.settings.webdav_pacing, &pacings).w(240).small().changed() {
            actions.push(UiAction::Settings(SettingsAction::SaveNow));
        }
        if ui.button(palette.t("测试登录", "Test login")).outline().small().clicked() {
            actions.push(UiAction::Settings(SettingsAction::TestWebDav));
        }
    });
}

/// 调整字号。
fn font_size(ui: &mut Ui<'_>, cur: u16, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    ui.row().w_fill().gap(8).items_center().children(|ui| {
        ui.text(palette.t("界面字体大小", "Font size")).text_sm().muted();
        ui.spacer();
        if ui.button("A−").outline().small().disabled(cur <= 85).clicked() {
            actions.push(UiAction::Settings(SettingsAction::SetFontScale(cur.saturating_sub(5).max(85))));
        }
        ui.text(format_args!("{cur}%")).text_sm().font_semibold();
        if ui.button("A").outline().small().clicked() {
            actions.push(UiAction::Settings(SettingsAction::SetFontScale(crate::settings_state::DEFAULT_FONT_SCALE)));
        }
        if ui.button("A+").outline().small().disabled(cur >= 150).clicked() {
            actions.push(UiAction::Settings(SettingsAction::SetFontScale((cur + 5).min(150))));
        }
    });
}

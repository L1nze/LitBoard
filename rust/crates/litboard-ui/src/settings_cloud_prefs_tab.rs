//! 设置中心「云同步」与「偏好」两个分组的卡片表单渲染。

use crate::settings_actions::SettingsAction;
use crate::settings_dialog::{
    aligned_row, inline_status, setting_check_row, setting_secret_field, setting_text_field,
    settings_card,
};
use crate::state::{UiAction, UiViewState};
use crate::theme::{UiAppearance, UiPalette};
use cpui::{IconName, Ui};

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

/// 渲染 WebDAV 云同步参数、限流档位、测试登录与立即同步卡片。
fn render_webdav_config_card(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    settings_card(ui, "WebDAV 云同步", palette, |ui| {
        setting_text_field(ui, "WebDAV 地址", &mut state.settings.webdav_url, "https://dav.jianguoyun.com/dav/", actions);
        ui.row().w_fill().gap(8).children(|ui| {
            ui.column().w_fill().children(|ui| {
                setting_text_field(ui, "账号", &mut state.settings.webdav_user, "邮箱或用户名", actions);
            });
            ui.column().w_fill().children(|ui| {
                setting_secret_field(ui, "应用密码", &mut state.settings.webdav_password_draft, state.settings.has_webdav_password, actions);
            });
        });
        setting_text_field(ui, "LitBoard 同步目录", &mut state.settings.webdav_folder, "LitBoard", actions);
        let pacings = [
            ("free".to_owned(), "坚果云免费版（600次/30分）"),
            ("pro".to_owned(), "坚果云专业版（1500次/30分）"),
            ("unlimited".to_owned(), "通用 WebDAV（不限速）"),
        ];
        ui.row().w_fill().gap(8).items_center().children(|ui| {
            ui.text("限流档位").text_sm().muted();
            if ui.select(&mut state.settings.webdav_pacing, &pacings).w(240).small().changed() {
                actions.push(UiAction::Settings(SettingsAction::SaveNow));
            }
            if ui.button("测试登录").outline().small().clicked() {
                actions.push(UiAction::Settings(SettingsAction::TestWebDav));
            }
        });
        inline_status(ui, &state.settings.webdav_test_status, palette);
        setting_check_row(ui, &mut state.settings.auto_sync, "内容变化时自动同步", "编辑后自动写入并定期核对；关闭后仅手动同步。", actions);
        ui.row().w_fill().gap(8).items_center().children(|ui| {
            if ui.button("立即同步").icon(IconName::Sync).primary().small().clicked() {
                actions.push(UiAction::Settings(SettingsAction::RunSyncNow));
            }
            if state.settings.sync_running && ui.button("停止同步").danger().small().clicked() {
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
    settings_card(ui, "云端恢复与冲突对照", palette, |ui| {
        ui.text("先只读检查云端版本；已有本地数据时生成逐字段对照，未解决冲突不会写回云端。").text_sm().muted();
        ui.flow().w_fill().gap(6).children(|ui| {
            if ui.button("查看云端内容").outline().small().clicked() {
                actions.push(UiAction::Settings(SettingsAction::InspectRemote));
            }
            if ui.button("从云端恢复…").outline().small().clicked() {
                actions.push(UiAction::Settings(SettingsAction::PrepareRemoteRestore));
            }
            if ui.button("对比本机与云端…").primary().small().clicked() {
                actions.push(UiAction::Settings(SettingsAction::PrepareRemoteMerge));
            }
            if ui.button("以本机为准整理云端…").outline().small().clicked() {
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
    render_shortcuts_prefs_card(ui, state, palette, actions);
    render_font_and_system_card(ui, state, palette, actions);
}

/// 渲染文献库全局快捷键自定义卡片（仅看 PDF 筛选与 bibkey 检索快捷键）。
fn render_shortcuts_prefs_card(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    settings_card(ui, "快捷键自定义", palette, |ui| {
        ui.text("使用 + 连接修饰键与按键（如 Ctrl+Shift+P），留空将在下次启动恢复默认。").text_sm().muted();
        ui.row().w_fill().gap(8).children(|ui| {
            ui.column().w_fill().children(|ui| {
                setting_text_field(ui, "仅搜索有 PDF 附件", &mut state.settings.shortcut_pdf_only, "Ctrl+Shift+P", actions);
            });
            ui.column().w_fill().children(|ui| {
                setting_text_field(ui, "按 bibkey 检索", &mut state.settings.shortcut_bibkey, "Ctrl+Shift+B", actions);
            });
        });
        ui.row().w_fill().justify_end().children(|ui| {
            if ui.button("恢复默认快捷键").outline().small().clicked() {
                state.settings.shortcut_pdf_only = "Ctrl+Shift+P".into();
                state.settings.shortcut_bibkey = "Ctrl+Shift+B".into();
                actions.push(UiAction::Settings(SettingsAction::SaveNow));
            }
        });
    });
}

/// 渲染界面主题风格（兼容 Electron 10 套 + Auto）、外观模式与界面语言卡片。
fn render_theme_and_lang_card(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    settings_card(ui, "界面与外观", palette, |ui| {
        let themes = [
            ("auto".to_owned(), "跟随系统 (Auto)"),
            ("light-linear".to_owned(), "Linear Frost（极简浅白）"),
            ("dark-obsidian".to_owned(), "Cursor Obsidian（曜石极简暗）"),
            ("light-everforest".to_owned(), "Everforest Mist（林雾护眼）"),
            ("dark-tokyonight".to_owned(), "Tokyo Night（东京夜色）"),
            ("light-rosepine".to_owned(), "Rosé Pine Dawn（晨曦玫瑰）"),
            ("dark-rosepine".to_owned(), "Rosé Pine Moon（月影玫瑰）"),
            ("light-github".to_owned(), "GitHub Light（经典白）"),
            ("dark-nord".to_owned(), "Nord（极光冷灰）"),
            ("dark-catppuccin".to_owned(), "Catppuccin Mocha（摩卡深色）"),
            ("dark-dracula".to_owned(), "Dracula（德古拉紫）"),
            ("dark-onedark".to_owned(), "One Dark（原子深灰）"),
            ("light-catppuccin".to_owned(), "Catppuccin Latte（柔和浅色）"),
            ("light-onelight".to_owned(), "One Light（原子浅灰）"),
            ("light-solarized".to_owned(), "Solarized Light（日耀米黄）"),
            ("light-gruvbox".to_owned(), "Gruvbox Light（复古羊皮）"),
        ];
        aligned_row(ui, "界面主题风格", |ui| {
            if ui.select(&mut state.settings.theme_id, &themes).w(240).small().changed() {
                actions.push(UiAction::Settings(SettingsAction::SelectThemeId(state.settings.theme_id.clone())));
            }
        });
        let mut app_idx = state.appearance.as_index();
        aligned_row(ui, "明暗外观", |ui| {
            if ui.segmented(&mut app_idx).small().children(|g| {
                g.item(0, "跟随系统");
                g.item(1, "浅色");
                g.item(2, "深色");
            }) {
                actions.push(UiAction::SetAppearance(UiAppearance::from_index(app_idx)));
            }
        });
        let langs = [
            ("auto".to_owned(), "跟随系统 (Auto)"),
            ("zh-CN".to_owned(), "简体中文"),
            ("en".to_owned(), "English"),
        ];
        aligned_row(ui, "界面语言 / Language", |ui| {
            if ui.select(&mut state.settings.language_id, &langs).w(240).small().changed() {
                actions.push(UiAction::Settings(SettingsAction::SelectLanguageId(state.settings.language_id.clone())));
            }
        });
    });
}

/// 渲染字体缩放（85%–130% A−/A/A+）、凭据后端与更新检查卡片。
fn render_font_and_system_card(
    ui: &mut Ui<'_>,
    state: &UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    settings_card(ui, "字体缩放与系统状态", palette, |ui| {
        let cur = state.settings.font_scale_pct;
        ui.row().w_fill().gap(8).items_center().children(|ui| {
            ui.text("界面字体大小").text_sm().muted();
            ui.spacer();
            if ui.button("A−").outline().small().disabled(cur <= 85).clicked() {
                actions.push(UiAction::Settings(SettingsAction::SetFontScale(cur.saturating_sub(5).max(85))));
            }
            ui.text(format_args!("{cur}%")).text_sm().font_semibold();
            if ui.button("A").outline().small().clicked() {
                actions.push(UiAction::Settings(SettingsAction::SetFontScale(100)));
            }
            if ui.button("A+").outline().small().disabled(cur >= 130).clicked() {
                actions.push(UiAction::Settings(SettingsAction::SetFontScale((cur + 5).min(130))));
            }
        });
        ui.separator();
        ui.text(format_args!("凭据保护后端：{}", state.credential_backend)).text_sm().muted();
        ui.row().w_fill().gap(8).items_center().children(|ui| {
            ui.text(format_args!("应用版本：{}", state.update_status_text)).text_sm().muted();
            ui.spacer();
            if ui.button("检查更新").icon(IconName::Refresh).outline().small().clicked() {
                actions.push(UiAction::CheckUpdates);
            }
        });
    });
}

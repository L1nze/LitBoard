//! 更新横幅、带更新日志的应用更新弹窗。
#![forbid(unsafe_code)]
use super::{IntegrationAction, Ui, UiAction, UiViewState, sync_dialog_flag};
use crate::markdown::render_markdown;
use crate::research_view::t;
use crate::theme::UiPalette;
use cpui::{Color, IconName};

const UPDATE_DOT_RED: Color = Color::hex(0xEF4444);

/// 在顶栏下方渲染高对比度、非阻断的新版本更新横幅。
pub(crate) fn render_update_banner(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let view = &mut state.integrations;
    let Some(ver) = view.update_available_version.clone() else { return };
    if view.update_banner_dismissed { return; }
    let cur = if state.app_version.is_empty() { "v2.0.4" } else { state.app_version.as_str() };
    let msg = if view.install_ready && view.portable_update {
        format!("{ver} {}", t(state.language, "便携版已校验，关闭应用后可替换原文件", "Portable update verified. Close the app before replacing it."))
    } else if view.install_ready {
        format!("{ver} {}", t(state.language, "更新包已校验，安装前会保存并退出", "Verified. The app will save and exit for installation."))
    } else if view.download_busy {
        view.download_status.clone()
    } else {
        format!("{} {ver}（{} {cur}）", t(state.language, "发现新版本", "New version available:"), t(state.language, "当前", "current"))
    };
    ui.row().w_fill().px(14).py(6).gap(10).items_center().bg(palette.amber_soft).border(1, palette.amber_text.alpha(0.45)).children(|ui| {
        ui.column().w(7).h(7).rounded(999).bg(UPDATE_DOT_RED);
        ui.row().px(6).py(1).rounded(4).bg(palette.amber_text).children(|ui| {
            ui.text("NEW").text_size(10).font_bold().text_color(Color::hex(0xFFFFFF));
        });
        ui.text(msg).text_sm().font_semibold().text_color(palette.amber_text).truncate();
        ui.spacer();
        render_banner_actions(ui, state.language, &ver, view, actions);
    });
}

/// 根据发行形态显示就绪操作。
fn update_action(lang: crate::UiLanguage, portable: bool) -> &'static str {
    if portable { t(lang, "定位新文件", "Show File") } else { t(lang, "验证并安装", "Verify & Install") }
}

/// 渲染顶部更新横幅右侧操作按钮（安装/下载、更新说明、跳过、稍后）。
fn render_banner_actions(ui: &mut Ui<'_>, lang: crate::UiLanguage, ver: &str, view: &mut crate::integration_state::IntegrationViewState, actions: &mut Vec<UiAction>) {
    if view.install_ready {
        if ui.button(update_action(lang, view.portable_update)).icon(IconName::Download).primary().small().disabled(view.download_busy || view.update_checking).clicked() {
            actions.push(UiAction::Integration(IntegrationAction::InstallUpdate));
        }
    } else if ui.button(t(lang, "立即下载更新", "Download Update")).icon(IconName::Download).primary().small().disabled(view.download_busy).clicked() {
        view.update_open = true;
        actions.push(UiAction::Integration(IntegrationAction::DownloadUpdate));
    }
    if ui.button(t(lang, "更新说明", "Release Notes")).outline().small().clicked() { view.update_open = true; }
    if ui.button(t(lang, "跳过此版本", "Skip")).ghost().small().clicked() {
        actions.push(UiAction::Integration(IntegrationAction::SkipUpdateVersion(ver.to_owned())));
    }
    if ui.button("×").ghost().small().tooltip(t(lang, "稍后提醒（顶栏仍保留提示）", "Remind me later")).clicked() {
        view.update_banner_dismissed = true;
    }
}

/// 展示版本对比、更新日志、校验下载与跳过选项的应用更新弹窗。
pub(super) fn render_update(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let (lang, cur) = (state.language, if state.app_version.is_empty() { "v2.0.4".to_owned() } else { state.app_version.clone() });
    ui.key("overlay-update", |ui| {
        let view = &mut state.integrations;
        sync_dialog_flag(ui, "update", view.update_open);
        ui.dialog("update").title(t(lang, "应用更新", "Software Update")).children(|ui| {
            ui.column().w(480).gap(10).children(|ui| {
                render_update_version_header(ui, lang, &cur, &state.update_status_text, view, palette);
                render_update_notes_box(ui, lang, view, palette);
                if !view.download_status.is_empty() { ui.text(&view.download_status).text_sm().text_color(palette.accent_text); }
                render_update_dialog_actions(ui, lang, view, actions);
            });
        });
        if ui.dialog_dismissed("update") { view.update_open = false; }
    });
}

/// 渲染弹窗顶部的版本对比条或当前检查状态。
fn render_update_version_header(ui: &mut Ui<'_>, lang: crate::UiLanguage, cur: &str, status: &str, view: &crate::integration_state::IntegrationViewState, palette: &UiPalette) {
    let Some(ver) = &view.update_available_version else {
        ui.text(status).font_semibold();
        if status.starts_with("检查失败") {
            ui.text(t(
                lang,
                "请检查网络连接或系统代理；也可点击下方「GitHub 发布页」手动下载安装包并核对同页 SHA256SUMS.txt。",
                "Check your network or system proxy, or open GitHub Releases below to download manually and verify SHA256SUMS.txt.",
            )).text_sm().muted();
        }
        return;
    };
    ui.row().w_fill().p(10).gap(8).items_center().rounded(8).bg(palette.amber_soft).border(1, palette.amber_text.alpha(0.35)).children(|ui| {
        ui.column().w(8).h(8).rounded(999).bg(UPDATE_DOT_RED);
        ui.text(format!("{cur}  →  {ver}")).font_bold().text_color(palette.amber_text).tabular_nums(true);
        ui.spacer();
        ui.text(t(lang, "下载与安装均强制校验 SHA-256", "SHA-256 verified")).text_sm().muted();
    });
}

/// 渲染 GitHub Release 更新日志 Markdown 卡片。
fn render_update_notes_box(ui: &mut Ui<'_>, lang: crate::UiLanguage, view: &crate::integration_state::IntegrationViewState, palette: &UiPalette) {
    if view.update_available_version.is_none() { return; }
    let border = ui.theme().border;
    ui.text(t(lang, "更新内容", "What's New")).text_sm().font_semibold().muted();
    ui.scroll().w_fill().max_h(200).p(10).rounded(8).bg(palette.surface_2).border(1, border).children(|ui| {
        if view.update_release_notes.trim().is_empty() {
            ui.text(t(lang, "本次发布未附带详细更新说明，可打开 GitHub 发布页查看完整变更记录。", "No release notes provided. Open GitHub Releases for full details.")).text_sm().muted();
        } else {
            render_markdown(ui, &view.update_release_notes, palette);
        }
    });
}

/// 渲染更新弹窗底部主操作与次操作按钮行。
fn render_update_dialog_actions(ui: &mut Ui<'_>, lang: crate::UiLanguage, view: &mut crate::integration_state::IntegrationViewState, actions: &mut Vec<UiAction>) {
    ui.row().w_fill().gap(8).items_center().children(|ui| {
        if view.update_release_url.is_some() {
            if view.install_ready {
                if ui.button(update_action(lang, view.portable_update)).icon(IconName::Download).primary().disabled(view.download_busy || view.update_checking).clicked() {
                    actions.push(UiAction::Integration(IntegrationAction::InstallUpdate));
                }
            } else if ui.button(t(lang, "下载并校验", "Download & Verify")).icon(IconName::Download).primary().disabled(view.download_busy).clicked() {
                actions.push(UiAction::Integration(IntegrationAction::DownloadUpdate));
            }
        } else if ui.button(t(lang, "重新检查", "Retry")).icon(IconName::Refresh).primary().disabled(view.update_checking).clicked() {
            actions.push(UiAction::CheckUpdates);
        }
        let page = if view.update_release_url.is_some() { "GitHub Release" } else { "GitHub Releases" };
        if ui.button(t(lang, "GitHub 发布页", page)).outline().clicked() {
            actions.push(UiAction::Integration(IntegrationAction::OpenUpdateReleaseUrl));
        }
        ui.spacer();
        if let Some(ver) = view.update_available_version.clone()
            && ui.button(t(lang, "跳过此版本", "Skip Version")).ghost().clicked()
        {
            actions.push(UiAction::Integration(IntegrationAction::SkipUpdateVersion(ver)));
        }
        let close_lbl = if view.update_available_version.is_some() { t(lang, "稍后提醒", "Later") } else { t(lang, "关闭", "Close") };
        if ui.button(close_lbl).ghost().clicked() { view.update_open = false; }
    });
}

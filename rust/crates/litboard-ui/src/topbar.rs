//! 顶栏品牌、标签和工作区快捷操作。
#[path = "topbar_window.rs"]
mod window_controls;

use crate::research_view::t;
use crate::integration_state::IntegrationAction;
use crate::state::{UiAction, UiViewState};
use crate::{UiPalette, WorkspaceAction};
use crate::workspace_layout::{RAIL_WIDTH, SPLIT_HANDLE, WorkspaceWidths};
use cpui::{Color, CursorIcon, IconName, Ui};
/// 渲染顶部标签栏与窗口操作。
pub(crate) fn render_winc_titlebar(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let border = ui.theme().border;
    let window = ui.window_size().0;
    let widths = WorkspaceWidths::workspace(window, state);
    let left = widths.left.filter(|_| !state.graph_view.open && !state.integrations.discovery.open);
    let right = widths.right.filter(|_| !state.graph_view.open && !state.integrations.discovery.open);
    ui.row().w_fill().h(40).items_center().drag_window().children(|ui| {
        render_brand_logo(ui, state, palette, actions);
        if let Some(left) = left {
            render_left_sidebar_header_slot(ui, state, left.shown, palette, actions);
        } else { render_compact_history_nav(ui, state, palette, actions); }
        render_center_tabs_zone(ui, state, palette, actions);
        render_right_titlebar_zone(ui, state, right.map(|pane| pane.shown), palette, border, actions);
    });
    if state.demo_mode { render_demo_notice(ui, palette); }
}

/// 预留独立位置显示演示会话提示。
fn render_demo_notice(ui: &mut Ui<'_>, palette: &UiPalette) {
    ui.row().w_fill().py(3).center().bg(palette.amber_soft).children(|ui| {
        ui.text(palette.t("演示模式 · 退出不保存", "Demo mode · Changes are discarded on exit"))
            .text_sm().text_color(palette.amber_text);
    });
}

/// 解码并缓存内嵌的官方 LitBoard 64×64 应用 Logo。
fn brand_logo_bitmap() -> Option<&'static cpui::Bitmap> {
    static LOGO: std::sync::OnceLock<Option<cpui::Bitmap>> = std::sync::OnceLock::new();
    LOGO.get_or_init(|| cpui::Bitmap::from_png(include_bytes!("../../../../build/icon-64.png")).ok()).as_ref()
}

/// 渲染最左 42×38 官方应用 Logo 位（与下方 42px 左侧功能轨垂直对齐，点击回文献库主标签）。
fn render_brand_logo(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let (_, resp) = ui.row().w(RAIL_WIDTH).h(38).center().hover(|s| s.bg(palette.surface_2)).children_with_response(|ui| {
        if let Some(bmp) = brand_logo_bitmap() {
            ui.image(bmp).size(26, 26);
        }
    });
    ui.tooltip(&resp, format!("LitBoard {} · {}", state.app_version, palette.t("纯 Rust 文献看板（点击回到文献库）", "Return to library")));
    if resp.hovered() { ui.set_cursor(CursorIcon::Pointer); }
    if resp.clicked() { state.graph_view.open = false; actions.push(UiAction::SelectTab(None)); }
}

/// 对齐左栏与顶部品牌入口。
fn render_left_sidebar_header_slot(ui: &mut Ui<'_>, state: &mut UiViewState, width: f32, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let compact = width < 212.0 || (width < 228.0 && state.settings.font_scale_pct > 115);
    ui.row().w(width).h(40).pl(8).pr(6).gap(4).items_center().children(|ui| {
        render_brand_version_and_update(ui, state, compact, palette, actions);
    });
    ui.row().w(SPLIT_HANDLE).h(38);
}

/// 侧栏收起时在左上角保留品牌、版本号与检查更新入口。
fn render_compact_history_nav(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    ui.row().h(40).px(6).gap(4).items_center().children(|ui| {
        render_brand_version_and_update(ui, state, false, palette, actions);
    });
}

/// 绘制品牌标题、版本号标签及带红点高亮的检查更新入口。
fn render_brand_version_and_update(ui: &mut Ui<'_>, state: &mut UiViewState, compact: bool, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let ver = if state.app_version.is_empty() { "v2.0.2" } else { state.app_version.as_str() };
    ui.text("LitBoard").text_sm().font_semibold().text_color(palette.text_secondary);
    ui.row().px(5).py(1).rounded(5).bg(palette.surface_2).children(|ui| {
        ui.text(ver).text_size(10.5).text_color(palette.text_secondary).tabular_nums(true);
    });
    ui.spacer();
    if let Some(new_ver) = state.integrations.update_available_version.clone() {
        render_new_version_pill(ui, state, compact, &new_ver, palette);
        return;
    }
    let tip = format!("{}（{}）", t(state.language, "检查更新", "Check for updates"), state.update_status_text);
    let label = if state.integrations.update_checking { t(state.language, "检查中…", "Checking…") } else { t(state.language, "检查更新", "Updates") };
    let clicked = if compact {
        bar_icon_btn(ui, label, IconName::Refresh, &tip, false, state.integrations.update_checking, palette)
    } else {
        ui.button(label).icon(IconName::Refresh).ghost().small().disabled(state.integrations.update_checking).tooltip(tip).clicked()
    };
    if clicked { actions.push(UiAction::CheckUpdates); }
}

/// 发现新版本时在左上角渲染带醒目红点的高对比胶囊入口。
fn render_new_version_pill(ui: &mut Ui<'_>, state: &mut UiViewState, compact: bool, new_ver: &str, palette: &UiPalette) {
    let tip = format!("{}（{}）", state.update_status_text, t(state.language, "点击查看更新说明与校验下载", "Click for release notes and verified download"));
    let text = if state.integrations.install_ready && state.integrations.portable_update {
        t(state.language, "定位新文件", "Show File").to_owned()
    } else if state.integrations.install_ready {
        t(state.language, "立即安装", "Install").to_owned()
    } else if compact { new_ver.to_owned() } else { format!("{} {new_ver}", t(state.language, "新版", "New")) };
    let (_, resp) = ui.row().h(24).px(7).gap(5).items_center().rounded(999)
        .bg(palette.amber_soft).border(1, palette.amber_text.alpha(0.65))
        .hover(|s| s.opacity(0.9)).active(|s| s.opacity(0.8))
        .children_with_response(|ui| {
            ui.column().w(6).h(6).rounded(999).bg(Color::hex(0xEF4444));
            ui.text(text).text_size(11).font_semibold().text_color(palette.amber_text).tabular_nums(true);
        });
    ui.tooltip(&resp, tip);
    if resp.hovered() { ui.set_cursor(CursorIcon::Pointer); }
    if resp.clicked() { state.integrations.update_open = true; }
}

/// 渲染工作区标签。
fn render_center_tabs_zone(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    ui.row().w_fill().h(40).pl(6).pr(6).gap(4).items_center().overflow_hidden().children(|ui| {
        if state.graph_view.open && render_winc_tab_item(ui, t(state.language, "引文网络", "Citation graph"), IconName::Share, true, true, palette).1 {
            state.graph_view.open = false;
        }
        render_quick_add_tab_btn(ui, state, palette);
        let list = palette.t("标签页列表", "Tab list");
        if bar_icon_btn(ui, list, IconName::List, list, false, false, palette) {
            ui.open_dialog(crate::workspace_view::LIST_DIALOG);
        }
        render_window_menu(ui, palette, actions);
        ui.spacer();
    });
}

/// 提供新窗口和显式退出动作。
fn render_window_menu(ui: &mut Ui<'_>, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let label = palette.t("窗口", "Window");
    let button = ui.button(label).icon(IconName::More).icon_only().ghost().small().tooltip(label).response();
    ui.dropdown_menu(&button).children(|ui| {
        if ui.menu_item(palette.t("新建窗口", "New window")).icon(IconName::WindowRestore).clicked() {
            actions.push(UiAction::Workspace(WorkspaceAction::NewWindow));
        }
        if ui.menu_item(palette.t("退出 LitBoard", "Quit LitBoard")).icon(IconName::LogOut).clicked() {
            actions.push(UiAction::Workspace(WorkspaceAction::QuitApplication));
        }
    });
}

/// 给右上角快捷工具与窗口按钮留位。
fn render_right_titlebar_zone(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    sidebar_width: Option<f32>,
    palette: &UiPalette,
    border: Color,
    actions: &mut Vec<UiAction>,
) {
    let inner = |ui: &mut Ui<'_>, state: &mut UiViewState, actions: &mut Vec<UiAction>| {
        render_running_enrich_pill(ui, state, palette, actions);
        render_top_right_quick_tools(ui, state, palette, border, actions);
        window_controls::render(ui, palette);
    };
    if let Some(width) = sidebar_width {
        let right_zone_w = (width + SPLIT_HANDLE + RAIL_WIDTH).max(232.0);
        ui.row().w(right_zone_w).h(38).items_center().children(|ui| {
            ui.spacer();
            inner(ui, state, actions);
        });
    } else {
        ui.row().h(38).items_center().children(|ui| inner(ui, state, actions));
    }
}

/// 渲染窗口快捷操作。
fn render_top_right_quick_tools(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    border: Color,
    actions: &mut Vec<UiAction>,
) {
    let issue_n = state.gov.issues.len();
    let bell_tip = notification_tooltip(issue_n, palette);
    let theme_icon = if state.theme_preset.is_dark() { IconName::Moon } else { IconName::Sun };
    let theme_tip = theme_tooltip(state.theme_preset, palette.language);
    ui.row().h(38).pr(4).gap(2).items_center().children(|ui| {
        if bar_icon_btn(ui, t(state.language, "撤销", "Undo"), IconName::Undo, palette.t("撤销 (Ctrl+Z)", "Undo (Ctrl+Z)"), false, !state.can_undo, palette) { actions.push(UiAction::Undo); }
        if bar_icon_btn(ui, t(state.language, "重做", "Redo"), IconName::Redo, palette.t("前进 / 重做 (Ctrl+Y)", "Redo (Ctrl+Y)"), false, !state.can_redo, palette) { actions.push(UiAction::Redo); }
        if bar_icon_btn(ui, t(state.language, "导入", "Import"), IconName::FolderOpen, palette.t("导入 .bib / .ris / .pdf / .json 文件", "Import .bib, .ris, .pdf, or .json files"), false, false, palette) { actions.push(UiAction::RequestImportDialog); }
        ui.row().w(1).h(14).mx(2).bg(border);
        if bar_icon_btn(ui, t(state.language, "同步", "Sync"), IconName::Sync, &state.sync_status, state.settings.sync_running, false, palette) {
            actions.push(UiAction::TriggerSyncCheck);
        }
        if bar_icon_btn(ui, t(state.language, "通知", "Alerts"), IconName::Bell, &bell_tip, issue_n > 0, false, palette) {
            state.gov.issues_open = true;
        }
        if bar_icon_btn(ui, t(state.language, "主题", "Theme"), theme_icon, &theme_tip, false, false, palette) {
            actions.push(UiAction::CycleThemePreset);
        }
    });
    ui.row().w(1).h(16).bg(border);
}

/// 在提示中显示当前实际主题。
fn theme_tooltip(theme: crate::ThemePreset, language: crate::UiLanguage) -> String {
    let name = theme.display_name(language);
    match language {
        crate::UiLanguage::ZhCn => format!("切换主题（当前：{name}）"),
        crate::UiLanguage::EnUs => format!("Change theme (current: {name})"),
    }
}

/// 显示通知数量或无通知提示。
fn notification_tooltip(count: usize, palette: &UiPalette) -> String {
    if count == 0 {
        palette.t("通知中心（暂无错误或警告）", "Notifications (no errors or warnings)").into()
    } else if palette.language == crate::UiLanguage::EnUs {
        format!("Notifications ({count} recent)")
    } else {
        format!("通知中心（{count} 条最近记录）")
    }
}

/// 渲染单个 Winc / Orca 风格悬浮磨砂标签胶囊（激活态半透明磨砂 + 1px 微光边缘 + 轻投影）。
fn render_winc_tab_item(
    ui: &mut Ui<'_>, label: &str, icon: IconName, active: bool, closable: bool, palette: &UiPalette,
) -> (bool, bool) {
    let text_fg = if active { ui.theme().foreground } else { palette.text_secondary };
    let mut closed = false;
    if active {
        let (_, resp) = ui
            .row().h(28).px(12).gap(6).items_center().rounded(8)
            .bg(palette.glass_panel).border(1, palette.glass_rim)
            .children_with_response(|ui| {
                ui.icon(icon).size(13).text_color(text_fg);
                ui.text(label).text_sm().text_color(text_fg).font_semibold();
                if closable { closed = render_inline_tab_close(ui, palette); }
            });
        if closable && resp.middle_clicked() { closed = true; }
        return (resp.clicked() && !closed, closed);
    }
    let (_, resp) = ui.row().h(28).px(10).gap(5).items_center().rounded(8)
        .hover(|s| s.bg(palette.glass_sidebar)).active(|s| s.opacity(0.84))
        .children_with_response(|ui| {
            ui.icon(icon).size(12).text_color(text_fg);
            ui.text(label).text_sm().text_color(text_fg);
            if closable { closed = render_inline_tab_close(ui, palette); }
        });
    if closable && resp.middle_clicked() { closed = true; }
    if resp.hovered() { ui.set_cursor(CursorIcon::Pointer); }
    (resp.clicked() && !closed, closed)
}

/// 渲染标签内轻量关闭图标（无重边框，悬停轻底色）。
fn render_inline_tab_close(ui: &mut Ui<'_>, palette: &UiPalette) -> bool {
    let (_, resp) = ui.row().size(16, 16).center().rounded(4).hover(|s| s.bg(palette.surface_2))
        .children_with_response(|ui| { ui.icon(IconName::Close).size(10).text_color(palette.text_secondary); });
    ui.tooltip(&resp, palette.t("关闭标签页", "Close tab"));
    if resp.hovered() { ui.set_cursor(CursorIcon::Pointer); }
    resp.clicked()
}

/// 显示快速添加按钮。
fn render_quick_add_tab_btn(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette) {
    let (_, resp) = ui.row().size(26, 26).ml(2).center().rounded(7)
        .hover(|s| s.bg(palette.glass_sidebar)).active(|s| s.opacity(0.84))
        .children_with_response(|ui| { ui.icon(IconName::Plus).size(13).text_color(palette.text_secondary); });
    ui.tooltip(&resp, t(state.language, "添加文献", "Add paper"));
    if resp.hovered() { ui.set_cursor(CursorIcon::Pointer); }
    if resp.clicked() { state.add_dialog_open = true; }
}

/// 渲染标题栏通用 26×26 静谧图标按钮。
fn bar_icon_btn(ui: &mut Ui<'_>, label: &str, icon: IconName, tip: &str, active: bool, disabled: bool, palette: &UiPalette) -> bool {
    let bg = if active { palette.accent_soft } else { Color::hex(0).alpha(0.0) };
    ui.row().size(26, 26).center().rounded(6).bg(bg).hover(|s| s.bg(palette.surface_2)).active(|s| s.opacity(0.84))
        .children(|ui| ui.button(label).icon(icon).icon_only().ghost().small().disabled(disabled).tooltip(tip).clicked())
}

/// 后台批量补全运行中时在标题栏右侧轻提示进度与中断按钮。
fn render_running_enrich_pill(ui: &mut Ui<'_>, state: &UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let enrich = &state.integrations.enrich;
    if !enrich.running { return; }
    ui.row().h(24).mr(6).px(8).gap(6).items_center().rounded(999).bg(palette.accent_soft).children(|ui| {
        ui.text(format_args!("{} {}/{}", palette.t("补全", "Enriching"), enrich.done, enrich.total)).text_sm().text_color(palette.accent_text).tabular_nums(true);
        if ui.button(palette.t("中断", "Stop")).icon(IconName::Stop).ghost().small().clicked() {
            actions.push(UiAction::Integration(IntegrationAction::CancelBatchEnrich));
        }
    });
}

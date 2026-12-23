//! Winc 风格一体化顶部标签标题栏（38px）：左侧栏顶栏放常用操作，中央独占标签页，右上角放轻量状态开关与窗口控制。
use crate::research_view::t;
use crate::integration_state::IntegrationAction;
use crate::state::{UiAction, UiViewState};
use crate::theme::UiPalette;
use cpui::{Color, CursorIcon, IconName, Ui};
/// `cpui::Resizable` 拖拽分隔柄逻辑宽度（与 `cpui-0.4.1` 保持像素级对齐）。
const RESIZABLE_HANDLE_W: f32 = 5.0;
/// 渲染 38px Winc 风格一体化顶栏（Logo + 版本更新 + 中央标签区 + 右上工具与窗口控制）。
pub(crate) fn render_winc_titlebar(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let border = ui.theme().border;
    let has_split_panes = !state.graph_view.open;
    ui.row().w_fill().h(40).pl(0).pr(0).gap(0).items_center().drag_window().children(|ui| {
        render_brand_logo(ui, state, palette, actions);
        if has_split_panes && !state.left_sidebar_collapsed { render_left_sidebar_header_slot(ui, state, palette, actions); }
        else { render_compact_history_nav(ui, state, palette, actions); }
        render_center_tabs_zone(ui, state, palette, actions);
        render_right_titlebar_zone(ui, state, has_split_panes, palette, border, actions);
    });
}

/// 解码并缓存内嵌的官方 LitBoard 64×64 应用 Logo。
fn brand_logo_bitmap() -> Option<&'static cpui::Bitmap> {
    static LOGO: std::sync::OnceLock<Option<cpui::Bitmap>> = std::sync::OnceLock::new();
    LOGO.get_or_init(|| cpui::Bitmap::from_png(include_bytes!("../../../../build/icon-64.png")).ok()).as_ref()
}

/// 渲染最左 42×38 官方应用 Logo 位（与下方 42px 左侧功能轨垂直对齐，点击回文献库主标签）。
fn render_brand_logo(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let (_, resp) = ui.row().w(42).h(38).center().hover(|s| s.bg(palette.surface_2)).children_with_response(|ui| {
        if let Some(bmp) = brand_logo_bitmap() {
            ui.image(bmp).size(26, 26);
        }
    });
    ui.tooltip(&resp, format!("LitBoard {} · 纯 Rust 文献看板（点击回到文献库）", state.app_version));
    if resp.hovered() { ui.set_cursor(CursorIcon::Pointer); }
    if resp.clicked() { state.graph_view.open = false; actions.push(UiAction::SelectTab(None)); }
}

/// 渲染左上角品牌名、版本号胶囊与检查更新入口。
fn render_left_sidebar_header_slot(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let compact = state.left_sidebar_width < 212.0;
    ui.row().w(state.left_sidebar_width).h(40).pl(8).pr(6).gap(4).items_center().children(|ui| {
        render_brand_version_and_update(ui, state, compact, palette, actions);
    });
    ui.row().w(RESIZABLE_HANDLE_W).h(38);
}

/// 侧栏收起时在左上角保留品牌、版本号与检查更新入口。
fn render_compact_history_nav(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    ui.row().h(40).px(6).gap(4).items_center().children(|ui| {
        render_brand_version_and_update(ui, state, false, palette, actions);
    });
}

/// 绘制品牌标题、版本号标签及带红点高亮的检查更新入口。
fn render_brand_version_and_update(ui: &mut Ui<'_>, state: &mut UiViewState, compact: bool, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let ver = if state.app_version.is_empty() { "v2.0.0" } else { state.app_version.as_str() };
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
    let text = if state.integrations.install_ready { t(state.language, "立即安装", "Install").to_owned() } else if compact { new_ver.to_owned() } else { format!("{} {new_ver}", t(state.language, "新版", "New")) };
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
    let border = ui.theme().border;
    let lib_active = !state.integrations.discovery.open && state.active_tab_id.is_none() && !state.graph_view.open;
    ui.row().w_fill().h(40).pl(6).pr(6).gap(4).items_center().children(|ui| {
        if render_winc_tab_item(ui, t(state.language, "文献库", "Library"), IconName::Files, lib_active, false, palette).0 {
            state.integrations.discovery.open = false;
            state.graph_view.open = false;
            actions.push(UiAction::SelectTab(None));
        }
        if !lib_active && !state.reader_tabs.is_empty() { tab_hairline(ui, border); }
        reader_tabs(ui, state, palette, actions);
        if state.graph_view.open && render_winc_tab_item(ui, t(state.language, "引文网络", "Citation graph"), IconName::Share, true, true, palette).1 {
            state.graph_view.open = false;
        }
        render_quick_add_tab_btn(ui, state, palette);
        ui.spacer();
    });
}

/// 渲染右侧栏头顶区域：放轻量状态快捷开关（云同步 / 通知 / 主题）与齐平窗口控制按钮。
fn render_right_titlebar_zone(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    in_library: bool,
    palette: &UiPalette,
    border: Color,
    actions: &mut Vec<UiAction>,
) {
    let inner = |ui: &mut Ui<'_>, state: &mut UiViewState, actions: &mut Vec<UiAction>| {
        render_running_enrich_pill(ui, state, palette, actions);
        render_top_right_quick_tools(ui, state, palette, border, actions);
        render_window_controls(ui, palette);
    };
    if in_library && !state.right_sidebar_collapsed {
        let right_zone_w = (state.right_sidebar_width + RESIZABLE_HANDLE_W + 42.0).max(232.0);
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
    let bell_tip = if issue_n == 0 { "通知中心（暂无错误或警告）".into() } else { format!("通知中心（{issue_n} 条最近记录）") };
    let theme_icon = if state.theme_preset.is_dark() { IconName::Moon } else { IconName::Sun };
    let theme_tip = format!("切换主题（当前：{}）", state.theme_preset.label());
    ui.row().h(38).pr(4).gap(2).items_center().children(|ui| {
        if bar_icon_btn(ui, t(state.language, "撤销", "Undo"), IconName::Undo, "撤销 (Ctrl+Z)", false, !state.can_undo, palette) { actions.push(UiAction::Undo); }
        if bar_icon_btn(ui, t(state.language, "重做", "Redo"), IconName::Redo, "前进 / 重做 (Ctrl+Y)", false, !state.can_redo, palette) { actions.push(UiAction::Redo); }
        if bar_icon_btn(ui, t(state.language, "导入", "Import"), IconName::FolderOpen, "导入 .bib / .ris / .pdf / .json 文件", false, false, palette) { actions.push(UiAction::RequestImportDialog); }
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
    ui.tooltip(&resp, "关闭标签页");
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

/// 绘制非激活标签间的 1×14 细竖分割线。
fn tab_hairline(ui: &mut Ui<'_>, border: Color) {
    ui.row().w(1).h(14).mb(11).bg(border);
}

/// 后台批量补全运行中时在标题栏右侧轻提示进度与中断按钮。
fn render_running_enrich_pill(ui: &mut Ui<'_>, state: &UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let enrich = &state.integrations.enrich;
    if !enrich.running { return; }
    ui.row().h(24).mr(6).px(8).gap(6).items_center().rounded(999).bg(palette.accent_soft).children(|ui| {
        ui.text(format_args!("补全 {}/{}", enrich.done, enrich.total)).text_sm().text_color(palette.accent_text).tabular_nums(true);
        if ui.button("中断").icon(IconName::Stop).ghost().small().clicked() {
            actions.push(UiAction::Integration(IntegrationAction::CancelBatchEnrich));
        }
    });
}

/// 渲染与标签齐平的右上角自绘窗口控制按钮（最小化 / 最大化还原 / 关闭，42×38）。
fn render_window_controls(ui: &mut Ui<'_>, palette: &UiPalette) {
    let (fg, hover_bg, maximized) = (palette.text_secondary, palette.surface_2, ui.window_maximized());
    ui.row().h(38).gap(0).items_center().children(|ui| {
        if win_ctrl_btn(ui, hover_bg, fg, "最小化", |p, c| p.line((1.0, 5.5), (10.0, 5.5), 1.1, c)) { ui.minimize_window(); }
        let max_tip = if maximized { "还原窗口" } else { "最大化" };
        if win_ctrl_btn(ui, hover_bg, fg, max_tip, |p, c| {
            p.line((1.5, 1.5), (9.5, 1.5), 1.1, c); p.line((9.5, 1.5), (9.5, 9.5), 1.1, c);
            p.line((9.5, 9.5), (1.5, 9.5), 1.1, c); p.line((1.5, 9.5), (1.5, 1.5), 1.1, c);
        }) { ui.set_window_maximized(!maximized); }
        if win_ctrl_btn(ui, palette.danger_soft, fg, "关闭", |p, c| {
            p.line((1.5, 1.5), (9.5, 9.5), 1.1, c); p.line((9.5, 1.5), (1.5, 9.5), 1.1, c);
        }) { ui.request_close(); }
    });
}

/// 绘制单个 42×38 矢量窗口控制按钮并返回是否被点击。
fn win_ctrl_btn(ui: &mut Ui<'_>, hover_bg: Color, fg: Color, tip: &str, draw: impl FnOnce(&mut cpui::Painter<'_>, Color)) -> bool {
    let (_, resp) = ui.row().w(42).h(38).center().hover(|s| s.bg(hover_bg))
        .children_with_response(|ui| { ui.canvas(11, 11).pointer_events_none().paint(|p| draw(p, fg)); });
    ui.tooltip(&resp, tip);
    if resp.hovered() { ui.set_cursor(CursorIcon::Pointer); }
    resp.clicked()
}

/// 按字符数截断过长标签标题以保持标题栏紧凑整洁。
fn truncate_label(text: &str, max_chars: usize) -> String {
    let mut chars = text.chars();
    let head: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() { format!("{head}…") } else { head }
}

/// 渲染阅读器标签。
fn reader_tabs(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let border = ui.theme().border;
    let tab_count = state.reader_tabs.len();
    for idx in 0..tab_count {
        let tab = &state.reader_tabs[idx];
        let active = !state.integrations.discovery.open && !state.graph_view.open && state.active_tab_id.as_deref() == Some(tab.id.as_str());
        let label = format!("{} · {}", tab.kind, truncate_label(&tab.title, 20));
        let (clicked, closed) = render_winc_tab_item(ui, &label, IconName::FileText, active, true, palette);
        if closed {
            actions.push(UiAction::CloseReaderTab(tab.id.clone()));
        } else if clicked {
            state.integrations.discovery.open = false;
            state.graph_view.open = false;
            actions.push(UiAction::SelectTab(Some(tab.id.clone())));
        }
        let next_active = idx + 1 < tab_count
            && !state.graph_view.open
            && state.active_tab_id.as_deref() == Some(state.reader_tabs[idx + 1].id.as_str());
        if !active && !next_active && idx + 1 < tab_count { tab_hairline(ui, border); }
    }
}

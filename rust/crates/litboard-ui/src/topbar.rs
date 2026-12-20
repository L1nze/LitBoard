//! Winc 风格一体化顶部标签标题栏（38px）：左侧栏顶栏放常用操作，中央独占标签页，右上角放轻量状态开关与窗口控制。

use crate::integration_state::IntegrationAction;
use crate::state::{UiAction, UiViewState};
use crate::theme::UiPalette;
use cpui::{Color, CursorIcon, IconName, Ui};

/// `cpui::Resizable` 拖拽分隔柄逻辑宽度（与 `cpui-0.4.1` 保持像素级对齐）。
const RESIZABLE_HANDLE_W: f32 = 5.0;

/// 渲染 38px Winc 风格一体化顶栏（Logo + 左侧栏头顶常用操作 + 中央无缝标签区 + 右上状态簇与窗口控制）。
pub(crate) fn render_winc_titlebar(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let border = ui.theme().border;
    let in_library = state.active_tab_id.is_none() && !state.graph_view.open;
    ui.row().w_fill().h(38).pl(0).pr(0).gap(0).items_end().bg(palette.tabbar_bg).drag_window().children(|ui| {
        render_brand_logo(ui, state, palette, actions);
        ui.row().w(1).h(38).bg(border);
        if in_library && !state.left_sidebar_collapsed {
            render_left_sidebar_header_slot(ui, state, palette, border, actions);
        } else {
            render_compact_history_nav(ui, state, palette, border, actions);
        }
        render_center_tabs_zone(ui, state, palette, actions);
        render_right_titlebar_zone(ui, state, in_library, palette, border, actions);
    });
    ui.row().w_fill().h(1).bg(border);
}

/// 渲染最左 42×38 品牌 Logo 位（与下方 42px 左侧功能轨垂直对齐，点击回文献库主标签）。
fn render_brand_logo(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let (accent, accent_soft) = (palette.accent_text, palette.accent_soft);
    let (_, resp) = ui.row().w(42).h(38).center().hover(|s| s.bg(palette.surface_2)).children_with_response(|ui| {
        ui.row().size(24, 24).center().rounded(6).bg(accent_soft).children(|ui| {
            ui.canvas(14, 14).paint(|p| {
                p.line((2.5, 2.5), (2.5, 11.5), 1.8, accent);
                p.line((2.5, 11.5), (8.0, 11.5), 1.8, accent);
                p.line((6.5, 3.0), (11.5, 3.0), 1.5, accent);
                p.line((6.5, 6.2), (11.5, 6.2), 1.5, accent);
                p.line((6.5, 9.2), (10.0, 9.2), 1.5, accent);
            });
        });
    });
    ui.tooltip(&resp, "LitBoard v0.2 · 纯 Rust 文献看板（点击回到文献库）");
    if resp.hovered() { ui.set_cursor(CursorIcon::Pointer); }
    if resp.clicked() {
        state.graph_view.open = false;
        actions.push(UiAction::SelectTab(None));
    }
}

/// 渲染左侧文献库头顶区域：左放 `LitBoard` 标识，右放高频快捷操作（撤销、重做、导入），动态对齐左侧栏宽度。
fn render_left_sidebar_header_slot(
    ui: &mut Ui<'_>,
    state: &UiViewState,
    palette: &UiPalette,
    border: Color,
    actions: &mut Vec<UiAction>,
) {
    ui.row().w(state.left_sidebar_width).h(38).pl(10).pr(6).gap(2).items_center().bg(palette.tabbar_bg).children(|ui| {
        ui.text("LitBoard").text_sm().font_semibold().text_color(palette.text_secondary);
        ui.spacer();
        if bar_icon_btn(ui, "撤销", IconName::Undo, "撤销 (Ctrl+Z)", false, !state.can_undo, palette) {
            actions.push(UiAction::Undo);
        }
        if bar_icon_btn(ui, "重做", IconName::Redo, "前进 / 重做 (Ctrl+Y)", false, !state.can_redo, palette) {
            actions.push(UiAction::Redo);
        }
        if bar_icon_btn(ui, "导入", IconName::FolderOpen, "导入 .bib / .ris / .pdf / .json 文件", false, false, palette) {
            actions.push(UiAction::RequestImportDialog);
        }
    });
    ui.row().w(RESIZABLE_HANDLE_W).h(38).items_center().justify_center().children(|ui| {
        ui.row().w(1).h(16).bg(border);
    });
}

/// 左侧栏收起或处于阅读标签页时，在 Logo 旁紧凑保留撤销/重做按钮，避免常用操作消失。
fn render_compact_history_nav(
    ui: &mut Ui<'_>,
    state: &UiViewState,
    palette: &UiPalette,
    border: Color,
    actions: &mut Vec<UiAction>,
) {
    ui.row().h(38).px(6).gap(2).items_center().children(|ui| {
        if bar_icon_btn(ui, "撤销", IconName::Undo, "撤销 (Ctrl+Z)", false, !state.can_undo, palette) {
            actions.push(UiAction::Undo);
        }
        if bar_icon_btn(ui, "重做", IconName::Redo, "前进 / 重做 (Ctrl+Y)", false, !state.can_redo, palette) {
            actions.push(UiAction::Redo);
        }
    });
    ui.row().w(1).h(16).mb(11).bg(border);
}

/// 渲染独占中央工作区正上方的 Winc 标签区（`w_fill()` 弹性占位，不侵占左右侧栏）。
fn render_center_tabs_zone(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let border = ui.theme().border;
    let lib_active = state.active_tab_id.is_none() && !state.graph_view.open;
    ui.row().w_fill().h(38).pl(6).pr(6).gap(2).items_end().children(|ui| {
        if render_winc_tab_item(ui, "文献库", IconName::Files, lib_active, false, palette).0 {
            state.graph_view.open = false;
            actions.push(UiAction::SelectTab(None));
        }
        if !lib_active && !state.reader_tabs.is_empty() { tab_hairline(ui, border); }
        let tab_count = state.reader_tabs.len();
        for idx in 0..tab_count {
            let tab = &state.reader_tabs[idx];
            let active = !state.graph_view.open && state.active_tab_id.as_deref() == Some(tab.id.as_str());
            let label = format!("{} · {}", tab.kind, truncate_label(&tab.title, 20));
            let (clicked, closed) = render_winc_tab_item(ui, &label, IconName::FileText, active, true, palette);
            if closed {
                actions.push(UiAction::CloseReaderTab(tab.id.clone()));
            } else if clicked {
                state.graph_view.open = false;
                actions.push(UiAction::SelectTab(Some(tab.id.clone())));
            }
            let next_active = idx + 1 < tab_count
                && !state.graph_view.open
                && state.active_tab_id.as_deref() == Some(state.reader_tabs[idx + 1].id.as_str());
            if !active && !next_active && idx + 1 < tab_count { tab_hairline(ui, border); }
        }
        if state.graph_view.open && render_winc_tab_item(ui, "引文网络", IconName::Share, true, true, palette).1 {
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
        let right_zone_w = (state.right_sidebar_width + RESIZABLE_HANDLE_W + 43.0).max(232.0);
        ui.row().w(right_zone_w).h(38).items_center().children(|ui| {
            ui.row().w(1).h(16).bg(border);
            ui.spacer();
            inner(ui, state, actions);
        });
    } else {
        ui.row().h(38).items_center().children(|ui| inner(ui, state, actions));
    }
}

/// 渲染右上角轻量状态操作簇（云同步、通知中心、明暗主题切换），减轻左侧竖轨负担。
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
        if bar_icon_btn(ui, "同步", IconName::Sync, &state.sync_status, false, false, palette) {
            actions.push(UiAction::TriggerSyncCheck);
        }
        if bar_icon_btn(ui, "通知", IconName::Bell, &bell_tip, issue_n > 0, false, palette) {
            state.gov.issues_open = true;
        }
        if bar_icon_btn(ui, "主题", theme_icon, &theme_tip, false, false, palette) {
            actions.push(UiAction::CycleThemePreset);
        }
    });
    ui.row().w(1).h(16).bg(border);
}

/// 渲染单个 Winc 风格标签（返回 `(是否点击切换, 是否点击关闭)`）。
fn render_winc_tab_item(
    ui: &mut Ui<'_>, label: &str, icon: IconName, active: bool, closable: bool, palette: &UiPalette,
) -> (bool, bool) {
    let fg = if active { palette.accent_text } else { palette.text_secondary };
    let text_fg = if active { ui.theme().foreground } else { palette.text_secondary };
    let mut closed = false;
    if active {
        let (_, resp) = ui.column().h(32).rounded_t(8).bg(palette.page_bg).children_with_response(|ui| {
            ui.row().w_fill().h(2).rounded_t(8).bg(palette.accent_text);
            ui.row().h(30).px(11).gap(6).items_center().children(|ui| {
                ui.icon(icon).size(13).text_color(fg);
                ui.text(label).text_sm().text_color(text_fg).font_semibold();
                if closable { closed = render_inline_tab_close(ui, palette); }
            });
        });
        return (resp.clicked() && !closed, closed);
    }
    let (_, resp) = ui.row().h(28).mb(4).px(10).gap(5).items_center().rounded(6)
        .hover(|s| s.bg(palette.surface_2)).active(|s| s.opacity(0.84))
        .children_with_response(|ui| {
            ui.icon(icon).size(12).text_color(fg);
            ui.text(label).text_sm().text_color(text_fg);
            if closable { closed = render_inline_tab_close(ui, palette); }
        });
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

/// 渲染标签末尾 Winc 式轻量 `+` 快捷按钮（打开快速添加文献弹窗）。
fn render_quick_add_tab_btn(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette) {
    let (_, resp) = ui.row().size(26, 26).ml(2).mb(5).center().rounded(6)
        .hover(|s| s.bg(palette.surface_2)).active(|s| s.opacity(0.84))
        .children_with_response(|ui| { ui.icon(IconName::Plus).size(13).text_color(palette.text_secondary); });
    ui.tooltip(&resp, "添加文献");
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
        }) { ui.close_window(); }
    });
}

/// 绘制单个 42×38 矢量窗口控制按钮并返回是否被点击。
fn win_ctrl_btn(ui: &mut Ui<'_>, hover_bg: Color, fg: Color, tip: &str, draw: impl FnOnce(&mut cpui::Painter<'_>, Color)) -> bool {
    let (_, resp) = ui.row().w(42).h(38).center().hover(|s| s.bg(hover_bg))
        .children_with_response(|ui| { ui.canvas(11, 11).paint(|p| draw(p, fg)); });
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

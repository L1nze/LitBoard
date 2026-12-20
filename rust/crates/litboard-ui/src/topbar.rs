//! Winc 风格一体化顶部标签标题栏（38px）：最左品牌 Logo + 无框贴底标签页 + 拖拽空白 + 右上角齐平窗口控制钮。

use crate::integration_state::IntegrationAction;
use crate::state::{UiAction, UiViewState};
use crate::theme::UiPalette;
use cpui::{Color, CursorIcon, IconName, Ui};

/// 渲染 38px Winc 风格一体化顶栏（Logo + 顶部无缝标签页 + 实时进度胶囊 + 右上角齐平窗口控制）。
pub(crate) fn render_winc_titlebar(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let border = ui.theme().border;
    ui.row()
        .w_fill()
        .h(38)
        .pl(0)
        .pr(0)
        .gap(0)
        .items_end()
        .bg(palette.tabbar_bg)
        .drag_window()
        .children(|ui| {
            render_brand_logo(ui, state, palette, actions);
            render_winc_tabs(ui, state, palette, actions);
            ui.spacer();
            render_running_enrich_pill(ui, state, palette, actions);
            render_window_controls(ui, palette);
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
    let accent = palette.accent_text;
    let accent_soft = palette.accent_soft;
    let (_, resp) = ui
        .row()
        .w(42)
        .h(38)
        .center()
        .hover(|s| s.bg(palette.surface_2))
        .children_with_response(|ui| {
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
    if resp.hovered() {
        ui.set_cursor(CursorIcon::Pointer);
    }
    if resp.clicked() {
        state.graph_view.open = false;
        actions.push(UiAction::SelectTab(None));
    }
}

/// 渲染 Winc 风格贴底无缝标签页（无重外框：激活态顶部圆角融合正文底色 + 细顶强调线，非激活态轻悬停胶囊）。
fn render_winc_tabs(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let border = ui.theme().border;
    let lib_active = state.active_tab_id.is_none() && !state.graph_view.open;
    ui.row().h(38).pl(4).pr(4).gap(2).items_end().children(|ui| {
        if render_winc_tab_item(ui, "文献库", IconName::Files, lib_active, false, palette).0 {
            state.graph_view.open = false;
            actions.push(UiAction::SelectTab(None));
        }
        if !lib_active && !state.reader_tabs.is_empty() {
            tab_hairline(ui, border);
        }
        let tab_count = state.reader_tabs.len();
        for idx in 0..tab_count {
            let tab = &state.reader_tabs[idx];
            let active = !state.graph_view.open && state.active_tab_id.as_deref() == Some(tab.id.as_str());
            let label = format!("{} · {}", tab.kind, truncate_label(&tab.title, 22));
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
            if !active && !next_active && idx + 1 < tab_count {
                tab_hairline(ui, border);
            }
        }
        if state.graph_view.open {
            let (_, closed) = render_winc_tab_item(ui, "引文网络", IconName::Share, true, true, palette);
            if closed {
                state.graph_view.open = false;
            }
        }
        render_quick_add_tab_btn(ui, state, palette);
    });
}

/// 渲染单个 Winc 风格标签（返回 `(是否点击切换, 是否点击关闭)`）。
fn render_winc_tab_item(
    ui: &mut Ui<'_>,
    label: &str,
    icon: IconName,
    active: bool,
    closable: bool,
    palette: &UiPalette,
) -> (bool, bool) {
    let fg = if active { palette.accent_text } else { palette.text_secondary };
    let text_fg = if active { ui.theme().foreground } else { palette.text_secondary };
    if active {
        let mut closed = false;
        let (_, resp) = ui
            .column()
            .h(32)
            .rounded_t(8)
            .bg(palette.page_bg)
            .children_with_response(|ui| {
                ui.row().w_fill().h(2).rounded_t(8).bg(palette.accent_text);
                ui.row().h(30).px(11).gap(6).items_center().children(|ui| {
                    ui.icon(icon).size(13).text_color(fg);
                    ui.text(label).text_sm().text_color(text_fg).font_semibold();
                    if closable {
                        closed = render_inline_tab_close(ui, palette);
                    }
                });
            });
        return (resp.clicked() && !closed, closed);
    }
    let mut closed = false;
    let (_, resp) = ui
        .row()
        .h(28)
        .mb(4)
        .px(10)
        .gap(5)
        .items_center()
        .rounded(6)
        .hover(|s| s.bg(palette.surface_2))
        .active(|s| s.opacity(0.84))
        .children_with_response(|ui| {
            ui.icon(icon).size(12).text_color(fg);
            ui.text(label).text_sm().text_color(text_fg);
            if closable {
                closed = render_inline_tab_close(ui, palette);
            }
        });
    if resp.hovered() {
        ui.set_cursor(CursorIcon::Pointer);
    }
    (resp.clicked() && !closed, closed)
}

/// 渲染标签内轻量关闭图标（无重边框，悬停轻底色）。
fn render_inline_tab_close(ui: &mut Ui<'_>, palette: &UiPalette) -> bool {
    let (_, resp) = ui
        .row()
        .size(16, 16)
        .center()
        .rounded(4)
        .hover(|s| s.bg(palette.surface_2))
        .children_with_response(|ui| {
            ui.icon(IconName::Close).size(10).text_color(palette.text_secondary);
        });
    ui.tooltip(&resp, "关闭标签页");
    if resp.hovered() {
        ui.set_cursor(CursorIcon::Pointer);
    }
    resp.clicked()
}

/// 渲染标签末尾 Winc 式轻量 `+` 快捷按钮（打开快速添加文献弹窗）。
fn render_quick_add_tab_btn(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette) {
    let (_, resp) = ui
        .row()
        .size(26, 26)
        .ml(2)
        .mb(5)
        .center()
        .rounded(6)
        .hover(|s| s.bg(palette.surface_2))
        .active(|s| s.opacity(0.84))
        .children_with_response(|ui| {
            ui.icon(IconName::Plus).size(13).text_color(palette.text_secondary);
        });
    ui.tooltip(&resp, "添加文献");
    if resp.hovered() {
        ui.set_cursor(CursorIcon::Pointer);
    }
    if resp.clicked() {
        state.add_dialog_open = true;
    }
}

/// 绘制非激活标签间的 1×14 细竖分割线。
fn tab_hairline(ui: &mut Ui<'_>, border: Color) {
    ui.row().w(1).h(14).mb(11).bg(border);
}

/// 后台批量补全运行中时在标题栏右侧轻提示进度与中断按钮。
fn render_running_enrich_pill(
    ui: &mut Ui<'_>,
    state: &UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let enrich = &state.integrations.enrich;
    if !enrich.running {
        return;
    }
    ui.row()
        .h(24)
        .mr(8)
        .mb(7)
        .px(8)
        .gap(6)
        .items_center()
        .rounded(999)
        .bg(palette.accent_soft)
        .children(|ui| {
            ui.text(format_args!("补全 {}/{}", enrich.done, enrich.total))
                .text_sm()
                .text_color(palette.accent_text)
                .tabular_nums(true);
            if ui.button("中断").icon(IconName::Stop).ghost().small().clicked() {
                actions.push(UiAction::Integration(IntegrationAction::CancelBatchEnrich));
            }
        });
}

/// 渲染与标签齐平的右上角自绘窗口控制按钮（最小化 / 最大化还原 / 关闭，42×38）。
fn render_window_controls(ui: &mut Ui<'_>, palette: &UiPalette) {
    let fg = palette.text_secondary;
    let hover_bg = palette.surface_2;
    let maximized = ui.window_maximized();
    ui.row().h(38).gap(0).items_center().children(|ui| {
        if win_ctrl_btn(ui, hover_bg, fg, "最小化", |p, c| {
            p.line((1.0, 5.5), (10.0, 5.5), 1.1, c);
        }) {
            ui.minimize_window();
        }
        let max_tip = if maximized { "还原窗口" } else { "最大化" };
        if win_ctrl_btn(ui, hover_bg, fg, max_tip, |p, c| {
            p.line((1.5, 1.5), (9.5, 1.5), 1.1, c);
            p.line((9.5, 1.5), (9.5, 9.5), 1.1, c);
            p.line((9.5, 9.5), (1.5, 9.5), 1.1, c);
            p.line((1.5, 9.5), (1.5, 1.5), 1.1, c);
        }) {
            ui.set_window_maximized(!maximized);
        }
        if win_ctrl_btn(ui, palette.danger_soft, fg, "关闭", |p, c| {
            p.line((1.5, 1.5), (9.5, 9.5), 1.1, c);
            p.line((9.5, 1.5), (1.5, 9.5), 1.1, c);
        }) {
            ui.close_window();
        }
    });
}

/// 绘制单个 42×38 矢量窗口控制按钮并返回是否被点击。
fn win_ctrl_btn(
    ui: &mut Ui<'_>,
    hover_bg: Color,
    fg: Color,
    tip: &str,
    draw: impl FnOnce(&mut cpui::Painter<'_>, Color),
) -> bool {
    let (_, resp) = ui
        .row()
        .w(42)
        .h(38)
        .center()
        .hover(|s| s.bg(hover_bg))
        .children_with_response(|ui| {
            ui.canvas(11, 11).paint(|p| draw(p, fg));
        });
    ui.tooltip(&resp, tip);
    if resp.hovered() {
        ui.set_cursor(CursorIcon::Pointer);
    }
    resp.clicked()
}

/// 按字符数截断过长标签标题以保持标题栏紧凑整洁。
fn truncate_label(text: &str, max_chars: usize) -> String {
    let mut chars = text.chars();
    let head: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() { format!("{head}…") } else { head }
}

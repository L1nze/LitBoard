//! 显示工作区窗格、标签栏和拖动落点。

#[path = "workspace_strip.rs"]
mod strip;
#[path = "workspace_drop_preview.rs"]
mod drop_preview;
#[path = "workspace_welcome.rs"]
mod welcome;
use crate::state::{UiAction, UiViewState};
use crate::workspace_tabs::{Pane, PaneTree};
use crate::{UiPalette, WorkspaceAction, WorkspaceTab};
use cpui::{Color, IconName, Rect, Ui};

pub(crate) use strip::render_drag_ghost;

pub(crate) const LIST_DIALOG: &str = "workspace-tab-list";

const DIVIDER: f32 = 5.0;

/// 渲染各窗格与标签正文。
pub(crate) fn render(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let tree = state.workspace.root.clone();
    ui.key(("workspace-window", state.workspace_window_id), |ui| render_tree(ui, &tree, state, palette, actions));
}

/// 遍历分栏树并记录窗格几何。
fn render_tree(ui: &mut Ui<'_>, tree: &PaneTree, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    match tree {
        PaneTree::Pane(pane) => ui.key(("pane", pane.id), |ui| {
            let (_, area) = ui.row().fill().overflow_hidden().children_with_response(|ui| {
                render_pane(ui, pane, state, palette, actions);
            });
            let rect = area.rect();
            state.workspace.remember_size(pane.id, (rect.w, rect.h));
        }),
        PaneTree::Split { id, vertical, ratio, initial_extent, first, second } => ui.key(("split", id), |ui| {
            render_split(ui, (*id, *vertical, *ratio, *initial_extent), (first, second), state, palette, actions);
        }),
    }
}

/// 绘制可拖动分隔线并更新比例。
fn render_split(
    ui: &mut Ui<'_>, (id, vertical, ratio, initial): (u64, bool, f32, f32),
    (first, second): (&PaneTree, &PaneTree), state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>,
) {
    let extent = ui.local("extent", || initial);
    let extent = if extent > 0.0 { extent }
        else if vertical { ui.window_size().1 - 80.0 } else { ui.available_width() };
    let room = (extent - DIVIDER).max(1.0);
    let before = room * ratio;
    let mut size = before;
    let (_, area) = ui.row().fill().overflow_hidden().children_with_response(|ui| {
        let min = (room * 0.18).min(144.0);
        let split = ui.resizable(&mut size).min(min).min_rest(min);
        let split = if vertical { split.vertical() } else { split };
        split.first(|ui| render_tree(ui, first, state, palette, actions))
            .second(|ui| render_tree(ui, second, state, palette, actions));
    });
    let measured = if vertical { area.rect().h } else { area.rect().w };
    if measured > 0.0 && (extent - measured).abs() > 0.5 {
        ui.local_mut("extent", || measured, |value| *value = measured);
        ui.request_repaint();
    }
    if size != before && measured > DIVIDER {
        state.workspace.root.set_ratio(id, (size / (measured - DIVIDER)).clamp(0.0, 1.0));
    }
}

/// 显示标签栏、正文及分栏落点。
fn render_pane(ui: &mut Ui<'_>, pane: &Pane, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let focused = state.workspace.focused == pane.id;
    ui.stack().fill().overflow_hidden().children(|ui| {
        let (body, bounds) = ui.column().fill().overflow_hidden().children_with_response(|ui| {
            strip::render(ui, pane, state, palette, actions);
            let Some(active) = pane.active() else {
                welcome::render(ui, state, palette, actions);
                return None;
            };
            let start = actions.len();
            let (_, body) = ui.column().fill().overflow_hidden().children_with_response(|ui| {
                render_body(ui, active, state, palette, actions, (pane.id, focused));
            });
            let input = ui.input();
            let hit = input.pointer.is_some_and(|(x, y)| body.rect().contains(x, y));
            let body_clicked = (input.pressed || input.secondary) && (hit || input.touch && body.pressed());
            if !focused && body_clicked && !crate::shortcuts_handler::dialog_open(ui, state) {
                actions.insert(start, UiAction::Workspace(WorkspaceAction::Select(active.clone())));
            }
            Some(body)
        });
        if let Some(body) = body {
            drop_preview::render(ui, &body, bounds.rect(), pane, state, palette, actions);
        }
    });
}

/// 使用该标签独立的文献或阅读状态。
fn render_body(ui: &mut Ui<'_>, tab: &WorkspaceTab, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>, (pane, focused): (u64, bool)) {
    match tab {
        WorkspaceTab::Library(id) => {
            let previous = state.mounted_library();
            state.mount_library(Some(*id));
            let active_reader = state.active_tab_id.take();
            let version = state.library_view_version;
            ui.key((tab, version), |ui| crate::workspace_layout::render_center_column(ui, state, palette, actions, focused));
            state.active_tab_id = active_reader;
            state.mount_library(previous);
        }
        WorkspaceTab::Reader(id) => {
            ui.key(tab, |ui| crate::reader::render_reader_view(ui, state, palette, actions, id, (pane, focused)));
        }
        WorkspaceTab::Note { paper_id, note_id } => {
            ui.key(tab, |ui| crate::workspace_note::render(ui, state, palette, paper_id.as_ref(), note_id, actions));
        }
    }
}

/// 绘制目录或文献拖入标签栏的落点。
fn overlay(ui: &mut Ui<'_>, rect: Rect, accent: Color) {
    ui.overlay(cpui::Place::At(rect.x, rect.y)).w(rect.w).h(rect.h)
        .rounded(4).border(2, accent).bg(accent.alpha(0.18));
}

/// 通过列表访问同一窗口的全部标签。
pub(crate) fn render_tab_list(ui: &mut Ui<'_>, state: &UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    ui.dialog(LIST_DIALOG).title(palette.t("标签页", "Tabs")).children(|ui| {
        ui.scroll().h(320).w(400).children(|ui| list_items(ui, &state.workspace.root, state, palette, actions));
    });
}

/// 按窗格顺序列出可切换的标签。
fn list_items(ui: &mut Ui<'_>, tree: &PaneTree, state: &UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    match tree {
        PaneTree::Pane(pane) => for tab in &pane.tabs {
            let (title, icon) = strip::tab_label(tab, state, palette);
            if ui.button(title).icon(if state.workspace.is_pinned(tab) { IconName::Pin } else { icon }).ghost().w_fill().clicked() {
                actions.push(UiAction::Workspace(WorkspaceAction::Select(tab.clone())));
                ui.close_dialog(LIST_DIALOG);
            }
        },
        PaneTree::Split { first, second, .. } => {
            list_items(ui, first, state, palette, actions);
            ui.separator();
            list_items(ui, second, state, palette, actions);
        }
    }
}

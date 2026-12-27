//! 标签栏、菜单、标签列表以及文献和目录拖放。

use crate::state::{UiAction, UiViewState};
use crate::theme::{selection_progress, tab_fill, tab_mark};
use crate::workspace_tabs::Pane;
use crate::{DragFolder, DragPaper, LibraryLocation, TabDrop, UiPalette, WorkspaceAction, WorkspaceTab};
use cpui::{Color, CursorIcon, IconName, Rect, Response, Ui};
use std::time::Duration;

const TAB_HEIGHT: f32 = 34.0;
const TAB_WIDTH: f32 = 148.0;

#[derive(Clone)]
struct DraggedTab {
    tab: WorkspaceTab,
    label: String,
}

/// 正文与标签栏共用的拖动反馈。
pub(super) enum TabDropHint { Allowed(TabDrop), OnlyTab }

/// 渲染可横滚的标签及常驻新建按钮。
pub(super) fn render(ui: &mut Ui<'_>, pane: &Pane, state: &UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let reveal = reveal_changed_tab(ui, pane, state);
    let border = ui.theme().border;
    ui.row().w_fill().h(TAB_HEIGHT).items_center().gap(2).px(3)
        .bg(palette.tabbar_bg).border(1, border).children(|ui| {
            let (_, strip) = ui.scroll().both_axes().w_fill().h(TAB_HEIGHT - 2.0)
                .children_with_response(|ui| {
                    let min_width = (TAB_WIDTH + 3.0) * pane.tabs.len() as f32 + 26.0;
                    ui.row().w_fill().min_w(min_width).h(31).gap(3).items_center().children(|ui| {
                        for (index, tab) in pane.tabs.iter().enumerate() {
                            ui.key(tab, |ui| render_tab(ui, pane, (index, reveal == Some(index)), state, palette, actions));
                        }
                        render_empty_strip(ui, pane, state, palette, actions);
                    });
                });
            let input = ui.input();
            let hovered = input.pointer.is_some_and(|(x, y)| strip.rect().contains(x, y));
            if hovered && !input.command && input.scroll.abs() > input.scroll_x.abs() {
                ui.set_scroll_offset_x(&strip, (ui.scroll_offset_x(&strip) + input.scroll).max(0.0));
            }
            let label = palette.t("新建文献库标签页", "New library tab");
            let plus = ui.button(label).icon(IconName::Plus).icon_only().ghost().small().tooltip(label).response();
            if plus.clicked() { new_tab_in_pane(pane, actions); }
            ui.context_menu(&plus).children(|ui| render_strip_menu(ui, pane, state, palette, actions));
        });
}

/// 只在焦点标签变化时将它滚入视野。
fn reveal_changed_tab(ui: &mut Ui<'_>, pane: &Pane, state: &UiViewState) -> Option<usize> {
    let active = pane.active().filter(|_| state.workspace.focused == pane.id).cloned();
    let previous = ui.local("last-revealed-tab", || None::<WorkspaceTab>);
    if active == previous { return None; }
    let reveal = active.as_ref().map(|_| pane.active);
    ui.local_mut("last-revealed-tab", || None, |stored| *stored = active);
    reveal
}

/// 在点选的窗格新建文献库标签。
fn new_tab_in_pane(pane: &Pane, actions: &mut Vec<UiAction>) {
    if let Some(tab) = pane.active() {
        actions.push(UiAction::Workspace(WorkspaceAction::Select(tab.clone())));
    }
    actions.push(UiAction::Workspace(WorkspaceAction::NewLibrary));
}

/// 绘制标签并绑定选择、右键与拖动。
fn render_tab(ui: &mut Ui<'_>, pane: &Pane, (index, reveal): (usize, bool), state: &UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let tab = &pane.tabs[index];
    let selected = index == pane.active;
    let focused = selected && state.workspace.focused == pane.id;
    let pinned = state.workspace.is_pinned(tab);
    let (title, icon) = tab_label(tab, state, palette);
    let progress = selection_progress(ui, focused);
    let bg = tab_fill(selected && !focused, progress, palette);
    let fg = if focused { ui.theme().foreground } else { palette.text_secondary };
    let hover = palette.surface_2.mix(palette.accent_text, 0.04 + 0.06 * progress);
    let pressed = palette.surface_2.mix(palette.accent_text, 0.14);
    let (_, area) = ui.row().w(TAB_WIDTH).h(26).pl(6).gap(4).items_center().rounded(6).bg(bg)
        .hover(|s| s.bg(hover)).active(|s| s.bg(pressed)).children_with_response(|ui| {
            ui.icon(if pinned { IconName::Pin } else { icon }).size(13).text_color(fg);
            ui.text(&title).w_fill().truncate().text_sm().text_color(fg).when(selected, |t| t.font_semibold());
            if !pinned && close_button(ui, palette) { actions.push(UiAction::Workspace(WorkspaceAction::Close(tab.clone()))); }
            tab_mark(ui, progress, palette);
        });
    if reveal { ui.scroll_into_view(&area); }
    ui.tooltip(&area, &title);
    if area.hovered() { ui.set_cursor(CursorIcon::Pointer); }
    handle_tab_response(ui, &area, (pane, index), (pinned, focused, title), state, palette, actions);
}

/// 分发单标签的点击、拖动与右键菜单。
fn handle_tab_response(
    ui: &mut Ui<'_>, area: &Response, (pane, index): (&Pane, usize), (pinned, focused, title): (bool, bool, String),
    state: &UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>,
) {
    let tab = &pane.tabs[index];
    ui.drag_source(area, || DraggedTab { tab: tab.clone(), label: title });
    if area.middle_clicked() && !pinned {
        actions.push(UiAction::Workspace(WorkspaceAction::Close(tab.clone())));
    } else if area.clicked() {
        actions.push(UiAction::Workspace(WorkspaceAction::Select(tab.clone())));
    }
    ui.context_menu(area).children(|ui| render_tab_menu(ui, pane, index, state, palette, actions));
    drag_hover_switch(ui, area, focused, tab, actions);
    drop_papers_on_note(ui, area, tab, palette, actions);
    let edge = |x, _| TabDrop::Insert(index + usize::from(x >= 0.5));
    if let Some(TabDropHint::Allowed(drop)) = tab_drop(ui, area, pane.id, state, edge, actions) {
        let rect = area.rect();
        marker(ui, rect, drop != TabDrop::Insert(index), palette.accent_text);
    }
}

/// 将落在笔记标签上的文献添加为引用。
fn drop_papers_on_note(ui: &mut Ui<'_>, area: &Response, tab: &WorkspaceTab, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let WorkspaceTab::Note { paper_id, note_id } = tab else { return };
    let mut drop = ui.drop_target::<DragPaper>(area);
    if let Some(drag) = drop.drop() {
        actions.push(UiAction::Workspace(WorkspaceAction::Select(tab.clone())));
        actions.push(UiAction::Workspace(WorkspaceAction::DropPapersIntoNote {
            paper_id: paper_id.clone(), note_id: note_id.clone(), papers: drag.paper_ids,
        }));
    } else if drop.hovered() {
        super::overlay(ui, area.rect(), palette.accent_text);
    }
}

/// 提供有无障碍名称的关闭按钮。
fn close_button(ui: &mut Ui<'_>, palette: &UiPalette) -> bool {
    let label = palette.t("关闭标签页", "Close tab");
    ui.button(label).icon(IconName::Close).icon_only().ghost().small().tooltip(label).clicked()
}

/// 在标签栏空处接收文献和目录。
fn render_empty_strip(ui: &mut Ui<'_>, pane: &Pane, state: &UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let (_, area) = ui.row().w_fill().min_w(26).h(28).children_with_response(|_| {});
    ui.context_menu(&area).children(|ui| render_strip_menu(ui, pane, state, palette, actions));
    if matches!(tab_drop(ui, &area, pane.id, state, |_, _| TabDrop::Insert(pane.tabs.len()), actions), Some(TabDropHint::Allowed(_))) {
        marker(ui, area.rect(), false, palette.accent_text);
    }
    let pending = ui.drop_target::<DragPaper>(&area).hovered() || ui.drop_target::<DragFolder>(&area).hovered();
    if let Some(drag) = ui.drop_target::<DragPaper>(&area).drop() {
        focus_pane(pane, actions);
        actions.push(UiAction::Workspace(WorkspaceAction::OpenPapers(drag.paper_ids)));
    }
    if let Some(drag) = ui.drop_target::<DragFolder>(&area).drop() {
        focus_pane(pane, actions);
        actions.extend(drag.folder_ids.into_iter().map(|id| UiAction::Workspace(WorkspaceAction::OpenLocation(LibraryLocation::Folder(id)))));
    }
    if pending { super::overlay(ui, area.rect(), palette.accent_text); }
}

/// 使新建标签落入当前投放窗格。
fn focus_pane(pane: &Pane, actions: &mut Vec<UiAction>) {
    if let Some(tab) = pane.active() {
        actions.push(UiAction::Workspace(WorkspaceAction::Select(tab.clone())));
    }
}

/// 悬停半秒后切换标签并保留拖动。
fn drag_hover_switch(ui: &mut Ui<'_>, area: &Response, focused: bool, tab: &WorkspaceTab, actions: &mut Vec<UiAction>) {
    let hovered = !focused && (ui.drop_target::<DragPaper>(area).hovered() || ui.drop_target::<DragFolder>(area).hovered());
    let now = ui.elapsed();
    let mut begin = ui.local("drag-hover", || None::<Duration>);
    if hovered {
        let start = *begin.get_or_insert(now);
        let delay = Duration::from_millis(450);
        if let Some(remaining) = delay.checked_sub(now.saturating_sub(start)) {
            ui.request_repaint_after(remaining.max(Duration::from_millis(1)));
        } else {
            actions.push(UiAction::Workspace(WorkspaceAction::Select(tab.clone())));
            begin = None;
        }
    } else {
        begin = None;
    }
    ui.local_mut("drag-hover", || None, |stored| *stored = begin);
}

/// 返回落区预览或派发已完成的移动。
pub(super) fn tab_drop(
    ui: &mut Ui<'_>, area: &Response, pane: u64, state: &UiViewState,
    zone: impl FnOnce(f32, f32) -> TabDrop, actions: &mut Vec<UiAction>,
) -> Option<TabDropHint> {
    let mut target = ui.drop_target::<DraggedTab>(area);
    let (x, y) = target.pointer_relative()?;
    let drop = zone(x, y);
    let tab = &target.payload()?.tab;
    let alone_here = state.workspace.siblings(tab).0.len() == 1
        && state.workspace.locate(tab).is_some_and(|(source, _)| source == pane);
    if alone_here { return ui.input().down.then_some(TabDropHint::OnlyTab); }
    if !state.workspace.can_drop(tab, pane, drop) { return None; }
    if let Some(drag) = target.drop() {
        actions.push(UiAction::Workspace(WorkspaceAction::Move { tab: drag.tab, pane, drop }));
        return None;
    }
    Some(TabDropHint::Allowed(drop))
}

/// 在目标标签边缘画插入线。
fn marker(ui: &mut Ui<'_>, rect: Rect, after: bool, accent: Color) {
    let x = if after { rect.x + rect.w } else { rect.x };
    ui.overlay(cpui::Place::At(x, rect.y)).w(3).h(rect.h).bg(accent);
}

/// 得到库位置或阅读文档的标签名称。
pub(super) fn tab_label(tab: &WorkspaceTab, state: &UiViewState, palette: &UiPalette) -> (String, IconName) {
    match tab {
        WorkspaceTab::Library(id) => match state.library_location(*id) {
            LibraryLocation::Folder(folder) => (
                state.folders.iter().find(|f| f.id == folder).map_or(folder, |f| f.name.clone()),
                IconName::Folder,
            ),
            LibraryLocation::Scope(scope) => {
                let (label, icon) = crate::sidebar::scope_label(scope, palette);
                (label.to_owned(), icon)
            }
        },
        WorkspaceTab::Reader(id) => {
            let title = state.workspace_reader_labels.get(id).cloned().or_else(|| {
                state.reader_tabs.iter().find(|t| &t.id == id).map(|t| format!("{} · {}", t.kind, t.title))
            });
            (title.unwrap_or_else(|| id.clone()), IconName::FileText)
        }
        WorkspaceTab::Note { note_id, .. } => {
            let title = state.workspace_notes.get(note_id).map_or_else(
                || palette.t("笔记", "Note").to_owned(), |note| note.title.clone());
            (title, IconName::PenTool)
        }
    }
}

/// 提供固定、复制、关闭与移动菜单。
fn render_tab_menu(ui: &mut Ui<'_>, pane: &Pane, index: usize, state: &UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let tab = &pane.tabs[index];
    let pinned = state.workspace.is_pinned(tab);
    let (pin, pin_icon) = if pinned { (palette.t("取消固定", "Unpin tab"), IconName::PinOff) }
        else { (palette.t("固定标签页", "Pin tab"), IconName::Pin) };
    if ui.menu_item(pin).icon(pin_icon).clicked() { actions.push(UiAction::Workspace(WorkspaceAction::TogglePinned(tab.clone()))); }
    if matches!(tab, WorkspaceTab::Library(_)) && ui.menu_item(palette.t("复制标签页", "Duplicate tab")).icon(IconName::Copy).clicked() {
        actions.push(UiAction::Workspace(WorkspaceAction::DuplicateLibrary(tab.clone())));
    }
    move_menu(ui, tab, state, palette, actions);
    ui.menu_separator();
    let choices = [
        (palette.t("关闭标签页", "Close tab"), WorkspaceAction::Close(tab.clone()), false),
        (palette.t("关闭其他标签页", "Close other tabs"), WorkspaceAction::CloseOthers(tab.clone()), pane.tabs.len() < 2),
        (palette.t("关闭左侧标签页", "Close tabs to the left"), WorkspaceAction::CloseLeft(tab.clone()), index == 0),
        (palette.t("关闭右侧标签页", "Close tabs to the right"), WorkspaceAction::CloseRight(tab.clone()), index + 1 == pane.tabs.len()),
    ];
    for (label, action, disabled) in choices {
        if ui.menu_item(label).disabled(disabled).clicked() { actions.push(UiAction::Workspace(action)); }
    }
    ui.menu_separator();
    render_strip_menu(ui, pane, state, palette, actions);
}

/// 在现有窗口或新窗口中移动标签。
fn move_menu(ui: &mut Ui<'_>, tab: &WorkspaceTab, state: &UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    ui.submenu(palette.t("移动到窗口", "Move to window")).icon(IconName::WindowRestore).children(|ui| {
        if ui.menu_item(palette.t("新窗口", "New window")).clicked() {
            actions.push(UiAction::Workspace(WorkspaceAction::MoveToNewWindow(tab.clone())));
        }
        for (window, title) in &state.workspace_windows {
            if ui.menu_item(title).clicked() {
                actions.push(UiAction::Workspace(WorkspaceAction::MoveToWindow { tab: tab.clone(), window: *window }));
            }
        }
    });
}

/// 提供空栏的新建与恢复入口。
fn render_strip_menu(ui: &mut Ui<'_>, pane: &Pane, state: &UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    if ui.menu_item(palette.t("新建文献库标签页", "New library tab")).icon(IconName::Plus).clicked() {
        new_tab_in_pane(pane, actions);
    }
    if ui.menu_item(palette.t("新建窗口", "New window")).icon(IconName::WindowRestore).clicked() {
        actions.push(UiAction::Workspace(WorkspaceAction::NewWindow));
    }
    if ui.menu_item(palette.t("恢复关闭的标签页", "Reopen closed tab")).icon(IconName::Undo)
        .disabled(!state.workspace.can_reopen() && !state.workspace_has_closed_window).clicked() {
        actions.push(UiAction::Workspace(WorkspaceAction::ReopenClosed));
    }
}

/// 显示拖影并将窗外落点交给窗口层。
pub(crate) fn render_drag_ghost(ui: &mut Ui<'_>, actions: &mut Vec<UiAction>) {
    if let Some(drag) = ui.take_dropped_outside::<DraggedTab>() {
        actions.push(UiAction::Workspace(WorkspaceAction::DetachTab(drag.tab)));
    } else if let Some(drag) = ui.drag_payload::<DraggedTab>().cloned() {
        ui.drag_preview(|ui| { ui.text(&drag.label).w(200).truncate(); });
    }
}

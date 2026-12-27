//! 绘制文件夹树，记录焦点及展开分支的实际落点。

use super::drag::{attach_folder_drop_targets, expand_after_hover, handle_root_folder_drop};
use super::drop_cue::{DropCue, folder_indent};
use super::folder_forms::attach_folder_context_menu;
use crate::state_types::FolderItemView;
use crate::theme::{navigation_mark, selection_fill, selection_progress};
use crate::{DragFolder, FolderDropMode, LibraryLocation, SelectionAction, UiAction, UiPalette, UiViewState, WorkspaceAction};
use cpui::{Color, CursorIcon, IconName, Rect, Response, Ui};

/// 单帧目录树的焦点与拖动提示。
#[derive(Default)]
pub(super) struct TreeFeedback {
    pub(super) focused: Option<(String, Response)>,
    pub(super) cue: Option<DropCue>,
}

/// 渲染可见文件夹和底部根级落区。
pub(super) fn render(ui: &mut Ui<'_>, folders: &[FolderItemView], state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) -> TreeFeedback {
    let mut feedback = TreeFeedback::default();
    render_folder_rows(ui, folders, ("", 0), state, palette, actions, &mut feedback);
    if let Some(cue) = render_root_drop_tail(ui, actions) { feedback.cue = Some(cue); }
    feedback
}

/// 绘制回到根目录末尾的落点。
fn render_root_drop_tail(ui: &mut Ui<'_>, actions: &mut Vec<UiAction>) -> Option<DropCue> {
    let (_, tail) = ui.row().w_fill().h(26).children_with_response(|_| {});
    handle_root_folder_drop(ui, &tail, actions).then(|| DropCue::root(&tail, true))
}

/// 绘制当前层并返回末个可见后代的位置。
fn render_folder_rows(
    ui: &mut Ui<'_>, folders: &[FolderItemView], (parent, depth): (&str, usize),
    state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>, feedback: &mut TreeFeedback,
) -> Option<Rect> {
    let siblings: Vec<_> = folders.iter().filter(|f| f.parent_id == parent).collect();
    let mut last = None;
    for (idx, folder) in siblings.iter().enumerate() {
        let (resp, zone) = render_folder_entry(ui, folders, (&siblings, idx, depth), state, palette, actions);
        if state.folder_has_focus && state.folder_focus_id.as_ref() == Some(&folder.id) {
            feedback.focused = Some((folder.id.clone(), resp));
        }
        let tail = state.expanded_folders.contains(&folder.id)
            .then(|| render_folder_rows(ui, folders, (&folder.id, depth + 1), state, palette, actions, feedback))
            .flatten().unwrap_or_else(|| resp.rect());
        if let Some(mode) = zone { feedback.cue = Some(DropCue::row(&resp, mode, depth, tail)); }
        last = Some(tail);
    }
    last
}

/// 保留目录行的选择、拖放、展开和菜单动作。
fn render_folder_entry(
    ui: &mut Ui<'_>, folders: &[FolderItemView], (siblings, idx, depth): (&[&FolderItemView], usize, usize),
    state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>,
) -> (Response, Option<FolderDropMode>) {
    let folder = siblings[idx];
    ui.key(("folder-row", folder.id.as_str()), |ui| {
        let has_children = folders.iter().any(|c| c.parent_id == folder.id);
        let open = state.expanded_folders.contains(&folder.id);
        let (resp, toggled) = render_single_folder_row(ui, folder, depth, has_children, open, state, palette);
        handle_folder_click(ui, &resp, folder, open, toggled, state, actions);
        let zone = attach_folder_drop_targets(ui, &resp, folders, folder, actions);
        expand_after_hover(ui, state, &folder.id, zone == Some(FolderDropMode::Inside) && has_children && !open);
        register_folder_sources(ui, &resp, folder, state, actions);
        attach_folder_context_menu(ui, &resp, folder, siblings, idx, state, actions);
        (resp, zone)
    })
}

/// 保留外部文件落点和多选目录拖动载荷。
fn register_folder_sources(ui: &mut Ui<'_>, resp: &Response, folder: &FolderItemView, state: &UiViewState, actions: &mut Vec<UiAction>) {
    crate::file_drop::folder(ui, resp, &folder.id, state, actions);
    ui.drag_source(resp, || {
        let folder_ids = if state.selected_folders.contains(&folder.id) {
            state.selected_folders.iter().cloned().collect()
        } else { vec![folder.id.clone()] };
        DragFolder { folder_ids }
    });
}
/// 展开箭头只修改展开态，目录主体点击应用修饰键选区。
fn handle_folder_click(ui: &Ui<'_>, resp: &cpui::Response, folder: &FolderItemView, open: bool, toggled: bool, state: &mut UiViewState, actions: &mut Vec<UiAction>) {
    if toggled {
        if open { state.expanded_folders.remove(&folder.id); }
        else { state.expanded_folders.insert(folder.id.clone()); }
    } else if resp.clicked() {
        let (additive, range) = (ui.input().command, ui.input().shift);
        let id = folder.id.clone();
        actions.push(if additive || range {
            UiAction::Selection(SelectionAction::Folder { id, additive, range })
        } else { UiAction::Workspace(WorkspaceAction::NavigateLocation(LibraryLocation::Folder(id))) });
    }
}

/// 渲染缩进的文件夹行及选中和焦点状态。
fn render_single_folder_row(
    ui: &mut Ui<'_>, folder: &FolderItemView, depth: usize, has_children: bool, open: bool,
    state: &UiViewState, palette: &UiPalette,
) -> (cpui::Response, bool) {
    let primary = state.selected_folder.as_deref() == Some(folder.id.as_str());
    let active = primary || state.selected_folders.contains(&folder.id);
    let progress = selection_progress(ui, active);
    let indent = folder_indent(depth);
    let is_source = ui.drag_payload::<DragFolder>().is_some_and(|drag| drag.folder_ids.contains(&folder.id));
    let bg = selection_fill(palette.accent_soft, progress);
    let hover = palette.surface_2.mix(palette.accent_text, 0.04 + 0.06 * progress);
    let pressed = palette.surface_2.mix(palette.accent_text, 0.14);
    let icon_fg = if active { palette.accent_text } else { palette.text_secondary };
    let focused = state.folder_has_focus && state.folder_focus_id.as_ref() == Some(&folder.id);
    let border = if focused { palette.accent_text } else { Color::hex(0).alpha(0.) };
    let (toggled, resp) = ui
        .row().w_fill().h(29).pl(indent).pr(8).gap(4).items_center().rounded(6)
        .bg(bg).border(1, border).hover(|s| s.bg(hover)).active(|s| s.bg(pressed))
        .opacity(if is_source { 0.64 } else { 1.0 })
        .children_with_response(|ui| {
            let toggled = render_folder_label(ui, folder, (has_children, open), primary, icon_fg, palette);
            navigation_mark(ui, 8.5, progress, palette);
            toggled
        });
    if resp.hovered() { ui.set_cursor(CursorIcon::Pointer); }
    (resp, toggled)
}

/// 展示名称、计数与展开按钮。
fn render_folder_label(ui: &mut Ui<'_>, folder: &FolderItemView, (has_children, open): (bool, bool), primary: bool, icon_fg: Color, palette: &UiPalette) -> bool {
    let toggled = render_folder_caret(ui, has_children, open, icon_fg, palette);
    let icon = if has_children && open { IconName::FolderOpen } else { IconName::Folder };
    ui.icon(icon).size(13).text_color(icon_fg);
    ui.text(&folder.name).text_sm().when(primary, |text| text.font_semibold()).truncate();
    ui.spacer();
    ui.text(folder.count).text_sm().text_color(palette.text_secondary).tabular_nums(true);
    toggled
}
/// 渲染展开箭头或等宽占位，返回箭头点击状态。
fn render_folder_caret(ui: &mut Ui<'_>, has_children: bool, open: bool, icon_fg: Color, palette: &UiPalette) -> bool {
    if !has_children {
        ui.row().w(14).h(14);
        return false;
    }
    let caret = if open { IconName::ChevronDown } else { IconName::ChevronRight };
    let (_, response) = ui.row().size(14, 14).center().rounded(3).hover(|s| s.bg(palette.surface_2))
        .children_with_response(|ui| {
            ui.icon(caret).size(10).text_color(icon_fg);
        });
    response.clicked()
}

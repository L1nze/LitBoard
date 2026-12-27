//! 左侧文献库导航，包含内置范围、可拖放目录树和标签筛选。

#[path = "sidebar_folder_forms.rs"]
mod folder_forms;
use folder_forms::render_new_folder_form;
#[path = "sidebar_drag.rs"]
mod drag;
#[path = "sidebar_drop_cue.rs"]
mod drop_cue;
#[path = "sidebar_tree.rs"]
mod tree;
#[path = "sidebar_folder_keys.rs"]
mod folder_keys;
#[path = "sidebar_scope_menu.rs"]
mod scope_menu;
pub(crate) use folder_keys::handle_folder_keys;
use crate::{governance_types::GovAction, research_view::t};
use crate::state::{UiAction, UiViewState};
use crate::state_actions::SelectionAction;
use crate::{state_types::LibraryScope, theme::{UiPalette, navigation_mark, selection_fill, selection_progress, tag_tint}};
use crate::{DragPaper, LibraryLocation, WorkspaceAction};
use cpui::{Color, CursorIcon, IconName, Response, Ui};

/// 渲染展开态左侧文献库主体（填充 `ui.resizable` 第一栏）。
pub(crate) fn render_left_sidebar_body(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let border = ui.theme().border;
    let (_, sidebar_resp) = ui.column().fill().p(10).gap(8).rounded(8).bg(palette.sidebar_bg).border(1, border).children_with_response(|ui| {
        render_library_header(ui, state);
        render_scope_nav(ui, state, palette, actions);
        ui.separator();
        render_folders_section(ui, state, palette, actions);
        ui.separator();
        render_tags_section(ui, state, palette, actions);
    });
    ui.key("sidebar-context-menu", |ui| {
        ui.context_menu(&sidebar_resp).children(|ui| {
            if ui.menu_item(palette.t("新建文件夹…", "New folder…")).icon(IconName::FolderPlus).clicked() {
                state.gov.new_folder_parent = None;
                state.new_folder_open = true;
            }
            if ui.menu_item(palette.t("导入文件夹…", "Import folder…")).icon(IconName::Folder).clicked() {
                actions.push(UiAction::Selection(SelectionAction::ImportFolderInto(None)));
            }
            if ui.menu_item(palette.t("显示全部文献", "Show all papers")).icon(IconName::Files).clicked() { actions.push(navigate_scope(LibraryScope::All)); }
            if state.selected_folder.is_some() && ui.menu_item(palette.t("清除目录筛选", "Clear folder filter")).icon(IconName::ClearResults).clicked() {
                actions.push(navigate_scope(LibraryScope::All));
            }
        });
    });
}
/// 渲染左侧顶部标题与新建文件夹按钮。
fn render_library_header(ui: &mut Ui<'_>, state: &mut UiViewState) {
    ui.row().w_fill().items_center().children(|ui| {
        ui.text(t(state.language, "文献库", "Library")).font_semibold();
        ui.spacer();
        if ui.button(t(state.language, "新建文件夹", "New folder")).icon(IconName::FolderPlus).icon_only().ghost().small().tooltip(t(state.language, "新建文件夹", "New folder")).clicked() {
            state.gov.new_folder_parent = None;
            state.new_folder_open = !state.new_folder_open;
        }
    });
}
/// 渲染四项顶层导航及其右键菜单。
fn render_scope_nav(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let items = [
        (LibraryScope::All, state.stats.total_active),
        (LibraryScope::Unfiled, state.stats.unfiled_count),
        (LibraryScope::Recent, state.stats.recent_count),
        (LibraryScope::Trash, state.stats.trash_count),
    ];
    ui.column().w_fill().gap(2).children(|ui| {
        for (scope, count) in items {
            let (label, icon) = scope_label(scope, palette);
            let active = state.mounted_library().is_some() && state.scope == scope && state.selected_folder.is_none();
            let resp = ui.key(("library-scope", icon), |ui| render_nav_row(ui, label, icon, count, active, palette));
            if scope == LibraryScope::All { crate::file_drop::folder(ui, &resp, "", state, actions); }
            if resp.clicked() { actions.push(navigate_scope(scope)); }
            handle_scope_drop(ui, &resp, scope, actions);
            scope_menu::attach_scope_menu(ui, &resp, scope, state, actions);
        }
    });
}

/// 导航到内置文献范围。
fn navigate_scope(scope: LibraryScope) -> UiAction {
    UiAction::Workspace(WorkspaceAction::NavigateLocation(LibraryLocation::Scope(scope)))
}

/// 返回内置文献视图的名称和图标。
pub(crate) fn scope_label(scope: LibraryScope, palette: &UiPalette) -> (&'static str, IconName) {
    match scope {
        LibraryScope::All => (palette.t("全部文献", "All papers"), IconName::Files),
        LibraryScope::Unfiled => (palette.t("未分类", "Unfiled"), IconName::Inbox),
        LibraryScope::Recent => (palette.t("最近阅读", "Recently read"), IconName::History),
        LibraryScope::Trash => (palette.t("回收站", "Trash"), IconName::Trash),
    }
}

/// 接收投向回收站或未分类的文献拖动。
fn handle_scope_drop(ui: &mut Ui<'_>, resp: &Response, scope: LibraryScope, actions: &mut Vec<UiAction>) {
    if !matches!(scope, LibraryScope::Trash | LibraryScope::Unfiled) { return; }
    if let Some(drag) = ui.drop_target::<DragPaper>(resp).drop() {
        let action = if scope == LibraryScope::Trash {
            SelectionAction::RequestTrashPapers(drag.paper_ids)
        } else {
            SelectionAction::DropPapersToFolder { ids: drag.paper_ids, folder: String::new(), remove_from: None }
        };
        actions.push(UiAction::Selection(action));
    }
}
/// 渲染可点击的分类行。
fn render_nav_row(ui: &mut Ui<'_>, label: &str, icon: IconName, count: usize, active: bool, palette: &UiPalette) -> cpui::Response {
    let progress = selection_progress(ui, active);
    let bg = selection_fill(palette.accent_soft, progress);
    let hover = palette.surface_2.mix(palette.accent_text, 0.04 + 0.06 * progress);
    let pressed = palette.surface_2.mix(palette.accent_text, 0.14);
    let icon_fg = if active { palette.accent_text } else { palette.text_secondary };
    let (_, resp) = ui
        .row().w_fill().h(30).px(8).gap(6).items_center().rounded(6).bg(bg)
        .hover(|s| s.bg(hover)).active(|s| s.bg(pressed))
        .children_with_response(|ui| {
            ui.icon(icon).size(14).text_color(icon_fg);
            ui.text(label).text_sm().when(active, |t| t.font_semibold());
            ui.spacer();
            ui.text(count).text_sm().text_color(palette.text_secondary).tabular_nums(true);
            navigation_mark(ui, 9.0, progress, palette);
        });
    if resp.hovered() { ui.set_cursor(CursorIcon::Pointer); }
    resp
}
/// 渲染文件夹树和拖放区域。
fn render_folders_section(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    ui.column().fill().gap(8).children(|ui| {
        let header = render_folders_header(ui, state, actions);
        let root = drag::handle_root_folder_drop(ui, &header, actions);
        if state.new_folder_open {
            render_new_folder_form(ui, state, palette, actions);
        }
        let folders = std::mem::take(&mut state.folders);
        let (feedback, scroll) = ui.scroll().fill().pr(4).gap(2).children_with_response(|ui| {
            if folders.is_empty() {
                ui.text(t(state.language, "点击 + 新建文件夹整理主题", "Click + to add a folder")).text_sm().muted();
                return tree::TreeFeedback::default();
            }
            tree::render(ui, &folders, state, palette, actions)
        });
        folder_keys::reveal_folder_focus(ui, feedback.focused.as_ref());
        let (clip, cue) = if root {
            (header.rect(), Some(drop_cue::DropCue::root(&header, false)))
        } else {
            (ui.scroll_viewport(&scroll).unwrap_or_else(|| scroll.rect()), feedback.cue)
        };
        drop_cue::paint_cue(ui, header.rect(), clip, cue, palette);
        state.folders = folders;
    });
}

/// 渲染目录树入口和返回全部文献。
fn render_folders_header(ui: &mut Ui<'_>, state: &mut UiViewState, actions: &mut Vec<UiAction>) -> Response {
    ui.row().w_fill().items_center().children_with_response(|ui| {
        render_folder_focus_button(ui, state, actions);
        ui.spacer();
        if state.selected_folder.is_some() && ui.button(t(state.language, "全部", "All")).ghost().small().clicked() {
            actions.push(UiAction::SelectFolder(None));
        }
    }).1
}

/// 为目录树提供可通过 Tab 到达的焦点。
fn render_folder_focus_button(ui: &mut Ui<'_>, state: &mut UiViewState, actions: &mut Vec<UiAction>) {
    let response = ui.button(t(state.language, "我的文件夹", "Folders")).ghost().small().response();
    let focused = response.focused();
    let was_focused = ui.local_mut("folder-tab-focus", || false, |previous| std::mem::replace(previous, focused));
    if focused || was_focused { state.folder_has_focus = focused; }
    if response.clicked() {
        let target = state.folder_focus_id.as_ref().or(state.selected_folder.as_ref())
            .or_else(|| state.folders.iter().find(|f| f.parent_id.is_empty()).map(|f| &f.id));
        if let Some(id) = target { actions.push(UiAction::SelectFolder(Some(id.clone()))); }
    }
}

/// 渲染常用标签。
fn render_tags_section(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let caret = if state.tags_collapsed { IconName::ChevronRight } else { IconName::ChevronDown };
    ui.row().w_fill().items_center().gap(4).children(|ui| {
        if ui.button(t(state.language, "常用标签", "Tags")).icon(caret).ghost().small().clicked() { state.tags_collapsed = !state.tags_collapsed; }
        ui.spacer();
        ui.text(format_args!("{}", state.tags.len())).text_sm().text_color(palette.text_secondary).tabular_nums(true);
        if ui.button(t(state.language, "管理", "Manage")).icon(IconName::Tag).icon_only().ghost().small().tooltip(palette.t("标签管理：重命名/合并/改色", "Rename, merge or recolor tags")).clicked() {
            actions.push(UiAction::Governance(GovAction::OpenTagManager));
        }
    });
    if state.tags_collapsed { return; }
    let is_dark = state.theme_preset.is_dark();
    ui.scroll().w_fill().max_h(140).children(|ui| {
        ui.flow().w_fill().gap(4).children(|ui| {
            for tag in &state.tags {
                let active = state.selected_tag.as_deref() == Some(tag.name.as_str());
                let (bg, fg) = tag_tint(&tag.name, tag.color_hex, is_dark);
                let border = if active { fg } else { Color::hex(0).alpha(0.0) };
                let (_, resp) = ui.row().px(7).py(3).gap(4).items_center().rounded(999).bg(if active { palette.accent_soft } else { bg }).border(1, border).hover(|s| s.border(1, fg)).active(|s| s.opacity(0.8)).children_with_response(|ui| {
                        ui.text(&tag.name).text_sm().text_color(fg).font_medium();
                        ui.text(tag.count).text_sm().text_color(palette.text_secondary).tabular_nums(true);
                    });
                if resp.hovered() { ui.set_cursor(CursorIcon::Pointer); }
                if resp.clicked() { actions.push(UiAction::ToggleTagFilter(tag.name.clone())); }
            }
        });
    });
}

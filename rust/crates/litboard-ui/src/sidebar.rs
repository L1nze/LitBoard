//! 左侧文献库导航栏（磨砂悬浮卡片）：顶层导航、支持拖动排序/嵌套/根级落区的目录树、右键菜单与标签胶囊。

use crate::research_view::t;
use crate::governance_types::GovAction;
use crate::state::{UiAction, UiViewState};
use crate::state_actions::FolderDropMode;
use crate::state_types::{FolderItemView, LibraryScope};
use crate::theme::{UiPalette, tag_tint};
use crate::{DragFolder, DragPaper};
use cpui::{Color, CursorIcon, IconName, Ui};
/// 渲染展开态左侧文献库主体（填充 `ui.resizable` 第一栏）。
pub(crate) fn render_left_sidebar_body(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let (_, sidebar_resp) = ui.column().fill().p(10).gap(8).rounded(12).bg(palette.glass_sidebar).border(1, palette.glass_rim).children_with_response(|ui| {
        render_library_header(ui, state);
        render_scope_nav(ui, state, palette, actions);
        ui.separator();
        render_folders_section(ui, state, palette, actions);
        ui.separator();
        render_tags_section(ui, state, palette, actions);
    });
    ui.key("sidebar-context-menu", |ui| {
        ui.context_menu(&sidebar_resp).children(|ui| {
            if ui.menu_item("新建文件夹…").icon(IconName::FolderPlus).clicked() { state.new_folder_open = true; }
            if ui.menu_item("显示全部文献").icon(IconName::Files).clicked() { actions.push(UiAction::SelectScope(LibraryScope::All)); }
            if state.selected_folder.is_some() && ui.menu_item("清除目录筛选").icon(IconName::ClearResults).clicked() {
                actions.push(UiAction::SelectFolder(None));
            }
        });
    });
}
/// 渲染左侧顶部标题与新建文件夹按钮。
fn render_library_header(ui: &mut Ui<'_>, state: &mut UiViewState) {
    ui.row().w_fill().items_center().children(|ui| {
        ui.text(t(state.language, "文献库", "Library")).text_sm().font_semibold().muted();
        ui.spacer();
        if ui.button(t(state.language, "新建文件夹", "New folder")).icon(IconName::FolderPlus).icon_only().ghost().small().tooltip(t(state.language, "新建文件夹", "New folder")).clicked() {
            state.new_folder_open = !state.new_folder_open;
        }
    });
}
/// 渲染四项顶层导航（支持拖拽文献直接投入回收站软删除）。
fn render_scope_nav(ui: &mut Ui<'_>, state: &UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let items = [
        (LibraryScope::All, t(state.language, "全部文献", "All papers"), IconName::Files, state.stats.total_active),
        (LibraryScope::Unfiled, t(state.language, "未分类", "Unfiled"), IconName::Inbox, state.stats.unfiled_count),
        (LibraryScope::Recent, t(state.language, "最近阅读", "Recently read"), IconName::History, state.stats.recent_count),
        (LibraryScope::Trash, t(state.language, "回收站", "Trash"), IconName::Trash, state.stats.trash_count),
    ];
    ui.column().w_fill().gap(2).children(|ui| {
        for (scope, label, icon, count) in items {
            let active = state.scope == scope && state.selected_folder.is_none();
            let resp = render_nav_row(ui, label, icon, count, active, palette);
            if resp.clicked() { actions.push(UiAction::SelectScope(scope)); }
            if scope == LibraryScope::Trash {
                let mut drop = ui.drop_target::<DragPaper>(&resp);
                if let Some(drag) = drop.drop() {
                    actions.push(UiAction::ConfirmDeletePaper(drag.paper_id));
                }
            }
        }
    });
}
/// 渲染单行整行可点击导航项。
fn render_nav_row(ui: &mut Ui<'_>, label: &str, icon: IconName, count: usize, active: bool, palette: &UiPalette) -> cpui::Response {
    let bg = if active { palette.accent_soft } else { Color::hex(0).alpha(0.0) };
    let hover_bg = if active { palette.accent_soft } else { palette.surface_2 };
    let fg = if active { palette.accent_text } else { ui.theme().foreground };
    let (_, resp) = ui
        .row().w_fill().h(30).px(8).gap(6).items_center().rounded(7).bg(bg)
        .hover(|s| s.bg(hover_bg)).active(|s| s.opacity(0.86))
        .children_with_response(|ui| {
            ui.icon(icon).size(14).text_color(fg);
            ui.text(label).text_sm().text_color(fg).when(active, |t| t.font_semibold());
            ui.spacer();
            ui.row().px(6).py(1).rounded(999).bg(palette.surface_2).children(|ui| {
                ui.text(count).text_sm().muted().tabular_nums(true);
            });
        });
    if resp.hovered() { ui.set_cursor(CursorIcon::Pointer); }
    resp
}
/// 渲染文件夹树和拖放区域。
fn render_folders_section(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let (_, header_resp) = ui.row().w_fill().items_center().children_with_response(|ui| {
        ui.text(t(state.language, "我的文件夹", "Folders")).text_sm().font_semibold().muted();
        ui.spacer();
        if state.selected_folder.is_some() && ui.button(t(state.language, "全部", "All")).ghost().small().clicked() {
            actions.push(UiAction::SelectFolder(None));
        }
    });
    handle_root_folder_drop(ui, &header_resp, palette, actions);
    if state.new_folder_open {
        render_new_folder_form(ui, state, palette, actions);
    }
    let folders = std::mem::take(&mut state.folders);
    ui.scroll().fill().pr(4).gap(2).children(|ui| {
        if folders.is_empty() {
            ui.text(t(state.language, "点击 + 新建文件夹整理主题", "Click + to add a folder")).text_sm().muted();
            return;
        }
        render_folder_rows(ui, &folders, "", 0, state, palette, actions);
        let (_, tail_resp) = ui.row().w_fill().h(26).items_center().px(6).rounded(6).children_with_response(|ui| {
            if ui.drag_payload::<DragFolder>().is_some() {
                ui.text("↳ 拖到此处移回根目录").text_size(11).text_color(palette.accent_text);
            }
        });
        handle_root_folder_drop(ui, &tail_resp, palette, actions);
    });
    state.folders = folders;
}
/// 接收拖到标题或底部空区的文件夹，移回根目录末尾。
fn handle_root_folder_drop(ui: &mut Ui<'_>, resp: &cpui::Response, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let (hovered, dropped) = {
        let mut drop = ui.drop_target::<DragFolder>(resp);
        (drop.hovered(), drop.drop())
    };
    if hovered { ui.row().w_fill().h(2).rounded(2).bg(palette.accent_text); }
    if let Some(drag) = dropped {
        actions.push(UiAction::MoveFolder { source_id: drag.folder_id, target_id: None, mode: FolderDropMode::RootEnd });
    }
}
/// 递归渲染支持拖放排序、嵌套子目录、展开折叠与右键菜单的层级目录行。
fn render_folder_rows(
    ui: &mut Ui<'_>, folders: &[FolderItemView], parent: &str, depth: usize,
    state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>,
) {
    let siblings: Vec<&FolderItemView> = folders.iter().filter(|f| f.parent_id == parent).collect();
    for (idx, folder) in siblings.iter().enumerate() {
        let has_children = folders.iter().any(|c| c.parent_id == folder.id);
        let open = state.expanded_folders.contains(&folder.id);
        let dragging_id = ui.drag_payload::<DragFolder>().map(|d| d.folder_id.clone());
        let blocked = dragging_id.as_deref().is_some_and(|src| is_self_or_descendant(folders, src, &folder.id));
        let (resp, toggled) = render_single_folder_row(ui, folder, depth, has_children, open, state, palette);
        if toggled {
            if open { state.expanded_folders.remove(&folder.id); } else { state.expanded_folders.insert(folder.id.clone()); }
        } else if resp.clicked() {
            let active = state.selected_folder.as_deref() == Some(folder.id.as_str());
            actions.push(UiAction::SelectFolder((!active).then(|| folder.id.clone())));
        }
        ui.drag_source(&resp, || DragFolder { folder_id: folder.id.clone(), name: folder.name.clone() });
        attach_folder_drop_targets(ui, &resp, folder, blocked, state, palette, actions);
        attach_folder_context_menu(ui, &resp, folder, &siblings, idx, state, actions);
        if has_children && open {
            render_folder_rows(ui, folders, &folder.id, depth + 1, state, palette, actions);
        }
    }
}
/// 渲染单行文件夹内容（含展开折叠小箭头、缩进与右侧不截断计数）。
fn render_single_folder_row(
    ui: &mut Ui<'_>, folder: &FolderItemView, depth: usize, has_children: bool, open: bool,
    state: &UiViewState, palette: &UiPalette,
) -> (cpui::Response, bool) {
    let active = state.selected_folder.as_deref() == Some(folder.id.as_str());
    let indent = 4.0 + (depth as f32) * 14.0;
    let bg = if active { palette.accent_soft } else { Color::hex(0).alpha(0.0) };
    let fg = if active { palette.accent_text } else { ui.theme().foreground };
    let icon_fg = if active { ui.theme().accent } else { ui.theme().muted_foreground };
    let mut toggled = false;
    let (_, resp) = ui
        .row().w_fill().h(29).pl(indent).pr(8).gap(4).items_center().rounded(6)
        .bg(bg).hover(|s| s.bg(palette.surface_2)).active(|s| s.opacity(0.85))
        .children_with_response(|ui| {
            if has_children {
                let caret = if open { IconName::ChevronDown } else { IconName::ChevronRight };
                let (_, cr) = ui.row().size(14, 14).center().rounded(3).hover(|s| s.bg(palette.surface_2))
                    .children_with_response(|ui| { ui.icon(caret).size(10).text_color(icon_fg); });
                if cr.clicked() { toggled = true; }
            } else {
                ui.row().w(14).h(14);
            }
            let icon = if has_children && open { IconName::FolderOpen } else { IconName::Folder };
            ui.icon(icon).size(13).text_color(icon_fg);
            ui.text(&folder.name).text_sm().text_color(fg).truncate();
            ui.spacer();
            ui.text(folder.count).text_sm().muted().tabular_nums(true);
        });
    if resp.hovered() { ui.set_cursor(CursorIcon::Pointer); }
    (resp, toggled)
}
/// 挂载文献拖入与文件夹拖放（前插 / 嵌套 / 后插三区判定与可视化落点提示）。
fn attach_folder_drop_targets(
    ui: &mut Ui<'_>, resp: &cpui::Response, folder: &FolderItemView, blocked: bool,
    state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>,
) {
    let (paper_hover, paper_drop) = {
        let mut t = ui.drop_target::<DragPaper>(resp);
        (t.hovered(), t.drop())
    };
    if paper_hover {
        ui.text("  ↳ 松开移入此文件夹").text_size(11).text_color(palette.accent_text);
    }
    if let Some(drag) = paper_drop {
        actions.push(UiAction::AssignPaperToFolder(drag.paper_id, folder.id.clone()));
    }
    if blocked { return; }
    let (hovered, mode, dropped) = {
        let mut ft = ui.drop_target::<DragFolder>(resp);
        let m = ft.pointer_relative().map(|(_, ry)| {
            if ry < 0.28 { FolderDropMode::Before } else if ry > 0.72 { FolderDropMode::After } else { FolderDropMode::Inside }
        });
        (ft.hovered(), m, ft.drop())
    };
    if hovered && let Some(m) = mode {
        let hint = match m {
            FolderDropMode::Before => "  ↑ 插在此文件夹上方",
            FolderDropMode::Inside => "  ↳ 放入成为子文件夹",
            FolderDropMode::After => "  ↓ 插在此文件夹下方",
            FolderDropMode::RootEnd => "  ↳ 移至根目录",
        };
        ui.text(hint).text_size(11).text_color(palette.accent_text);
    }
    if let (Some(drag), Some(m)) = (dropped, mode) {
        if m == FolderDropMode::Inside { state.expanded_folders.insert(folder.id.clone()); }
        actions.push(UiAction::MoveFolder { source_id: drag.folder_id, target_id: Some(folder.id.clone()), mode: m });
    }
}
/// 渲染文件夹右键菜单（新建子文件夹、上移/下移排序、移到根目录、删除）。
fn attach_folder_context_menu(
    ui: &mut Ui<'_>, resp: &cpui::Response, folder: &FolderItemView,
    siblings: &[&FolderItemView], idx: usize, state: &mut UiViewState, actions: &mut Vec<UiAction>,
) {
    ui.key(("folder-ctx", folder.id.as_str()), |ui| {
        ui.context_menu(resp).children(|ui| {
            if ui.menu_item("新建子文件夹…").icon(IconName::FolderPlus).clicked() {
                state.selected_folder = Some(folder.id.clone());
                state.expanded_folders.insert(folder.id.clone());
                state.new_folder_open = true;
            }
            if idx > 0 && ui.menu_item("上移一位").icon(IconName::ArrowUp).clicked() {
                actions.push(UiAction::MoveFolder { source_id: folder.id.clone(), target_id: Some(siblings[idx - 1].id.clone()), mode: FolderDropMode::Before });
            }
            if idx + 1 < siblings.len() && ui.menu_item("下移一位").icon(IconName::ArrowDown).clicked() {
                actions.push(UiAction::MoveFolder { source_id: folder.id.clone(), target_id: Some(siblings[idx + 1].id.clone()), mode: FolderDropMode::After });
            }
            if !folder.parent_id.is_empty() && ui.menu_item("移到根目录").icon(IconName::Folder).clicked() {
                actions.push(UiAction::MoveFolder { source_id: folder.id.clone(), target_id: None, mode: FolderDropMode::RootEnd });
            }
            ui.menu_separator();
            if ui.menu_item("删除文件夹").icon(IconName::Trash).danger().clicked() {
                actions.push(UiAction::DeleteFolder(folder.id.clone()));
            }
        });
    });
}
/// 检测 `candidate_id` 是否等于 `source_id` 或位于其后代子树中（防止循环嵌套）。
fn is_self_or_descendant(folders: &[FolderItemView], source_id: &str, candidate_id: &str) -> bool {
    let (mut cur, mut hops) = (candidate_id, 0usize);
    while !cur.is_empty() && hops <= folders.len() {
        if cur == source_id { return true; }
        cur = folders.iter().find(|f| f.id == cur).map(|f| f.parent_id.as_str()).unwrap_or("");
        hops += 1;
    }
    false
}
/// 渲染行内新建文件夹输入框与提交按钮。
fn render_new_folder_form(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let border = ui.theme().border_strong;
    ui.column().w_fill().p(6).gap(6).rounded(7).bg(palette.card_bg).border(1, border).children(|ui| {
        let submit = ui.text_input(&mut state.new_folder_name).placeholder("输入文件夹名称…").w_fill().small().response().submitted();
        ui.row().w_fill().gap(6).justify_end().children(|ui| {
            if ui.button(t(state.language, "取消", "Cancel")).ghost().small().clicked() { state.new_folder_open = false; state.new_folder_name.clear(); }
            if (ui.button("创建").primary().small().clicked() || submit) && !state.new_folder_name.trim().is_empty() {
                let parent_id = state.selected_folder.clone().unwrap_or_default();
                actions.push(UiAction::CreateFolder { name: state.new_folder_name.trim().to_owned(), parent_id });
                state.new_folder_name.clear();
                state.new_folder_open = false;
            }
        });
    });
}
/// 渲染常用标签。
fn render_tags_section(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let caret = if state.tags_collapsed { IconName::ChevronRight } else { IconName::ChevronDown };
    ui.row().w_fill().items_center().gap(4).children(|ui| {
        if ui.button(t(state.language, "常用标签", "Tags")).icon(caret).ghost().small().clicked() { state.tags_collapsed = !state.tags_collapsed; }
        ui.spacer();
        ui.text(format_args!("{}", state.tags.len())).text_sm().muted().tabular_nums(true);
        if ui.button(t(state.language, "管理", "Manage")).icon(IconName::Tag).icon_only().ghost().small().tooltip("标签管理：重命名/合并/改色").clicked() {
            actions.push(UiAction::Governance(GovAction::OpenTagManager));
        }
    });
    if state.tags_collapsed { return; }
    let is_dark = state.theme_preset.is_dark();
    ui.scroll().w_fill().max_h(140).children(|ui| {
        ui.flow().w_fill().gap(4).children(|ui| {
            for tag in state.tags.iter().take(16) {
                let active = state.selected_tag.as_deref() == Some(tag.name.as_str());
                let (bg, fg) = tag_tint(&tag.name, tag.color_hex, is_dark);
                let border = if active { fg } else { Color::hex(0).alpha(0.0) };
                let (_, resp) = ui.row().px(7).py(3).gap(4).items_center().rounded(999).bg(if active { palette.accent_soft } else { bg }).border(1, border).hover(|s| s.border(1, fg)).active(|s| s.opacity(0.8)).children_with_response(|ui| {
                        ui.text(&tag.name).text_sm().text_color(fg).font_medium();
                        ui.text(tag.count).text_sm().muted().tabular_nums(true);
                    });
                if resp.hovered() { ui.set_cursor(CursorIcon::Pointer); }
                if resp.clicked() { actions.push(UiAction::ToggleTagFilter(tag.name.clone())); }
            }
        });
    });
}

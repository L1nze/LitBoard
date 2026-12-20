//! 左侧文献库导航栏（可拖拽分栏、收起/展开）：顶层导航、文件夹拖放归类、右键菜单与标签胶囊。

use crate::DragPaper;
use crate::governance_more::render_saved_searches_section;
use crate::governance_types::GovAction;
use crate::state::{UiAction, UiViewState};
use crate::state_types::{FolderItemView, LibraryScope};
use crate::theme::{UiPalette, tag_tint};
use cpui::{Color, CursorIcon, IconName, Ui};

/// 渲染收起态 28px 边缘展开条。
pub(crate) fn render_collapsed_left_rail(ui: &mut Ui<'_>, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let border = ui.theme().border;
    ui.column().w(28).h_fill().py(10).items_center().bg(palette.sidebar_bg).border(1, border).children(|ui| {
        if ui.button("展开左侧栏").icon(IconName::ChevronRight).icon_only().ghost().small().tooltip("展开左侧文献库").clicked() {
            actions.push(UiAction::ToggleLeftSidebar);
        }
    });
}

/// 渲染展开态左侧文献库主体（填充 `ui.resizable` 第一栏）。
pub(crate) fn render_left_sidebar_body(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let border = ui.theme().border;
    let (_, sidebar_resp) = ui
        .column()
        .fill()
        .p(10)
        .gap(8)
        .bg(palette.sidebar_bg)
        .border(1, border)
        .children_with_response(|ui| {
            render_library_header(ui, state, actions);
            render_scope_nav(ui, state, palette, actions);
            ui.separator();
            render_folders_section(ui, state, palette, actions);
            ui.separator();
            render_saved_searches_section(ui, state, palette, actions);
            ui.separator();
            render_tags_section(ui, state, palette, actions);
        });
    ui.key("sidebar-context-menu", |ui| {
        ui.context_menu(&sidebar_resp).children(|ui| {
            if ui.menu_item("新建文件夹…").icon(IconName::FolderPlus).clicked() {
                state.new_folder_open = true;
            }
            if ui.menu_item("显示全部文献").icon(IconName::Files).clicked() {
                actions.push(UiAction::SelectScope(LibraryScope::All));
            }
            if state.selected_folder.is_some()
                && ui.menu_item("清除目录筛选").icon(IconName::ClearResults).clicked()
            {
                actions.push(UiAction::SelectFolder(None));
            }
        });
    });
}

/// 渲染左侧顶部标题与收起/新建文件夹按钮。
fn render_library_header(ui: &mut Ui<'_>, state: &mut UiViewState, actions: &mut Vec<UiAction>) {
    ui.row().w_fill().items_center().children(|ui| {
        ui.text("文献库").text_sm().font_semibold().muted();
        ui.spacer();
        if ui.button("收起左侧栏").icon(IconName::ChevronLeft).icon_only().ghost().small().tooltip("收起左侧栏").clicked() {
            actions.push(UiAction::ToggleLeftSidebar);
        }
        if ui.button("新建文件夹").icon(IconName::FolderPlus).icon_only().ghost().small().tooltip("新建文件夹").clicked() {
            state.new_folder_open = !state.new_folder_open;
        }
    });
}

/// 渲染四项顶层导航（含 Linear 风格左侧强调条、悬停/按下动效与回收站拖放删除）。
fn render_scope_nav(
    ui: &mut Ui<'_>,
    state: &UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let items = [
        (LibraryScope::All, "全部文献", IconName::Files, state.stats.total_active),
        (LibraryScope::Unfiled, "未分类", IconName::Inbox, state.stats.unfiled_count),
        (LibraryScope::Recent, "最近阅读", IconName::History, state.stats.recent_count),
        (LibraryScope::Trash, "回收站", IconName::Trash, state.stats.trash_count),
    ];
    ui.column().w_fill().gap(2).children(|ui| {
        for (scope, label, icon, count) in items {
            let active = state.scope == scope && state.selected_folder.is_none();
            let resp = render_nav_row(ui, label, icon, count, active, palette);
            if resp.clicked() {
                actions.push(UiAction::SelectScope(scope));
            }
            if scope == LibraryScope::Trash {
                let mut drop = ui.drop_target::<DragPaper>(&resp);
                if let Some(drag) = drop.drop() {
                    actions.push(UiAction::ConfirmDeletePaper(drag.paper_id));
                }
            }
        }
    });
}

/// 渲染单行整行可点击导航项（带悬停过渡与按下反馈）。
fn render_nav_row(
    ui: &mut Ui<'_>,
    label: &str,
    icon: IconName,
    count: usize,
    active: bool,
    palette: &UiPalette,
) -> cpui::Response {
    let bg = if active { palette.accent_soft } else { Color::hex(0).alpha(0.0) };
    let hover_bg = if active { palette.accent_soft } else { palette.surface_2 };
    let fg = if active { palette.accent_text } else { ui.theme().foreground };
    let (_, resp) = ui
        .row()
        .w_fill()
        .h(28)
        .px(8)
        .gap(6)
        .items_center()
        .rounded(7)
        .bg(bg)
        .hover(|s| s.bg(hover_bg))
        .active(|s| s.opacity(0.86))
        .children_with_response(|ui| {
            ui.icon(icon).size(14).text_color(fg);
            ui.text(label).text_sm().text_color(fg).when(active, |t| t.font_semibold());
            ui.spacer();
            ui.row().px(6).py(1).rounded(999).bg(palette.surface_2).children(|ui| {
                ui.text(count).text_sm().muted().tabular_nums(true);
            });
        });
    if resp.hovered() {
        ui.set_cursor(CursorIcon::Pointer);
    }
    resp
}

/// 渲染「我的文件夹」层级目录列表（支持拖拽文献直接投入文件夹与悬停高亮）。
fn render_folders_section(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    ui.row().w_fill().items_center().children(|ui| {
        ui.text("我的文件夹").text_sm().font_semibold().muted();
        ui.spacer();
        if state.selected_folder.is_some() && ui.button("全部").ghost().small().clicked() {
            actions.push(UiAction::SelectFolder(None));
        }
    });
    if state.new_folder_open {
        render_new_folder_form(ui, state, palette, actions);
    }
    let folders = state.folders.clone();
    ui.scroll().fill().gap(2).children(|ui| {
        if folders.is_empty() {
            ui.text("点击 + 新建文件夹整理主题").text_sm().muted();
            return;
        }
        render_folder_rows(ui, &folders, "", 0, state, palette, actions);
    });
}

/// 递归渲染支持拖放文献与右键菜单的层级目录行。
fn render_folder_rows(
    ui: &mut Ui<'_>,
    folders: &[FolderItemView],
    parent: &str,
    depth: usize,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let accent = ui.theme().accent;
    let muted_fg = ui.theme().muted_foreground;
    for folder in folders.iter().filter(|f| f.parent_id == parent) {
        let active = state.selected_folder.as_deref() == Some(folder.id.as_str());
        let has_children = folders.iter().any(|c| c.parent_id == folder.id);
        let open = state.expanded_folders.contains(&folder.id);
        let indent = 6.0 + (depth as f32) * 14.0;
        let bg = if active { palette.accent_soft } else { Color::hex(0).alpha(0.0) };
        let fg = if active { palette.accent_text } else { ui.theme().foreground };
        let icon_fg = if active { accent } else { muted_fg };
        let (_, resp) = ui
            .row().w_fill().h(27).pl(indent).pr(6).gap(5).items_center().rounded(6)
            .bg(bg).hover(|s| s.bg(palette.surface_2)).active(|s| s.opacity(0.85))
            .children_with_response(|ui| {
                let icon = if has_children && open { IconName::FolderOpen } else { IconName::Folder };
                ui.icon(icon).size(13).text_color(icon_fg);
                ui.text(&folder.name).text_sm().text_color(fg).truncate();
                ui.spacer();
                ui.text(folder.count).text_sm().muted().tabular_nums(true);
            });
        if resp.hovered() {
            ui.set_cursor(CursorIcon::Pointer);
        }
        if resp.clicked() {
            actions.push(UiAction::SelectFolder((!active).then(|| folder.id.clone())));
        }
        let (drop_hovered, dropped) = {
            let mut target = ui.drop_target::<DragPaper>(&resp);
            (target.hovered(), target.drop())
        };
        if drop_hovered {
            ui.text("  ↳ 松开移入此文件夹").text_sm().text_color(palette.accent_text);
        }
        if let Some(drag) = dropped {
            actions.push(UiAction::AssignPaperToFolder(drag.paper_id, folder.id.clone()));
        }
        if has_children && open {
            render_folder_rows(ui, folders, &folder.id, depth + 1, state, palette, actions);
        }
    }
}

/// 渲染行内新建文件夹输入框与提交按钮。
fn render_new_folder_form(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let border = ui.theme().border_strong;
    ui.column().w_fill().p(6).gap(6).rounded(7).bg(palette.card_bg).border(1, border).children(|ui| {
        let input = ui.text_input(&mut state.new_folder_name).placeholder("输入文件夹名称…").w_fill().small().response();
        let submit = input.submitted();
        ui.row().w_fill().gap(6).justify_end().children(|ui| {
            if ui.button("取消").ghost().small().clicked() {
                state.new_folder_open = false;
                state.new_folder_name.clear();
            }
            if (ui.button("创建").primary().small().clicked() || submit)
                && !state.new_folder_name.trim().is_empty()
            {
                let parent_id = state.selected_folder.clone().unwrap_or_default();
                actions.push(UiAction::CreateFolder {
                    name: state.new_folder_name.trim().to_owned(),
                    parent_id,
                });
                state.new_folder_name.clear();
                state.new_folder_open = false;
            }
        });
    });
}

/// 渲染底部可折叠「常用标签」色彩胶囊区（右侧提供标签管理弹窗入口）。
fn render_tags_section(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let caret = if state.tags_collapsed { IconName::ChevronRight } else { IconName::ChevronDown };
    ui.row().w_fill().items_center().gap(4).children(|ui| {
        if ui.button("常用标签").icon(caret).ghost().small().clicked() {
            state.tags_collapsed = !state.tags_collapsed;
        }
        ui.spacer();
        ui.text(format_args!("{}", state.tags.len())).text_sm().muted().tabular_nums(true);
        if ui.button("管理").icon(IconName::Tag).icon_only().ghost().small().tooltip("标签管理：重命名/合并/改色").clicked() {
            actions.push(UiAction::Governance(GovAction::OpenTagManager));
        }
    });
    if state.tags_collapsed {
        return;
    }
    let is_dark = state.theme_preset.is_dark();
    ui.scroll().w_fill().max_h(112).children(|ui| {
        ui.flow().w_fill().gap(4).children(|ui| {
            for tag in state.tags.iter().take(16) {
                let active = state.selected_tag.as_deref() == Some(tag.name.as_str());
                let (bg, fg) = tag_tint(&tag.name, tag.color_hex, is_dark);
                let border = if active { fg } else { Color::hex(0).alpha(0.0) };
                let chip_bg = if active { palette.accent_soft } else { bg };
                let (_, resp) = ui
                    .row().px(7).py(3).gap(4).items_center().rounded(999).bg(chip_bg).border(1, border)
                    .hover(|s| s.border(1, fg)).active(|s| s.opacity(0.8))
                    .children_with_response(|ui| {
                        ui.text(&tag.name).text_sm().text_color(fg).font_medium();
                        ui.text(tag.count).text_sm().muted().tabular_nums(true);
                    });
                if resp.hovered() { ui.set_cursor(CursorIcon::Pointer); }
                if resp.clicked() { actions.push(UiAction::ToggleTagFilter(tag.name.clone())); }
            }
        });
    });
}

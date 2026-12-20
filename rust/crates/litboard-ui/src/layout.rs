//! 主工作区三栏布局：顶栏、左侧目录树、虚拟化文献表与右侧内嵌详情预览。

use crate::dialogs::render_paper_details;
use crate::state::{FolderItemView, LibraryScope, UiAction, UiViewState};
use cpui::{Align, Key, TableColumn, TreeUi, Ui, t};

/// 渲染顶部工具栏（标题、搜索框、导入、详情抽屉与设置按钮）。
pub(crate) fn render_toolbar(ui: &mut Ui<'_>, state: &mut UiViewState, actions: &mut Vec<UiAction>) {
    ui.row().w_fill().px(14).py(10).gap(10).items_center().bg_surface().bordered().children(|ui| {
        ui.heading(t!("app-title"));
        let prev = state.search_query.clone();
        let search_resp = ui.text_input(&mut state.search_query).placeholder(t!("search-placeholder")).w(280).response();
        state.search_focused = search_resp.focused();
        if state.search_query != prev {
            actions.push(UiAction::SearchChanged(state.search_query.clone()));
        }
        ui.spacer();
        ui.text(t!("paper-count", count = state.visible_papers.len())).muted();
        if ui.button(t!("btn-import")).small().clicked() {
            actions.push(UiAction::RequestImportDialog);
        }
        if ui.button(t!("btn-open-detail")).small().clicked() {
            actions.push(UiAction::ToggleDetailDrawer(!state.detail_drawer_open));
        }
        if ui.button(t!("btn-settings")).small().clicked() {
            actions.push(UiAction::OpenSettings);
        }
    });
}

/// 渲染左侧文献范围与层级文件夹树。
pub(crate) fn render_sidebar(ui: &mut Ui<'_>, state: &mut UiViewState, actions: &mut Vec<UiAction>) {
    ui.column().w(220).h_fill().p(12).gap(8).bg_surface().bordered().children(|ui| {
        ui.sidebar_label(t!("sidebar-library"));
        let prev_scope = state.scope;
        ui.sidebar_item(&mut state.scope, LibraryScope::All, t!("sidebar-all"));
        ui.sidebar_item(&mut state.scope, LibraryScope::Unread, t!("sidebar-unread"));
        ui.sidebar_item(&mut state.scope, LibraryScope::Reading, t!("sidebar-reading"));
        if state.scope != prev_scope {
            actions.push(UiAction::SelectScope(state.scope));
        }
        ui.sidebar_label(t!("sidebar-folders"));
        let prev_folder = state.selected_folder.clone();
        let folders = state.folders.clone();
        ui.tree(&mut state.selected_folder)
            .expanded(&mut state.expanded_folders)
            .children(|tree| render_folder_nodes(tree, &folders, ""));
        if state.selected_folder != prev_folder {
            actions.push(UiAction::SelectFolder(state.selected_folder.clone()));
        }
    });
}

/// 递归构建文件夹树节点。
fn render_folder_nodes(tree: &mut TreeUi<'_, '_, String>, folders: &[FolderItemView], parent: &str) {
    for folder in folders.iter().filter(|f| f.parent_id == parent) {
        let has_children = folders.iter().any(|c| c.parent_id == folder.id);
        let label = format!("{} ({})", folder.name, folder.count);
        if has_children {
            tree.item(folder.id.clone(), label)
                .default_open(true)
                .children(|child| render_folder_nodes(child, folders, &folder.id));
        } else {
            tree.item(folder.id.clone(), label).show();
        }
    }
}

/// 渲染中间虚拟化可排序文献表与键盘导航。
pub(crate) fn render_paper_table(ui: &mut Ui<'_>, state: &mut UiViewState, actions: &mut Vec<UiAction>) {
    handle_table_keyboard(ui, state, actions);
    let titles = [t!("col-title"), t!("col-authors"), t!("col-year"), t!("col-venue"), t!("col-status")]
        .map(|s| s.to_string());
    let columns = [
        TableColumn::new(&titles[0]).w_fill().sortable(),
        TableColumn::new(&titles[1]).w(170).sortable(),
        TableColumn::new(&titles[2]).w(68).align(Align::End).sortable(),
        TableColumn::new(&titles[3]).w(160).sortable(),
        TableColumn::new(&titles[4]).w(76),
    ];
    let prev_row = state.selected_row;
    let resp = ui
        .table(&columns, state.visible_papers.len()).row_height(32).h_fill()
        .selected(&mut state.selected_row).sort(&mut state.table_sort)
        .show(|row, idx| render_table_row(row, &state.visible_papers[idx]));
    if state.selected_row != prev_row {
        actions.push(UiAction::SelectPaper(state.selected_paper().map(|p| p.id.clone())));
    }
    if resp.activated().is_some() {
        actions.push(UiAction::ToggleDetailDrawer(true));
    }
}

/// 填充单行文献表单元格。
fn render_table_row(row: &mut cpui::TableRow<'_, '_>, p: &crate::state::PaperRowView) {
    row.text(&p.title);
    row.text(&p.authors).muted();
    row.text(p.year.map(|y| y.to_string()).unwrap_or_default()).muted();
    row.text(&p.venue).muted();
    row.text(t!(if p.status == "reading" { "status-reading" } else { "status-unread" }));
}

/// 处理文献表上下键选择与回车打开详情抽屉（弹窗/抽屉打开或搜索框聚焦时屏蔽）。
fn handle_table_keyboard(ui: &Ui<'_>, state: &mut UiViewState, actions: &mut Vec<UiAction>) {
    let blocked = state.visible_papers.is_empty()
        || state.search_focused
        || state.detail_drawer_open
        || state.settings_open
        || state.close_confirm_open
        || ui.is_dialog_open("confirm-delete");
    if blocked {
        return;
    }
    let last = state.visible_papers.len() - 1;
    let next = if ui.key_pressed(Key::Down) {
        Some(state.selected_row.map_or(0, |r| (r + 1).min(last)))
    } else if ui.key_pressed(Key::Up) {
        Some(state.selected_row.map_or(0, |r| r.saturating_sub(1)))
    } else {
        None
    };
    if let Some(row) = next && state.selected_row != Some(row) {
        state.selected_row = Some(row);
        actions.push(UiAction::SelectPaper(Some(state.visible_papers[row].id.clone())));
    }
    if ui.key_pressed(Key::Enter) && state.selected_row.is_some() {
        actions.push(UiAction::ToggleDetailDrawer(true));
    }
}

/// 渲染右侧固定详情预览栏（窄屏下可切换抽屉）。
pub(crate) fn render_inspector_pane(ui: &mut Ui<'_>, state: &UiViewState, actions: &mut Vec<UiAction>) {
    ui.column().w(300).h_fill().p(14).gap(10).bg_surface().bordered().children(|ui| {
        ui.sidebar_label(t!("detail-title"));
        match state.selected_paper() {
            None => { ui.text(t!("detail-empty")).muted(); }
            Some(paper) => render_paper_details(ui, paper, actions),
        }
    });
}

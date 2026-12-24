//! 验证库标签各自保留选择、筛选和滚动。

use super::{LitBoardApp, click_at, label_position, tab_position};
use cpui::{Context, Offscreen, Sort};
use litboard_ui::{StatusFilter, UiAction, WorkspaceAction, WorkspaceTab};

/// 验证各库标签独立保留列表滚动。
pub(super) fn verify_scroll_isolation(ctx: &mut Context, target: &mut Offscreen, app: &mut LitBoardApp, first: &WorkspaceTab, second: &WorkspaceTab) -> Result<(), String> {
    app.state.dispatch(UiAction::Workspace(WorkspaceAction::Select(first.clone())));
    app.state.dispatch(UiAction::ClearAllFilters);
    let first_paper = &app.state.view.visible_papers[0];
    let title_a = first_paper.title.clone();
    let selected = first_paper.id.clone();
    app.state.dispatch(UiAction::SelectPaper(Some(selected.clone())));
    for _ in 0..3 { ctx.frame(target, app); }
    tab_position(ctx, &title_a)?;
    ctx.input.pointer = Some((510.0, 465.0));
    ctx.input.scroll = 490.0;
    ctx.frame(target, app);
    ctx.frame(target, app);
    if tab_position(ctx, &title_a).is_ok() { return Err("paper table did not scroll".into()); }
    app.state.dispatch(UiAction::Workspace(WorkspaceAction::Select(second.clone())));
    app.state.dispatch(UiAction::SearchChanged(String::new()));
    let title_b = app.state.view.visible_papers[0].title.clone();
    for _ in 0..3 { ctx.frame(target, app); }
    tab_position(ctx, &title_b)?;
    app.state.dispatch(UiAction::Workspace(WorkspaceAction::Select(first.clone())));
    for _ in 0..3 { ctx.frame(target, app); }
    if tab_position(ctx, &title_a).is_ok() || app.state.view.library_selected_paper().map(|p| &p.id) != Some(&selected) {
        return Err("returning to the first tab lost its scroll offset or selection".into());
    }
    app.state.dispatch(UiAction::Workspace(WorkspaceAction::Select(second.clone())));
    Ok(())
}

/// 验证重复打开、复用和右键新建。
pub(super) fn verify_library_isolation(ctx: &mut Context, target: &mut Offscreen, app: &mut LitBoardApp) -> Result<(WorkspaceTab, WorkspaceTab), String> {
    let first = app.state.view.workspace.active().cloned().ok_or("first folder tab missing")?;
    app.state.dispatch(UiAction::SearchChanged("Rust".into()));
    app.state.dispatch(UiAction::SetStatusFilter(StatusFilter::Reading));
    if let Some(row) = app.state.view.visible_papers.first() {
        app.state.dispatch(UiAction::SelectPaper(Some(row.id.clone())));
    }
    let (x, y) = label_position(ctx, "CPUI 与界面")?;
    click_at(ctx, target, app, x, y);
    click_at(ctx, target, app, x, y);
    if app.state.view.workspace.active() != Some(&first) || app.state.view.selected_folder.as_deref() != Some("f_ui")
        || app.state.view.status_filter != StatusFilter::All || app.state.view.selected_row.is_some()
        || !app.state.view.search_query.is_empty() {
        return Err("folder click did not reuse its tab or repeated click reset the folder".into());
    }
    let selected = prepare_first_library(app);
    open_second_library(ctx, target, app, &first, (x, y), selected.as_ref())
}

/// 设定首标签的独立条件及行选择。
fn prepare_first_library(app: &mut LitBoardApp) -> Option<litboard_types::PaperId> {
    app.state.dispatch(UiAction::SelectFolder(Some("f_root".into())));
    app.state.dispatch(UiAction::SearchChanged("Rust".into()));
    app.state.dispatch(UiAction::SetStatusFilter(StatusFilter::Reading));
    app.state.dispatch(UiAction::Workspace(WorkspaceAction::SortLibrary(Some(Sort::descending(4)))));
    if let Some(paper) = app.state.view.visible_papers.first() {
        app.state.dispatch(UiAction::SelectPaper(Some(paper.id.clone())));
    }
    app.state.view.library_selected_paper().map(|p| p.id.clone())
}

/// 从目录右键菜单打开第二个库标签。
fn open_second_library(
    ctx: &mut Context, target: &mut Offscreen, app: &mut LitBoardApp, first: &WorkspaceTab,
    (x, y): (f32, f32), selected: Option<&litboard_types::PaperId>,
) -> Result<(WorkspaceTab, WorkspaceTab), String> {
    ctx.frame(target, app);
    ctx.input.pointer = Some((x, y));
    ctx.input.secondary = true;
    ctx.frame(target, app);
    if app.state.view.workspace.active() != Some(first) {
        return Err("folder context menu changed the active tab".into());
    }
    ctx.frame(target, app);
    let (x, y) = label_position(ctx, "在新标签页打开")?;
    click_at(ctx, target, app, x, y);
    let second = app.state.view.workspace.active().cloned().ok_or("second folder tab missing")?;
    verify_isolated_filters(app, first, &second, selected)?;
    Ok((first.clone(), second))
}

/// 校验两个库标签各自恢复筛选。
fn verify_isolated_filters(app: &mut LitBoardApp, first: &WorkspaceTab, second: &WorkspaceTab, selected: Option<&litboard_types::PaperId>) -> Result<(), String> {
    if first == second || app.state.view.selected_folder.as_deref() != Some("f_ui")
        || !app.state.view.search_query.is_empty() || app.state.view.table_sort.is_some() {
        return Err("new folder tab inherited previous filters or id".into());
    }
    app.state.dispatch(UiAction::SearchChanged("CPUI".into()));
    app.state.dispatch(UiAction::Workspace(WorkspaceAction::Select(first.clone())));
    if app.state.view.search_query != "Rust" || app.state.view.status_filter != StatusFilter::Reading
        || app.state.view.table_sort != Some(Sort::descending(4))
        || app.state.view.library_selected_paper().map(|p| &p.id) != selected {
        return Err("previous folder tab did not restore its filters".into());
    }
    app.state.dispatch(UiAction::Workspace(WorkspaceAction::Select(second.clone())));
    if app.state.view.search_query != "CPUI" { return Err("query leaked between tabs".into()); }
    Ok(())
}

//! 用离屏鼠标事件验证文件夹导航、分栏和阅读状态。

use cpui::{Context, Key, Offscreen, Shortcut};
use litboard_ui::{LibraryLocation, UiAction, WorkspaceAction, WorkspaceTab, litboard_light_theme};
use super::{LitBoardApp, click_at};
#[path = "smoke_workspace_library.rs"]
mod library;
use library::{verify_library_isolation, verify_scroll_isolation};
#[cfg(test)]
#[path = "smoke_workspace_drag_tests.rs"]
mod drag_tests;

/// 从空工作区通过共享目录打开文献表。
fn open_initial_folder(ctx: &mut Context, target: &mut Offscreen, app: &mut LitBoardApp) -> Result<(), String> {
    let initial = app.state.view.workspace.active().cloned().ok_or("initial library missing")?;
    if app.state.view.workspace.is_pinned(&initial) { return Err("initial library was pinned automatically".into()); }
    app.state.dispatch(UiAction::Workspace(WorkspaceAction::Close(initial)));
    if app.state.view.workspace.active().is_some() { return Err("last library tab did not close".into()); }
    ctx.frame(target, app);
    let (x, y) = label_position(ctx, "Rust 迁移研究")?;
    click_at(ctx, target, app, x, y);
    ctx.frame(target, app);
    if app.state.view.selected_folder.as_deref() != Some("f_root") || app.state.view.selected_row.is_some() {
        return Err(format!("initial folder click selected {:?} and row {:?}", app.state.view.selected_folder, app.state.view.selected_row));
    }
    Ok(())
}

/// 验证切换、分栏和恢复空白工作区。
pub(super) fn verify_workspace_tabs() -> Result<(), String> {
    let mut target = Offscreen::new(1280.0, 820.0, 1.0).map_err(|e| format!("{e:?}"))?;
    let mut ctx = Context::new(litboard_light_theme());
    let mut app = LitBoardApp::with_synthetic_count(100);
    app.state.dispatch(UiAction::ToggleRightSidebar);
    ctx.frame(&mut target, &mut app);
    verify_manual_pin(&mut ctx, &mut target, &mut app)?;
    verify_tab_shortcuts(&mut ctx, &mut target, &mut app)?;
    verify_tab_strip_scroll()?;
    open_initial_folder(&mut ctx, &mut target, &mut app)?;
    let (first, second) = verify_library_isolation(&mut ctx, &mut target, &mut app)?;
    verify_library_reorder(&mut ctx, &mut target, &mut app, &first, &second)?;
    verify_split_edges(&mut ctx, &mut target, &mut app)?;
    verify_scroll_isolation(&mut ctx, &mut target, &mut app, &first, &second)?;
    verify_reader_move(&mut ctx, &mut target, &mut app)?;
    app.state.dispatch(UiAction::Workspace(WorkspaceAction::Close(first)));
    app.state.dispatch(UiAction::Workspace(WorkspaceAction::Close(second)));
    if app.state.view.workspace.active().is_some() { return Err("empty panes were not collapsed".into()); }
    Ok(())
}

/// 确认可手工固定默认库标签并取消固定。
fn verify_manual_pin(ctx: &mut Context, target: &mut Offscreen, app: &mut LitBoardApp) -> Result<(), String> {
    let tab = app.state.view.workspace.active().cloned().ok_or("initial library missing")?;
    if app.state.view.workspace.is_pinned(&tab) { return Err("initial library was pinned automatically".into()); }
    app.state.dispatch(UiAction::Workspace(WorkspaceAction::TogglePinned(tab.clone())));
    if !app.state.view.workspace.is_pinned(&tab) { return Err("manual pin was not applied".into()); }
    ctx.frame(target, app);
    capture(target, "pinned-library.png")?;
    app.state.dispatch(UiAction::Workspace(WorkspaceAction::TogglePinned(tab.clone())));
    if app.state.view.workspace.is_pinned(&tab) { return Err("manual pin was not removed".into()); }
    ctx.frame(target, app);
    Ok(())
}

/// 验证焦点标签自动显露并允许手动横滚。
fn verify_tab_strip_scroll() -> Result<(), String> {
    let mut target = Offscreen::new(1000.0, 760.0, 1.0).map_err(|e| format!("{e:?}"))?;
    let mut ctx = Context::new(litboard_light_theme());
    let mut app = LitBoardApp::with_synthetic_count(10);
    for _ in 0..9 { app.state.dispatch(UiAction::Workspace(WorkspaceAction::NewLibrary)); }
    app.state.dispatch(UiAction::Workspace(WorkspaceAction::OpenLocation(LibraryLocation::Folder("f_reader".into()))));
    let visible = |ctx: &Context| find_position(ctx, "PDF/EPUB 阅读器", |x, y| x > 270.0 && x < 650.0 && y < 74.0).is_ok();
    ctx.frame(&mut target, &mut app);
    ctx.frame(&mut target, &mut app);
    if !visible(&ctx) {
        let _ = capture(&target, "overflow-tabs.png");
        return Err("new tab stayed outside the visible strip".into());
    }
    ctx.input.pointer = Some((350.0, 56.0));
    ctx.input.scroll = -2000.0;
    ctx.frame(&mut target, &mut app);
    ctx.frame(&mut target, &mut app);
    if visible(&ctx) { return Err("tab strip did not preserve manual horizontal scrolling".into()); }
    for digit in ['1', '9'] {
        ctx.input.push_shortcut(Shortcut::command(digit));
        ctx.frame(&mut target, &mut app);
        ctx.frame(&mut target, &mut app);
    }
    if !visible(&ctx) { return Err("Ctrl+9 did not reveal the last tab".into()); }
    Ok(())
}

/// 验证新建、关闭、恢复和标签列表。
fn verify_tab_shortcuts(ctx: &mut Context, target: &mut Offscreen, app: &mut LitBoardApp) -> Result<(), String> {
    let initial = app.state.view.workspace.active().cloned().ok_or("initial tab missing")?;
    ctx.input.push_shortcut(Shortcut::command('t'));
    ctx.frame(target, app);
    let created = app.state.view.workspace.active().cloned().ok_or("Ctrl+T did not create a tab")?;
    if created == initial { return Err("Ctrl+T did not create a separate tab".into()); }
    ctx.input.push_shortcut(Shortcut::command('w'));
    ctx.frame(target, app);
    if app.state.view.workspace.active() != Some(&initial) { return Err("Ctrl+W did not restore focus".into()); }
    ctx.input.push_shortcut(Shortcut::command('t').shift());
    ctx.frame(target, app);
    if app.state.view.workspace.active() != Some(&created) { return Err("Ctrl+Shift+T did not reopen the tab".into()); }
    ctx.input.push_shortcut(Shortcut::command(';'));
    ctx.frame(target, app);
    ctx.frame(target, app);
    label_position(ctx, "标签页")?;
    ctx.input.push_key(Key::Escape);
    ctx.frame(target, app);
    app.state.dispatch(UiAction::Workspace(WorkspaceAction::Close(created)));
    ctx.frame(target, app);
    Ok(())
}

/// 验证同一窗格内的拖动排序。
fn verify_library_reorder(ctx: &mut Context, target: &mut Offscreen, app: &mut LitBoardApp, first: &WorkspaceTab, second: &WorkspaceTab) -> Result<(), String> {
    ctx.frame(target, app);
    let ahead = tab_position(ctx, "Rust 迁移研究")?;
    drag_tab(ctx, target, app, "CPUI 与界面", ahead, 1)?;
    if app.state.view.workspace.focused_tabs() != [second.clone(), first.clone()] {
        return Err("same-pane tab reordering did not place the dragged tab first".into());
    }
    Ok(())
}

/// 验证从四个边缘拆分并重新合并。
fn verify_split_edges(ctx: &mut Context, target: &mut Offscreen, app: &mut LitBoardApp) -> Result<(), String> {
    for edge in [(284.0, 420.0), (1225.0, 420.0), (756.0, 83.0), (756.0, 803.0)] {
        ctx.frame(target, app);
        drag_tab(ctx, target, app, "CPUI 与界面", edge, 1)?;
        if app.state.view.workspace.visible_libraries().len() != 2 {
            return Err(format!("split not committed at {edge:?}"));
        }
        ctx.frame(target, app);
        ctx.frame(target, app);
        if edge.0 > 1200.0 {
            capture(target, "split-library.png")?;
            verify_resize(ctx, target, app)?;
        }
        let (x, y) = tab_position(ctx, "Rust 迁移研究")?;
        drag_tab(ctx, target, app, "CPUI 与界面", (x, y), 2)?;
        if app.state.view.workspace.focused_tabs().len() != 2 {
            return Err("cross-pane tab insertion did not merge panes".into());
        }
    }
    Ok(())
}

/// 按需保存已渲染的标签验收图。
fn capture(target: &Offscreen, name: &str) -> Result<(), String> {
    let Some(dir) = std::env::var_os("LITBOARD_WORKSPACE_SMOKE_SCREENSHOT_DIR") else { return Ok(()) };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).map_err(|err| err.to_string())?;
    let frame = target.snapshot();
    crate::screenshot::write_argb_png(&dir.join(name), frame.width, frame.height, &frame.pixels)
}

/// 检查等分并拖动中央分隔线。
fn verify_resize(ctx: &mut Context, target: &mut Offscreen, app: &mut LitBoardApp) -> Result<(), String> {
    let bounds = ctx.accessibility().nodes.iter().find_map(|(_, node)| {
        (node.role() == cpui::accesskit::Role::Splitter)
            .then(|| node.bounds()).flatten().filter(|r| r.x0 > 500.0 && r.y1 - r.y0 > 400.0)
    }).ok_or("workspace splitter missing")?;
    let x = ((bounds.x0 + bounds.x1) / 2.0) as f32;
    let y = ((bounds.y0 + bounds.y1) / 2.0) as f32;
    if !(740.0..770.0).contains(&x) { return Err(format!("split panes were not equal at x={x}")); }
    let (initial, _) = tab_position(ctx, "CPUI 与界面")?;
    ctx.input.pointer = Some((x, y));
    ctx.input.pressed = true;
    ctx.input.down = true;
    ctx.frame(target, app);
    ctx.input.pointer = Some((x + 80.0, y));
    ctx.frame(target, app);
    ctx.input.down = false;
    ctx.input.released = true;
    ctx.frame(target, app);
    ctx.frame(target, app);
    let (moved, _) = tab_position(ctx, "CPUI 与界面")?;
    if moved < initial + 60.0 { return Err("workspace splitter did not resize panes".into()); }
    Ok(())
}

/// 验证 PDF 松手移动且导航文件夹保留阅读焦点。
fn verify_reader_move(ctx: &mut Context, target: &mut Offscreen, app: &mut LitBoardApp) -> Result<(), String> {
    app.state.dispatch(UiAction::SearchChanged(String::new()));
    let paper = app.state.view.visible_papers.first().ok_or("missing synthetic reader paper")?;
    app.state.dispatch(UiAction::OpenPaperReader(paper.id.clone()));
    let id = app.state.view.active_tab_id.clone().ok_or("missing PDF tab")?;
    app.state.dispatch(UiAction::Reader(litboard_ui::ReaderAction::SetZoom { tab_id: id.clone(), zoom_pct: 140 }));
    app.state.dispatch(UiAction::Reader(litboard_ui::ReaderAction::JumpToPage { tab_id: id.clone(), page_1based: 2 }));
    ctx.frame(target, app);
    ctx.frame(target, app);
    let tab = app.state.view.reader_tabs.iter().find(|t| t.id == id).ok_or("missing PDF document")?;
    let label = app.state.view.workspace_reader_labels.get(&id).cloned()
        .unwrap_or_else(|| format!("{} · {}", tab.kind, tab.title));
    let before = app.state.view.reader_tabs[0].page_index;
    drag_tab(ctx, target, app, &label, (1220.0, 420.0), 0)?;
    ctx.frame(target, app);
    ctx.frame(target, app);
    verify_reader_body_focus(ctx, target, app, &id, &label)?;
    verify_reader_navigation(ctx, target, app, id, before)
}

/// 验证另一窗格的导航不改变阅读进度。
fn verify_reader_navigation(ctx: &mut Context, target: &mut Offscreen, app: &mut LitBoardApp, id: String, before: usize) -> Result<(), String> {
    app.state.dispatch(UiAction::Workspace(WorkspaceAction::NavigateLocation(LibraryLocation::Folder("f_storage".into()))));
    let view = &app.state.view;
    if view.active_tab_id.as_deref() != Some(&id) || view.selected_folder.as_deref() != Some("f_storage")
        || view.reader_tabs.len() != 1 || view.reader_tabs[0].zoom_pct != 140
        || view.reader_tabs[0].page_index != before {
        return Err("PDF move or background folder navigation changed reader state".into());
    }
    ctx.input.push_key(Key::Left);
    ctx.frame(target, app);
    if app.state.view.reader_tabs[0].page_index != before.saturating_sub(1) {
        return Err("reader shortcut was not routed to the focused PDF".into());
    }
    verify_recent_folder_routing(app, id)
}

/// 验证右窗格正文能取得并保留焦点。
fn verify_reader_body_focus(ctx: &mut Context, target: &mut Offscreen, app: &mut LitBoardApp, reader: &str, label: &str) -> Result<(), String> {
    let library = app.state.view.workspace.recent_library().ok_or("missing neighboring folder tab")?;
    app.state.dispatch(UiAction::Workspace(WorkspaceAction::Select(WorkspaceTab::Library(library))));
    ctx.frame(target, app);
    let (x, y) = tab_position(ctx, label)?;
    for _ in 0..2 {
        click_at(ctx, target, app, x, y + 320.0);
        if app.state.view.active_tab_id.as_deref() != Some(reader) {
            return Err("PDF body click did not keep focus in the reader pane".into());
        }
    }
    Ok(())
}

/// 验证目录导航复用最近使用的标签。
fn verify_recent_folder_routing(app: &mut LitBoardApp, reader: String) -> Result<(), String> {
    let left = app.state.view.workspace.recent_library().ok_or("missing left folder tab")?;
    app.state.dispatch(UiAction::Workspace(WorkspaceAction::OpenLocation(LibraryLocation::Folder("f_ui".into()))));
    let Some(WorkspaceTab::Library(recent)) = app.state.view.workspace.active().cloned() else {
        return Err("missing recently opened folder tab".into());
    };
    app.state.dispatch(UiAction::SelectTab(Some(reader.clone())));
    app.state.dispatch(UiAction::Workspace(WorkspaceAction::NavigateLocation(LibraryLocation::Folder("f_root".into()))));
    let view = &app.state.view;
    if view.workspace.active() != Some(&WorkspaceTab::Library(recent))
        || view.selected_folder.as_deref() != Some("f_root")
        || view.library_location(left) != litboard_ui::LibraryLocation::Folder("f_storage".into()) {
        return Err("folder click replaced an older tab in another pane".into());
    }
    app.state.dispatch(UiAction::Workspace(WorkspaceAction::Close(WorkspaceTab::Library(recent))));
    app.state.dispatch(UiAction::CloseReaderTab(reader));
    Ok(())
}

/// 模拟完整拖拽并验证松手前窗格数。
fn drag_tab(ctx: &mut Context, target: &mut Offscreen, app: &mut LitBoardApp, title: &str, end: (f32, f32), before: usize) -> Result<(), String> {
    ctx.input.pointer = Some(tab_position(ctx, title)?);
    ctx.input.pressed = true;
    ctx.input.down = true;
    ctx.frame(target, app);
    ctx.input.pointer = Some(end);
    ctx.frame(target, app);
    ctx.frame(target, app);
    if app.state.view.workspace.visible_libraries().len() != before {
        return Err("pane layout changed before the mouse was released".into());
    }
    ctx.input.down = false;
    ctx.input.released = true;
    ctx.frame(target, app);
    Ok(())
}

/// 返回标签栏正文的可点击位置。
fn tab_position(ctx: &Context, label: &str) -> Result<(f32, f32), String> {
    find_position(ctx, label, |x, y| x > 270.0 && y >= 40.0)
}

/// 返回目录或菜单文本的可点击位置。
pub(super) fn label_position(ctx: &Context, label: &str) -> Result<(f32, f32), String> {
    find_position(ctx, label, |_, _| true)
}

/// 从 CPUI 无障碍节点取得文本坐标。
fn find_position(ctx: &Context, label: &str, include: impl Fn(f64, f64) -> bool) -> Result<(f32, f32), String> {
    ctx.accessibility().nodes.iter()
        .filter(|(_, node)| node.label() == Some(label) || node.value() == Some(label))
        .filter_map(|(_, node)| node.bounds())
        .filter(|r| r.x1 > r.x0 && r.y1 > r.y0 && include(r.x0, r.y0))
        .min_by(|a, b| a.y0.total_cmp(&b.y0))
        .map(|r| ((r.x0 + 4.0) as f32, ((r.y0 + r.y1) / 2.0) as f32))
        .ok_or_else(|| format!("missing visible control {label}"))
}

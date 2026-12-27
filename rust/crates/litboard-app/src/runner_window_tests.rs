//! 用合成文献检查多窗口的状态隔离和恢复。

use super::*;
use litboard_ui::{RightPanelTab, UiAction, WorkspaceAction};

/// 仅记录 CPUI 原生窗口请求，避免打开真实桌面。
struct WindowCommand { app: LitBoardApp, action: Option<UiAction> }

impl cpui::App for WindowCommand {
    /// 只执行单条离屏窗口命令。
    fn ui(&mut self, ui: &mut Ui<'_>) {
        if let Some(action) = self.action.take() { self.app.dispatch_window_action(ui, action); }
    }
}

/// 阅读偏好使用 CPUI 正式的新窗口接口。
#[test]
fn reader_preference_requests_native_window() {
    litboard_ui::install_translations();
    let mut app = LitBoardApp::with_synthetic_count(4);
    app.state.view.settings.open_reader_in_window = true;
    let id = app.state.view.visible_papers[0].id.clone();
    let mut command = WindowCommand { app, action: Some(UiAction::Workspace(WorkspaceAction::OpenPaper(id))) };
    let mut context = cpui::Context::new(litboard_ui::litboard_light_theme());
    let mut target = cpui::Offscreen::new(900.0, 700.0, 1.0).unwrap();
    let frame = context.frame(&mut target, &mut command);
    assert_eq!(frame.open_windows.len(), 1);
    assert_ne!(frame.open_windows[0].0, Window::MAIN);
    let app = &mut command.app;
    assert!(app.state.view.active_tab_id.is_none());
    app.mount_workspace_window(1);
    assert!(app.state.view.active_tab_id.is_some());
    assert_eq!(app.state.view.reader_tabs.len(), 1);
}

/// 新窗口的普通库与指定目录都不自动固定。
#[test]
fn new_window_library_tabs_are_unpinned() {
    use litboard_ui::{LibraryLocation, LibraryScope};
    litboard_ui::install_translations();
    let actions = [
        (WorkspaceAction::NewWindow, LibraryLocation::Scope(LibraryScope::All)),
        (WorkspaceAction::OpenLocationInNewWindow(LibraryLocation::Folder("f_ui".into())), LibraryLocation::Folder("f_ui".into())),
    ];
    for (action, location) in actions {
        let app = LitBoardApp::with_synthetic_count(4);
        let mut command = WindowCommand { app, action: Some(UiAction::Workspace(action)) };
        let mut ctx = cpui::Context::new(litboard_ui::litboard_light_theme());
        let mut target = cpui::Offscreen::new(1280., 800., 1.).unwrap();
        assert_eq!(ctx.frame(&mut target, &mut command).open_windows.len(), 1);
        command.app.mount_workspace_window(1);
        let view = &command.app.state.view;
        let tabs = view.workspace.all_tabs();
        let [WorkspaceTab::Library(id)] = tabs.as_slice() else { panic!("独立窗口应只有单个库标签") };
        assert_eq!(view.library_location(*id), location);
        assert!(!view.workspace.is_pinned(&tabs[0]));
    }
}

/// 新窗口的明暗主题都读取保存的动效偏好。
#[test]
fn new_workspace_window_uses_saved_motion_preference() {
    for reduced in [true, false] {
        let mut app = LitBoardApp::with_synthetic_count(4);
        app.state.view.settings.theme_id = "auto".into();
        app.state.settings.reduce_motion = reduced;
        let mut command = WindowCommand { app, action: Some(UiAction::Workspace(WorkspaceAction::NewWindow)) };
        let mut ctx = cpui::Context::new(litboard_ui::litboard_light_theme());
        let mut target = cpui::Offscreen::new(900.0, 700.0, 1.0).unwrap();
        let frame = ctx.frame(&mut target, &mut command);
        let [(_, options)] = frame.open_windows.as_slice() else { panic!("应请求新工作区窗口") };
        assert_eq!(options.appearance, cpui::Appearance::System);
        for theme in [&options.themes.0, &options.themes.1] {
            assert_eq!(theme.motion == 0.0, reduced);
            assert!(!theme.motion_enabled(cpui::MotionEffect::Scroll));
        }
    }
}

/// 拖出标签后的窗口请求带走原标签和固定状态。
#[test]
fn dropping_outside_requests_detached_native_window() {
    litboard_ui::install_translations();
    let mut app = LitBoardApp::with_synthetic_count(4);
    app.state.dispatch(UiAction::Workspace(WorkspaceAction::NewLibrary));
    let tab = app.state.view.workspace.active().cloned().unwrap();
    app.state.view.workspace.set_pinned(&tab, true);
    let action = UiAction::Workspace(WorkspaceAction::DetachTab(tab.clone()));
    let mut command = WindowCommand { app, action: Some(action) };
    let mut context = cpui::Context::new(litboard_ui::litboard_light_theme());
    let mut target = cpui::Offscreen::new(900.0, 700.0, 1.0).unwrap();
    let frame = context.frame(&mut target, &mut command);
    assert_eq!(frame.open_windows.len(), 1);
    assert!(!command.app.state.view.workspace.contains(&tab));
    command.app.mount_workspace_window(1);
    assert_eq!(command.app.state.view.workspace.active(), Some(&tab));
    assert!(command.app.state.view.workspace.is_pinned(&tab));
}

/// 两个窗口保有各自检索、列布局和详情面板。
#[test]
fn switching_windows_keeps_local_preferences() {
    let mut app = LitBoardApp::with_synthetic_count(8);
    app.state.view.left_sidebar_width = 280.0;
    app.state.view.fulltext_enabled = true;
    app.state.view.right_panel = RightPanelTab::AnnotationsNotes;
    let next = app.fresh_window_view();
    assert_eq!(next.left_sidebar_width, 280.0);
    assert!(next.fulltext_enabled);
    let (secondary, _) = app.register_workspace_window(next);
    app.mount_workspace_window(secondary);
    app.state.view.left_sidebar_width = 310.0;
    app.state.view.right_panel = RightPanelTab::AiAssistant;
    app.state.view.fulltext_enabled = false;
    app.state.dispatch(UiAction::SearchChanged("secondary query".into()));
    app.mount_workspace_window(0);
    assert_eq!(app.state.view.left_sidebar_width, 280.0);
    assert_eq!(app.state.view.right_panel, RightPanelTab::AnnotationsNotes);
    assert!(app.state.view.fulltext_enabled);
    assert!(app.state.view.search_query.is_empty());
    app.mount_workspace_window(secondary);
    assert_eq!(app.state.view.left_sidebar_width, 310.0);
    assert_eq!(app.state.view.right_panel, RightPanelTab::AiAssistant);
    assert_eq!(app.state.view.search_query, "secondary query");
}

/// 阅读标签移动后仍使用原阅读器与滚动位置。
#[test]
fn moving_reader_reuses_document_and_viewport() {
    let mut app = LitBoardApp::with_synthetic_count(3);
    let paper = app.state.view.visible_papers[0].id.clone();
    app.state.dispatch(UiAction::Workspace(WorkspaceAction::OpenPaper(paper)));
    let tab = app.state.view.workspace.active().cloned().unwrap();
    let WorkspaceTab::Reader(id) = &tab else { panic!("阅读标签应已打开") };
    let reader = app.state.view.reader_tabs.iter_mut().find(|reader| &reader.id == id).unwrap();
    reader.scroll_y = 275.0;
    let transfer = app.state.take_workspace_tab(&tab).unwrap();
    let (secondary, _) = app.register_workspace_window(app.fresh_window_view());
    app.mount_workspace_window(secondary);
    app.state.receive_workspace_tab(transfer);
    app.relocate_reader_scroll(&tab);
    assert_eq!(app.state.view.active_tab_id.as_deref(), Some(id.as_str()));
    assert!(app.state.open_docs.contains_key(id));
    assert_eq!(app.state.view.reader_tabs[0].pending_pdf_scroll, Some(275.0));
    app.mount_workspace_window(0);
    assert!(!app.state.view.workspace.contains(&tab));
    assert_eq!(app.owner_of_tab(&tab), Some(secondary));
}

/// 关闭副窗后可带回标签组且共用服务仍存活。
#[test]
fn closing_secondary_preserves_primary_and_archives_group() {
    let mut app = LitBoardApp::with_synthetic_count(6);
    let (secondary, _) = app.register_workspace_window(app.fresh_window_view());
    app.mount_workspace_window(secondary);
    app.state.dispatch(UiAction::Workspace(WorkspaceAction::NewLibrary));
    app.state.dispatch(UiAction::SearchChanged("group query".into()));
    app.state.view.settings.webdav_password_draft = "synthetic-secret".into();
    let tabs = app.state.view.workspace.all_tabs();
    app.archive_closed_windows(&[Window::MAIN]);
    assert_eq!(app.windows.mounted, 0);
    assert!(app.is_last_workspace_window());
    assert_eq!(app.state.workspace_ref().papers.len(), 6);
    let saved = app.windows.closed.pop().unwrap().snapshot;
    let mut restored = app.fresh_window_view();
    saved.restore_view(&mut restored, |_| false);
    assert_eq!(restored.workspace.all_tabs(), tabs);
    assert_eq!(restored.search_query, "group query");
    assert!(restored.settings.webdav_password_draft.is_empty());
}

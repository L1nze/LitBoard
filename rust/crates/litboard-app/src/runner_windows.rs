//! 在一个应用中管理原生窗口、窗口位置及关闭历史。

#[path = "runner_window_actions.rs"]
mod actions;
#[path = "runner_window_view.rs"]
mod view;
#[path = "runner_window_snapshot.rs"]
pub(crate) mod snapshot;
#[path = "runner_workspace_file.rs"]
mod file;
#[path = "runner_workspace_session.rs"]
mod session;
#[path = "runner_workspace_quit.rs"]
mod quit;
#[cfg(test)]
#[path = "runner_window_tests.rs"]
mod tests;
#[cfg(test)]
#[path = "runner_workspace_session_tests.rs"]
mod session_tests;
use super::{LitBoardApp, WindowConfig};
use cpui::{AppControl, Ui, Window};
use litboard_ui::{UiViewState, WorkspaceTab};
use snapshot::WindowWorkspaceSnapshot;
use std::collections::BTreeMap;
use std::time::Instant;

const MAX_CLOSED_WINDOWS: usize = 6;

/// 窗口记录，活动视图驻留在 AppState。
struct WindowEntry {
    native: Window,
    view: Option<UiViewState>,
    bounds: Option<[f32; 4]>,
    focus_order: u64,
    generation: u64,
    reader_labels: Option<(u64, litboard_ui::settings_state::TabTitleFormat)>,
    initialized: bool,
    dialogs: WindowDialogs,
}

/// 选择器结果只提交给发起它的窗口。
#[derive(Default)]
pub(in crate::runner) struct WindowDialogs {
    pub(in crate::runner) attach_paper: Option<litboard_types::PaperId>,
    pub(in crate::runner) note_docx_tab: Option<String>,
}

/// 非末窗可在本次运行中恢复。
struct ClosedWindow {
    snapshot: WindowWorkspaceSnapshot,
    closed_at: Instant,
}

/// 所有窗口共用进程内文献库及后台服务。
pub(super) struct DesktopWindows {
    entries: BTreeMap<u64, WindowEntry>,
    closed: Vec<ClosedWindow>,
    mounted: u64,
    focused: u64,
    focus_order: u64,
    pending_focus: Option<u64>,
    next_id: u64,
    session: session::SessionRuntime,
}

impl Default for DesktopWindows {
    /// 首窗沿用 CPUI 的默认标识。
    fn default() -> Self {
        Self { entries: [(0, WindowEntry::new(Window::MAIN, None))].into(), closed: Vec::new(),
            mounted: 0, focused: 0, focus_order: 0, pending_focus: None, next_id: 1, session: Default::default() }
    }
}

impl WindowEntry {
    /// 准备新窗口的初始视图与导航位置。
    fn new(native: Window, view: Option<UiViewState>) -> Self {
        let initialized = view.is_none();
        Self { native, view, bounds: None, focus_order: 0, generation: 0, reader_labels: None,
            initialized, dialogs: WindowDialogs::default() }
    }

    /// 检查桌面坐标是否落入此窗口。
    fn contains_point(&self, (x, y): (f32, f32)) -> bool {
        self.bounds.is_some_and(|[left, top, width, height]| {
            x >= left && x < left + width && y >= top && y < top + height
        })
    }
}

impl LitBoardApp {
    /// 获取当前窗口的原生文件对话框请求。
    pub(super) fn window_dialogs(&mut self) -> &mut WindowDialogs {
        &mut self.windows.entries.get_mut(&self.windows.mounted).expect("当前窗口已注册").dialogs
    }

    /// 查找原生句柄对应的工作区窗口。
    pub(super) fn workspace_window_id(&self, native: Window) -> Option<u64> {
        let native = if native == Window::named("main") { Window::MAIN } else { native };
        self.windows.entries.iter().find_map(|(&id, entry)| (entry.native == native).then_some(id))
    }

    /// 挂载当前帧对应的窗口并记录鼠标落区。
    pub(super) fn prepare_workspace_frame(&mut self, ui: &mut Ui<'_>) -> bool {
        let Some(id) = self.workspace_window_id(ui.window()) else { return false };
        if ui.window_focused() && self.windows.focused != id {
            self.mount_workspace_window(self.windows.focused);
            self.finish_pdf_session();
            self.windows.focused = id;
            self.windows.focus_order += 1;
            self.windows.entries.get_mut(&id).expect("已注册窗口").focus_order = self.windows.focus_order;
        }
        self.mount_workspace_window(id);
        let (width, height) = ui.window_size();
        self.windows.entries.get_mut(&id).expect("已注册窗口").bounds =
            ui.window_position().map(|(x, y)| [x, y, width, height]);
        self.update_window_menu(ui);
        true
    }

    /// 刷新窗口标题和可移动标签的目标列表。
    fn update_window_menu(&mut self, ui: &mut Ui<'_>) {
        let current = self.windows.mounted;
        let english = self.state.view.language == litboard_ui::UiLanguage::EnUs;
        self.state.view.workspace_windows = self.windows.entries.iter()
            .filter(|&(&id, entry)| id != current && ui.is_window_open(entry.native))
            .map(|(&id, _)| (id, window_name(id, english))).collect();
        self.state.view.workspace_has_closed_window = !self.windows.closed.is_empty();
        self.state.view.workspace_quit_all = self.windows.session.quit_all;
        ui.set_title(window_name(current, english));
    }

    /// 在桌面落点处选择最近处于前方的窗口。
    fn target_at_pointer(&self, ui: &Ui<'_>) -> Option<u64> {
        let (left, top) = ui.window_position()?;
        let (x, y) = ui.pointer()?;
        self.windows.entries.iter().filter(|&(&id, entry)| {
            id != self.windows.mounted && ui.is_window_open(entry.native) && entry.contains_point((left + x, top + y))
        }).max_by_key(|(_, entry)| entry.focus_order).map(|(&id, _)| id)
    }

    /// 注册新的完整工作区并创建原生窗口。
    fn open_workspace_window(&mut self, ui: &mut Ui<'_>, view: UiViewState, at_pointer: bool) -> u64 {
        let english = view.language == litboard_ui::UiLanguage::EnUs;
        let (id, native) = self.register_workspace_window(view);
        let config = WindowConfig { title: window_name(id, english), ..WindowConfig::default() };
        let prefs = &self.state.view.settings;
        let mut options = Self::window_options_for_preferences(&config, &prefs.theme_id, self.state.settings.reduce_motion);
        if let Some((left, top)) = ui.window_position() {
            let offset = if at_pointer { ui.pointer().unwrap_or((35.0, 35.0)) } else { (35.0, 35.0) };
            options = options.position(left + offset.0, top + offset.1);
        }
        ui.open_window(native, options);
        id
    }

    /// 分配标识并登记完整工作区视图。
    fn register_workspace_window(&mut self, mut view: UiViewState) -> (u64, Window) {
        let id = self.windows.next_id;
        self.windows.next_id += 1;
        view.workspace_window_id = id;
        let native = Window::named(("litboard-workspace", id));
        self.windows.entries.insert(id, WindowEntry::new(native, Some(view)));
        (id, native)
    }

    /// 下一次更新时带到前台。
    fn request_workspace_focus(&mut self, ui: &mut Ui<'_>, id: u64) {
        self.windows.pending_focus = Some(id);
        ui.waker().wake();
    }

    /// 处理原生关闭回调之后的窗口登记变化。
    pub(super) fn update_workspace_windows(&mut self, control: &mut AppControl<'_>) {
        self.archive_closed_windows(control.windows());
        if let Some(id) = self.windows.pending_focus.take()
            && let Some(entry) = self.windows.entries.get(&id)
        {
            control.show_window(entry.native);
            control.focus_window(entry.native);
        }
        self.mount_workspace_window(self.windows.focused);
    }

    /// 回收已关闭的窗口并保存最近关闭的工作区。
    fn archive_closed_windows(&mut self, open: &[Window]) {
        if open.is_empty() { return; }
        let closed: Vec<_> = self.windows.entries.iter().filter_map(|(&id, entry)|
            (!open.contains(&entry.native)).then_some(id)).collect();
        for id in closed {
            self.mount_workspace_window(id);
            self.stop_closed_window_speech();
            let view = &self.state.view;
            let snapshot = WindowWorkspaceSnapshot::capture(view, &view.reader_tabs);
            let next = self.windows.entries.iter().filter(|(_, entry)| open.contains(&entry.native))
                .max_by_key(|(_, entry)| entry.focus_order).map(|(&id, _)| id).expect("至少一窗仍在运行");
            self.mount_workspace_window(next);
            if self.windows.focused == id { self.windows.focused = next; }
            self.windows.entries.remove(&id);
            self.windows.closed.push(ClosedWindow { snapshot, closed_at: Instant::now() });
        }
        self.trim_closed_windows();
    }

    /// 关闭窗口后停止属于它的朗读。
    fn stop_closed_window_speech(&mut self) {
        if let Some(id) = self.state.epub_tts.owner().map(str::to_owned)
            && self.state.view.workspace.contains(&WorkspaceTab::Reader(id.clone()))
        { self.state.stop_epub_speech(&id); }
    }

    /// 清理超出历史保留数量的阅读文档。
    fn trim_closed_windows(&mut self) {
        while self.windows.closed.len() > MAX_CLOSED_WINDOWS {
            let old = self.windows.closed.remove(0);
            for reader in old.snapshot.readers {
                self.release_unowned_reader(&reader.id);
            }
        }
    }

    /// 在现存视图中定位阅读或库标签归属。
    fn owner_of_tab(&self, tab: &WorkspaceTab) -> Option<u64> {
        self.windows.entries.iter().find_map(|(&id, entry)| {
            let view = entry.view.as_ref().unwrap_or(&self.state.view);
            view.workspace.contains(tab).then_some(id)
        })
    }

    /// 只清理未被现存与历史窗口持有的阅读器。
    fn release_unowned_reader(&mut self, id: &str) {
        let tab = WorkspaceTab::Reader(id.to_owned());
        if self.owner_of_tab(&tab).is_none() && !self.windows.closed.iter().any(|w| w.snapshot.readers.iter().any(|r| r.id == id)) {
            self.state.release_reader_tab(id);
        }
    }

    /// 窗口关闭时仅末窗沿用退出保护。
    pub(super) fn is_last_workspace_window(&self) -> bool { self.windows.entries.len() <= 1 }

    /// 每轮只由最近激活窗口推进全局定时任务。
    pub(super) fn poll_focused_window_jobs(&mut self, ui: &mut Ui<'_>) {
        if self.focused_workspace_window() != Some(ui.window()) { return; }
        let now = Instant::now();
        if let Some(delay) = self.state.poll_pdf_reading_frame(now, ui.window_focused()) { ui.request_repaint_after(delay); }
        self.poll_folder_import_frame(ui);
        if let Some(delay) = self.state.poll_library_maintenance() { ui.request_repaint_after(delay); }
        if let Some(delay) = self.state.next_update_delay(now) { ui.request_repaint_after(delay); }
        self.state.maybe_trigger_auto_sync();
        if let Some(delay) = self.state.next_auto_sync_delay() { ui.request_repaint_after(delay); }
    }

    /// 返回最近激活的主工作区的句柄。
    pub(super) fn focused_workspace_window(&self) -> Option<Window> {
        self.windows.entries.get(&self.windows.focused).map(|entry| entry.native)
    }
}

/// 为原生标题和移动目标生成稳定名称。
fn window_name(id: u64, english: bool) -> String {
    if id == 0 { return "LitBoard".into(); }
    let label = if english { "Window" } else { "窗口" };
    format!("LitBoard · {label} {}", id + 1)
}

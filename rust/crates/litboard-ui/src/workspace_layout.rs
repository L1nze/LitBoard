//! 分配两侧工具轨和工作区分栏的可用宽度。

use crate::state::{UiAction, UiViewState};
use crate::state_types::{ResultViewMode, RightPanelTab};
use crate::theme::UiPalette;
use cpui::{Sizing, Ui};

pub(crate) const RAIL_WIDTH: f32 = 42.0;
pub(crate) const SPLIT_HANDLE: f32 = 5.0;

pub(crate) struct PaneWidth {
    pub(crate) min: f32,
    pub(crate) max: f32,
    pub(crate) shown: f32,
}

impl PaneWidth {
    /// 钳制本帧尺寸，保留用户宽度。
    fn new(preferred: f32, min: f32, max: f32) -> Self {
        let max = max.max(min);
        Self { min, max, shown: preferred.clamp(min, max) }
    }
}

pub(crate) struct WorkspaceWidths {
    pub(crate) body: f32,
    pub(crate) left: Option<PaneWidth>,
    pub(crate) right: Option<PaneWidth>,
}

impl WorkspaceWidths {
    /// 计算文献库分栏的显示宽度。
    pub(crate) fn library(window: f32, state: &UiViewState) -> Self {
        Self::fit(window, state, 490.0, Some(184.0), 280.0)
    }

    /// 为共享侧栏和中央工作区分配宽度。
    pub(crate) fn workspace(window: f32, state: &UiViewState) -> Self {
        if state.active_tab_id.is_some() {
            Self::fit(window, state, 440.0, Some(184.0), 256.0)
        } else {
            Self::library(window, state)
        }
    }

    /// 先留主栏与两侧最小宽度，再分配余量。
    fn fit(window: f32, state: &UiViewState, center: f32, left_min: Option<f32>, right_min: f32) -> Self {
        let body = (window - 2.0 * RAIL_WIDTH).max(0.0);
        let left_min = left_min.filter(|_| !state.left_sidebar_collapsed);
        let right_min = (!state.right_sidebar_collapsed).then_some(if state.right_panel == RightPanelTab::AiAssistant {
            right_min.max(280.0)
        } else { right_min });
        let left_reserved = left_min.map_or(0.0, |w| w + SPLIT_HANDLE);
        let right_reserved = right_min.map_or(0.0, |w| w + SPLIT_HANDLE);
        let side_space = body - center.min((body - left_reserved - right_reserved).max(0.0));
        let left = left_min.map(|min| PaneWidth::new(
            state.left_sidebar_width, min, (side_space - right_reserved - SPLIT_HANDLE).min(320.0),
        ));
        let left_used = left.as_ref().map_or(0.0, |pane| pane.shown + SPLIT_HANDLE);
        let right = right_min.map(|min| PaneWidth::new(
            state.right_sidebar_width, min, (side_space - left_used - SPLIT_HANDLE).min(460.0),
        ));
        Self { body, left, right }
    }
}

/// 在固定宽度内渲染当前工作区。
pub(crate) fn render_body(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    state.agent.editor_focused = false;
    state.reader_workbench.inline_text_focused = false;
    let widths = WorkspaceWidths::workspace(ui.window_size().0, state);
    if crate::reader_sidebar::reader_jobs_running(state) {
        ui.request_repaint_after(std::time::Duration::from_millis(120));
        actions.push(UiAction::Reader(crate::ReaderAction::PollReaderJobs));
    }
    ui.column().w(widths.body).h_fill().overflow_hidden().children(|ui| {
        if state.graph_view.open {
            crate::graph_view::render_citation_graph_view(ui, state, palette, actions);
        } else if state.integrations.discovery.open {
            crate::research_view::render(ui, state, actions);
        } else {
            render_shared_workspace(ui, state, &widths, palette, actions);
        }
    });
}

/// 渲染文献库导航、矩阵和右侧面板。
fn render_shared_workspace(
    ui: &mut Ui<'_>, state: &mut UiViewState, widths: &WorkspaceWidths, palette: &UiPalette, actions: &mut Vec<UiAction>,
) {
    if let Some(left) = &widths.left {
        let mut width = state.left_sidebar_width;
        // CPUI 只在分隔柄操作时回写宽度。
        ui.resizable(&mut width).min(left.min).max(left.max).min_rest(0)
            .first(|ui| crate::sidebar::render_left_sidebar_body(ui, state, palette, actions))
            .second(|ui| render_center_and_right(ui, state, widths.right.as_ref(), palette, actions));
        state.left_sidebar_width = width;
    } else {
        render_center_and_right(ui, state, widths.right.as_ref(), palette, actions);
    }
    // 编辑框渲染后才能读取本帧的焦点。
    let library_focused = matches!(state.workspace.active(), Some(crate::WorkspaceTab::Library(_)));
    if library_focused {
        crate::shortcuts_handler::handle_global_library_shortcuts(ui, state, actions);
    }
    crate::reader::handle_active_shortcuts(ui, state, actions);
    if library_focused && state.result_view == ResultViewMode::Papers {
        crate::center_views::handle_table_keyboard(ui, state, actions);
    }
    crate::file_drop::library(ui, state, actions);
}

/// 给矩阵与右栏分配实际宽度。
fn render_center_and_right(
    ui: &mut Ui<'_>, state: &mut UiViewState, right: Option<&PaneWidth>, palette: &UiPalette, actions: &mut Vec<UiAction>,
) {
    // 行裁剪使矩阵内的最小内容宽度不向外层分栏传播。
    ui.row().fill().overflow_hidden().children(|ui| {
        if let Some(right) = right {
            let mut width = state.right_sidebar_width;
            ui.resizable(&mut width).size_second().min(right.min).max(right.max).min_rest(0)
                .first(|ui| crate::workspace_view::render(ui, state, palette, actions))
                .second(|ui| crate::right_panel::render_right_panel_body(ui, state, palette, actions));
            state.right_sidebar_width = width;
        } else {
            crate::workspace_view::render(ui, state, palette, actions);
        }
    });
}

/// 渲染统计、筛选与文献表格。
pub(crate) fn render_center_column(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>, focused: bool) {
    ui.row().fill().overflow_hidden().children(|ui| {
        ui.column().w(Sizing::Percent(1.0)).h_fill().px(8).gap(8).children(|ui| {
            crate::stats::render_stats_row(ui, state, palette, actions);
            crate::center::render_filter_bar(ui, state, palette, actions, focused);
            crate::center::render_table_card(ui, state, palette, actions);
        });
    });
}

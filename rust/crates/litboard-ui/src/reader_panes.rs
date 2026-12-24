//! 渲染可折叠 PDF 页面导航和共享批注工作台。

use super::{render_outline_pane, render_page_canvas_or_text};
use crate::reader_panel::render_reader_workbench_with_notes;
use crate::reader_types::ReaderTabView;
use crate::state::{UiAction, UiViewState};
use crate::theme::UiPalette;
use cpui::Ui;

/// 给 PDF 目录和画布留出空间。
pub(super) fn render(ui: &mut Ui<'_>, state: &mut UiViewState, tab: &mut ReaderTabView, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let max = (ui.available_width() - 144.0).clamp(100.0, 280.0);
    let mut width = ui.local("outline-width", || 218.0_f32);
    ui.row().fill().overflow_hidden().children(|ui| {
        if tab.pdf_outline_open && ui.available_width() >= 248.0 {
            ui.resizable(&mut width).min(100).max(max).min_rest(144)
                .first(|ui| render_outline_pane(ui, state, tab, palette, actions))
                .second(|ui| render_page_canvas_or_text(ui, tab, palette, actions));
        } else {
            render_page_canvas_or_text(ui, tab, palette, actions);
        }
    });
    ui.local_mut("outline-width", || width, |stored| *stored = width);
}

/// 显示焦点阅读标签的批注与笔记。
pub(crate) fn render_focused_panel(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) -> bool {
    let Some(id) = state.active_tab_id.as_deref() else { return false };
    let Some(index) = state.reader_tabs.iter().position(|tab| tab.id == id) else { return false };
    let mut tab = state.reader_tabs[index].clone();
    ui.key(("reader-workbench", tab.id.clone()), |ui| {
        if tab.kind == "EPUB" {
            crate::epub_reader::layout::render_annotations(ui, state, &tab, palette, actions);
        } else {
            render_reader_workbench_with_notes(ui, state, &mut tab, palette, actions);
        }
    });
    state.reader_workbench.inline_text_focused |= tab.pdf_input_focused;
    state.reader_tabs[index] = tab;
    true
}

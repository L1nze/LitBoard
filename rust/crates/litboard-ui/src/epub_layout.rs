//! 电子书与侧栏布局及阅读快捷键。

use super::{EpubAction, EpubReaderViewState, render_epub_body};
use crate::ai_state::AgentAction;
use crate::reader_panel_notes::{render_embedded_note_panel, render_workbench_annotations_full};
use crate::state::{UiAction, UiViewState};
use crate::theme::UiPalette;
use cpui::{Key, Shortcut, Ui};

/// 渲染当前电子书与侧栏。
pub(crate) fn render_active_epub(ui: &mut Ui<'_>, state: &mut UiViewState, pos: usize, palette: &UiPalette, actions: &mut Vec<UiAction>, (pane, focused): (u64, bool)) {
    let tab = &mut state.reader_tabs[pos];
    let Some(book) = state.reader_workbench.epub_views.get_mut(&tab.id) else { return };
    tab.annotations.clone_from(&book.annotations);
    let viewport = Some((state.workspace_window_id, pane));
    if tab.epub_viewport.is_some() && tab.epub_viewport != viewport {
        book.pending_scroll_para.get_or_insert(book.visible_para);
    }
    tab.epub_viewport = viewport;
    let mut reader_actions = Vec::new();
    let typing = ui.key(("epub-reader", &tab.id), |ui| {
        render_epub_body(ui, book, palette, &mut reader_actions, focused)
    });
    state.reader_workbench.inline_text_focused |= typing;
    actions.extend(reader_actions.into_iter().map(|action| UiAction::Epub { tab_id: tab.id.clone(), action }));
}

/// 使用现有批注与笔记操作入口。
pub(crate) fn render_annotations(ui: &mut Ui<'_>, state: &mut UiViewState, tab: &crate::ReaderTabView, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    ui.scroll().fill().p(8).gap(8).children(|ui| {
        render_embedded_note_panel(ui, state, tab, palette, actions);
        render_workbench_annotations_full(ui, state, tab, palette, actions);
    });
}

/// 显示选中笔记的变更或删除来源。
pub(crate) fn render_stale(ui: &mut Ui<'_>, state: &UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let note_id = state.reader_workbench.active_note_id.as_deref();
    for item in state.agent.notes_extra.stale_items.iter().filter(|item| Some(item.note_id.as_str()) == note_id) {
        let deleted = item.status == "deleted";
        let label = if deleted { palette.t("来源已删除", "Source deleted") } else { palette.t("来源已更新", "Source changed") };
        ui.column().w_fill().p(6).gap(4).bg(palette.amber_soft).children(|ui| {
            ui.text(format_args!("{label} · {}", item.preview)).text_sm().text_color(palette.amber_text);
            ui.row().gap(4).children(|ui| {
                if deleted && ui.button(palette.t("移除摘录", "Remove excerpt")).ghost().small().clicked() {
                    actions.push(UiAction::Agent(AgentAction::RemoveStaleExcerpt { note_id: item.note_id.clone(), annotation_id: item.annotation_id.clone() }));
                }
                if !deleted && ui.button(palette.t("采用更新", "Update excerpt")).outline().small().clicked() {
                    actions.push(UiAction::Agent(AgentAction::AdoptStaleExcerpt { note_id: item.note_id.clone(), annotation_id: item.annotation_id.clone() }));
                }
                if !deleted && ui.button(palette.t("保留摘录", "Keep excerpt")).ghost().small().clicked() {
                    actions.push(UiAction::Agent(AgentAction::KeepStaleExcerpt { note_id: item.note_id.clone(), annotation_id: item.annotation_id.clone() }));
                }
            });
        });
    }
}

/// 输入时屏蔽翻章与关闭快捷键。
pub(crate) fn shortcuts(ui: &Ui<'_>, book: &EpubReaderViewState, typing: bool, actions: &mut Vec<EpubAction>) {
    if typing || ui.input().command || ui.shortcut_pressed(Shortcut::command('f')) { return; }
    let action = if ui.key_pressed(Key::Escape) {
        if book.popover_open { EpubAction::DismissPopover } else { EpubAction::CloseTab }
    } else if ui.key_pressed(Key::Right) || ui.key_pressed(Key::PageDown) {
        if book.chapter_index + 1 >= book.chapter_count { return; }
        EpubAction::NextChapter
    } else if ui.key_pressed(Key::Left) || ui.key_pressed(Key::PageUp) {
        if book.chapter_index == 0 { return; }
        EpubAction::PrevChapter
    } else { return };
    actions.push(action);
}

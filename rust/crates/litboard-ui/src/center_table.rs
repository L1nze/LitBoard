//! 文献虚拟表格逐行渲染及当前帧交互结果。

use super::{paper_click_selection, rows::render_table_row};
use crate::center_views::RowMenuSource;
use crate::governance_types::GovAction;
use crate::file_drop::TableDrop;
use crate::paper_row::{TableDisplayModel, TableDisplayRow, handle_table_selection, render_attachment_subrow};
use crate::state::{PaperRowView, UiAction, UiViewState};
use crate::state_types::{FolderItemView, LibraryScope};
use crate::theme::UiPalette;
use cpui::{Sort, TableColumn, TableRow, Ui};
use litboard_types::PaperId;
use std::collections::BTreeSet;

/// 单帧表格的行投影、显示选项和待处理交互。
struct PaperTableRows<'a> {
    papers: &'a [PaperRowView],
    folders: &'a [FolderItemView],
    checked_ids: &'a BTreeSet<PaperId>,
    expanded_ids: &'a BTreeSet<PaperId>,
    source_folder: Option<&'a str>,
    selected_row: Option<usize>,
    in_trash: bool,
    is_dark: bool,
    extra_cols: (bool, bool, bool, bool),
    visible: [bool; 8],
    palette: &'a UiPalette,
    drop: TableDrop,
    clicked_main: Option<(PaperId, bool)>,
    toggle_expand: Option<PaperId>,
}

impl<'a> PaperTableRows<'a> {
    /// 借用行数据与独立可变的表格排序状态。
    fn new(
        ui: &Ui<'_>, state: &'a mut UiViewState, palette: &'a UiPalette,
        extra_cols: (bool, bool, bool, bool),
    ) -> (Self, &'a mut Option<Sort>) {
        let drop = TableDrop::new(ui, state);
        let source_folder = state.selected_folders.is_empty()
            .then_some(state.selected_folder.as_deref()).flatten();
        let rows = Self {
            papers: &state.visible_papers,
            folders: &state.folders,
            checked_ids: &state.gov.checked_ids,
            expanded_ids: &state.expanded_paper_ids,
            source_folder,
            selected_row: state.selected_row,
            in_trash: state.scope == LibraryScope::Trash,
            is_dark: state.theme_preset.is_dark(),
            extra_cols,
            visible: std::array::from_fn(|i| state.column_layout.shown(i)),
            palette,
            drop,
            clicked_main: None,
            toggle_expand: None,
        };
        (rows, &mut state.table_sort)
    }

    /// 根据显示行类型绘制主行或附件子行，并记录文件落点。
    fn render_row(&mut self, row: &mut TableRow<'_, '_>, entry: Option<TableDisplayRow>, actions: &mut Vec<UiAction>) {
        match entry {
            Some(TableDisplayRow::Paper(pi)) => self.render_main_row(row, pi, actions),
            Some(TableDisplayRow::Attachment { paper_idx, att_idx }) => {
                let p = &self.papers[paper_idx];
                self.drop.observe(p, row.response().rect());
                if let Some(att) = p.attachments.get(att_idx) {
                    render_attachment_subrow(row, &p.id, att, self.palette, self.extra_cols, self.visible, actions);
                }
            }
            None => {}
        }
    }

    /// 记录主行点击并渲染高亮、附件展开及拖动入口。
    fn render_main_row(&mut self, row: &mut TableRow<'_, '_>, pi: usize, actions: &mut Vec<UiAction>) {
        let p = &self.papers[pi];
        let row_resp = row.response();
        self.drop.observe(p, row_resp.rect());
        let flags = (
            pi % 2 == 1 && self.selected_row != Some(pi),
            self.in_trash,
            self.is_dark,
            self.checked_ids.contains(&p.id),
            self.selected_row == Some(pi),
        );
        if row_resp.clicked() || (row_resp.secondary_clicked() && !flags.3) {
            self.clicked_main = Some((p.id.clone(), row_resp.secondary_clicked()));
        }
        render_table_row(
            row,
            p,
            self.palette,
            &row_resp,
            flags,
            self.extra_cols, self.visible,
            &RowMenuSource { palette: self.palette, checked: self.checked_ids, papers: self.papers, folders: self.folders },
            (self.checked_ids, self.source_folder),
            self.expanded_ids.contains(&p.id),
            &mut self.toggle_expand,
            actions,
        );
    }
}

/// 绘制虚拟表，再按原顺序处理附件展开、文件落点和选区动作。
pub(super) fn render(
    ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette,
    columns: &[TableColumn<'static>], extra_cols: (bool, bool, bool, bool),
    display: &TableDisplayModel, actions: &mut Vec<UiAction>,
) {
    let mut display_sel = state.selected_row.and_then(|pi| display.paper_to_display(pi));
    let prev_disp = display_sel;
    let keys = state.column_layout.visible_keys(extra_cols);
    let mut widths = keys.iter().map(|&key| state.column_layout.widths.get(key).map_or(-1.0, |v| f32::from(*v))).collect();
    let (mut rows, sort) = PaperTableRows::new(ui, state, palette, extra_cols);
    let resp = ui.table(columns, display.len())
        .row_height(34)
        .h_fill()
        .selected(&mut display_sel)
        .column_widths(&mut widths)
        .sort(sort)
        .show(|row, d_idx| rows.render_row(row, display.get(d_idx), actions));
    let PaperTableRows { drop, clicked_main, toggle_expand, .. } = rows;
    state.library_scroll.table.sync(ui, &resp.response(), true);
    state.column_layout.update_widths(&keys, &widths);
    if let Some(pid) = toggle_expand && !state.expanded_paper_ids.remove(&pid) {
        state.expanded_paper_ids.insert(pid.clone());
        actions.push(UiAction::Governance(GovAction::RefreshPaperAttachments(pid)));
    }
    drop.finish(ui, resp.response().rect(), actions);
    let (prev, selection) = paper_click_selection(ui, clicked_main, prev_disp, display_sel);
    actions.extend(selection);
    handle_table_selection(state, display, prev, display_sel, resp.activated(), actions);
}

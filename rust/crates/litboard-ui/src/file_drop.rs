//! 将窗口文件拖放分配给 AI 面板、可见文献行或文献库空白处。

use crate::shortcuts_handler::dialog_open;
use crate::{IntegrationAction, LibraryScope, PaperRowView, UiAction, UiViewState};
use cpui::{Rect, Ui};
use litboard_types::PaperId;

/// 只接收实际落在助手面板内的文件。
pub(crate) fn agent(ui: &Ui<'_>, panel: Rect, state: &UiViewState, actions: &mut Vec<UiAction>) {
    if !ui.dropped_files().is_empty() && !dialog_open(ui, state)
        && ui.input().pointer.is_some_and(|(x, y)| panel.contains(x, y))
    {
        actions.push(UiAction::Integration(IntegrationAction::DropFilesOnAgent(ui.dropped_files().to_vec())));
    }
}

/// 侧栏目录落点优先于空白处，目录和 PDF 共用目标文件夹。
pub(crate) fn folder(ui: &Ui<'_>, row: &cpui::Response, folder_id: &str, state: &UiViewState, actions: &mut Vec<UiAction>) {
    if !ui.dropped_files().is_empty() && !dialog_open(ui, state) && row.hovered() {
        actions.push(UiAction::Integration(IntegrationAction::DropFilesIntoFolder {
            folder_id: folder_id.to_owned(), paths: ui.dropped_files().to_vec(),
        }));
    }
}

/// 优先处理指定目标，未命中时才导入。
pub(crate) fn library(ui: &Ui<'_>, state: &UiViewState, actions: &mut Vec<UiAction>) {
    if ui.dropped_files().is_empty() || dialog_open(ui, state) { return; }
    if !actions.iter().any(|a| matches!(a, UiAction::AttachAgentPaths(_) | UiAction::DropLibraryFiles { .. }
        | UiAction::Integration(IntegrationAction::DropFilesIntoFolder { .. } | IntegrationAction::DropFilesOnAgent(_)))) {
        actions.push(UiAction::DropLibraryFiles { target: None, paths: ui.dropped_files().to_vec() });
    }
}

/// 只在当前帧记录落点和文献 ID。
pub(crate) struct TableDrop {
    point: Option<(f32, f32)>,
    hit: Option<(PaperId, f32)>,
}

impl TableDrop {
    /// 回收站和被弹窗遮挡的行不接收附件。
    pub(crate) fn new(ui: &Ui<'_>, state: &UiViewState) -> Self {
        let point = ui.input().pointer.filter(|_| !ui.dropped_files().is_empty()
            && state.scope != LibraryScope::Trash && !dialog_open(ui, state));
        Self { point, hit: None }
    }

    /// 整行都能命中，包括勾选框和附件名按钮。
    pub(crate) fn observe(&mut self, paper: &PaperRowView, row: Rect) {
        if !paper.deleted && self.point.is_some_and(|(x, y)| row.contains(x, y)) {
            self.hit = Some((paper.id.clone(), row.h));
        }
    }

    /// 排除表头及虚拟列表在视口外预绘的行。
    pub(crate) fn finish(self, ui: &Ui<'_>, table: Rect, actions: &mut Vec<UiAction>) {
        let (Some((x, y)), Some((id, height))) = (self.point, self.hit) else { return };
        if table.contains(x, y) && y >= table.y + height {
            actions.push(UiAction::DropLibraryFiles { target: Some(id), paths: ui.dropped_files().to_vec() });
        }
    }
}

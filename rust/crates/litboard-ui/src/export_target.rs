//! 文献导出入口共享的目标与文件格式。

use crate::state_types::{ExportFormat, LibraryScope};
use crate::UiAction;
use cpui::Ui;
use litboard_types::PaperId;

/// 导出请求的范围在打开文件选择器时解析。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum ExportTarget {
    /// 全库活跃文献，备份包含完整工作区。
    #[default]
    Library,
    /// 当前列表中可见的活跃文献。
    Visible,
    /// 已勾选的活跃文献。
    Checked,
    /// 行菜单打开时冻结的文献。
    Papers(Vec<PaperId>),
    /// 目录及其所有活跃子目录。
    Folder(String),
    /// 独立于当前筛选的内置视图。
    Scope(LibraryScope),
}

/// 目录、视图和文献行使用同一组文件操作。
pub(crate) fn export_menu(ui: &mut Ui<'_>, target: ExportTarget, actions: &mut Vec<UiAction>) {
    use crate::IntegrationAction::RequestScopedExport;
    for (label, format) in [("导出 BibTeX…", ExportFormat::Bibtex), ("导出 RIS…", ExportFormat::Ris)] {
        if ui.menu_item(label).clicked() {
            actions.push(UiAction::Integration(RequestScopedExport(target.clone(), Some(format))));
        }
    }
    if ui.menu_item("导出 PDF…").clicked() {
        actions.push(UiAction::Integration(RequestScopedExport(target, None)));
    }
}

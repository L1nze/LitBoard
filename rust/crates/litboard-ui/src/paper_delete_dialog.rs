//! 文献移入回收站与永久删除的目标确认。

use crate::dialogs::sync_dialog_flag;
use crate::governance_types::GovAction;
use crate::state::{UiAction, UiViewState};
use cpui::Ui;
use crate::research_view::t;

/// 确认前不提交文献变更，取消保留原选择。
pub(super) fn render_paper_delete(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    actions: &mut Vec<UiAction>,
) {
    ui.key("overlay-paper-delete", |ui| {
        sync_dialog_flag(ui, "paper-delete", state.gov.paper_delete.is_some());
        let mut decision = None;
        ui.dialog("paper-delete")
            .title(t(state.language, "确认删除文献", "Confirm deletion"))
            .children(|ui| {
                let Some((permanent, ids)) = &state.gov.paper_delete else {
                    return;
                };
                decision = delete_body(ui, state.language, *permanent, ids.len());
            });
        if decision.is_some() || ui.dialog_dismissed("paper-delete") {
            ui.close_dialog("paper-delete");
            if let Some((permanent, ids)) = state.gov.paper_delete.take()
                && decision == Some(true)
            {
                submit(actions, permanent, ids);
            }
        }
    });
}

/// 显示文献删除方式与篇数，返回用户确认结果。
fn delete_body(ui: &mut Ui<'_>, lang: crate::UiLanguage, permanent: bool, count: usize) -> Option<bool> {
    let mut decision = None;
    let text = if lang == crate::UiLanguage::EnUs {
        if permanent { format!("Permanently delete {count} papers? This cannot be undone.") }
        else { format!("Move {count} papers to Trash?") }
    } else if permanent {
        format!("永久删除 {count} 篇文献？此操作无法撤销。")
    } else {
        format!("将 {count} 篇文献移入回收站？")
    };
    ui.column().w(340).gap(10).children(|ui| {
        ui.text(text);
        ui.row().justify_end().gap(8).children(|ui| {
            if ui.button(t(lang, "取消", "Cancel")).ghost().clicked() {
                decision = Some(false);
            }
            if ui.button(t(lang, "删除", "Delete")).danger().clicked() {
                decision = Some(true);
            }
        });
    });
    decision
}

/// 提交冻结目标并保留用户后来选择的文献。
fn submit(actions: &mut Vec<UiAction>, permanent: bool, ids: Vec<litboard_types::PaperId>) {
    actions.push(UiAction::Governance(GovAction::ConfirmDeletePapers { ids, permanent }));
}

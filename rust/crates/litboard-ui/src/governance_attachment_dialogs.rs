//! 单个附件移除和冻结选区的 PDF 模板重命名确认。

use crate::dialogs::sync_dialog_flag;
use crate::research_view::t;
use crate::governance_types::{GovAction, GovernanceState};
use crate::state::{UiAction, UiViewState};
use cpui::Ui;

/// 按冻结的文献和附件 ID 构建确认动作。
pub(super) fn render(ui: &mut Ui<'_>, state: &mut UiViewState, actions: &mut Vec<UiAction>) {
    render_remove(ui, state.language, &mut state.gov, actions);
    render_rename(ui, state.language, &mut state.gov, actions);
}

/// 移除附件前说明磁盘文件会保留。
fn render_remove(ui: &mut Ui<'_>, lang: crate::UiLanguage, gov: &mut GovernanceState, actions: &mut Vec<UiAction>) {
    ui.key("remove-paper-attachment", |ui| {
        let key = "remove-paper-attachment";
        sync_dialog_flag(ui, key, gov.attachment_remove.is_some());
        let mut decision = None;
        ui.dialog(key).title(t(lang, "确认移除附件", "Confirm attachment removal")).children(|ui| {
            if let Some((_, _, name)) = &gov.attachment_remove {
                ui.column().w(385).gap(9).children(|ui| {
                    ui.text(name).w_fill().truncate();
                    ui.text(t(lang, "从文献中移除附件，保留本机文件。", "Remove this attachment from the paper and keep the local file."));
                    decision = buttons(ui, lang, false);
                });
            }
        });
        if decision.is_some() || ui.dialog_dismissed(key) {
            ui.close_dialog(key);
            if let Some((paper_id, attachment_id, _)) = gov.attachment_remove.take() && decision == Some(true) {
                actions.push(UiAction::RemoveAttachment { paper_id, attachment_id });
            }
        }
    });
}

/// 同一确认弹窗支持单篇和当前选区。
fn render_rename(ui: &mut Ui<'_>, lang: crate::UiLanguage, gov: &mut GovernanceState, actions: &mut Vec<UiAction>) {
    ui.key("rename-paper-pdf", |ui| {
        let key = "rename-paper-pdf";
        sync_dialog_flag(ui, key, !gov.paper_pdf_rename.is_empty());
        let mut decision = None;
        let count = gov.paper_pdf_rename.len();
        ui.dialog(key).title(if lang == crate::UiLanguage::EnUs { format!("Rename {count} primary PDFs by template") } else { format!("按模板重命名 {count} 个主 PDF") }).children(|ui| {
            ui.column().w(410).gap(9).children(|ui| {
                if let [file] = gov.paper_pdf_rename.as_slice() { ui.text(&file.name).w_fill().truncate(); }
                ui.text_input(&mut gov.paper_pdf_template).placeholder("{author} - {year} - {title}").w_fill().small();
                ui.text(t(lang, "占位符：{author}、{authors3}、{year}、{title}、{venue}、{citekey}", "Placeholders: {author}, {authors3}, {year}, {title}, {venue}, {citekey}")).text_sm().muted().w_fill();
                decision = buttons(ui, lang, true);
            });
        });
        if decision.is_some() || ui.dialog_dismissed(key) {
            ui.close_dialog(key);
            let sources = std::mem::take(&mut gov.paper_pdf_rename);
            if decision == Some(true) {
                actions.push(UiAction::Governance(GovAction::ConfirmPaperRename {
                    sources, template: gov.paper_pdf_template.clone(),
                }));
            }
        }
    });
}

/// 读取取消或确认选择。
fn buttons(ui: &mut Ui<'_>, lang: crate::UiLanguage, rename: bool) -> Option<bool> {
    let mut decision = None;
    ui.row().w_fill().gap(8).justify_end().children(|ui| {
        if ui.button(t(lang, "取消", "Cancel")).ghost().small().clicked() { decision = Some(false); }
        let submit = if rename { ui.button(t(lang, "重命名", "Rename")).primary() } else { ui.button(t(lang, "移除", "Remove")).danger() };
        if submit.small().clicked() { decision = Some(true); }
    });
    decision
}

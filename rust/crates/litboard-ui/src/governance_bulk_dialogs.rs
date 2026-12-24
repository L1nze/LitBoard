//! 批量编辑表单、补全入口和冻结操作确认弹窗。

use crate::dialogs::sync_dialog_flag;
use crate::research_view::t;
use crate::governance_types::{BulkField, GovAction, PaperBatchChange, PaperBatchReview};
use crate::state::{UiAction, UiViewState};
use cpui::{IconName, Ui};

/// 绘制冻结范围的字段编辑和提交预览。
pub(super) fn render(ui: &mut Ui<'_>, state: &mut UiViewState, actions: &mut Vec<UiAction>) {
    render_edit_form(ui, state, actions);
    render_review(ui, state, actions);
}

/// 编辑表单的预览请求携带冻结的文献 ID。
fn render_edit_form(ui: &mut Ui<'_>, state: &mut UiViewState, actions: &mut Vec<UiAction>) {
    let lang = state.language;
    let gov = &mut state.gov;
    ui.key("overlay-bulk-edit", |ui| {
        sync_dialog_flag(ui, "bulk-edit", gov.bulk_edit_open);
        let mut decision = None;
        let n = gov.bulk_edit_ids.len();
        ui.dialog("bulk-edit").title(if lang == crate::UiLanguage::EnUs { format!("Edit {n} papers") } else { format!("编辑 {n} 篇文献") }).children(|ui| {
            ui.column().w(460).gap(9).children(|ui| {
                render_fields(ui, lang, gov);
                decision = render_buttons(ui, lang, t(lang, "预览影响", "Preview changes"), n > 0 && !gov.bulk_fields.is_empty());
            });
        });
        if decision.is_some() || ui.dialog_dismissed("bulk-edit") {
            gov.bulk_edit_open = false;
            ui.close_dialog("bulk-edit");
            let ids = std::mem::take(&mut gov.bulk_edit_ids);
            let fields = std::mem::take(&mut gov.bulk_fields);
            if decision == Some(true) {
                actions.push(UiAction::Governance(GovAction::ReviewPaperChange {
                    ids, change: PaperBatchChange::Edit(fields),
                }));
            }
        }
    });
}

/// 切换字段时保留已经填写的其他字段。
fn render_fields(ui: &mut Ui<'_>, lang: crate::UiLanguage, gov: &mut crate::governance_types::GovernanceState) {
    let fields = BulkField::ALL.map(|field| (field, field.localized_label(lang)));
    ui.select(&mut gov.bulk_edit_field, &fields).small().w_fill();
    let field = gov.bulk_edit_field;
    let existing = gov.bulk_fields.get(&field);
    let mut clear = existing.is_some_and(String::is_empty);
    let mut value = existing.cloned().unwrap_or_default();
    ui.key(field as u8, |ui| {
        if !clear {
            render_field_input(ui, lang, field, &mut value);
        }
        if !matches!(field, BulkField::AddTags | BulkField::RemoveTags) {
            ui.checkbox(&mut clear, t(lang, "明确清空", "Clear field"));
        }
    });
    if clear {
        gov.bulk_fields.insert(field, String::new());
    } else if value.trim().is_empty() {
        gov.bulk_fields.remove(&field);
    } else {
        gov.bulk_fields.insert(field, value);
    }
    show_changed_fields(ui, lang, gov);
}

/// 列出待修改的字段。
fn show_changed_fields(ui: &mut Ui<'_>, lang: crate::UiLanguage, gov: &crate::governance_types::GovernanceState) {
    let labels: Vec<_> = gov.bulk_fields.keys().map(|field| field.localized_label(lang)).collect();
    if !labels.is_empty() {
        ui.text(format!("{}{}", t(lang, "待修改：", "Changes: "), labels.join(t(lang, "、", ", ")))).text_sm().muted();
    }
}

/// 状态和评分使用约束选项，其余字段允许文本。
fn render_field_input(ui: &mut Ui<'_>, lang: crate::UiLanguage, field: BulkField, value: &mut String) {
    match field {
        BulkField::Status => {
            let options = [("", t(lang, "保留", "Keep")), ("unread", t(lang, "未读", "Unread")), ("reading", t(lang, "在读", "Reading"))];
            let options = options.map(|(value, label)| (value.to_owned(), label));
            ui.select(value, &options).small().w_fill();
        }
        BulkField::Rating => {
            let options = [
                ("", t(lang, "保留", "Keep")), ("0", t(lang, "0 星", "0 stars")),
                ("1", t(lang, "1 星", "1 star")), ("2", t(lang, "2 星", "2 stars")),
                ("3", t(lang, "3 星", "3 stars")), ("4", t(lang, "4 星", "4 stars")),
                ("5", t(lang, "5 星", "5 stars")),
            ];
            let options = options.map(|(value, label)| (value.to_owned(), label));
            ui.select(value, &options).small().w_fill();
        }
        BulkField::Authors | BulkField::Abstract => {
            let hint = if field == BulkField::Authors { t(lang, "分行或用分号分隔作者，留空保留", "Separate authors by lines or semicolons. Leave blank to keep.") } else { t(lang, "留空保留", "Leave blank to keep") };
            ui.textarea(value).placeholder(hint).w_fill().h(74);
        }
        _ => {
            let hint = if matches!(field, BulkField::Tags | BulkField::AddTags | BulkField::RemoveTags) {
                t(lang, "用逗号或分号分隔标签，留空保留", "Separate tags with commas or semicolons. Leave blank to keep.")
            } else { t(lang, "留空保留", "Leave blank to keep") };
            ui.text_input(value).placeholder(hint).w_fill().small();
        }
    }
}

/// 用户确认后提交预览中的同一组文献。
fn render_review(ui: &mut Ui<'_>, state: &mut UiViewState, actions: &mut Vec<UiAction>) {
    let lang = state.language;
    let review = &mut state.gov.paper_batch_review;
    ui.key("overlay-paper-batch-review", |ui| {
        sync_dialog_flag(ui, "paper-batch-review", review.is_some());
        let mut decision = None;
        ui.dialog("paper-batch-review").title(t(lang, "确认文献操作", "Confirm changes")).children(|ui| {
            if let Some(review) = review.as_ref() {
                decision = review_contents(ui, lang, review);
            }
        });
        if decision.is_some() || ui.dialog_dismissed("paper-batch-review") {
            ui.close_dialog("paper-batch-review");
            if let Some(review) = review.take() && decision == Some(true) {
                actions.push(UiAction::Governance(GovAction::ApplyPaperChange {
                    ids: review.ids, change: review.change,
                }));
            }
        }
    });
}

/// 显示实际影响篇数及目标字段的当前值。
fn review_contents(ui: &mut Ui<'_>, lang: crate::UiLanguage, review: &PaperBatchReview) -> Option<bool> {
    let mut decision = None;
    ui.column().w(460).gap(9).children(|ui| {
        ui.text(&review.summary).w_fill();
        if !review.distribution.is_empty() {
            ui.scroll().max_h(180).children(|ui| {
                for values in &review.distribution {
                    ui.text(values).text_sm().muted().w_fill();
                }
            });
        }
        decision = render_buttons(ui, lang, t(lang, "确认应用", "Apply changes"), review.can_apply);
    });
    decision
}

/// 显示取消和提交按钮。
fn render_buttons(ui: &mut Ui<'_>, lang: crate::UiLanguage, submit: &str, enabled: bool) -> Option<bool> {
    let mut decision = None;
    ui.row().w_fill().gap(8).justify_end().children(|ui| {
        if ui.button(t(lang, "取消", "Cancel")).ghost().small().clicked() {
            decision = Some(false);
        }
        if ui.button(submit).icon(IconName::Check).primary().small().disabled(!enabled).clicked() {
            decision = Some(true);
        }
    });
    decision
}

/// 从批量栏打开冻结选区的补全确认。
pub(crate) fn render_bulk_enrich(ui: &mut Ui<'_>, state: &UiViewState, actions: &mut Vec<UiAction>) {
    let lang = state.language;
    let button = ui.button(t(lang, "补全", "Enrich")).icon(IconName::FileSearch).ghost().small().response();
    ui.dropdown_menu(&button).children(|ui| {
        for (text, force) in [(t(lang, "补全所选文献…", "Fill missing metadata…"), false), (t(lang, "强制重查所选文献…", "Force metadata refresh…"), true)] {
            if ui.menu_item(text).disabled(state.integrations.enrich.running).clicked() {
                actions.push(UiAction::Governance(GovAction::ReviewPaperChange {
                    ids: state.gov.checked_ids.iter().cloned().collect(), change: PaperBatchChange::Enrich { force },
                }));
            }
        }
    });
}

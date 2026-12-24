//! 冻结文献范围的批量预览、确认和提交。

use super::bulk_fields;
use crate::actions_library::now_millis;
use crate::governance_merge::apply_bulk_draft_to_paper;
use crate::state::{AppState, DispatchEffects};
use litboard_model::PaperSnapshot;
use litboard_types::PaperId;
use litboard_ui::{BulkField, IntegrationAction, PaperBatchChange, PaperBatchReview};
use std::collections::BTreeSet;
use litboard_ui::{UiLanguage, research_view::t};

impl AppState {
    /// 打开编辑表单并记录活跃文献的冻结 ID。
    pub(super) fn begin_paper_edit(&mut self, ids: &[PaperId], field: BulkField) {
        let ids = self.batch_papers(ids, false).map(|paper| paper.id.clone()).collect::<Vec<_>>();
        if ids.is_empty() {
            return;
        }
        let gov = &mut self.view.gov;
        gov.bulk_edit_ids = ids;
        gov.bulk_edit_field = field;
        gov.bulk_fields.clear();
        gov.bulk_edit_open = true;
    }

    /// 使用提交时相同的规则计算预计影响范围。
    pub(super) fn review_paper_change(&mut self, ids: Vec<PaperId>, mut change: PaperBatchChange) {
        let papers: Vec<_> = if change == PaperBatchChange::ForceAllEnrich {
            self.workspace_ref().papers.iter().filter(|paper| paper.deleted_at.is_none()
                && crate::live_enrich::needs_metadata_enrich(paper)).collect()
        } else {
            self.batch_papers(&ids, change == PaperBatchChange::Restore).collect()
        };
        let (summary, distribution, can_apply) = self.describe_change(&change, &papers);
        if change == PaperBatchChange::ForceAllEnrich {
            change = PaperBatchChange::Enrich { force: true };
        }
        self.view.gov.paper_batch_review = Some(PaperBatchReview {
            ids: papers.into_iter().map(|paper| paper.id.clone()).collect(),
            change, summary, distribution, can_apply,
        });
    }

    /// 预览明确列出操作及文献数。
    fn describe_change(&self, change: &PaperBatchChange, papers: &[&PaperSnapshot]) -> (String, Vec<String>, bool) {
        let n = papers.len();
        let lang = self.view.language;
        let summary = match change {
            PaperBatchChange::Edit(fields) => {
                return self.describe_edit(fields, papers);
            }
            PaperBatchChange::Folder { id, add } => return self.describe_folder(id, *add, papers),
            PaperBatchChange::Restore => if lang == UiLanguage::EnUs {
                format!("Restore {n} papers from Trash?")
            } else { format!("从回收站恢复 {n} 篇文献？") },
            PaperBatchChange::Enrich { force: false } => if lang == UiLanguage::EnUs {
                format!("Check {n} selected papers online for missing metadata. Skip recent attempts.")
            } else { format!("检查所选 {n} 篇文献的元数据并联网补全缺项。近期已尝试的条目会跳过。") },
            PaperBatchChange::Enrich { force: true } => if lang == UiLanguage::EnUs {
                format!("Refresh metadata online for {n} selected papers, including recent attempts.")
            } else { format!("强制联网重查所选 {n} 篇文献的元数据，跳过近期尝试限制。") },
            PaperBatchChange::ForceAllEnrich => if lang == UiLanguage::EnUs {
                format!("Refresh metadata online for all {n} incomplete papers, including recent attempts.")
            } else { format!("强制联网重查全库 {n} 篇待补文献，跳过近期尝试限制。") },
        };
        (summary, Vec::new(), n > 0)
    }

    /// 预览影响篇数、清空字段及现有值。
    fn describe_edit(&self, fields: &litboard_ui::PaperFieldEdits, papers: &[&PaperSnapshot]) -> (String, Vec<String>, bool) {
        let lang = self.view.language;
        let n = papers.len();
        let affected = papers.iter().filter(|paper| edited_paper(paper, fields).is_some()).count();
        let summary = match bulk_fields::validate(fields, self.view.language) {
            Ok(()) => if lang == UiLanguage::EnUs { format!("{affected} / {n} papers will change.") } else { format!("将影响 {affected} / {n} 篇文献。") },
            Err(error) => return (error.into(), Vec::new(), false),
        };
        let cleared: Vec<_> = fields.iter().filter(|(_, value)| value.is_empty())
            .map(|(field, _)| field.localized_label(lang)).collect();
        let summary = if cleared.is_empty() { summary } else { format!("{summary} {}{}{}", t(lang, "明确清空 ", "Clear "), cleared.join(t(lang, "、", ", ")), t(lang, "。", ".")) };
        (summary, bulk_fields::distribution(papers, fields, lang), affected > 0)
    }

    /// 说明目录归属的修改方向和实际影响。
    fn describe_folder(&self, id: &str, add: bool, papers: &[&PaperSnapshot]) -> (String, Vec<String>, bool) {
        let Some(folder) = self.workspace_ref().folders.iter().find(|f| f.id == id && f.deleted_at.is_none()) else {
            return (t(self.view.language, "目标文件夹已不存在。", "The folder no longer exists.").into(), Vec::new(), false);
        };
        let affected = papers.iter().filter(|p| p.folder_ids.iter().any(|f| f == id) != add).count();
        if self.view.language == UiLanguage::EnUs {
            let op = if add { "Add" } else { "Remove" };
            let direction = if add { "to" } else { "from" };
            let summary = format!("{op} {affected} / {} papers {direction} folder “{}”.", papers.len(), folder.name);
            return (summary, Vec::new(), affected > 0);
        }
        let op = if add { "加入" } else { "移出" };
        (format!("将 {affected} / {} 篇文献{op}文件夹「{}」。", papers.len(), folder.name), Vec::new(), affected > 0)
    }

    /// 直接向既有补全入口派发确认后的冻结目标。
    pub(super) fn apply_paper_change(&mut self, ids: &[PaperId], change: PaperBatchChange, fx: &mut DispatchEffects) {
        if ids.is_empty() {
            return;
        }
        if let PaperBatchChange::Enrich { force } = change {
            self.dispatch_integration(IntegrationAction::EnrichPapers { ids: ids.to_vec(), force }, fx);
        } else {
            self.with_history_group("library_batch", |app| app.apply_database_batch(ids, change, fx));
        }
    }

    /// 将一组数据库变更保存为一次撤销记录。
    fn apply_database_batch(&mut self, ids: &[PaperId], change: PaperBatchChange, fx: &mut DispatchEffects) {
        match change {
            PaperBatchChange::Edit(fields) => self.apply_field_edits(ids, &fields, fx),
            PaperBatchChange::Folder { id, add } => self.apply_folder_batch(ids, &id, add, fx),
            PaperBatchChange::Restore => self.restore_batch(ids, fx),
            PaperBatchChange::Enrich { .. } | PaperBatchChange::ForceAllEnrich => {}
        }
    }

    /// 拒绝无效输入并只保存真正变化的文献。
    pub(super) fn apply_field_edits(&mut self, ids: &[PaperId], fields: &litboard_ui::PaperFieldEdits, fx: &mut DispatchEffects) {
        if let Err(error) = bulk_fields::validate(fields, self.view.language) {
            fx.toast = Some(error.into());
            return;
        }
        let updated = self.batch_papers(ids, false).filter_map(|paper| edited_paper(paper, fields)).collect();
        self.commit_paper_batch(updated, "批量编辑完成，已更新", fx);
    }

    /// 批量调整有效文件夹的归属关系。
    pub(super) fn apply_folder_batch(&mut self, ids: &[PaperId], id: &str, add: bool, fx: &mut DispatchEffects) {
        if !self.workspace_ref().folders.iter().any(|folder| folder.id == id && folder.deleted_at.is_none()) {
            fx.toast = Some("目标文件夹已不存在。".into());
            return;
        }
        let updated = self.batch_papers(ids, false).filter_map(|paper| {
            if paper.folder_ids.iter().any(|f| f == id) == add {
                return None;
            }
            let mut paper = paper.clone();
            if add {
                paper.folder_ids.push(id.into());
            } else {
                paper.folder_ids.retain(|f| f != id);
            }
            Some(paper)
        }).collect();
        self.commit_paper_batch(updated, if add { "已加入目标文件夹" } else { "已从目标文件夹移出" }, fx);
    }

    /// 仅恢复冻结范围内仍在回收站的文献。
    pub(super) fn restore_batch(&mut self, ids: &[PaperId], fx: &mut DispatchEffects) {
        let updated = self.batch_papers(ids, true).map(|paper| {
            let mut paper = paper.clone();
            paper.deleted_at = None;
            paper
        }).collect();
        if self.commit_paper_batch(updated, "已恢复", fx) {
            self.view.gov.checked_ids.retain(|id| !ids.contains(id));
        }
    }

    /// 更新时间并统一提交，保存冲突时保留待保存更改。
    fn commit_paper_batch(&mut self, papers: Vec<PaperSnapshot>, label: &str, fx: &mut DispatchEffects) -> bool {
        let n = papers.len();
        if n == 0 {
            fx.toast = Some("没有需要修改的文献".into());
            return false;
        }
        let now = now_millis();
        for mut paper in papers {
            paper.updated_at = now;
            self.upsert_paper_quiet(paper);
        }
        if !self.commit_governance(fx) {
            return false;
        }
        fx.toast = Some(format!("{label} {n} 篇文献"));
        true
    }

    /// 单次扫描取得目标，忽略重复、失效或范围不符的 ID。
    pub(super) fn batch_papers(&self, ids: &[PaperId], trash: bool) -> impl Iterator<Item = &PaperSnapshot> {
        let ids: BTreeSet<_> = ids.iter().cloned().collect();
        let now = now_millis();
        self.workspace_ref().papers.iter().filter(move |paper| {
            ids.contains(&paper.id) && if trash { crate::folder_ops::trash::in_trash(paper, now) } else { paper.deleted_at.is_none() }
        })
    }
}

/// 预览和提交共享同一份规范化字段应用逻辑。
fn edited_paper(paper: &PaperSnapshot, fields: &litboard_ui::PaperFieldEdits) -> Option<PaperSnapshot> {
    let mut edited = paper.clone();
    apply_bulk_draft_to_paper(&mut edited, fields);
    (edited != *paper).then_some(edited)
}

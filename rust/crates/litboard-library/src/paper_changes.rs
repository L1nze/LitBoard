//! 以真实提交结果归集后台维护工作量，启动后只追踪新增和有变化的文献。

use super::WorkspaceService;
use litboard_core::WorkspaceSignatures;
use litboard_db::SaveReceipt;
use litboard_model::PaperSnapshot;
use std::collections::{BTreeMap, HashSet};

/// 首次按行分批，后续按文献 ID 读取。
#[derive(Debug)]
pub enum PaperChanges {
    /// 启动或显式检查整个库。
    Initial,
    /// true 表示需要为新建或重新激活的条目查重并登记。
    Saved(BTreeMap<String, bool>),
}

impl PaperChanges {
    /// 合并同一篇的多次写入，保留进入活跃集合的标记。
    pub(super) fn capture(&mut self, receipt: &SaveReceipt) {
        let Self::Saved(ids) = self else { return };
        for (collection, id) in &receipt.removed {
            if *collection == "papers" { ids.remove(id); }
        }
        for (id, newly_active) in &receipt.saved_papers {
            *ids.entry(id.clone()).or_default() |= *newly_active;
        }
    }

    /// 整库刷新后识别变化的标识及重新激活的文献。
    pub(super) fn capture_replacement(&mut self, before: &WorkspaceSignatures, after: &WorkspaceSignatures,
        previous: &[PaperSnapshot], next: &[PaperSnapshot]) {
        let Self::Saved(ids) = self else { return };
        ids.retain(|id, _| after.papers.contains_key(id));
        let deleted: HashSet<_> = previous.iter().filter(|p| p.deleted_at.is_some())
            .map(|p| p.id.as_str()).collect();
        for p in next {
            let id = p.id.as_str();
            let original = before.papers.get(id);
            if original != after.papers.get(id) {
                let newly_active = p.deleted_at.is_none() && (original.is_none() || deleted.contains(id));
                *ids.entry(id.to_owned()).or_default() |= newly_active;
            }
        }
    }

    /// 自动归并后不再维护来源，且目标的新增附件需要检查。
    pub(super) fn capture_fresh_pdf_merge(&mut self, source: &str, target: &str) {
        let Self::Saved(ids) = self else { return };
        ids.remove(source);
        ids.entry(target.to_owned()).or_default();
    }
}

impl WorkspaceService {
    /// 新 PDF 的联网补全结束后再用最终题录登记。
    pub fn schedule_registration(&mut self, paper_id: &str) {
        if let PaperChanges::Saved(ids) = &mut self.changes { ids.insert(paper_id.into(), true); }
    }

    /// 空闲窗口检查为常数时间。
    pub fn has_paper_changes(&self) -> bool {
        !matches!(&self.changes, PaperChanges::Saved(map) if map.is_empty())
    }

    /// 消费已保存的变更，执行中仍可累积新的提交。
    pub fn take_paper_changes(&mut self) -> PaperChanges {
        std::mem::replace(&mut self.changes, PaperChanges::Saved(BTreeMap::new()))
    }

    /// 只在中断后请求重新检查，不把未提交的内存写入调研库。
    pub fn recheck_papers(&mut self) {
        self.changes = PaperChanges::Initial;
    }
}

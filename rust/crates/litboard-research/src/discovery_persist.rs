//! 写入调研库后，以最终存活身份回填聚合检索结果。
use super::{DiscoveryReport, MergedCandidate};
use crate::{ResearchError, SharedResearchDb};
use std::collections::HashMap;

/// 一次提交并回读最终身份，合并原来不同来源的同篇条目。
pub fn persist_discovery_report(db: &SharedResearchDb, mut report: DiscoveryReport) -> Result<DiscoveryReport, ResearchError> {
    let works: Vec<_> = report.candidates.iter().map(|c| c.work.clone()).collect();
    let stored = db.with_db_mut(|db| {
        let outcome = db.upsert_works(&works)?;
        let ids: Vec<_> = works.iter().map(|w| outcome.redirects.get(&w.id).unwrap_or(&w.id).clone()).collect();
        db.get_works(&ids)
    })?;
    if stored.len() != report.candidates.len() {
        return Err(ResearchError::InvalidInput("调研库写入后无法回读全部结果".into()));
    }
    let mut positions = HashMap::<String, usize>::new();
    let mut merged: Vec<MergedCandidate> = Vec::new();
    for (candidate, work) in report.candidates.into_iter().zip(stored) {
        if let Some(&index) = positions.get(&work.id) {
            for source in candidate.found_in {
                if !merged[index].found_in.contains(&source) { merged[index].found_in.push(source); }
            }
        } else {
            positions.insert(work.id.clone(), merged.len());
            merged.push(MergedCandidate { work, found_in: candidate.found_in });
        }
    }
    report.candidates = merged;
    Ok(report)
}

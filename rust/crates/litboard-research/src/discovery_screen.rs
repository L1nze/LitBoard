//! 将文献类型、年份、摘要与期刊条件应用到检索结果，再交给调研库保存。

use super::{DiscoveryQuery, DiscoveryReport, HttpClient, LiveDiscoveryClient, ResearchError, ResearchWork};
use crate::{SharedResearchDb, quality::{self, RankConfig, RankReport}};
use litboard_net::CancelToken;
use std::collections::HashMap;
use std::sync::Arc;

/// 仅当调用方给出条件才启用相应筛选。
#[derive(Clone, Debug, Default)]
pub struct Screen {
    /// 分区、核心期刊或影响因子表达式。
    pub journal_rank: String,
    /// 仅采纳含真实摘要的文献。
    pub abstracts: bool,
    /// 仅采纳开放获取记录。
    pub open_access: bool,
}

/// 保留实际查询线路与质量筛查统计。
#[derive(Debug)]
pub struct Screened {
    /// 符合用户要求的候选。
    pub report: DiscoveryReport,
    /// 无筛选表达式时为空。
    pub quality: Option<RankReport>,
}

impl LiveDiscoveryClient {
    /// 载入宿主的分区配置，使用独立的限域传输。
    pub fn with_rank_service(mut self, config: RankConfig, client: Arc<dyn HttpClient>) -> Self {
        self.rank = config;
        self.rank_client = Some(client);
        self
    }

    /// 在任何网络请求前拒绝非法条件及未配置服务。
    pub fn validate_rank(&self, rule: &str) -> Result<(), ResearchError> {
        quality::validate(rule, &self.rank)
    }

    /// 本地证据检索只用缓存，不要求凭据。
    pub fn validate_cached_rank(&self, rule: &str) -> Result<(),ResearchError> {
        quality::local::validate_local(rule)
    }

    /// 按证据预算选择在线检索或本地缓存。
    pub fn screen_evidence(&self, db:&SharedResearchDb, works:&mut Vec<ResearchWork>, rule:&str,
        online:bool, cancel:&CancelToken) -> Result<RankReport, ResearchError> {
        cancel.check().map_err(|e| ResearchError::InvalidInput(e.to_string()))?;
        if !online { return quality::local::cached(works,rule,db,&self.rank); }
        let http = self.rank_client.as_deref().unwrap_or(self.http.as_ref());
        quality::screen(works,rule,db,http,&self.rank,cancel)
    }

    /// 按用户选择筛查候选，保留实际命中来源。
    pub fn screen_report(&self, db: &SharedResearchDb, mut report: DiscoveryReport,
        screen: &Screen, cancel: &CancelToken) -> Result<Screened, ResearchError> {
        cancel.check().map_err(|e| ResearchError::InvalidInput(e.to_string()))?;
        let rule = screen.journal_rank.trim();
        if rule.is_empty() { return Ok(Screened { report, quality: None }); }
        let mut sources = HashMap::new();
        let mut works = report.candidates.drain(..).map(|candidate| {
            sources.insert(candidate.work.id.clone(), candidate.found_in);
            candidate.work
        }).collect();
        let client = self.rank_client.as_deref().unwrap_or(self.http.as_ref());
        let stats = quality::screen(&mut works, rule, db, client, &self.rank, cancel)?;
        report.candidates = works.into_iter().map(|work| super::MergedCandidate {
            found_in: sources.remove(&work.id).unwrap_or_default(), work,
        }).collect();
        Ok(Screened { report, quality: Some(stats) })
    }

    /// 所有入口共用检索与筛选次序，不做隐式下载。
    pub fn screened_search(&self, db: &SharedResearchDb, q: &DiscoveryQuery, screen: &Screen,
        semantic: bool, cancel: &CancelToken) -> Result<Screened,ResearchError> {
        self.validate_rank(&screen.journal_rank)?;
        let mut report = if semantic { self.search_semantic(q, cancel)? }
            else { self.clone().with_open_access_filter(screen.open_access).search(q, cancel)? };
        report.candidates.retain(|c| {
            let w = &c.work;
            w.year.is_none_or(|y| q.year_from.is_none_or(|f| y >= f) && q.year_to.is_none_or(|t| y <= t))
                && matches_kind(w, self.document_type.as_deref())
                && (!screen.open_access || w.is_oa)
                && (!screen.abstracts || !w.abstract_text.trim().is_empty())
        });
        self.screen_report(db,report,screen,cancel)
    }
}

/// 文章与学位论文使用来源明确提供的文献类型。
pub fn matches_kind(work: &ResearchWork, kind: Option<&str>) -> bool {
    match kind {
        Some("journal") => matches!(work.work_type.as_str(), "article" | "journal-article"),
        Some("master") => work.work_type == "master-thesis",
        Some("doctoral") => work.work_type == "doctoral-thesis",
        _ => true,
    }
}

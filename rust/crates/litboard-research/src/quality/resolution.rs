//! 期刊等级查询状态、结果缓存与最终筛选。

use super::{
    RankConfig, RankReport,
    cache::{self, Cache, CacheWrite},
    check_cancel,
    config::{Provider, contains_secret},
    normalize,
    providers::{self, Failure, RequestContext},
    refs::{JournalGroup, JournalRef},
    rules::{Rank, Rule},
};
use crate::{ResearchError, ResearchWork, SharedResearchDb};

pub(super) struct Resolution {
    ranks: Vec<Option<Rank>>,
    used: Vec<String>,
    warnings: Vec<String>,
    writes: Vec<CacheWrite>,
    definitive_miss: bool,
    remote_success: bool,
}

impl Resolution {
    /// 基于正缓存初始化期刊等级查询状态。
    pub(super) fn new(groups: &[JournalGroup], cache: &Cache, providers: &[Provider]) -> Self {
        let ranks: Vec<_> = groups
            .iter()
            .map(|g| cache.positive(&g.reference, providers))
            .collect();
        let used = if ranks.iter().any(Option::is_some) {
            vec!["cache".into()]
        } else {
            Vec::new()
        };
        Self {
            ranks,
            used,
            warnings: Vec::new(),
            writes: Vec::new(),
            definitive_miss: false,
            remote_success: false,
        }
    }

    /// 只查询前序渠道未找到且本渠道没有负缓存的期刊。
    pub(super) fn fetch(
        &mut self,
        provider: Provider,
        groups: &[JournalGroup],
        cache: &Cache,
        config: &RankConfig,
        ctx: &RequestContext<'_>,
    ) -> Result<(), ResearchError> {
        let pending = self.pending(provider, groups, cache);
        if pending.is_empty() {
            return Ok(());
        }
        let fetched = providers::fetch(provider, config, &pending, ctx).map_err(provider_error)?;
        self.accept_fetched(provider, groups, config, fetched);
        Ok(())
    }

    /// 筛选前序未命中且无当前渠道负缓存的期刊。
    fn pending<'a>(
        &mut self,
        provider: Provider,
        groups: &'a [JournalGroup],
        cache: &Cache,
    ) -> Vec<(usize, &'a JournalRef)> {
        let mut pending = Vec::new();
        for (idx, group) in groups.iter().enumerate() {
            if self.ranks[idx].is_some() {
                continue;
            }
            if cache.negative(&group.reference, provider) {
                self.definitive_miss = true;
                self.use_cache();
            } else {
                pending.push((idx, &group.reference));
            }
        }
        pending
    }

    /// 登记实际响应、等级与待写缓存。
    fn accept_fetched(
        &mut self,
        provider: Provider,
        groups: &[JournalGroup],
        config: &RankConfig,
        fetched: providers::FetchReport,
    ) {
        if !fetched.rows.is_empty() {
            self.remote_success = true;
            self.used.push(provider.name().into());
        }
        if let Some(reason) = fetched.warning {
            self.warnings.push(format!("{}：{reason}", provider.name()));
        }
        for (idx, mut rank) in fetched.rows {
            normalize::redact_rank(&mut rank, config);
            if rank.matched {
                self.ranks[idx] = Some(rank.clone());
            }
            self.writes.push(CacheWrite::new(
                provider,
                &groups[idx].reference,
                rank,
                config,
            ));
        }
    }

    /// 登记本次期刊评级已使用缓存。
    fn use_cache(&mut self) {
        if !self.used.iter().any(|name| name == "cache") {
            self.used.insert(0, "cache".into());
        }
    }

    /// 核对查询结果和取消状态后写入等级缓存。
    pub(super) fn finish(
        &self,
        db: &SharedResearchDb,
        ctx: &RequestContext<'_>,
    ) -> Result<(), ResearchError> {
        check_cancel(ctx.cancel)?;
        if !self.remote_success && !self.definitive_miss && !self.warnings.is_empty() {
            return Err(ResearchError::WebFetchBlocked(format!(
                "期刊等级查询失败：{}",
                self.warnings.join("；")
            )));
        }
        cache::store(db, &self.writes, ctx.clock.now_ms())
    }
}

/// 将评级渠道失败转换为调研筛查错误。
fn provider_error(error: Failure) -> ResearchError {
    match error {
        Failure::Cancelled => super::cancelled(),
        Failure::Rejected(reason) => {
            ResearchError::WebFetchBlocked(format!("期刊等级查询失败：{reason}"))
        }
    }
}

/// 仅在所有查询已结束且保存成功后筛选候选。
pub(super) fn apply_screen(
    works: &mut Vec<ResearchWork>,
    groups: &[JournalGroup],
    resolution: Resolution,
    rule: &Rule,
    config: &RankConfig,
) -> RankReport {
    let total = works.len();
    let (badges, unmatched) = matching_badges(groups, resolution.ranks, rule, total);
    retain_ranked(works, badges);
    let kept = works.len();
    RankReport {
        total,
        kept,
        unknown: total - kept - unmatched,
        unmatched,
        providers: resolution.used,
        expression: if contains_secret(&rule.expression, config) {
            "[已脱敏]".into()
        } else {
            rule.expression.clone()
        },
        warnings: resolution.warnings,
    }
}

/// 按原始文献位置分配徽章，单独累计明确不达标的项。
fn matching_badges(
    groups: &[JournalGroup],
    ranks: Vec<Option<Rank>>,
    rule: &Rule,
    total: usize,
) -> (Vec<Option<String>>, usize) {
    let mut badges = vec![None; total];
    let mut unmatched = 0;
    for (group, rank) in groups.iter().zip(ranks) {
        let Some(rank) = rank else {
            continue;
        };
        if rule.matches(&rank) {
            let badge = rank.badge();
            for &idx in &group.works {
                badges[idx] = Some(badge.clone());
            }
        } else {
            unmatched += group.works.len();
        }
    }
    (badges, unmatched)
}

/// 按原次序保留达标文献并填入评级徽章。
fn retain_ranked(works: &mut Vec<ResearchWork>, mut badges: Vec<Option<String>>) {
    let mut index = 0;
    works.retain_mut(|work| {
        let badge = badges[index].take();
        index += 1;
        if let Some(badge) = badge {
            work.rank_badge = badge;
            true
        } else {
            false
        }
    });
}

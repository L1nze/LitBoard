//! 期刊等级质量筛查：规则预检、双渠道查询、正负缓存和徽章回填。

#[path = "quality/cache.rs"]
mod cache;
#[path = "quality/local.rs"]
pub(crate) mod local;
#[path = "quality/config.rs"]
mod config;
#[path = "quality/normalize.rs"]
mod normalize;
#[path = "quality/providers.rs"]
mod providers;
#[path = "quality/refs.rs"]
mod refs;
#[path = "quality/rules.rs"]
mod rules;
#[path = "quality/resolution.rs"]
mod resolution;

use crate::{ResearchError, ResearchWork, SharedResearchDb};
use cache::Cache;
pub use config::RankConfig;
use config::{Provider, active_providers};
use litboard_net::{CancelToken, HostThrottle, HostThrottlePolicy, HttpClient, SystemClock};
use providers::RequestContext;
use refs::JournalGroup;
use resolution::{Resolution, apply_screen};
use rules::parse_rule;
#[cfg(test)]
use rules::Rank;
use serde::Serialize;
use std::sync::LazyLock;

/// 一次质量筛查的计数及实际使用渠道；未知与不达标分别统计。
#[derive(Debug, Clone, Default, Serialize)]
pub struct RankReport {
    /// 原始文献数。
    pub total: usize,
    /// 满足表达式的文献数。
    pub kept: usize,
    /// 期刊未知、未查到等级或部分查询失效的文献数。
    pub unknown: usize,
    /// 已获得等级但不满足条件的文献数。
    pub unmatched: usize,
    /// 实际使用的渠道及 cache（如有）。
    pub providers: Vec<String>,
    /// 本次筛查表达式。
    pub expression: String,
    /// 渠道降级或部分响应失败的安全说明。
    pub warnings: Vec<String>,
}

/// 检索前校验表达式及可用凭据，无规则时无需凭据。
pub fn validate(rule: &str, config: &RankConfig) -> Result<(), ResearchError> {
    if parse_rule(rule)?.is_some() {
        active_providers(config)?;
    }
    Ok(())
}

static PACER: LazyLock<HostThrottle> = LazyLock::new(new_pacer);

/// 初始化期刊评级接口的分域并发和限速策略。
fn new_pacer() -> HostThrottle {
    let pacer = HostThrottle::new(HostThrottlePolicy {
        concurrency: 1,
        min_interval_ms: 650,
    });
    pacer.set_policy(
        Provider::SciGreat.host(),
        HostThrottlePolicy {
            concurrency: 1,
            min_interval_ms: 600,
        },
    );
    pacer
}

/// 筛除未知及不达标文献，保持原始次序并填入等级徽章；失败或取消保留输入。
pub fn screen(
    works: &mut Vec<ResearchWork>,
    rule: &str,
    db: &SharedResearchDb,
    client: &dyn HttpClient,
    config: &RankConfig,
    cancel: &CancelToken,
) -> Result<RankReport, ResearchError> {
    let ctx = RequestContext {
        client,
        cancel,
        clock: &SystemClock,
        throttle: &PACER,
    };
    screen_with_context(works, rule, db, config, &ctx)
}

/// 按评级规则组织缓存查询、渠道降级及文献筛选。
fn screen_with_context(
    works: &mut Vec<ResearchWork>,
    expression: &str,
    db: &SharedResearchDb,
    config: &RankConfig,
    ctx: &RequestContext<'_>,
) -> Result<RankReport, ResearchError> {
    let total = works.len();
    let Some(rule) = parse_rule(expression)? else {
        return Ok(RankReport {
            total,
            kept: total,
            ..RankReport::default()
        });
    };
    let providers = active_providers(config)?;
    check_cancel(ctx.cancel)?;
    let groups = refs::group_works(works);
    let cache = load_cache(db, &groups, &providers, ctx)?;
    let mut resolution = Resolution::new(&groups, &cache, &providers);
    for provider in providers {
        resolution.fetch(provider, &groups, &cache, config, ctx)?;
    }
    resolution.finish(db, ctx)?;
    check_cancel(ctx.cancel)?;
    let report = apply_screen(works, &groups, resolution, &rule, config);
    Ok(report)
}

/// 按当前期刊分组和可用渠道加载有效等级缓存。
fn load_cache(
    db: &SharedResearchDb,
    groups: &[JournalGroup],
    providers: &[Provider],
    ctx: &RequestContext<'_>,
) -> Result<Cache, ResearchError> {
    let references: Vec<_> = groups.iter().map(|g| &g.reference).collect();
    if groups.is_empty() {
        Ok(Cache::default())
    } else {
        Cache::load(db, &references, providers, ctx.clock.now_ms())
    }
}

/// 构造期刊等级筛查取消错误。
fn cancelled() -> ResearchError {
    ResearchError::WebFetchBlocked("期刊等级筛查已取消".into())
}
/// 检查期刊等级筛查是否取消。
fn check_cancel(cancel: &CancelToken) -> Result<(), ResearchError> {
    cancel.check().map_err(|_| cancelled())
}

#[cfg(test)]
#[path = "quality/tests.rs"]
mod tests;

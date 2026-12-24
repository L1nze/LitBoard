//! 纯本地证据查询只使用仍然有效的期刊缓存，未核实项独立计数。
use super::{Cache, Provider, ResearchError, ResearchWork, RankConfig, RankReport, Resolution, apply_screen, parse_rule, refs};
use crate::SharedResearchDb;
use litboard_net::{Clock, SystemClock};

/// 离线不探测凭据，不为未知期刊发请求。
pub(crate) fn cached(works:&mut Vec<ResearchWork>, rule:&str, db:&SharedResearchDb, config:&RankConfig)
    -> Result<RankReport,ResearchError> {
    let Some(parsed) = parse_rule(rule)? else { return Ok(RankReport::default()) };
    let mut order = [Provider::SciGreat, Provider::EasyScholar];
    if config.provider.trim().to_ascii_lowercase().starts_with("easyscholar") { order.reverse(); }
    let groups = refs::group_works(works);
    let refs: Vec<_> = groups.iter().map(|g| &g.reference).collect();
    let cache = Cache::load(db,&refs,&order,SystemClock.now_ms())?;
    let resolved = Resolution::new(&groups,&cache,&order);
    Ok(apply_screen(works,&groups,resolved,&parsed,config))
}

/// 仅校验语法，离线允许没有服务密钥。
pub(crate) fn validate_local(rule:&str) -> Result<(),ResearchError> { parse_rule(rule).map(|_| ()) }

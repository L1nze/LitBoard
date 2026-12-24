//! 按渠道、规范刊名及 ISSN 缓存成功响应，网络访问在数据库锁之外进行。

use super::{
    config::{Provider, RankConfig, contains_secret},
    refs::{JournalRef, normalize_name},
    rules::Rank,
};
use crate::{ResearchError, SharedResearchDb};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

const POSITIVE_TTL: u64 = 30 * 24 * 60 * 60 * 1000;
const NEGATIVE_TTL: u64 = 7 * 24 * 60 * 60 * 1000;
const TABLE: &str = "CREATE TABLE IF NOT EXISTS journal_rank_cache (
    provider TEXT NOT NULL, lookup_key TEXT NOT NULL, updated_at_ms INTEGER NOT NULL,
    rank_json TEXT NOT NULL, PRIMARY KEY(provider, lookup_key)
)";

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Record {
    reference: JournalRef,
    rank: Rank,
}

#[derive(Default)]
pub(super) struct Cache {
    records: HashMap<(Provider, String), Record>,
}

impl Cache {
    /// 仅一次短数据库访问读取当前筛查可能使用的有效记录。
    pub(super) fn load(
        db: &SharedResearchDb,
        refs: &[&JournalRef],
        providers: &[Provider],
        now: u64,
    ) -> Result<Self, ResearchError> {
        db.with_db_mut(|db| {
            let conn = db.connection();
            conn.execute_batch(TABLE)?;
            let mut stmt = conn.prepare_cached("SELECT updated_at_ms, rank_json FROM journal_rank_cache WHERE provider=?1 AND lookup_key=?2")?;
            let mut cache = Self::default();
            let keys: std::collections::BTreeSet<_> = refs.iter().flat_map(|r| r.keys()).collect();
            for &provider in providers {
                for key in &keys {
                    let row: Option<(i64,String)> = stmt.query_row(params![provider.name(),key], |r| Ok((r.get(0)?,r.get(1)?))).optional()?;
                    if let Some((stamp,json)) = row && let Ok(stamp) = u64::try_from(stamp) && let Ok(record) = serde_json::from_str::<Record>(&json)
                        && fresh(&record,stamp,now) {
                        cache.records.insert((provider,key.clone()),record);
                    }
                }
            }
            Ok(cache)
        })
    }

    /// 按渠道优先级查找身份兼容的已命中等级缓存。
    pub(super) fn positive(&self, reference: &JournalRef, providers: &[Provider]) -> Option<Rank> {
        for &provider in providers {
            for key in reference.keys() {
                if let Some(record) = self.records.get(&(provider, key))
                    && record.rank.matched
                    && compatible(reference, &record.reference)
                {
                    return Some(record.rank.clone());
                }
            }
        }
        None
    }

    /// 只跳过该渠道已明确查无结果的身份；新出现的 ISSN/刊名需要重查。
    pub(super) fn negative(&self, reference: &JournalRef, provider: Provider) -> bool {
        reference.keys().into_iter().any(|key| {
            self.records.get(&(provider, key)).is_some_and(|record| {
                !record.rank.matched
                    && compatible(reference, &record.reference)
                    && covered(reference, &record.reference, provider)
            })
        })
    }
}

/// 按是否命中判定等级缓存的有效期。
fn fresh(record: &Record, stamp: u64, now: u64) -> bool {
    let ttl = if record.rank.matched {
        POSITIVE_TTL
    } else {
        NEGATIVE_TTL
    };
    now.checked_sub(stamp).is_some_and(|age| age <= ttl)
}

/// 同名但有不同明确 ISSN 的期刊不能通过名称缓存误匹配。
fn compatible(query: &JournalRef, cached: &JournalRef) -> bool {
    query.issns.is_empty()
        || cached.issns.is_empty()
        || query.issns.iter().any(|id| cached.issns.contains(id))
}

/// 判断负缓存是否覆盖渠道本次查询的期刊身份。
fn covered(query: &JournalRef, cached: &JournalRef, provider: Provider) -> bool {
    if provider == Provider::EasyScholar {
        return query
            .name()
            .zip(cached.name())
            .is_some_and(|(a, b)| normalize_name(a) == normalize_name(b));
    }
    query.issns.iter().all(|id| cached.issns.contains(id))
        && query.names.iter().all(|name| {
            cached
                .names
                .iter()
                .any(|cached| normalize_name(cached) == normalize_name(name))
        })
}

pub(super) struct CacheWrite {
    provider: Provider,
    record: Record,
}

impl CacheWrite {
    /// 同一响应同时覆盖所有实际查询别名及返回的规范刊名/ISSN。
    pub(super) fn new(
        provider: Provider,
        reference: &JournalRef,
        rank: Rank,
        config: &RankConfig,
    ) -> Self {
        let mut reference = reference.clone();
        if !rank.issn.is_empty() && !reference.issns.contains(&rank.issn) {
            reference.issns.push(rank.issn.clone());
        }
        if !rank.journal_name.is_empty()
            && !reference
                .names
                .iter()
                .any(|n| normalize_name(n) == normalize_name(&rank.journal_name))
        {
            reference.names.push(rank.journal_name.clone());
        }
        reference
            .names
            .retain(|name| !contains_secret(name, config));
        reference.issns.retain(|id| !contains_secret(id, config));
        Self {
            provider,
            record: Record { reference, rank },
        }
    }
}

/// 请求完成后以一次 SQLite 事务写入正、负缓存；失败响应不会进入这里。
pub(super) fn store(
    db: &SharedResearchDb,
    writes: &[CacheWrite],
    now: u64,
) -> Result<(), ResearchError> {
    if writes.is_empty() {
        return Ok(());
    }
    let stamp =
        i64::try_from(now).map_err(|_| ResearchError::InvalidInput("期刊缓存时间戳无效".into()))?;
    db.with_db_mut(|db| {
        let tx = db.connection().unchecked_transaction()?;
        {
            let mut stmt = tx.prepare_cached("INSERT INTO journal_rank_cache(provider,lookup_key,updated_at_ms,rank_json) VALUES (?1,?2,?3,?4)
                ON CONFLICT(provider,lookup_key) DO UPDATE SET updated_at_ms=excluded.updated_at_ms,rank_json=excluded.rank_json
                WHERE excluded.updated_at_ms >= journal_rank_cache.updated_at_ms")?;
            for write in writes {
                let json = serde_json::to_string(&write.record)?;
                for key in write.record.reference.keys() { stmt.execute(params![write.provider.name(),key,stamp,json])?; }
            }
        }
        tx.commit()?;
        Ok(())
    })
}

//! 正式库收藏索引缓存：严格按主库实例标识与提交版本（外加 TTL）失效。

use crate::normalize::normalize_doi;
use std::collections::HashSet;

/// 默认收藏索引缓存 TTL（30 秒）。
pub const DEFAULT_FAVORITE_TTL_MS: u64 = 30_000;

/// 主库文献的最小收藏引用信息。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FavoritePaperRef {
    /// 关联的调研库 `workId` 列表。
    pub research_ids: Vec<String>,
    /// 文献 DOI（可为空）。
    pub doi: String,
    /// 是否已被软删除（已删除条目不计入已收藏）。
    pub deleted: bool,
}

/// 收藏状态索引缓存：当主库实例 ID 或提交版本变化时立即失效重建。
#[derive(Debug, Clone)]
pub struct FavoriteIndexCache {
    ttl_ms: u64,
    instance_id: String,
    commit_revision: u64,
    loaded_at_ms: u64,
    initialized: bool,
    entries: HashSet<String>,
    rebuild_count: usize,
}

impl FavoriteIndexCache {
    /// 创建指定 TTL 的收藏索引缓存。
    pub fn new(ttl_ms: u64) -> Self {
        Self {
            ttl_ms,
            instance_id: String::new(),
            commit_revision: 0,
            loaded_at_ms: 0,
            initialized: false,
            entries: HashSet::new(),
            rebuild_count: 0,
        }
    }

    /// 按主库实例标识与提交版本获取有效缓存，失效时调用 `loader` 重建。
    pub fn get_or_refresh<F>(
        &mut self,
        instance_id: &str,
        commit_revision: u64,
        now_ms: u64,
        loader: F,
    ) -> &HashSet<String>
    where
        F: FnOnce() -> Vec<FavoritePaperRef>,
    {
        let fresh = self.initialized
            && self.instance_id == instance_id
            && self.commit_revision == commit_revision
            && now_ms.saturating_sub(self.loaded_at_ms) < self.ttl_ms;
        if !fresh {
            self.entries = build_index(loader());
            self.instance_id = instance_id.to_string();
            self.commit_revision = commit_revision;
            self.loaded_at_ms = now_ms;
            self.initialized = true;
            self.rebuild_count += 1;
        }
        &self.entries
    }

    /// 判断给定调研文献（按 `work_id` 或 `doi`）是否已被正式库收藏。
    pub fn contains_work(&self, work_id: &str, doi: &str) -> bool {
        if !work_id.is_empty() && self.entries.contains(work_id) {
            return true;
        }
        let norm = normalize_doi(doi);
        !norm.is_empty() && self.entries.contains(&format!("doi:{norm}"))
    }

    /// 返回累计重建次数（便于测试与诊断）。
    pub fn rebuild_count(&self) -> usize {
        self.rebuild_count
    }

    /// 主动清空当前缓存，强制下次查询重建。
    pub fn invalidate(&mut self) {
        self.initialized = false;
        self.entries.clear();
    }
}

impl Default for FavoriteIndexCache {
    fn default() -> Self {
        Self::new(DEFAULT_FAVORITE_TTL_MS)
    }
}

/// 将正式库文献引用构建为去重索引集合。
fn build_index(papers: Vec<FavoritePaperRef>) -> HashSet<String> {
    let mut set = HashSet::new();
    for paper in papers {
        if paper.deleted {
            continue;
        }
        for id in paper.research_ids {
            if !id.is_empty() {
                set.insert(id);
            }
        }
        let norm = normalize_doi(&paper.doi);
        if !norm.is_empty() {
            set.insert(format!("doi:{norm}"));
        }
    }
    set
}

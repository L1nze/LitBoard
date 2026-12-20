//! `ResearchDb` 调研库主存储：双库管理（`research.db` + `vec.db`）、FTS 精准维护与查询。

use crate::db_ops::{
    build_query_sql, lookup_ext_id, now_ms, rebuild_fts_with_fulltext, resolve_redirect,
    resolve_work_id, row_to_work, save_aliases_and_provenance,
};
use crate::db_write::{exec_upsert_row, is_vec_stale, read_text_triple, upsert_provenance};
use crate::error::ResearchError;
use crate::models::{
    FulltextWindow, PendingEmbedding, QueryResult, ResearchStats, ResearchWork, UpsertOutcome,
    VecCoverage, VecEntry, VecHit, VectorReadiness, WorkQuery, WorkTextPatch,
};
use crate::normalize::{ext_ids_for_work, normalize_title_key};
use crate::schema::{init_vec_schema, init_works_schema};
use crate::vec_store;
use rusqlite::{Connection, OptionalExtension, params, params_from_iter};
use std::collections::HashMap;
use std::path::Path;

/// 双库句柄：持有耐久的 `research.db` 与独立可再生的 `vec.db`。
pub struct ResearchDb {
    works: Connection,
    vec: Connection,
}

impl ResearchDb {
    /// 在指定目录打开或初始化 `research.db` 与 `vec.db`。
    pub fn open(dir: &Path) -> Result<Self, ResearchError> {
        std::fs::create_dir_all(dir)?;
        let works = Connection::open(dir.join("research.db"))?;
        let vec = Connection::open(dir.join("vec.db"))?;
        init_works_schema(&works)?;
        init_vec_schema(&vec)?;
        Ok(Self { works, vec })
    }

    /// 打开内存隔离双库实例（专供无盘单测）。
    pub fn open_in_memory() -> Result<Self, ResearchError> {
        let works = Connection::open_in_memory()?;
        let vec = Connection::open_in_memory()?;
        init_works_schema(&works)?;
        init_vec_schema(&vec)?;
        Ok(Self { works, vec })
    }

    /// 批量去重写入文献；内容未变不重建 `works_fts`，变更时带 `fulltext` 重建并失效旧向量。
    pub fn upsert_works(&mut self, rows: &[ResearchWork]) -> Result<UpsertOutcome, ResearchError> {
        let mut outcome = UpsertOutcome::default();
        if rows.is_empty() {
            return Ok(outcome);
        }
        let mut stale_vecs = Vec::new();
        let tx = self.works.transaction()?;
        for row in rows {
            if row.id.trim().is_empty() && row.title.trim().is_empty() {
                continue;
            }
            let target_id = resolve_work_id(&tx, row, &ext_ids_for_work(row))?;
            if !row.id.trim().is_empty() && row.id.trim() != target_id {
                outcome.redirects.insert(row.id.trim().to_string(), target_id.clone());
            }
            let prev_text = read_text_triple(&tx, &target_id)?;
            exec_upsert_row(&tx, &target_id, row)?;
            let next_text = read_text_triple(&tx, &target_id)?;
            let abstract_changed = prev_text.as_ref().map(|t| t.1.as_str()) != next_text.as_ref().map(|t| t.1.as_str());
            let snippet_changed = prev_text.as_ref().map(|t| t.2.as_str()) != next_text.as_ref().map(|t| t.2.as_str());
            save_aliases_and_provenance(&tx, &target_id, row, now_ms(), abstract_changed, snippet_changed)?;
            if prev_text != next_text {
                rebuild_fts_with_fulltext(&tx, &target_id)?;
                outcome.fts_rebuilt_ids.push(target_id.clone());
            }
            if is_vec_stale(&tx, &self.vec, &target_id)? {
                stale_vecs.push(target_id);
            }
            outcome.count += 1;
        }
        let backup = vec_store::drop_stale_vectors(&self.vec, &stale_vecs)?;
        if let Err(err) = tx.commit() {
            let _ = vec_store::restore_vec_rows(&self.vec, &backup);
            return Err(err.into());
        }
        outcome.invalidated_vec_ids = backup.into_iter().map(|r| r.work_id).collect();
        Ok(outcome)
    }

    /// 回填或修改标题/摘要：内容未变短路返回 false；变更时带 `fulltext` 重建 FTS 并删除旧向量。
    pub fn update_work_text(
        &mut self,
        work_id: &str,
        patch: &WorkTextPatch,
        source: &str,
    ) -> Result<bool, ResearchError> {
        let id = resolve_redirect(&self.works, work_id)?;
        let Some((cur_title, cur_abs, _)) = read_text_triple(&self.works, &id)? else {
            return Ok(false);
        };
        let new_title = patch.title.as_deref().filter(|s| !s.is_empty() && *s != cur_title);
        let new_abs = patch.abstract_text.as_deref().filter(|s| !s.is_empty() && *s != cur_abs);
        if new_title.is_none() && new_abs.is_none() {
            return Ok(false);
        }
        let now = now_ms();
        let tx = self.works.transaction()?;
        if let Some(t) = new_title {
            tx.execute("UPDATE works SET title = ?1, title_norm = ?2, updated_at = ?3 WHERE id = ?4", params![t, normalize_title_key(t), now, id])?;
            upsert_provenance(&tx, &id, "title", source, now)?;
        }
        if let Some(a) = new_abs {
            tx.execute("UPDATE works SET abstract = ?1, updated_at = ?2 WHERE id = ?3", params![a, now, id])?;
            upsert_provenance(&tx, &id, "abstract", source, now)?;
        }
        rebuild_fts_with_fulltext(&tx, &id)?;
        let backup = vec_store::drop_stale_vectors(&self.vec, &[id])?;
        if let Err(err) = tx.commit() {
            let _ = vec_store::restore_vec_rows(&self.vec, &backup);
            return Err(err.into());
        }
        Ok(true)
    }

    /// 写入全文侧表并连同元信息重建五列 `works_fts`（全文不影响向量）。
    pub fn upsert_fulltext(&mut self, work_id: &str, content: &str) -> Result<usize, ResearchError> {
        if work_id.is_empty() || content.trim().is_empty() {
            return Ok(0);
        }
        let capped: String = content.chars().take(400_000).collect();
        let chars = capped.chars().count();
        let id = resolve_redirect(&self.works, work_id)?;
        let tx = self.works.transaction()?;
        tx.execute(
            "INSERT INTO works_fulltext(work_id, content, chars, fetched_at) VALUES(?1, ?2, ?3, ?4)
             ON CONFLICT(work_id) DO UPDATE SET content = excluded.content, chars = excluded.chars, fetched_at = excluded.fetched_at",
            params![id, capped, chars as i64, now_ms()],
        )?;
        rebuild_fts_with_fulltext(&tx, &id)?;
        tx.commit()?;
        Ok(chars)
    }

    /// 按字符窗口读取已存全文，避免整篇大文本一次性载入。
    pub fn get_fulltext_window(
        &self,
        work_id: &str,
        from_char: usize,
        length: usize,
    ) -> Result<Option<FulltextWindow>, ResearchError> {
        let id = resolve_redirect(&self.works, work_id)?;
        let row: Option<(String, i64)> = self
            .works
            .query_row("SELECT content, chars FROM works_fulltext WHERE work_id = ?1", [&id], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .optional()?;
        let Some((content, stored_chars)) = row else { return Ok(None) };
        let total = (stored_chars as usize).max(content.chars().count());
        let from = from_char.min(total.saturating_sub(1));
        let len = length.clamp(200, 20_000);
        let text: String = content.chars().skip(from).take(len).collect();
        Ok(Some(FulltextWindow { work_id: id, char_total: total, from_char: from, text }))
    }

    /// 查询调研库（严格不做全量 COUNT(*)，满页时标记 `total_is_lower_bound = true`）。
    pub fn query_works(&self, query: &WorkQuery) -> Result<QueryResult, ResearchError> {
        let limit = if query.limit == 0 { 20 } else { query.limit.min(100) };
        let (from, clauses, mut values) = build_query_sql(query);
        let where_sql = if clauses.is_empty() { String::new() } else { format!(" WHERE {}", clauses.join(" AND ")) };
        values.push((limit as i64).into());
        let limit_idx = values.len();
        values.push((query.offset as i64).into());
        let offset_idx = values.len();
        let sql = format!(
            "SELECT works.*, NULL AS abstract_provider, NULL AS snippet_provider,
                COALESCE((SELECT chars FROM works_fulltext f WHERE f.work_id = works.id), 0) AS fulltext_chars
             FROM {from}{where_sql}
             ORDER BY works.cited_by DESC, works.id ASC LIMIT ?{limit_idx} OFFSET ?{offset_idx}"
        );
        let mut stmt = self.works.prepare(&sql)?;
        let rows = stmt.query_map(params_from_iter(values), row_to_work)?.collect::<Result<Vec<_>, _>>()?;
        Ok(QueryResult { total: query.offset + rows.len(), total_is_lower_bound: rows.len() >= limit, works: rows })
    }

    /// 按 ID 批量获取完整文献行（含重定向追踪与证据来源）。
    pub fn get_works(&self, ids: &[String]) -> Result<Vec<ResearchWork>, ResearchError> {
        let mut out = Vec::new();
        for raw in ids.iter().take(500) {
            let id = resolve_redirect(&self.works, raw)?;
            let work = self.works.query_row(
                "SELECT works.*, a.source AS abstract_provider, s.source AS snippet_provider,
                    COALESCE((SELECT chars FROM works_fulltext f WHERE f.work_id = works.id), 0) AS fulltext_chars
                 FROM works
                 LEFT JOIN field_provenance a ON a.work_id = works.id AND a.field = 'abstract'
                 LEFT JOIN field_provenance s ON s.work_id = works.id AND s.field = 'snippet'
                 WHERE works.id = ?1",
                [&id],
                row_to_work,
            ).optional()?;
            if let Some(item) = work {
                out.push(item);
            }
        }
        Ok(out)
    }

    /// 按外部标识查找存活文献 ID。
    pub fn find_by_ext_id(&self, kind: &str, value: &str) -> Result<Option<String>, ResearchError> {
        lookup_ext_id(&self.works, kind, value)
    }

    /// 返回所有带引用边的 `(work_id, refs)` 快照，供引文图邻接构建。
    pub fn get_refs_snapshot(&self) -> Result<HashMap<String, Vec<String>>, ResearchError> {
        let mut stmt = self.works.prepare("SELECT id, refs_json FROM works")?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
        let mut map = HashMap::new();
        for pair in rows {
            let (id, json) = pair?;
            let refs: Vec<String> = serde_json::from_str(&json).unwrap_or_default();
            if !refs.is_empty() {
                map.insert(id, refs);
            }
        }
        Ok(map)
    }

    /// 统计调研库与向量库概览数据。
    pub fn stats(&self) -> Result<ResearchStats, ResearchError> {
        let (total, with_abs, sources, min_year, max_year, searches): (i64, i64, i64, Option<i32>, Option<i32>, i64) =
            self.works.query_row(
                "SELECT COUNT(*), COALESCE(SUM(CASE WHEN abstract != '' THEN 1 ELSE 0 END), 0),
                    COUNT(DISTINCT source_id), MIN(year), MAX(year), (SELECT COUNT(*) FROM searches)
                 FROM works",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)),
            )?;
        let vectors: i64 = self.vec.query_row("SELECT COUNT(*) FROM vecs", [], |r| r.get(0))?;
        Ok(ResearchStats {
            total: total as usize,
            with_abstract: with_abs as usize,
            sources: sources as usize,
            min_year,
            max_year,
            searches: searches as usize,
            vectors: vectors as usize,
        })
    }

    /// 批量写入向量到独立 `vec.db`。
    pub fn vec_put(&mut self, batch: &[VecEntry]) -> Result<usize, ResearchError> {
        vec_store::vec_put(&mut self.vec, batch)
    }

    /// 删除指定文献的向量行。
    pub fn vec_delete(&mut self, work_ids: &[String]) -> Result<(), ResearchError> {
        vec_store::vec_delete(&mut self.vec, work_ids)
    }

    /// 清空全部向量缓存。
    pub fn vec_clear(&mut self) -> Result<(), ResearchError> {
        vec_store::vec_clear(&self.vec)
    }

    /// 统计当前模型+配方下的向量覆盖度。
    pub fn vec_coverage(&self, model: &str, recipe: i32) -> Result<VecCoverage, ResearchError> {
        vec_store::vec_coverage(&self.vec, model, recipe)
    }

    /// 判定当前向量空间是否可用于语义检索。
    pub fn vector_readiness(&self, configured: bool, model: &str, recipe: i32) -> Result<VectorReadiness, ResearchError> {
        Ok(vec_store::vector_readiness(configured, self.vec_coverage(model, recipe)?))
    }

    /// 获取待嵌入文献队列（跳过已有同模型+配方向量及空文本条目）。
    pub fn pending_embeddings(&self, model: &str, recipe: i32, limit: usize) -> Result<Vec<PendingEmbedding>, ResearchError> {
        vec_store::pending_embeddings(&self.works, &self.vec, model, recipe, limit)
    }

    /// 在 `vec.db` 执行余弦相似度检索，按 `(model, recipe)` 隔离向量空间并支持年份过滤。
    pub fn cosine_search(
        &self,
        query_vec: &[f32],
        model: &str,
        recipe: i32,
        year_from: Option<i32>,
        year_to: Option<i32>,
        limit: usize,
    ) -> Result<Vec<VecHit>, ResearchError> {
        vec_store::cosine_search(&self.works, &self.vec, query_vec, model, recipe, year_from, year_to, limit)
    }
}

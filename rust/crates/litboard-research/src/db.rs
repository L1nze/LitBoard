//! 调研文献、全文与来源信息的 SQLite 持久化及查询。

use crate::db_ops::{
    build_query_sql, lookup_ext_id, now_ms, rebuild_fts_with_fulltext, resolve_redirect,
    resolve_work_id, row_to_work, save_aliases_and_provenance,
};
use crate::db_write::{exec_upsert_row, read_text_triple, upsert_provenance};
use crate::error::ResearchError;
use crate::models::{
    FulltextWindow, QueryResult, ResearchStats, ResearchWork, UpsertOutcome,
    WorkQuery, WorkTextPatch,
};
use crate::normalize::{ext_ids_for_work, normalize_title_key};
use crate::schema::init_works_schema;
use rusqlite::{Connection, OptionalExtension, params, params_from_iter};
use std::collections::HashMap;
use std::path::Path;

#[path = "library_registration.rs"]
mod registration;
pub use registration::Registration;

/// 保存调研文献、全文和引文关系的单库句柄。
pub struct ResearchDb {
    works: Connection,
}

impl ResearchDb {
    /// 为同库期刊缓存借用连接。
    pub(crate) fn connection(&self) -> &Connection { &self.works }

    /// 打开或初始化调研库。
    pub fn open(dir: &Path) -> Result<Self, ResearchError> {
        std::fs::create_dir_all(dir)?;
        Self::from_connection(Connection::open(dir.join("research.db"))?)
    }

    /// 为隔离测试或演示创建内存库。
    pub fn open_in_memory() -> Result<Self, ResearchError> {
        Self::from_connection(Connection::open_in_memory()?)
    }

    /// 磁盘库和内存库共享同一份表结构。
    fn from_connection(works: Connection) -> Result<Self, ResearchError> {
        init_works_schema(&works)?;
        Ok(Self { works })
    }

    /// 批量去重写入，内容变化时更新全文索引。
    pub fn upsert_works(&mut self, rows: &[ResearchWork]) -> Result<UpsertOutcome, ResearchError> {
        let mut outcome = UpsertOutcome::default();
        if rows.is_empty() {
            return Ok(outcome);
        }
        let tx = self.works.transaction()?;
        for row in rows {
            if row.id.trim().is_empty() && row.title.trim().is_empty() {
                continue;
            }
            let target_id = resolve_work_id(&tx, row, &ext_ids_for_work(row))?;
            if !row.id.trim().is_empty() && row.id.trim() != target_id {
                outcome.redirects.insert(row.id.trim().to_string(), target_id.clone());
            }
            update_catalog(&tx, &target_id, row, &mut outcome)?;
            outcome.count += 1;
        }
        tx.commit()?;
        Ok(outcome)
    }

    /// 回填标题或摘要，保留原有正文。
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
        tx.commit()?;
        Ok(true)
    }

    /// 保存正文并刷新全文检索。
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
            "SELECT works.*,
                (SELECT issns_json FROM work_journals WHERE work_id=works.id) AS issns_json,
                (SELECT rank_badge FROM work_journals WHERE work_id=works.id) AS rank_badge,
                (SELECT source FROM field_provenance WHERE work_id = works.id AND field='abstract') AS abstract_provider,
                (SELECT source FROM field_provenance WHERE work_id = works.id AND field='snippet') AS snippet_provider,
                COALESCE((SELECT chars FROM works_fulltext f WHERE f.work_id = works.id), 0) AS fulltext_chars
             FROM {from}{where_sql}
             ORDER BY works.cited_by DESC, works.id ASC LIMIT ?{limit_idx} OFFSET ?{offset_idx}"
        );
        let mut stmt = self.works.prepare(&sql)?;
        let mut rows = stmt.query_map(params_from_iter(values), row_to_work)?.collect::<Result<Vec<_>, _>>()?;
        for work in &mut rows { work.extra_ids = self.work_identifiers(&work.id)?; }
        Ok(QueryResult { total: query.offset + rows.len(), total_is_lower_bound: rows.len() >= limit, works: rows })
    }

    /// 按 ID 批量获取完整文献行（含重定向追踪与证据来源）。
    pub fn get_works(&self, ids: &[String]) -> Result<Vec<ResearchWork>, ResearchError> {
        let mut out = Vec::new();
        for raw in ids.iter().take(500) {
            let id = resolve_redirect(&self.works, raw)?;
            let work = self.works.query_row(
                "SELECT works.*, j.issns_json AS issns_json, j.rank_badge AS rank_badge,
                    a.source AS abstract_provider, s.source AS snippet_provider,
                    COALESCE((SELECT chars FROM works_fulltext f WHERE f.work_id = works.id), 0) AS fulltext_chars
                 FROM works
                 LEFT JOIN work_journals j ON j.work_id=works.id
                 LEFT JOIN field_provenance a ON a.work_id = works.id AND a.field = 'abstract'
                 LEFT JOIN field_provenance s ON s.work_id = works.id AND s.field = 'snippet'
                 WHERE works.id = ?1",
                [&id],
                row_to_work,
            ).optional()?;
            if let Some(mut item) = work {
                item.extra_ids = self.work_identifiers(&id)?;
                out.push(item);
            }
        }
        Ok(out)
    }

    /// 回读原生编号，保留多来源追溯信息。
    fn work_identifiers(&self, id: &str) -> Result<Vec<crate::ExtId>, ResearchError> {
        let mut stmt = self.connection().prepare_cached(
            "SELECT kind, value FROM ext_ids WHERE work_id=?1 AND kind NOT IN ('url','doi') ORDER BY kind, value",
        )?;
        let ids = stmt.query_map([id], |r| Ok(crate::ExtId { kind: r.get(0)?, value: r.get(1)? }))?;
        Ok(ids.collect::<Result<Vec<_>, _>>()?)
    }

    /// 精确标题必须唯一，歧义项由用户指定标识。
    pub fn exact_title(&self, title: &str) -> Result<Option<ResearchWork>, ResearchError> {
        let key = normalize_title_key(title);
        if key.is_empty() { return Err(ResearchError::InvalidInput("无有效标题".into())); }
        let mut stmt = self.works.prepare("SELECT id FROM works WHERE title_norm=?1 LIMIT 2")?;
        let ids: Vec<String> = stmt.query_map([key], |r| r.get(0))?.collect::<Result<_,_>>()?;
        if ids.len() > 1 {
            return Err(ResearchError::InvalidInput("标题对应多篇文献，请指定 DOI 或 OpenAlex ID".into()));
        }
        Ok(self.get_works(&ids)?.pop())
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

    /// 不启动迁移或写入事务，适用于后台统计。
    pub fn stats_at(dir:&Path)->Result<ResearchStats,ResearchError> {
        let works=Connection::open_with_flags(dir.join("research.db"),rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        Self{works}.stats()
    }

    /// 统计调研库概览数据。
    pub fn stats(&self) -> Result<ResearchStats, ResearchError> {
        let (total, with_abs, sources, min_year, max_year, searches): (i64, i64, i64, Option<i32>, Option<i32>, i64) =
            self.works.query_row(
                "SELECT COUNT(*), COALESCE(SUM(CASE WHEN abstract != '' THEN 1 ELSE 0 END), 0),
                    COUNT(DISTINCT source_id), MIN(year), MAX(year), (SELECT COUNT(*) FROM searches)
                 FROM works",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)),
            )?;
        Ok(ResearchStats {
            total: total as usize,
            with_abstract: with_abs as usize,
            sources: sources as usize,
            min_year,
            max_year,
            searches: searches as usize,
        })
    }
}

/// 维护题录来源和全文检索投影。
fn update_catalog(tx: &rusqlite::Transaction<'_>, target_id: &str, row: &ResearchWork,
    outcome: &mut UpsertOutcome) -> Result<(), ResearchError> {
    let prev_text = read_text_triple(tx, target_id)?;
    exec_upsert_row(tx, target_id, row)?;
    let next_text = read_text_triple(tx, target_id)?;
    let abstract_changed = prev_text.as_ref().map(|t| t.1.as_str()) != next_text.as_ref().map(|t| t.1.as_str());
    let snippet_changed = prev_text.as_ref().map(|t| t.2.as_str()) != next_text.as_ref().map(|t| t.2.as_str());
    save_aliases_and_provenance(tx, target_id, row, now_ms(), abstract_changed, snippet_changed)?;
    if prev_text != next_text {
        if prev_text.is_none() {
            crate::db_ops::insert_fts(tx, target_id)?;
        } else {
            rebuild_fts_with_fulltext(tx, target_id)?;
        }
        outcome.fts_rebuilt_ids.push(target_id.to_owned());
    }
    Ok(())
}

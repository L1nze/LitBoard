//! 仅从当前调研库读取明确选中的文献及重定向身份。

use super::*;
use crate::{ResearchWork, db_ops::resolve_redirect};
use rusqlite::OptionalExtension;
use std::collections::BTreeSet;

/// 单次 BibTeX 导出的选中文献上限。
pub const MAX_EXPORT_IDS: usize = 100;
const MAX_METADATA_BYTES: usize = 500_000;

/// 已读回的实际文献及用户选中标识到规范标识的映射。
pub struct CatalogSelection {
    /// 已存在且去重的题录。
    pub works: Vec<ResearchWork>,
    /// 请求 ID 和存活 ID。
    pub resolved: Vec<(String, String)>,
    /// 不存在的请求 ID。
    pub missing: Vec<String>,
}

impl CatalogReader {
    /// 按明确 ID 读取书目字段，不读取正文、向量或其他数据库。
    pub fn selection(&self, ids: &[String]) -> Result<CatalogSelection, ResearchError> {
        if ids.is_empty() || ids.len() > MAX_EXPORT_IDS || ids.iter().any(|id| id.trim().is_empty() || id == "*" || id.len() > 256) {
            return Err(invalid("须明确选择 1–100 个有效 work ID，禁止通配导出"));
        }
        let tx = self.conn.unchecked_transaction()?;
        let mut seen = BTreeSet::new();
        let mut requested = BTreeSet::new();
        let mut result = CatalogSelection { works: Vec::new(), resolved: Vec::new(), missing: Vec::new() };
        let mut size = 0;
        for raw in ids {
            self.check()?;
            if !requested.insert(raw) { continue; }
            let id = resolve_redirect(&tx, raw)?;
            if let Some(work) = read_work(&tx, &id)? {
                if seen.insert(id.clone()) {
                    size += serde_json::to_vec(&work)?.len();
                    if size > MAX_METADATA_BYTES { return Err(invalid("选中文献题录超过导出预算，请分批导出")); }
                    result.works.push(work);
                }
                result.resolved.push((raw.clone(), id));
            } else { result.missing.push(raw.clone()); }
        }
        tx.commit()?;
        Ok(result)
    }
}

/// 按编号读取选中文献书目字段和作者。
fn read_work(conn: &Connection, id: &str) -> Result<Option<ResearchWork>, ResearchError> {
    let record = conn.query_row("SELECT id,doi,title,year,pubdate,type,source_id,source_name,abstract,page_url,lang,cited_by,is_oa,oa_url,authors_json FROM works WHERE id=?1", [id], |r| {
        Ok((ResearchWork {
            id: r.get(0)?, doi: r.get::<_,Option<String>>(1)?.unwrap_or_default(), title: r.get(2)?, year: r.get(3)?,
            pubdate: r.get::<_,Option<String>>(4)?.unwrap_or_default(), work_type: r.get::<_,Option<String>>(5)?.unwrap_or_default(),
            source_id: r.get::<_,Option<String>>(6)?.unwrap_or_default(), source_name: r.get::<_,Option<String>>(7)?.unwrap_or_default(),
            abstract_text: r.get::<_,Option<String>>(8)?.unwrap_or_default(), page_url: r.get::<_,Option<String>>(9)?.unwrap_or_default(),
            lang: r.get::<_,Option<String>>(10)?.unwrap_or_default(), cited_by: r.get::<_,Option<i64>>(11)?.unwrap_or_default(),
            is_oa: r.get::<_,Option<i64>>(12)?.unwrap_or_default() == 1, oa_url: r.get::<_,Option<String>>(13)?.unwrap_or_default(),
            ..Default::default()
        }, r.get::<_,Option<String>>(14)?.unwrap_or_else(|| "[]".into())))
    }).optional()?;
    record.map(|(mut work, authors)| {
        work.authors = serde_json::from_str(&authors)?;
        Ok(work)
    }).transpose()
}

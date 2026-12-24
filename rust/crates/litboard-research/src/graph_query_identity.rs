//! 仅索引当前调研库的身份、别名和计数，避免逐条引用执行 SQL。

use super::{CancelToken, Connection, ResearchError, check};
use crate::normalize::{normalize_doi, normalize_ext_value, openalex_work_id};
use std::collections::HashMap;

pub(super) struct GraphIdentity {
    live: HashMap<String, i64>,
    aliases: HashMap<String, HashMap<String, String>>,
    redirects: HashMap<String, String>,
}

impl GraphIdentity {
    /// 从同一快照建立图身份索引。
    pub(super) fn load(conn: &Connection, cancel: &CancelToken) -> Result<Self, ResearchError> {
        let mut identity = Self {
            live: HashMap::new(),
            aliases: HashMap::new(),
            redirects: HashMap::new(),
        };
        identity.load_works(conn, cancel)?;
        identity.load_aliases(conn, cancel)?;
        let mut stmt = conn.prepare("SELECT old_id,new_id FROM merge_log")?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            check(cancel)?;
            identity.redirects.insert(row.get(0)?, row.get(1)?);
        }
        Ok(identity)
    }

    /// 读取存活文献和直接 DOI 索引。
    fn load_works(&mut self, conn: &Connection, cancel: &CancelToken) -> Result<(), ResearchError> {
        let mut stmt = conn.prepare("SELECT id,cited_by,doi FROM works")?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            check(cancel)?;
            let id: String = row.get(0)?;
            let doi = normalize_doi(&row.get::<_, Option<String>>(2)?.unwrap_or_default());
            self.live.insert(
                id.clone(),
                row.get::<_, Option<i64>>(1)?.unwrap_or_default(),
            );
            if !doi.is_empty() {
                self.aliases
                    .entry("doi".into())
                    .or_default()
                    .insert(doi, id);
            }
        }
        Ok(())
    }

    /// 索引外部身份别名。
    fn load_aliases(
        &mut self,
        conn: &Connection,
        cancel: &CancelToken,
    ) -> Result<(), ResearchError> {
        let mut stmt = conn.prepare("SELECT kind,value,work_id FROM ext_ids")?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            check(cancel)?;
            let kind: String = row.get(0)?;
            let value: String = row.get(1)?;
            self.aliases
                .entry(kind)
                .or_default()
                .insert(value, row.get(2)?);
        }
        Ok(())
    }

    /// 直接 ID、重定向、OpenAlex/DOI 及明确类型的外部别名均只指向存活记录。
    pub(super) fn resolve(&self, raw: &str) -> Option<&str> {
        let raw = raw.trim();
        if let Some(id) = self.live_id(raw) {
            return Some(id);
        }
        let oa = normalized_openalex(raw);
        if !oa.is_empty()
            && let Some(id) = self.live_id(&oa).or_else(|| self.alias("openalex", &oa))
        {
            return Some(id);
        }
        let doi = normalize_doi(raw);
        if !doi.is_empty()
            && let Some(id) = self.alias("doi", &doi)
        {
            return Some(id);
        }
        if let Some((kind, value)) = raw.split_once(':')
            && self.aliases.contains_key(&kind.to_ascii_lowercase())
        {
            let kind = kind.to_ascii_lowercase();
            if let Some(id) = self.alias(&kind, &normalize_ext_value(&kind, value)) {
                return Some(id);
            }
        }
        self.alias("url", raw)
    }

    /// 查找指定类型的别名并跟随重定向。
    fn alias(&self, kind: &str, value: &str) -> Option<&str> {
        let id = self.aliases.get(kind)?.get(value)?;
        self.live_id(id)
    }

    /// 最多跟随八跳并确认目标仍存活。
    fn live_id(&self, id: &str) -> Option<&str> {
        let mut current = id;
        for _ in 0..8 {
            let Some(next) = self.redirects.get(current) else {
                break;
            };
            if next == current {
                break;
            }
            current = next;
        }
        self.live.get_key_value(current).map(|(id, _)| id.as_str())
    }

    /// 检查规范 ID 是否在当前库内。
    pub(super) fn contains(&self, id: &str) -> bool {
        self.live.contains_key(id)
    }

    /// 按全球被引降序和 ID 次序去重排名。
    pub(super) fn rank_ids(&self, ids: impl IntoIterator<Item = String>) -> Vec<String> {
        let mut ids: Vec<_> = ids.into_iter().collect();
        ids.sort_by(|a, b| {
            self.live
                .get(b)
                .cmp(&self.live.get(a))
                .then_with(|| a.cmp(b))
        });
        ids.dedup();
        ids
    }
}

/// 统一 OpenAlex API 路径与标准作品号。
fn normalized_openalex(raw: &str) -> String {
    let raw = raw
        .strip_prefix("https://api.openalex.org/works/")
        .unwrap_or(raw);
    openalex_work_id(raw)
}

/// 库外边只用于去重计数，规范 OpenAlex/DOI 长短形式。
pub(super) fn external_key(raw: &str) -> String {
    let oa = normalized_openalex(raw);
    if !oa.is_empty() {
        return oa;
    }
    let doi = normalize_doi(raw);
    if !doi.is_empty() {
        return doi;
    }
    raw.trim().to_owned()
}

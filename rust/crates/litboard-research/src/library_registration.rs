//! 在同一事务内按索引查重，仅登记缺失的正式库题录，保留已有调研成果。

use super::{ResearchDb, ResearchError, ResearchWork};
use crate::{AuthorEntry, EvidenceProviders, normalize_doi, normalize_title_key, openalex_work_id};
use crate::db_ops::{insert_fts, now_ms, save_aliases_and_provenance};
use crate::db_write::exec_upsert_row;
use litboard_protocol::PaperSnapshot;
use rusqlite::{Connection, TransactionBehavior, params};

/// 本批登记结果。回收站与无内容条目不参与。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Registration {
    /// 新增文献数。
    pub added: usize,
    /// 已存在而跳过的文献数。
    pub known: usize,
}

impl ResearchDb {
    /// 先检查主键和 DOI，启动巡检无需反序列化已登记的大文献。
    pub fn missing_local_ids(&self, keys: &[(String,String)]) -> Result<Vec<String>, ResearchError> {
        let mut stmt = self.works.prepare_cached(
            "SELECT 1 FROM works WHERE id=?1
             UNION ALL SELECT 1 FROM works WHERE ?2<>'' AND doi=?2
             UNION ALL SELECT 1 FROM ext_ids WHERE ?2<>'' AND kind='doi' AND value=?2 LIMIT 1"
        )?;
        let mut missing = Vec::new();
        for (id, raw) in keys {
            if !stmt.exists(params![format!("local:{id}"), normalize_doi(raw)])? { missing.push(id.clone()); }
        }
        Ok(missing)
    }

    /// 用提交后的快照补缺，永不覆盖调研库已有条目。
    pub fn register_missing(&mut self, papers: &[PaperSnapshot]) -> Result<Registration, ResearchError> {
        self.register_if_current(papers, ||true)?.ok_or_else(||ResearchError::InvalidInput("登记已取消".into()))
    }

    /// 获取写锁后及提交前各核验一次，外部变更使本批回滚。
    pub fn register_if_current(&mut self,papers:&[PaperSnapshot], current:impl Fn()->bool)
        ->Result<Option<Registration>,ResearchError> {
        let mut result = Registration::default();
        if papers.is_empty() { return Ok(Some(result)); }
        let tx = self.works.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if !current() {return Ok(None);}
        for paper in papers.iter().filter(|p| p.deleted_at.is_none()) {
            let oa = openalex_work_id(&paper.openalex_id);
            let doi = normalize_doi(&paper.doi);
            if paper.title.trim().is_empty() && oa.is_empty() && doi.is_empty() { continue; }
            let local = format!("local:{}", paper.id.as_str());
            if exists(&tx, &local, paper, &oa, &doi)? {
                result.known += 1;
                continue;
            }
            let id = if oa.is_empty() { local } else { oa };
            let work = project(paper, id, doi);
            exec_upsert_row(&tx, &work.id, &work)?;
            save_aliases_and_provenance(&tx, &work.id, &work, now_ms(), true, false)?;
            insert_fts(&tx, &work.id)?;
            result.added += 1;
        }
        if !current() {return Ok(None);}
        tx.commit()?;
        Ok(Some(result))
    }
}

/// 主键及外部标识走等值索引，避免拉取整行和正文。
fn exists(db: &Connection, local: &str, p: &PaperSnapshot, oa: &str, doi: &str) -> rusqlite::Result<bool> {
    let mut ids = db.prepare_cached(
        "SELECT 1 FROM works WHERE id=?1 UNION ALL SELECT 1 FROM merge_log WHERE old_id=?1 LIMIT 1"
    )?;
    if ids.exists([local])? || matched_alias(db,local,p,oa,doi)? {return Ok(true);}
    if !doi.is_empty() && db.prepare_cached(
        "SELECT 1 FROM works WHERE doi=?1 UNION ALL SELECT 1 FROM ext_ids WHERE kind='doi' AND value=?1 LIMIT 1"
    )?.exists([doi])? { return Ok(true); }
    if !oa.is_empty() && (ids.exists([oa])? || db.prepare_cached(
        "SELECT 1 FROM ext_ids WHERE kind='openalex' AND value=?1"
    )?.exists([oa])?) { return Ok(true); }
    for raw in &p.research_ids {
        if !raw.is_empty() && ids.exists([raw])? { return Ok(true); }
    }
    let Some(owner) = same_title(db, p, oa, doi)? else {return Ok(false)};
    // 只登记本地主键别名，后续同名论文出现也不重写已认领的题录。
    db.prepare_cached("INSERT INTO ext_ids(work_id,kind,value) VALUES(?1,'litboard',?2)
         ON CONFLICT(kind,value) DO UPDATE SET work_id=excluded.work_id")?.execute(params![owner,local])?;
    Ok(true)
}

/// 只认领唯一且无冲突的同题文献。
fn same_title(db:&Connection, p:&PaperSnapshot, oa:&str, doi:&str) -> rusqlite::Result<Option<String>> {
    let title = normalize_title_key(&p.title);
    if title.chars().count() < 8 { return Ok(None); }
    let mut stmt = db.prepare_cached("SELECT id,doi,year,authors_json FROM works WHERE title_norm=?1 LIMIT 2")?;
    let mut found = stmt.query(params![title])?;
    let Some(row) = found.next()? else { return Ok(None); };
    let owner = compatible(row,p,oa,doi)?;
    Ok(if found.next()?.is_some() {None} else {owner})
}

/// 历史题名关联必须仍符合当前身份，旧库恢复可复用主键。
fn matched_alias(db:&Connection, local:&str,p:&PaperSnapshot,oa:&str,doi:&str)->rusqlite::Result<bool> {
    let mut stmt=db.prepare_cached(
        "SELECT w.id,w.doi,w.year,w.authors_json,w.title_norm FROM ext_ids e JOIN works w ON w.id=e.work_id
         WHERE e.kind='litboard' AND e.value=?1")?;
    let mut rows=stmt.query([local])?;
    let Some(row)=rows.next()? else {return Ok(false)};
    if row.get::<_,String>(4)?==normalize_title_key(&p.title) && compatible(row,p,oa,doi)?.is_some() {
        return Ok(true);
    }
    drop(rows);
    db.execute("DELETE FROM ext_ids WHERE kind='litboard' AND value=?1",[local])?;
    Ok(false)
}

/// 强标识、年份和已知作者中的任何冲突均否决回退。
fn compatible(row:&rusqlite::Row<'_>,p:&PaperSnapshot,oa:&str,doi:&str) -> rusqlite::Result<Option<String>> {
    let id = row.get::<_,String>(0)?;
    let existing_oa = openalex_work_id(&id);
    let stored = row.get::<_, Option<String>>(1)?.unwrap_or_default();
    let year = row.get::<_, Option<i64>>(2)?;
    let names = row.get::<_, Option<String>>(3)?.unwrap_or_default();
    if (!oa.is_empty() && !existing_oa.is_empty() && oa != existing_oa)
        || (!doi.is_empty() && !stored.is_empty() && doi != stored)
        || year.zip(p.year).is_some_and(|(a,b)| a != b)
        || !authors_agree(&names,&p.authors,year.is_some() && p.year.is_some())
    { return Ok(None); }
    Ok(Some(id))
}

/// 忽略姓与名的排列，不把不同作者合成一条。
fn authors_agree(json:&str, incoming:&[String], same_year:bool)->bool {
    let Ok(stored)=serde_json::from_str::<Vec<AuthorEntry>>(json) else {return false};
    let (Some(first),Some(next))=(stored.first(),incoming.first()) else {return same_year};
    let key=|raw:&str| {
        let normalized=normalize_title_key(raw);
        let mut parts:Vec<_>=normalized.split_whitespace().collect();
        parts.sort_unstable();
        parts.join(" ")
    };
    let signature=key(&first.name);
    !signature.is_empty() && signature==key(next)
}

/// 仅提取书目信息，不带文件路径、用户笔记或批注。
fn project(p: &PaperSnapshot, id: String, doi: String) -> ResearchWork {
    let public_link = |url: &str| {
        if url.starts_with("https://") || url.starts_with("http://") { url.to_owned() } else { String::new() }
    };
    let oa_url = public_link(&p.oa_url);
    ResearchWork {
        id, doi, title: p.title.clone(), year: p.year.and_then(|v| v.try_into().ok()),
        source_name: p.venue.clone(), pubdate: p.date.clone(), work_type: p.entry_type.clone(),
        issns: p.issn.split([',', ';', ' ']).filter(|v| !v.is_empty()).map(String::from).collect(),
        abstract_text: p.abstract_text.clone(), cited_by: p.citations.unwrap_or_default(),
        authors: p.authors.iter().map(|name| AuthorEntry { name: name.clone(), orcid: None }).collect(),
        page_url: public_link(&p.url), is_oa: !oa_url.is_empty(), oa_url, lang: p.language.clone(),
        evidence_providers: EvidenceProviders {
            abstract_provider: (!p.abstract_text.trim().is_empty()).then(|| "library".into()),
            ..Default::default()
        },
        ..Default::default()
    }
}

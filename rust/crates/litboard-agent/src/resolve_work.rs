//! 用 DOI、OpenAlex ID 或唯一精确题名读取调研文献；未命中时才走指定来源。

use crate::AgentError;
use litboard_net::CancelToken;
use litboard_protocol::WorkspaceSnapshot;
use litboard_research::{
    LiveDiscoveryClient, ResearchDb, ResearchError, ResearchWork, SharedResearchDb, normalize_doi, openalex_work_id,
};
use serde_json::{Value, json};

/// 同组候选只扫描一次正式库。
pub(super) struct LibraryKeys {
    ids: std::collections::HashSet<String>,
    dois: std::collections::HashSet<String>,
}

impl LibraryKeys {
    /// 采集活动条目的本地与外部身份。
    pub(super) fn new(ws: &WorkspaceSnapshot) -> Self {
        let mut keys = Self { ids: Default::default(), dois: Default::default() };
        for p in ws.papers.iter().filter(|p| p.deleted_at.is_none()) {
            keys.ids.insert(format!("local:{}", p.id.as_str()));
            keys.ids.extend(p.research_ids.iter().filter(|s| !s.is_empty()).cloned());
            let id = openalex_work_id(&p.openalex_id);
            if !id.is_empty() { keys.ids.insert(id); }
            let doi = normalize_doi(&p.doi);
            if !doi.is_empty() { keys.dois.insert(doi); }
        }
        keys
    }

    /// 题名不参与正式库身份判断。
    pub(super) fn contains(&self, w: &ResearchWork) -> bool {
        self.ids.contains(&w.id) || self.dois.contains(&normalize_doi(&w.doi))
            || w.extra_ids.iter().any(|x| matches!(x.kind.as_str(),"openalex"|"litboard") && self.ids.contains(&x.value))
    }
}

/// 正式库收藏状态只认可靠外部标识。
pub(super) fn in_library(ws: &WorkspaceSnapshot, work: &ResearchWork) -> bool {
    let doi = normalize_doi(&work.doi);
    ws.papers.iter().filter(|p| p.deleted_at.is_none()).any(|p| {
        work.id.strip_prefix("local:") == Some(p.id.as_str())
            || work.extra_ids.iter().any(|x| x.kind=="litboard" && x.value.strip_prefix("local:")==Some(p.id.as_str()))
            || (!p.openalex_id.is_empty() && openalex_work_id(&p.openalex_id) == work.id)
            || p.research_ids.contains(&work.id) || (!doi.is_empty() && normalize_doi(&p.doi) == doi)
    })
}

/// 命中本地标识或题名时不消耗网络配额。
fn local(db: &ResearchDb, raw: &str) -> Result<Option<ResearchWork>, ResearchError> {
    let doi = normalize_doi(raw);
    let oa = openalex_work_id(raw);
    let id = if !doi.is_empty() {
        db.find_by_ext_id("doi", &doi)?
    } else if !oa.is_empty() {
        db.find_by_ext_id("openalex", &oa)?.or(Some(oa))
    } else {
        if let Some(found) = db.get_works(&[raw.to_owned()])?.pop() { return Ok(Some(found)); }
        return db.exact_title(raw);
    };
    match id {
        Some(id) => Ok(db.get_works(&[id])?.pop()),
        None => Ok(None),
    }
}

/// 拒绝把无效链接、内部编号或路径当成标题发送。
fn allowed_remote(query: &str) -> bool {
    if !normalize_doi(query).is_empty() || !openalex_work_id(query).is_empty() { return true; }
    !query.starts_with(['/', '\\']) && !query.contains(['\\', '@']) && !query.contains(":/")
        && !query.starts_with("local:") && !query.starts_with("10.")
        && !query.to_ascii_lowercase().ends_with(".pdf")
}

/// 接受明确标识并返回真实提交后可再次读取的 ID。
pub(crate) fn resolve(disc: &LiveDiscoveryClient, db: &SharedResearchDb, ws: &WorkspaceSnapshot,
    args: &Value, cancel: &CancelToken) -> Result<Value, AgentError> {
    let raw = args["query"].as_str().unwrap_or("").trim();
    if raw.is_empty() || raw.chars().count() > 500 || raw.chars().any(char::is_control) {
        return Err(AgentError::InvalidInput("需要提供有效 DOI、OpenAlex ID 或精确题名".into()));
    }
    cancel.check()?;
    let cached = db.with_db(|d| local(d, raw)).map_err(|e| AgentError::InvalidInput(e.to_string()))?;
    if let Some(row) = cached { return Ok(details(&row, "local", ws)); }
    if !allowed_remote(raw) { return Err(AgentError::InvalidInput("无法解析该文献标识".into())); }
    let result = disc.resolve_work(raw, cancel);
    cancel.check()?;
    let Some(row) = result.map_err(|e| AgentError::UpstreamError(e.to_string()))? else {
        return Ok(json!({"ok":false,"found":false,"note":"未找到精确匹配，请检查标识或使用 search_papers"}));
    };
    let source = if openalex_work_id(&row.id).is_empty() { "crossref" } else { "openalex" };
    let saved = save_exact(db, row)?;
    Ok(details(&saved, source, ws))
}

/// 提交精确结果并回读存活身份。
fn save_exact(db: &SharedResearchDb, mut row: ResearchWork) -> Result<ResearchWork, AgentError> {
    if row.id.is_empty() { row.id = litboard_research::normalize::generate_local_id(); }
    let work = db.with_db_mut(|d| {
        let result = d.upsert_works(std::slice::from_ref(&row))?;
        let id = result.redirects.get(&row.id).unwrap_or(&row.id);
        d.get_works(std::slice::from_ref(id))
    }).map_err(|e| AgentError::PersistenceFailed(e.to_string()))?;
    work.into_iter().next().ok_or_else(|| AgentError::PersistenceFailed("写入后无法回读题录".into()))
}

/// 限量返回题录、来源和可读正文状态。
fn details(work: &ResearchWork, source: &str, ws: &WorkspaceSnapshot) -> Value {
    let mut item = super::work_detail::details(work);
    item["ok"] = json!(true);
    item["found"] = json!(true);
    item["origin"] = json!(source);
    item["venue"] = std::mem::replace(&mut item["source"],json!(source));
    item["inLibrary"] = json!(in_library(ws, work));
    item["inResearch"] = json!(true);
    item["references"] = item.as_object_mut().expect("detail object").remove("refs").unwrap_or(json!([]));
    item["referencesTotal"] = json!(work.refs.len());
    item
}

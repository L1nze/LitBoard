//! 补充调研工具：精读摘要（`summarize_paper`）、实体补全、Scopus、TinyFish 学术网页检索与 PDF 页渲染。

#[path = "research_text_fetch.rs"]
pub(crate) mod research_text_fetch;
#[path = "pdf_vision.rs"]
pub(crate) mod pdf_vision;

use crate::error::AgentError;
use crate::local_tools::paper_read;
use crate::research_tools::ResearchToolDeps;
use crate::research_tools_ops::exec_search_papers;
use crate::tools::ToolRegistry;
use litboard_net::{CancelToken, HostWhitelist, HttpClient, HttpRequest};
use litboard_protocol::WorkspaceSnapshot;
use litboard_research::{
    LiveDiscoveryClient, SharedResearchDb, normalize_web_search_response,
    webfetch::check_academic_url, work_from_web_item,
};
use serde_json::{Value, json};
use std::sync::Arc;

/// TinyFish 学术网页检索显式开关与端点配置。
#[derive(Debug, Clone)]
pub struct WebSearchConfig {
    /// 是否由用户显式启用联网网页检索。
    pub enabled: bool,
    /// TinyFish API Key。
    pub api_key: String,
    /// TinyFish 检索端点（可覆写为本机回环地址供测试）。
    pub base_url: String,
}

impl WebSearchConfig {
    /// 从环境变量读取默认网页检索配置（默认关闭，需显式启用并配 Key）。
    pub fn from_env() -> Self {
        let enabled = matches!(
            std::env::var("LITBOARD_WEB_SEARCH_ENABLED").unwrap_or_default().trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "yes"
        );
        let api_key = std::env::var("LITBOARD_TINYFISH_API_KEY")
            .or_else(|_| std::env::var("TINYFISH_API_KEY"))
            .unwrap_or_default();
        let base_url = std::env::var("LITBOARD_TINYFISH_BASE_URL")
            .unwrap_or_else(|_| "https://agent.tinyfish.ai/v1/search".into());
        Self { enabled, api_key, base_url }
    }
}

/// 将 6 类补充工具全部注册到 `ToolRegistry`。
pub(crate) fn register_extra_research_tools(reg: &mut ToolRegistry, deps: &ResearchToolDeps) {
    let (ws1, ft1, db1, cancel1) = (Arc::clone(&deps.workspace), deps.fulltext.clone(), Arc::clone(&deps.research_db), deps.cancel.clone());
    let disc = deps.discovery.clone();
    reg.register_retrieval("summarize_paper", "读取已登记附件或已存调研正文；显式审批后可获取缺失正文", false, disc.pdf_fetch_enabled(), move |args, _| {
        paper_read::summarize(&ws1, ft1.as_deref(), &db1, &disc, args, &cancel1)
    });
    let (d1, c1) = (deps.discovery.clone(), deps.cancel.clone());
    reg.register_read_tool("autocomplete_entity", "补全 OpenAlex 作者/机构/期刊/概念实体", true, false, move |args, _| {
        exec_autocomplete_entity(&d1, args, &c1)
    });
    let ws2 = deps.workspace.clone();
    let (d2, db2, c2) = (deps.discovery.clone(), Arc::clone(&deps.research_db), deps.cancel.clone());
    reg.register_read_tool("search_scopus", "使用 Elsevier API Key 检索 Scopus 并入调研库", true, false, move |args, _| {
        exec_search_scopus(&d2, &db2, &ws2, args, &c2)
    });
    let (http, db3, cfg, c3) = (Arc::clone(&deps.http), Arc::clone(&deps.research_db), deps.web_search.clone(), deps.cancel.clone());
    reg.register_read_tool("web_search", "经学术白名单与开关守卫的 TinyFish 学术网页检索", true, false, move |args, _| {
        exec_web_search(http.as_ref(), &db3, &cfg, args, &c3)
    });
    pdf_vision::register(reg, Arc::clone(&deps.workspace));
    if let Some(store) = deps.session_store.clone() { pdf_vision::register_session(reg, store); }
}

/// 自动补全 OpenAlex 实体及其旧字段。
pub(crate) fn exec_autocomplete_entity(disc: &LiveDiscoveryClient, args: &Value, cancel: &CancelToken) -> Result<Value, AgentError> {
    let entity_type = args.get("entity_type").or_else(|| args.get("entityType")).or_else(|| args.get("entity"))
        .or_else(|| args.get("type")).filter(|v| !v.is_null()).map(|v| v.as_str()
            .ok_or_else(|| AgentError::InvalidInput("实体类型必须为文本".into()))).transpose()?.unwrap_or("authors");
    let query = args.get("query").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
        .ok_or_else(|| AgentError::InvalidInput("缺少必填参数 query".into()))?;
    let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(8).clamp(1, 20) as usize;
    let items = disc.autocomplete_entity(entity_type, query, limit, cancel)
        .map_err(|e| AgentError::UpstreamError(e.to_string()))?;
    let results = items.iter().map(|item| {
        let mut value = json!(item);
        value["name"] = json!(item.display_name);
        value["citedBy"] = json!(item.cited_by_count);
        value
    }).collect::<Vec<_>>();
    Ok(json!({ "entity":entity_type,"entityType":entity_type,"query":query,"count":results.len(),"results":results }))
}

/// 通过 Elsevier API Key 检索 Scopus 并写入 `ResearchDb`；未配 Key 返回清晰配置指引。
fn exec_search_scopus(disc: &LiveDiscoveryClient, db: &SharedResearchDb, ws: &WorkspaceSnapshot, args: &Value, cancel: &CancelToken) -> Result<Value, AgentError> {
    let query = args.get("query").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
        .ok_or_else(|| AgentError::InvalidInput("缺少必填参数 query".into()))?;
    if disc.scopus_api_key().trim().is_empty() {
        return Ok(json!({
            "configured": false, "query": query, "works": [],
            "message": "尚未配置 Elsevier / Scopus API Key，请在设置或环境变量 LITBOARD_ELSEVIER_API_KEY 中填入有效密钥后重试。"
        }));
    }
    let mut fixed = args.clone();
    fixed["sources"] = json!(["scopus"]);
    if fixed.get("yearFrom").is_none() {fixed["yearFrom"]=json!(0);}
    if fixed.get("limit").is_none() {fixed["limit"]=json!(10);}
    let mut output = exec_search_papers(disc, db, ws, &fixed, &[], cancel)?;
    output["configured"] = json!(true);
    Ok(output)
}

/// 经显式启用开关 + TinyFish Key + 学术域白名单守卫的网页学术检索。
fn exec_web_search(http: &dyn HttpClient, db: &SharedResearchDb, cfg: &WebSearchConfig, args: &Value, cancel: &CancelToken) -> Result<Value, AgentError> {
    let query = args.get("query").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
        .ok_or_else(|| AgentError::InvalidInput("缺少必填参数 query".into()))?;
    if !cfg.enabled || cfg.api_key.trim().is_empty() {
        return Ok(json!({
            "enabled": cfg.enabled, "configured": !cfg.api_key.trim().is_empty(), "results": [],
            "message": "TinyFish 学术网页检索未启用或缺少 API Key（请显式开启 LITBOARD_WEB_SEARCH_ENABLED=1 并配置 TINYFISH_API_KEY）。"
        }));
    }
    let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(8).clamp(1, 15) as usize;
    let raw=web_search_response(http,cfg,query,limit,cancel)?;
    record_public_hits(db,query,raw,cancel)
}

/// 服务请求与公开结果的过滤分开执行。
fn web_search_response(http:&dyn HttpClient,cfg:&WebSearchConfig,query:&str,limit:usize,cancel:&CancelToken)
    ->Result<Value,AgentError> {
    let body = serde_json::to_string(&json!({ "query": query, "num_results": limit }))?;
    let mut req = HttpRequest::post_json(&cfg.base_url, body);
    req.headers.insert("X-API-Key".into(), cfg.api_key.trim().into());
    req.headers.insert("User-Agent".into(), "LitBoard-Rust/0.2".into());
    let resp = http.send(&req, cancel)?;
    if !resp.is_success() {
        return Err(AgentError::UpstreamError(format!("学术网页服务 HTTP {}",resp.status)));
    }
    Ok(serde_json::from_slice(&resp.body)?)
}

/// 校验公开链接后提交实际可用题录。
fn record_public_hits(db:&SharedResearchDb,query:&str,raw:Value,cancel:&CancelToken)->Result<Value,AgentError> {
    let wl = HostWhitelist::academic_defaults();
    let parsed = normalize_web_search_response(&raw);
    let (mut kept, mut works, mut blocked) = (Vec::new(), Vec::new(), 0usize);
    for item in parsed {
        if check_academic_url(&item.page_url, &wl).is_ok() {
            works.push(work_from_web_item(&item));
            kept.push(item);
        } else {
            blocked += 1;
        }
    }
    cancel.check()?;
    if !works.is_empty() {
        db.with_db_mut(|d| d.upsert_works(&works)).map_err(|e|AgentError::PersistenceFailed(e.to_string()))?;
    }
    Ok(json!({ "enabled": true, "query": query, "count": kept.len(), "filteredOut": blocked, "results": kept }))
}

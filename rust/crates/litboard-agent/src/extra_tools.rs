//! 补充调研工具：精读摘要（`summarize_paper`）、实体补全、Scopus、TinyFish 学术网页检索与 PDF 页渲染。

use crate::error::AgentError;
use crate::research_tools::ResearchToolDeps;
use crate::research_tools_ops::compact_work_json;
use crate::session_fs::resolve_safe_attachment_path;
use crate::session_store::SessionStore;
use crate::tools::ToolRegistry;
use base64::Engine;
use litboard_net::{CancelToken, HostWhitelist, HttpClient, HttpRequest};
use litboard_protocol::WorkspaceSnapshot;
use litboard_reader_core::ReaderDocument;
use litboard_reader_pdf::PdfDocument;
use litboard_research::{
    LiveDiscoveryClient, SharedResearchDb, normalize_web_search_response,
    webfetch::check_academic_url, work_from_web_item,
};
use litboard_search::SharedFulltextStore;
use serde_json::{Value, json};
use std::fs;
use std::path::Path;
use std::sync::Arc;

/// PDF 页面渲染像素上限（防止超大尺寸图撑爆内存与多模态上下文）。
const MAX_PDF_EDGE_PX: f64 = 1280.0;
const MAX_PDF_TOTAL_PIXELS: f64 = 1_638_400.0;
const MAX_RENDER_PAGES: usize = 4;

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
    let (ws1, ft1, db1) = (Arc::clone(&deps.workspace), deps.fulltext.clone(), Arc::clone(&deps.research_db));
    reg.register_read_tool("summarize_paper", "读取文献元数据、全文与批注供精读总结", false, false, move |args, _| {
        exec_summarize_paper(&ws1, ft1.as_deref(), &db1, args)
    });
    let (d1, c1) = (deps.discovery.clone(), deps.cancel.clone());
    reg.register_read_tool("autocomplete_entity", "补全 OpenAlex 作者/机构/期刊/概念实体", true, false, move |args, _| {
        exec_autocomplete_entity(&d1, args, &c1)
    });
    let (d2, db2, c2) = (deps.discovery.clone(), Arc::clone(&deps.research_db), deps.cancel.clone());
    reg.register_read_tool("search_scopus", "使用 Elsevier API Key 检索 Scopus 并入调研库", true, false, move |args, _| {
        exec_search_scopus(&d2, &db2, args, &c2)
    });
    let (http, db3, cfg, c3) = (Arc::clone(&deps.http), Arc::clone(&deps.research_db), deps.web_search.clone(), deps.cancel.clone());
    reg.register_read_tool("web_search", "经学术白名单与开关守卫的 TinyFish 学术网页检索", true, false, move |args, _| {
        exec_web_search(http.as_ref(), &db3, &cfg, args, &c3)
    });
    let (ws2, ss1) = (Arc::clone(&deps.workspace), deps.session_store.clone());
    reg.register_read_tool("render_pdf_pages", "将主库文献 PDF 指定页渲染为多模态 PNG", false, false, move |args, sid| {
        exec_render_paper_pdf(&ws2, ss1.as_ref(), sid, args)
    });
    let ss2 = deps.session_store.clone();
    reg.register_read_tool("render_session_pdf_pages", "将会话附件 PDF 指定页渲染为多模态 PNG", false, false, move |args, sid| {
        exec_render_session_pdf(ss2.as_ref(), sid, args)
    });
}

/// 聚合单篇文献的元数据、摘要、已索引全文（带字符上限）与批注，供模型生成精读总结。
fn exec_summarize_paper(ws: &WorkspaceSnapshot, ft: Option<&SharedFulltextStore>, db: &SharedResearchDb, args: &Value) -> Result<Value, AgentError> {
    let target = args.get("paperId").or_else(|| args.get("workId")).and_then(Value::as_str)
        .map(str::trim).filter(|s| !s.is_empty())
        .ok_or_else(|| AgentError::InvalidInput("缺少必填参数 paperId 或 workId".into()))?;
    let cap = args.get("maxChars").and_then(Value::as_u64).unwrap_or(6000).clamp(500, 16_000) as usize;
    if let Some(p) = ws.papers.iter().find(|p| p.deleted_at.is_none() && p.id.as_str() == target) {
        let (excerpt, total, truncated) = read_paper_excerpt(p, ft, cap);
        let anns: Vec<Value> = p.pdf_annotations.iter().take(30)
            .map(|a| json!({ "page": a.position.page_index.map(|i| i + 1), "kind": a.kind, "text": a.text, "comment": a.comment }))
            .collect();
        return Ok(json!({
            "source": "library", "paperId": p.id.as_str(), "title": p.title, "authors": p.authors,
            "year": p.year, "venue": p.venue, "doi": p.doi, "tags": p.tags,
            "abstract": p.abstract_text, "notes": p.notes, "annotations": anns,
            "fulltextExcerpt": excerpt, "charTotal": total, "truncated": truncated
        }));
    }
    let mut rows = db.with_db(|d| d.get_works(&[target.into()])).map_err(|e| AgentError::PersistenceFailed(e.to_string()))?;
    let w = rows.pop().ok_or_else(|| AgentError::NotFound(format!("未找到文献：{target}")))?;
    let win = db.with_db(|d| d.get_fulltext_window(&w.id, 0, cap)).ok().flatten();
    let excerpt = win.as_ref().map(|x| x.text.as_str()).unwrap_or("");
    let total = win.as_ref().map(|x| x.char_total).unwrap_or(0);
    Ok(json!({
        "source": "research", "workId": w.id, "title": w.title,
        "authors": w.authors.iter().map(|a| &a.name).collect::<Vec<_>>(),
        "year": w.year, "venue": w.source_name, "doi": w.doi, "abstract": w.abstract_text,
        "fulltextExcerpt": excerpt, "charTotal": total, "truncated": total > excerpt.chars().count()
    }))
}

/// 从主库全文存储按附件候选读取指定字符上限的精读摘录。
fn read_paper_excerpt(p: &litboard_protocol::PaperSnapshot, ft: Option<&SharedFulltextStore>, cap: usize) -> (String, usize, bool) {
    let Some(store) = ft else { return (String::new(), 0, false) };
    let mut cands: Vec<String> = p.attachments.iter().map(|a| a.id.as_str().to_string()).collect();
    cands.push(format!("att_{}", p.id.as_str()));
    cands.push(String::new());
    for att_id in cands {
        if let Ok(Some(rec)) = store.with_store(|st| st.get(p.id.as_str(), &att_id, true)) {
            let full = rec.pages.join("\n");
            let total = full.chars().count();
            return (full.chars().take(cap).collect(), total, total > cap);
        }
    }
    (String::new(), 0, false)
}

/// 调用 OpenAlex 自动补全作者 / 机构 / 期刊 / 概念实体 ID 与名称。
fn exec_autocomplete_entity(disc: &LiveDiscoveryClient, args: &Value, cancel: &CancelToken) -> Result<Value, AgentError> {
    let entity_type = args.get("entityType").or_else(|| args.get("type")).and_then(Value::as_str).unwrap_or("authors");
    let query = args.get("query").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
        .ok_or_else(|| AgentError::InvalidInput("缺少必填参数 query".into()))?;
    let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(8).clamp(1, 20) as usize;
    let items = disc.autocomplete_entity(entity_type, query, limit, cancel)
        .map_err(|e| AgentError::UpstreamError(e.to_string()))?;
    Ok(json!({ "entityType": entity_type, "query": query, "count": items.len(), "results": items }))
}

/// 通过 Elsevier API Key 检索 Scopus 并写入 `ResearchDb`；未配 Key 返回清晰配置指引。
fn exec_search_scopus(disc: &LiveDiscoveryClient, db: &SharedResearchDb, args: &Value, cancel: &CancelToken) -> Result<Value, AgentError> {
    let query = args.get("query").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
        .ok_or_else(|| AgentError::InvalidInput("缺少必填参数 query".into()))?;
    if disc.scopus_api_key().trim().is_empty() {
        return Ok(json!({
            "configured": false, "query": query, "works": [],
            "message": "尚未配置 Elsevier / Scopus API Key，请在设置或环境变量 LITBOARD_ELSEVIER_API_KEY 中填入有效密钥后重试。"
        }));
    }
    let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(10).clamp(1, 25) as usize;
    let y1 = args.get("yearFrom").and_then(Value::as_i64).map(|y| y as i32);
    let y2 = args.get("yearTo").and_then(Value::as_i64).map(|y| y as i32);
    let works = disc.search_scopus(query, limit, y1, y2, cancel).map_err(|e| AgentError::UpstreamError(e.to_string()))?;
    let _ = db.with_db_mut(|d| d.upsert_works(&works));
    let compact: Vec<Value> = works.iter().map(|w| compact_work_json(w, &[])).collect();
    Ok(json!({ "configured": true, "query": query, "count": compact.len(), "works": compact }))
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
    let body = serde_json::to_string(&json!({ "query": query, "num_results": limit }))?;
    let mut req = HttpRequest::post_json(&cfg.base_url, body);
    req.headers.insert("X-API-Key".into(), cfg.api_key.trim().into());
    req.headers.insert("User-Agent".into(), "LitBoard-Rust/0.2".into());
    let resp = http.send(&req, cancel)?;
    let raw: Value = serde_json::from_slice(&resp.body).unwrap_or_else(|_| json!({}));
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
    if !works.is_empty() { let _ = db.with_db_mut(|d| d.upsert_works(&works)); }
    Ok(json!({ "enabled": true, "query": query, "count": kept.len(), "filteredOut": blocked, "results": kept }))
}

/// 将主库文献关联的本地 PDF 指定 1 基页渲染为受像素限幅的 base64 PNG 图像块。
fn exec_render_paper_pdf(ws: &WorkspaceSnapshot, store: Option<&SessionStore>, session_id: &str, args: &Value) -> Result<Value, AgentError> {
    let pid = args.get("paperId").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
        .ok_or_else(|| AgentError::InvalidInput("缺少必填参数 paperId".into()))?;
    let paper = ws.papers.iter().find(|p| p.deleted_at.is_none() && p.id.as_str() == pid)
        .ok_or_else(|| AgentError::NotFound(format!("未找到主库文献：{pid}")))?;
    let pdf_path = paper.attachments.iter()
        .find(|a| a.kind.eq_ignore_ascii_case("pdf") || a.path.to_ascii_lowercase().ends_with(".pdf"))
        .map(|a| a.path.as_str())
        .or_else(|| (!paper.pdf_path.trim().is_empty()).then_some(paper.pdf_path.as_str()))
        .ok_or_else(|| AgentError::NotFound("该文献尚未关联本地 PDF 附件".into()))?;
    render_pdf_file_pages(Path::new(pdf_path), store, session_id, pid, args)
}

/// 将当前会话附件目录中的 PDF 指定 1 基页渲染为 base64 PNG 图像块（含路径穿越防护）。
fn exec_render_session_pdf(store: Option<&SessionStore>, session_id: &str, args: &Value) -> Result<Value, AgentError> {
    let ss = store.ok_or_else(|| AgentError::PersistenceFailed("会话存储未就绪".into()))?;
    let file = args.get("file").or_else(|| args.get("relPath")).or_else(|| args.get("name"))
        .and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
        .ok_or_else(|| AgentError::InvalidInput("缺少必填参数 file".into()))?;
    let entry = ss.find_entry(session_id)?;
    let abs = resolve_safe_attachment_path(&ss.sessions_root().join(&entry.dir), file)?;
    if !abs.is_file() {
        return Err(AgentError::NotFound(format!("会话 PDF 附件不存在：{file}")));
    }
    render_pdf_file_pages(&abs, Some(ss), session_id, file, args)
}

/// 共用 PDF 光栅化辅助：校验 `%PDF-`、按像素上限钳制倍率、产出 base64 图像块与可选会话附件引用。
fn render_pdf_file_pages(path: &Path, store: Option<&SessionStore>, session_id: &str, label: &str, args: &Value) -> Result<Value, AgentError> {
    let bytes = fs::read(path)?;
    if !bytes.starts_with(b"%PDF-") {
        return Err(AgentError::InvalidInput("目标文件不是有效的 PDF 文档".into()));
    }
    let doc = PdfDocument::open(&bytes).map_err(|e| AgentError::InvalidInput(format!("打开 PDF 失败：{e}")))?;
    let pages = parse_requested_pages(args);
    let req_scale = args.get("scale").and_then(Value::as_f64).unwrap_or(1.25).clamp(0.5, 2.0);
    let mut images = Vec::new();
    for page_num in pages {
        let safe_scale = compute_capped_scale(&doc, page_num, req_scale);
        match doc.export_page_png(page_num, safe_scale) {
            Ok(img) => {
                let att_ref = store.and_then(|ss| {
                    let name = format!("pdf_page_{}.png", img.page);
                    ss.save_attachment(session_id, &name, &img.png_bytes, "image/png", "PDF页面截图").ok().map(|a| a.rel_path)
                });
                let b64 = base64::engine::general_purpose::STANDARD.encode(&img.png_bytes);
                images.push(json!({
                    "page": img.page, "width": img.width, "height": img.height,
                    "mime": "image/png", "byteSize": img.png_bytes.len(),
                    "attachmentRef": att_ref, "base64": b64, "dataUrl": img.data_url
                }));
            }
            Err(err) => images.push(json!({ "page": page_num, "error": err.to_string() })),
        }
    }
    Ok(json!({ "source": label, "pageCount": doc.page_count(), "renderedCount": images.len(), "images": images }))
}

/// 解析 1 基页码数组（去重保序，最多 4 页，缺省渲染第 1 页）。
fn parse_requested_pages(args: &Value) -> Vec<usize> {
    let mut out = Vec::new();
    if let Some(arr) = args.get("pages").and_then(Value::as_array) {
        for p in arr.iter().filter_map(Value::as_u64).map(|v| v.max(1) as usize) {
            if !out.contains(&p) { out.push(p); }
            if out.len() >= MAX_RENDER_PAGES { break; }
        }
    } else if let Some(single) = args.get("page").and_then(Value::as_u64) {
        out.push(single.max(1) as usize);
    }
    if out.is_empty() { out.push(1); }
    out
}

/// 根据目标页尺寸与最大边/总像素预算自动收缩缩放倍率，防 OOM。
fn compute_capped_scale(doc: &PdfDocument, page_number: usize, req_scale: f64) -> f64 {
    let Ok(vp) = doc.viewport(page_number.saturating_sub(1), req_scale, 0) else {
        return req_scale.min(1.25);
    };
    let (w, h) = (vp.width.max(1.0), vp.height.max(1.0));
    let edge_factor = (MAX_PDF_EDGE_PX / w.max(h)).min(1.0);
    let area_factor = (MAX_PDF_TOTAL_PIXELS / (w * h)).sqrt().min(1.0);
    (req_scale * edge_factor.min(area_factor)).clamp(0.35, 2.0)
}

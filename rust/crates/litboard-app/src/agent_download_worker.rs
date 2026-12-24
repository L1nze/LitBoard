//! OA 下载在后台线程完成，经当前轮授权提交会话附件或显式指定的主库附件。
use crate::agent_commands::pdf_intake::VerifiedAgentPdf;
use crate::agent_commands::research_collection::resolve_agent_work;
use crate::state::AppState;
use litboard_agent::{DownloadedPdf, PermissionMode, download_tools::save_downloaded_pdf};
use litboard_net::{CancelToken, HttpClient};
use litboard_protocol::CommandEnvelope;
use litboard_research::{ResearchWork, SharedResearchDb, acquisition::{PdfAccess, acquire_pdf}, normalize_doi};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

#[cfg(test)]
#[path = "agent_download_worker_tests.rs"]
mod tests;

struct DownloadRequest {
    work: ResearchWork,
    title: String,
    paper_id: Option<String>,
    work_id: Option<String>,
}

struct DownloadItem {
    pdf: DownloadedPdf,
    request: DownloadRequest,
    source: String,
}

/// 独占暂存目录，取消或失败时自动删除临时文件。
pub(super) struct PreparedDownloads {
    dir: PathBuf,
    items: Vec<DownloadItem>,
    errors: Vec<Value>,
}

impl Drop for PreparedDownloads {
    /// 释放下载任务时清理独占暂存目录。
    fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.dir); }
}

impl PreparedDownloads {
    /// 创建独占的PDF下载暂存目录及结果容器。
    fn new() -> Result<Self, String> {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("litboard-agent-pdf-{}-{}-{seq}", std::process::id(), crate::actions_library::now_millis()));
        std::fs::create_dir(&dir).map_err(|e| e.to_string())?;
        Ok(Self { dir, items: Vec::new(), errors: Vec::new() })
    }

    /// 两种参数独立限幅；所有下载都使用本轮取消令牌。
    pub(super) fn prepare(command: &CommandEnvelope, db: Option<&SharedResearchDb>, client: &dyn HttpClient, access: &PdfAccess, cancel: &CancelToken, permission: impl Fn() -> PermissionMode, approved: bool) -> Result<Self, String> {
        let payload: Value = serde_json::from_str(command.payload.as_str()).map_err(|e| e.to_string())?;
        let args = download_args(&payload)?;
        let (items, legacy) = download_inputs(&args)?;
        let mut result = Self::new()?;
        for item in items {
            check_write_allowed(cancel, permission(), approved)?;
            match DownloadRequest::resolve(item, legacy, db).and_then(|req| result.download(req, client, access, cancel)) {
                Ok(pdf) => result.items.push(pdf),
                Err(error) => result.errors.push(failed_input(item, legacy, error)),
            }
        }
        check_write_allowed(cancel, permission(), approved)?;
        Ok(result)
    }

    /// 下载开放获取PDF并保存至暂存目录。
    fn download(&self, request: DownloadRequest, client: &dyn HttpClient, access: &PdfAccess, cancel: &CancelToken) -> Result<DownloadItem, String> {
        let acquired = acquire_pdf(client, &request.work, access, cancel).map_err(|e| e.to_string())?;
        let pdf = save_downloaded_pdf(&self.dir, &request.title, &acquired.bytes, cancel).map_err(|e| e.to_string())?;
        Ok(DownloadItem { pdf, request, source: acquired.source })
    }
}

impl DownloadRequest {
    /// workId 解析为存活身份及权威 OA 链接，拒绝伪造另一 URL 的绑定。
    fn resolve(item: &Value, legacy: bool, db: Option<&SharedResearchDb>) -> Result<Self, String> {
        if legacy {
            let id = item.as_str().filter(|s| !s.trim().is_empty()).ok_or("无效 workId")?;
            let work = resolve_agent_work(db, id.trim())?;
            return Ok(Self { title: work.title.clone(), paper_id: None, work_id: Some(work.id.clone()), work });
        }
        let url = item.get("url").and_then(Value::as_str).ok_or("缺少 PDF URL")?.trim().to_owned();
        let mut title = item.get("title").and_then(Value::as_str).ok_or("缺少 PDF 标题")?.to_owned();
        let paper_id = optional_id(item, "paperId")?;
        let work_id = optional_id(item, "workId")?;
        let (work, work_id) = match work_id {
            Some(id) => {
                let work = resolve_agent_work(db, &id)?;
                if work.oa_url != url { return Err("PDF URL 与已登记调研文献 OA 链接不一致".into()); }
                title = work.title.clone();
                let canonical = work.id.clone();
                (work, Some(canonical))
            }
            None => (ResearchWork { oa_url: url, title: title.clone(), ..Default::default() }, None),
        };
        Ok(Self { work, title, paper_id, work_id })
    }
}

/// LitMCP 名称仅适配参数，继续使用独立会话下载路径。
fn download_args(payload: &Value) -> Result<Value, String> {
    let args = payload.get("args").ok_or("缺少下载参数")?;
    if payload["tool"] != "download_pdf" { return Ok(args.clone()); }
    match args.get("save_to_project") {
        Some(Value::Bool(true)) => return Err("桌面端仅支持保存到当前会话，再按用户选择另行导出到项目目录".into()),
        Some(Value::Bool(false)) | None => {},
        _ => return Err("save_to_project 必须为布尔值".into()),
    }
    let ids = args.get("work_ids").and_then(Value::as_str).ok_or("缺少逗号分隔的 work_ids")?;
    let ids: Vec<&str> = ids.split(',').map(str::trim).filter(|v| !v.is_empty()).collect();
    Ok(json!({"workIds":ids}))
}

/// 校验两种下载输入的互斥关系及各自数量上限。
fn download_inputs(args: &Value) -> Result<(&[Value], bool), String> {
    let (items, legacy, limit) = match (args.get("workIds"), args.get("items")) {
        (Some(ids), None) => (ids, true, 20),
        (None, Some(items)) => (items, false, 5),
        _ => return Err("workIds 与 items 只能选择一种".into()),
    };
    let items = items.as_array().filter(|v| !v.is_empty() && v.len() <= limit).ok_or_else(|| format!("下载参数需包含 1–{limit} 项"))?;
    Ok((items, legacy))
}

/// 生成包含关联文献标识的单项下载失败回执。
fn failed_input(item: &Value, legacy: bool, error: String) -> Value {
    let work = if legacy { Some(item) } else { item.get("workId") };
    json!({"ok":false,"workId":work,"paperId":item.get("paperId"),"error":error})
}

/// 收紧后未显式批准的写指令必须停止。
pub(super) fn check_write_allowed(cancel: &CancelToken, mode: PermissionMode, approved: bool) -> Result<(), String> {
    cancel.check().map_err(|e| e.to_string())?;
    if mode != PermissionMode::Full && !approved { return Err("权限已收紧，此次写入需要用户批准".into()); }
    Ok(())
}

impl AppState {
    /// 下载默认登记会话附件；只有显式 paperId 才写正式库。
    pub(super) fn commit_agent_downloads(&mut self, session_id: &str, downloads: PreparedDownloads, cancel: &CancelToken, approved: bool) -> Result<Value, String> {
        check_write_allowed(cancel, self.permission_mode, approved)?;
        let mut results = downloads.errors.clone();
        for item in &downloads.items {
            let result = check_write_allowed(cancel, self.permission_mode, approved).and_then(|()| self.commit_agent_pdf(session_id, item, cancel));
            results.push(result.unwrap_or_else(|error| json!({"ok":false,"workId":item.request.work_id,"paperId":item.request.paper_id,"fileName":item.pdf.file_name,"error":error})));
        }
        let count = results.iter().filter(|r| r["ok"] == true || r["committed"] == true).count();
        let failed = results.iter().filter(|r| r["ok"] != true).count();
        Ok(json!({"ok":failed==0 && count>0,"count":count,"results":results,"summary":format!("已保存 {count} 份 OA PDF，失败或索引异常 {failed} 份")}))
    }

    /// 核验下载PDF后按指定文献或当前会话收纳。
    fn commit_agent_pdf(&mut self, session_id: &str, item: &DownloadItem, cancel: &CancelToken) -> Result<Value, String> {
        let pdf = VerifiedAgentPdf::read(&item.pdf.path)?;
        if let Some(id) = &item.request.paper_id {
            let paper = self.agent_paper(id)?;
            if let Some(work_id) = &item.request.work_id {
                let work = self.agent_research_work(work_id)?;
                let doi = normalize_doi(&work.doi);
                let paper_doi = normalize_doi(&paper.doi);
                if !doi.is_empty() && !paper_doi.is_empty() && doi != paper_doi { return Err("目标主库文献 DOI 与调研文献冲突".into()); }
            }
            let mut result = self.persist_agent_pdf(paper, &pdf, cancel)?;
            result["workId"] = json!(item.request.work_id);
            result["source"] = json!(item.source);
            return Ok(result);
        }
        cancel.check().map_err(|e| e.to_string())?;
        let work_id = item.request.work_id.as_deref().unwrap_or("");
        let att = self.agent_store.save_downloaded_pdf(session_id, &item.pdf.file_name, &pdf.bytes, work_id, &pdf.fingerprint).map_err(|e| e.to_string())?;
        let link = litboard_agent::file_tools::session_links::session_attachment_link(session_id, &att.rel_path);
        Ok(json!({"ok":true,"workId":item.request.work_id,"file":att.rel_path,"fileName":att.name,"attachmentId":att.id,"title":item.request.title,"size":att.size,"source":item.source,"link":link}))
    }
}

/// 读取可选标识参数，拒绝无效或空白字符串。
fn optional_id(item: &Value, key: &str) -> Result<Option<String>, String> {
    match item.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(id)) if !id.trim().is_empty() => Ok(Some(id.trim().to_owned())),
        _ => Err(format!("无效 {key}")),
    }
}

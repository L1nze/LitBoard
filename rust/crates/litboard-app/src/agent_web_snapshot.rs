//! 在宿主复核目标后登记学术网页快照和正文索引。
use crate::actions_library::now_millis;
use crate::pdf_direct_import::{build_attachment_snap, sha256_hex};
use crate::state::AppState;
use litboard_agent::file_tools::session_links::{checked_link_directory, checked_link_file, session_attachment_link};
use litboard_agent::file_tools::summary::managed_summary_dir;
use litboard_model::{AttachmentSnapshot, PaperSnapshot};
use litboard_net::{CancelToken, HostWhitelist};
use litboard_research::webfetch::check_academic_url;
use litboard_search::FulltextEntry;
use serde_json::{Value, json};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

impl AppState {
    /// 仅接受同一轮宿主生成的首块归档命令。
    pub(super) fn save_web_snapshot(&mut self, payload: &Value, session: &str, cancel: &CancelToken) -> Result<Value, String> {
        let mut receipt = payload["args"].clone();
        if payload["sessionId"] != session || payload["tool"] != "fetch_page" || receipt["offset"] != 0
            || receipt["ok"] != true || receipt["partial"] != false || session.is_empty() {
            return Err("网页归档命令身份或状态无效".into());
        }
        for key in ["url", "finalUrl"] {
            check_academic_url(receipt[key].as_str().ok_or("缺少来源")?, &HostWhitelist::academic_defaults())
                .map_err(|err| err.to_string())?;
        }
        let body = receipt.as_object_mut().and_then(|map| map.remove("body")).ok_or("缺少网页正文")?;
        let body = body.as_str().filter(|s| !s.trim().is_empty() && s.len() <= 2 * 1024 * 1024).ok_or("无效网页正文")?;
        let doc = self.agent_store.read(session).map_err(|e| e.to_string())?;
        if doc.id != session { return Err("会话身份已变更".into()); }
        cancel.check().map_err(|e| e.to_string())?;
        let title = receipt["title"].as_str().unwrap_or("网页正文").chars().take(80).collect::<String>();
        if let Some(id) = receipt["paperId"].as_str() {
            let paper = self.agent_paper(id)?;
            if receipt["paperTitle"] != paper.title || receipt["paperUpdatedAt"] != paper.updated_at {
                return Err("目标文献已变更，请重新抓取并确认".into());
            }
            self.archive_page(paper, &title, body, &mut receipt, cancel)?;
        } else if receipt["paperId"].is_null() {
            self.archive_session_page(session, &title, body, &mut receipt)?;
        } else { return Err("无效文献标识".into()); }
        let fields = receipt.as_object_mut().ok_or("无效网页回执")?;
        fields.remove("paperTitle");
        fields.remove("paperUpdatedAt");
        Ok(receipt)
    }

    /// 通过会话存储登记正文并返回精确附件链接。
    fn archive_session_page(&self, session: &str, title: &str, body: &str, receipt: &mut Value) -> Result<(), String> {
        let name = format!("web-snapshot-{}.md", litboard_agent::session_types::generate_session_id());
        let saved = self.agent_store.save_attachment(session, &name, body.as_bytes(), "text/markdown", title)
            .map_err(|e| e.to_string())?;
        receipt["file"] = json!(saved.rel_path);
        receipt["name"] = json!(saved.name);
        receipt["attachmentId"] = json!(saved.id);
        receipt["link"] = json!(session_attachment_link(session, &saved.rel_path));
        receipt["summary"] = json!(format!("已将「{title}」保存为会话附件"));
        Ok(())
    }

    /// 复核文献基线后独占创建快照，按正文去重。
    fn archive_page(&mut self, mut paper: PaperSnapshot, title: &str, body: &str, receipt: &mut Value, cancel: &CancelToken) -> Result<(), String> {
        let lib = self.library.as_ref().ok_or("正式库未打开")?;
        lib.verify_sync_base(lib.data_version().map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        let fingerprint = sha256_hex(body.as_bytes());
        let dir = self.settings_rt.config_dir.join(managed_summary_dir(paper.id.as_str()).map_err(|e| e.to_string())?);
        let existing = paper.attachments.iter().find(|a| a.kind == "snapshot" && a.fingerprint == fingerprint);
        let attachment = if let Some(att) = existing {
            verify_existing(&dir, att, body)?;
            att.clone()
        } else {
            let id = format!("att_{}", litboard_agent::session_types::generate_session_id());
            let target = dir.join(format!("{id}.snapshot"));
            let html = render_html(title, body, receipt["finalUrl"].as_str().unwrap_or_default());
            write_snapshot(&dir, &target, body, &html, cancel)?;
            let att = build_attachment_snap(id, "snapshot".into(), title.into(), target, &fingerprint, now_millis());
            paper.updated_at = att.added_at;
            paper.attachments.push(att.clone());
            self.persist_paper(paper.clone())?;
            att
        };
        self.index_snapshot(&paper, &attachment, body, receipt)
    }

    /// 等待真实全文索引结果，失败时如实报告已保存状态。
    fn index_snapshot(&mut self, paper: &PaperSnapshot, att: &AttachmentSnapshot, body: &str, receipt: &mut Value) -> Result<(), String> {
        if !self.agent_paper(paper.id.as_str())?.attachments.contains(att) { return Err("未能核验已保存快照".into()); }
        self.ensure_fulltext_loaded();
        let mut chars = body.chars();
        let mut pages = Vec::new();
        while !chars.as_str().is_empty() { pages.push(chars.by_ref().take(200_000).collect()); }
        let entry = FulltextEntry { paper_id: paper.id.to_string(), attachment_id: att.id.to_string(),
            method: "snapshot".into(), fingerprint: att.fingerprint.clone(), pages, updated_at: now_millis() };
        let indexed = self.fulltext.as_ref().ok_or_else(|| "全文索引不可用".to_owned())
            .and_then(|store| store.with_store(|s| {
                if let Some(meta) = s.entry_meta(&entry.paper_id, &entry.attachment_id).map_err(|err| err.to_string())? {
                    if meta.method != "snapshot" || meta.fingerprint != entry.fingerprint {
                        return Err("附件已有其他索引，请核对内容".into());
                    }
                    if meta.has_pages { return Ok(0); }
                }
                s.put(&entry).map_err(|err| err.to_string())
            }));
        let link = format!("litboard://open/item-file/{}/{}", paper.id, att.id);
        receipt["attachment"] = json!({"id":att.id,"kind":att.kind,"path":att.path,"fileName":att.file_name,"fingerprint":att.fingerprint});
        receipt["link"] = json!(litboard_platform::deep_link::parse_file_link(&link).map(|_| link));
        receipt["attachmentId"] = json!(att.id);
        receipt["committed"] = json!(true);
        receipt["indexed"] = json!(indexed.is_ok());
        receipt["ok"] = json!(indexed.is_ok());
        receipt["summary"] = json!(if indexed.is_ok() { "网页快照已保存并建立全文索引" } else { "快照已保存，全文索引失败" });
        if let Err(error) = indexed { receipt["error"] = json!(error); }
        self.rebuild_projection();
        Ok(())
    }
}

/// 复用前校验原附件归属、目录和正文内容。
fn verify_existing(dir: &Path, att: &AttachmentSnapshot, body: &str) -> Result<(), String> {
    let path = Path::new(&att.path);
    if path.parent() != Some(dir) { return Err("已有快照不属于该受管目录".into()); }
    let file = checked_link_file(&path.join("page.md")).map_err(|err| err.to_string())?;
    checked_link_file(&path.join("index.html")).map_err(|err| err.to_string())?;
    if fs::metadata(&file).map_err(|e| e.to_string())?.len() != body.len() as u64
        || fs::read(&file).map_err(|e| e.to_string())? != body.as_bytes() {
        return Err("已有快照与原正文不一致".into());
    }
    Ok(())
}

/// 逐层拒绝链接，按受管目录独占创建。
fn ensure_directory(dir: &Path) -> Result<PathBuf, String> {
    if !dir.is_absolute() { return Err("快照目录必须是本地绝对路径".into()); }
    if !dir.exists() {
        let parent = dir.parent().ok_or("缺少受管目录")?;
        ensure_directory(parent)?;
        fs::create_dir(dir).map_err(|err| err.to_string())?;
    }
    checked_link_directory(dir).map_err(|err| err.to_string())
}

/// 写入失败或取消只清理本次独占创建的文件。
fn write_snapshot(dir: &Path, target: &Path, body: &str, html: &str, cancel: &CancelToken) -> Result<(), String> {
    ensure_directory(dir)?;
    cancel.check().map_err(|e| e.to_string())?;
    fs::create_dir(target).map_err(|e| e.to_string())?;
    let mut created = Vec::new();
    let result = (|| {
        checked_link_directory(target).map_err(|e| e.to_string())?;
        for (name, content) in [("page.md", body), ("index.html", html)] {
            cancel.check().map_err(|e| e.to_string())?;
            let path = target.join(name);
            let mut file = fs::File::create_new(&path).map_err(|e| e.to_string())?;
            created.push(path);
            file.write_all(content.as_bytes()).and_then(|_| file.flush()).map_err(|e| e.to_string())?;
        }
        cancel.check().map_err(|e| e.to_string())
    })();
    if result.is_err() {
        for path in created { let _ = fs::remove_file(path); }
        let _ = fs::remove_dir(target);
    }
    result
}

/// 生成无脚本、无外部资源的静态网页。
fn render_html(title: &str, body: &str, source: &str) -> String {
    let escape = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
        .replace('"', "&quot;").replace('\'', "&#39;");
    format!(concat!("<!DOCTYPE html><html><head><meta charset=\"utf-8\">",
        "<meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; base-uri 'none'; form-action 'none'\">",
        "<title>{}</title></head><body><h1>{}</h1><p>{}</p><pre>{}</pre></body></html>"),
        escape(title), escape(title), escape(source), escape(body))
}

#[cfg(test)]
#[path = "agent_web_snapshot_tests.rs"]
mod tests;

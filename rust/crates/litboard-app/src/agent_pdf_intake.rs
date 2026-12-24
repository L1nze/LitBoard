//! 已登记 PDF 的身份核验与受管收纳，保存成功后才建立索引。
use crate::actions_library::now_millis;
use crate::pdf_direct_import::{apply_auto_rename_if_enabled, build_attachment_snap, copy_into_managed_item_dir, index_attachment_if_missing, insert_attachment_ordered, repair_managed_attachment, sha256_hex};
use crate::state::AppState;
use litboard_model::{AttachmentSnapshot, PaperSnapshot, normalize_paper};
use litboard_net::CancelToken;
use litboard_reader_core::ReaderDocument;
use litboard_reader_pdf::PdfDocument;
use serde_json::{Value, json};
use std::io::Read;
use std::path::{Path, PathBuf};

/// 实际读取同一份 PDF 字节并计算指纹，防止文件身份被替换。
pub(crate) struct VerifiedAgentPdf {
    pub path: PathBuf,
    pub bytes: Vec<u8>,
    pub fingerprint: String,
}

impl VerifiedAgentPdf {
    /// 限制PDF体积，验证可解析页面并计算指纹。
    pub(crate) fn read(path: &Path) -> Result<Self, String> {
        const LIMIT: u64 = 80 * 1024 * 1024;
        let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
        let mut bytes = Vec::new();
        file.take(LIMIT + 1).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
        if bytes.len() as u64 > LIMIT || !bytes.starts_with(b"%PDF-") { return Err("无效 PDF 或超过下载体积上限".into()); }
        let doc = PdfDocument::open(&bytes).map_err(|e| format!("PDF 无法解析：{e}"))?;
        if doc.page_count() == 0 { return Err("PDF 没有有效页面".into()); }
        drop(doc);
        let fingerprint = sha256_hex(&bytes);
        Ok(Self { path: path.to_owned(), bytes, fingerprint })
    }
}

impl AppState {
    /// 经独立批准后，使用真实会话登记与调研身份分项收纳。
    pub(crate) fn import_agent_session_pdfs(&mut self, session_id: &str, args: &Value, folder: Option<&str>, cancel: &CancelToken) -> Result<Value, String> {
        let files = args.get("files").and_then(Value::as_array).filter(|arr| !arr.is_empty() && arr.len() <= 20).ok_or("files 需包含 1–20 项")?;
        let mut items = Vec::new();
        for item in files {
            let result = self.import_agent_session_pdf(session_id, item, folder, cancel);
            items.push(result.unwrap_or_else(|error| json!({"ok":false,"file":item.get("file"),"workId":item.get("workId"),"error":error})));
        }
        let count = items.iter().filter(|r| r["committed"] == true).count();
        let failed = items.iter().filter(|r| r["ok"] != true).count();
        Ok(json!({"ok":failed==0,"count":count,"files":items,"summary":format!("已收入 {count} 份 PDF，失败或索引异常 {failed} 份")}))
    }

    /// 核验会话附件登记及调研身份后收入主库。
    fn import_agent_session_pdf(&mut self, session_id: &str, item: &Value, folder: Option<&str>, cancel: &CancelToken) -> Result<Value, String> {
        cancel.check().map_err(|e| e.to_string())?;
        self.ensure_agent_write_ready()?;
        let file = item.get("file").and_then(Value::as_str).filter(|s| !s.trim().is_empty()).ok_or("缺少会话文件")?;
        let id = item.get("workId").and_then(Value::as_str).filter(|s| !s.trim().is_empty()).ok_or("缺少 workId")?;
        let work = self.agent_research_work(id)?;
        let (record, path) = self.agent_store.registered_attachment(session_id, file).map_err(|e| e.to_string())?;
        if record.research_work_id.is_empty() || record.fingerprint.is_empty() { return Err("会话文件没有可信的调研下载身份，请按 workId 下载后再收入".into()); }
        if self.agent_research_work(&record.research_work_id)?.id != work.id { return Err("会话 PDF 与所选调研文献身份不一致".into()); }
        let pdf = VerifiedAgentPdf::read(&path)?;
        if pdf.fingerprint != record.fingerprint || pdf.bytes.len() as u64 != record.size { return Err("会话 PDF 内容已变化，无法核验下载身份".into()); }
        let (paper, added) = self.prepare_research_paper(id, &work, folder, Some(&pdf.fingerprint))?;
        let mut receipt = self.persist_agent_pdf(paper, &pdf, cancel)?;
        receipt["file"] = json!(record.rel_path);
        receipt["workId"] = json!(work.id);
        receipt["added"] = json!(added);
        Ok(receipt)
    }

    /// 收纳 PDF 并返回已登记附件链接。
    pub(crate) fn persist_agent_pdf(&mut self, mut paper: PaperSnapshot, pdf: &VerifiedAgentPdf, cancel: &CancelToken) -> Result<Value, String> {
        self.ensure_agent_write_ready()?;
        cancel.check().map_err(|e| e.to_string())?;
        let before = self.agent_paper(paper.id.as_str()).ok();
        let attachment = self.stage_agent_pdf(&mut paper, pdf)?;
        cancel.check().map_err(|e| e.to_string())?;
        let now = now_millis();
        if before.as_ref() != Some(&paper) {
            paper.updated_at = now;
            normalize_paper(&mut paper);
            self.persist_paper(paper.clone())?;
        }
        let saved = self.agent_paper(paper.id.as_str())?;
        let attachment = saved.attachments.iter().find(|a| a.id == attachment.id && a.fingerprint == pdf.fingerprint)
            .ok_or("未能核验已提交附件")?;
        self.ensure_fulltext_loaded();
        let indexed = index_attachment_if_missing(self.fulltext.as_ref(), saved.id.as_str(), attachment, None, now);
        let error = indexed.err();
        if error.is_some() { self.view.status_banner = Some("PDF 已保存，全文索引失败".into()); }
        self.rebuild_projection();
        let url = format!("litboard://open/item-file/{}/{}", saved.id.as_str(), attachment.id.as_str());
        let link = litboard_platform::deep_link::parse_file_link(&url).map(|_| url);
        Ok(json!({"ok":error.is_none(),"committed":true,"paperId":saved.id.as_str(),"attachmentId":attachment.id.as_str(),"fileName":attachment.file_name,"indexed":error.is_none(),"error":error,"link":link}))
    }

    /// 按指纹修复已有PDF或复制新增受管附件。
    fn stage_agent_pdf(&mut self, paper: &mut PaperSnapshot, pdf: &VerifiedAgentPdf) -> Result<AttachmentSnapshot, String> {
        let config = &self.settings_rt.config_dir;
        if let Some(att) = paper.attachments.iter_mut().find(|a| a.kind == "pdf" && a.fingerprint.eq_ignore_ascii_case(&pdf.fingerprint)) {
            repair_managed_attachment(config, paper.id.as_str(), &pdf.path, &pdf.bytes, &pdf.fingerprint, att)?;
            return Ok(att.clone());
        }
        let stored = copy_into_managed_item_dir(config, paper.id.as_str(), &pdf.path, &pdf.bytes, &pdf.fingerprint)?;
        let now = now_millis();
        let name = pdf.path.file_name().and_then(|n| n.to_str()).unwrap_or("download.pdf");
        let attachment = build_attachment_snap(format!("att_{now}_{}", self.next_seq()), "pdf".into(), name.into(), stored, &pdf.fingerprint, now);
        insert_attachment_ordered(paper, attachment.clone());
        if self.settings.auto_rename_on_import {
            apply_auto_rename_if_enabled(paper, attachment.id.as_str(), &self.settings.pdf_rename_template);
        }
        Ok(paper.attachments.iter().find(|a| a.id == attachment.id).cloned().unwrap_or(attachment))
    }
}

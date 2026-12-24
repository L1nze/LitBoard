//! 会话附件登记与失败回滚。
use super::{SessionStore, lock_session_store};
use crate::error::AgentError;
use crate::session_fs::{checked_session_dir, read_json_with_backup, reserve_unique_filename, resolve_safe_attachment_path, split_safe_filename};
use crate::session_types::{SessionAttachment, SessionDocument, utc_date_and_iso_now};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;

impl SessionStore {
    /// 校验会话后写入附件，登记失败时移除本次副本。
    pub fn save_attachment(
        &self, session_id: &str, raw_name: &str, bytes: &[u8], mime: &str, label: &str,
    ) -> Result<SessionAttachment, AgentError> {
        let record = SessionAttachment { mime: mime.into(), label: label.into(), ..Default::default() };
        self.save_attachment_record(session_id, raw_name, bytes, record)
    }

    /// 宿主登记已下载 PDF 的真实文献身份与内容指纹。
    pub fn save_downloaded_pdf(&self, session_id: &str, raw_name: &str, bytes: &[u8], work_id: &str, fingerprint: &str) -> Result<SessionAttachment, AgentError> {
        if !bytes.starts_with(b"%PDF-") || bytes.len() > 80 * 1024 * 1024 || fingerprint.len() != 64 || !fingerprint.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(AgentError::InvalidInput("无效下载 PDF 或指纹".into()));
        }
        let record = SessionAttachment {
            mime: "application/pdf".into(), label: raw_name.into(), research_work_id: work_id.into(),
            fingerprint: fingerprint.into(), ..Default::default()
        };
        self.save_attachment_record(session_id, raw_name, bytes, record)
    }

    /// 统一登记路径，避免普通上传与下载产生两种存储契约。
    fn save_attachment_record(&self, session_id: &str, raw_name: &str, bytes: &[u8], record: SessionAttachment) -> Result<SessionAttachment, AgentError> {
        if bytes.is_empty() {
            return Err(AgentError::InvalidInput("附件内容不能为空".into()));
        }
        let _guard = lock_session_store();
        let entry = self.find_entry(session_id)?;
        let session_dir = checked_session_dir(&self.sessions_root().canonicalize()?, &entry)?;
        let mut doc: SessionDocument = read_json_with_backup(&session_dir.join("session.json"))?;
        let att_dir = session_dir.join("附件");
        fs::create_dir_all(&att_dir)?;
        let (stem, ext) = split_safe_filename(raw_name);
        let final_name = reserve_unique_filename(&att_dir, &stem, &ext);
        let target = resolve_safe_attachment_path(&session_dir, &final_name)?;
        write_new_attachment(&target, bytes)?;
        let att = attachment_record(&doc, final_name, bytes.len(), record);
        doc.updated_at.clone_from(&att.added_at);
        doc.attachments.push(att.clone());
        if let Err(err) = self.write_session_file(&entry.dir, &doc) {
            let _ = fs::remove_file(&target);
            return Err(err);
        }
        Ok(att)
    }
}

/// 排他创建附件，写入失败时清理半成品。
fn write_new_attachment(path: &Path, bytes: &[u8]) -> Result<(), AgentError> {
    let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
    if let Err(err) = file.write_all(bytes) {
        drop(file);
        let _ = fs::remove_file(path);
        return Err(err.into());
    }
    Ok(())
}

/// 保留旧登记 ID，并避免删除后的编号冲突。
fn attachment_record(doc: &SessionDocument, name: String, len: usize, mut record: SessionAttachment) -> SessionAttachment {
    let id = (doc.attachments.len() + 1..).map(|n| format!("sa_{n}"))
        .find(|id| !doc.attachments.iter().any(|a| a.id == *id)).expect("attachment id");
    let (_, added_at) = utc_date_and_iso_now();
    record.id = id;
    record.rel_path = format!("附件/{name}");
    record.name = name;
    record.size = len as u64;
    record.added_at = added_at;
    record
}

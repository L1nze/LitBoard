//! 登记成功写入的输出，按会话身份解析可点击文件。

use super::paths::{Target, display_path, reserved_session_name, valid_name};
use crate::session_fs::{backup_path_for, checked_session_dir, read_json_with_backup};
use crate::session_store::lock_session_store;
use crate::session_types::generate_session_id;
use crate::{AgentError, SessionDocument, SessionStore};
use serde::{Deserialize, Serialize};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

/// 已保存的本机文件或文献附件身份。
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SessionFileOutput {
    /// 输出登记号。
    pub id: String,
    /// 创建输出的轮次。
    pub turn_id: String,
    /// 会话根内的文档名。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_file: Option<String>,
    /// 已获准写入的本机路径。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// 关联的文献。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub paper_id: Option<String>,
    /// 关联文献的附件。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attachment_id: Option<String>,
}

/// 已校验登记的输出目标。
pub enum RegisteredOutput {
    /// 本机普通文件。
    File(PathBuf),
    /// 文献的精确附件身份。
    Item {
        /// 文献标识。
        paper_id: String,
        /// 附件标识。
        attachment_id: String,
    },
}

impl SessionStore {
    /// 为编辑成功的普通文件保存稳定链接。
    pub(super) fn record_file_output(&self, session: &str, turn: &str, path: &Path, local: bool) -> Result<String, AgentError> {
        let _guard = lock_session_store();
        let (entry, dir) = self.checked_link_session(session)?;
        let target = checked_link_file(path)?;
        let mut doc: SessionDocument = read_json_with_backup(&dir.join("session.json"))?;
        let (session_file, path) = if local {
            let name = target.file_name().and_then(|n| n.to_str()).filter(|n| safe_session_output(n));
            let name = name.filter(|_| target.parent() == Some(dir.as_path())).ok_or_else(invalid_target)?;
            (Some(name.to_owned()), None)
        } else {
            (None, Some(display_path(&target)))
        };
        let prior = doc.file_outputs.iter().find(|item| item.session_file == session_file && item.path == path);
        if let Some(item) = prior { return Ok(format!("litboard://open/output/{session}/{}", item.id)); }
        let id = next_output_id(&doc.file_outputs);
        doc.file_outputs.push(SessionFileOutput { id: id.clone(), turn_id: turn.into(), session_file, path, ..Default::default() });
        self.write_session_file(&entry.dir, &doc)?;
        Ok(format!("litboard://open/output/{session}/{id}"))
    }

    /// 按相对路径精确查找登记的会话附件。
    pub fn registered_session_file(&self, session: &str, name: &str) -> Result<PathBuf, AgentError> {
        if !valid_name(name) { return Err(invalid_target()); }
        let _guard = lock_session_store();
        let (_, dir) = self.checked_link_session(session)?;
        let doc: SessionDocument = read_json_with_backup(&dir.join("session.json"))?;
        let rel = format!("附件/{name}");
        if !doc.attachments.iter().any(|item| item.rel_path.replace('\\', "/") == rel) {
            return Err(AgentError::NotFound("会话未登记该附件".into()));
        }
        checked_link_file(&dir.join("附件").join(name))
    }

    /// 只解析会话输出表中的持久化登记。
    pub fn registered_output(&self, session: &str, id: &str) -> Result<RegisteredOutput, AgentError> {
        let _guard = lock_session_store();
        let (_, dir) = self.checked_link_session(session)?;
        let doc: SessionDocument = read_json_with_backup(&dir.join("session.json"))?;
        let mut records = doc.file_outputs.into_iter().filter(|item| item.id == id);
        let item = records.next().filter(|_| records.next().is_none())
            .ok_or_else(|| AgentError::NotFound("会话未登记该输出".into()))?;
        match (item.paper_id, item.attachment_id, item.session_file, item.path) {
            (Some(paper_id), Some(attachment_id), None, None) => Ok(RegisteredOutput::Item { paper_id, attachment_id }),
            (None, None, Some(name), None) if safe_session_output(&name) => {
                checked_link_file(&dir.join(name)).map(RegisteredOutput::File)
            }
            (None, None, None, Some(path)) if !super::paths::protected_session_file(self.sessions_root(), Path::new(&path))? => {
                checked_link_file(Path::new(&path)).map(RegisteredOutput::File)
            }
            _ => Err(invalid_target()),
        }
    }

    /// 登记已经提交的文献附件身份。
    pub(super) fn record_item_output(&self, session: &str, turn: &str, paper: &str, attachment: &str) -> Result<String, AgentError> {
        let _guard = lock_session_store();
        let (entry, dir) = self.checked_link_session(session)?;
        let mut doc: SessionDocument = read_json_with_backup(&dir.join("session.json"))?;
        if let Some(prior) = doc.file_outputs.iter().find(|o| o.paper_id.as_deref() == Some(paper) && o.attachment_id.as_deref() == Some(attachment)) {
            return Ok(format!("litboard://open/output/{session}/{}", prior.id));
        }
        let id = next_output_id(&doc.file_outputs);
        doc.file_outputs.push(SessionFileOutput { id: id.clone(), turn_id: turn.into(), paper_id: Some(paper.into()),
            attachment_id: Some(attachment.into()), ..Default::default() });
        self.write_session_file(&entry.dir, &doc)?;
        Ok(format!("litboard://open/output/{session}/{id}"))
    }

    /// 校验会话索引和实际目录归属。
    pub(super) fn checked_link_session(&self, session: &str) -> Result<(crate::SessionIndexEntry, PathBuf), AgentError> {
        let root = Target::inspect(self.sessions_root())?;
        let index = self.index_path();
        Target::inspect(&index)?;
        Target::inspect(&backup_path_for(&index))?;
        let entry = self.find_entry(session)?;
        let dir = checked_session_dir(&root.path, &entry)?;
        Ok((entry, dir))
    }
}

/// 复制分支内的已登记会话根文件。
pub(crate) fn copy_registered_outputs(src: &Path, dst: &Path, items: &[SessionFileOutput]) -> Result<(), AgentError> {
    let names = items.iter().filter_map(|item| item.session_file.as_deref()).collect::<std::collections::BTreeSet<_>>();
    for name in names {
        if !safe_session_output(name) { return Err(invalid_target()); }
        let source = Target::inspect(&src.join(name))?;
        if !source.exists() { continue; }
        let path = checked_link_file(&source.path)?;
        let mut input = std::fs::File::open(path)?;
        let mut output = std::fs::OpenOptions::new().write(true).create_new(true).open(dst.join(name))?;
        std::io::copy(&mut input, &mut output)?;
    }
    Ok(())
}

/// 校验本机路径及全部上级路径，避免探测远程目录。
pub fn checked_local_path(path: &Path) -> Result<PathBuf, AgentError> {
    let target = Target::inspect(path)?;
    if !target.exists() { return Err(invalid_target()); }
    Ok(target.path)
}

/// 校验本机目录及全部上级路径。
pub fn checked_link_directory(path: &Path) -> Result<PathBuf, AgentError> {
    let target = Target::inspect(path)?;
    if !target.directory() { return Err(invalid_target()); }
    Ok(target.path)
}

/// 排除链接、特殊类型及不存在的文件。
pub fn checked_link_file(path: &Path) -> Result<PathBuf, AgentError> {
    let target = Target::inspect(path)?;
    if !target.metadata.is_some_and(|m| m.is_file()) { return Err(invalid_target()); }
    Ok(target.path)
}

/// 从已保存的附件名生成安全链接。
pub fn session_attachment_link(session: &str, rel_path: &str) -> Option<String> {
    let rel_path = rel_path.replace('\\', "/");
    let name = rel_path.strip_prefix("附件/").filter(|s| valid_name(s))?;
    if session.is_empty() || session.len() > 120 || !session.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')) {
        return None;
    }
    let mut url = format!("litboard://open/session-file/{session}/");
    for b in name.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') { url.push(char::from(b)); }
        else { let _ = write!(url, "%{b:02X}"); }
    }
    Some(url)
}

/// 确保输出登记号无碰撞。
fn next_output_id(existing: &[SessionFileOutput]) -> String {
    loop {
        let left = generate_session_id();
        let right = generate_session_id();
        let id = format!("o{}{}", &left[1..], &right[1..]);
        if existing.iter().all(|item| item.id != id) { return id; }
    }
}

/// 排除会话保留文件与非法名称。
fn safe_session_output(name: &str) -> bool { valid_name(name) && !reserved_session_name(name) }

/// 返回文件已失效的提示。
fn invalid_target() -> AgentError { AgentError::InvalidInput("已登记文件无效或已移除".into()) }

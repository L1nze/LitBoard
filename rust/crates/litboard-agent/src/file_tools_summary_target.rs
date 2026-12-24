//! 冻结保存目标并独占发布已批准的新文本。

use super::super::{FileToolRoots, invalid, paths, text};
use super::validate_name;
use crate::{AgentError, SessionStore};
use litboard_net::CancelToken;
use serde_json::{Value, json};
use std::fs::{self, Metadata};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

/// 宿主已解析的单一新文件目标。
pub struct FrozenTextTarget {
    directory: Directory,
    path: PathBuf,
    session: Option<String>,
}

struct Directory {
    path: PathBuf,
    identity: Metadata,
    #[cfg(windows)]
    _handle: fs::File,
}

impl Directory {
    /// 锁定目录身份并拒绝任何链接。
    fn open(path: &Path) -> Result<Self, AgentError> {
        let target = paths::Target::inspect(path)?;
        let identity = target.metadata.filter(Metadata::is_dir).ok_or_else(|| invalid("保存目录已失效"))?;
        let path = target.path;
        #[cfg(windows)]
        let handle = {
            use std::os::windows::fs::OpenOptionsExt;
            fs::OpenOptions::new().read(true).share_mode(3).custom_flags(0x02200000).open(&path)?
        };
        let directory = Self { path, identity, #[cfg(windows)] _handle: handle };
        directory.verify()?;
        Ok(directory)
    }

    /// 复核审批时看到的目录。
    fn verify(&self) -> Result<(), AgentError> {
        let inspected = paths::Target::inspect(&self.path)?;
        let meta = inspected.metadata.filter(Metadata::is_dir).ok_or_else(|| invalid("保存目录已失效"))?;
        #[cfg(unix)]
        let same = {
            use std::os::unix::fs::MetadataExt;
            self.identity.dev() == meta.dev() && self.identity.ino() == meta.ino()
        };
        #[cfg(not(unix))]
        let same = self.identity.created().ok().zip(meta.created().ok()).is_some_and(|(a, b)| a == b);
        if !same { return Err(invalid("保存目录在审批后发生变化")); }
        Ok(())
    }
}

impl FrozenTextTarget {
    /// 冻结会话根目录，按实际重名确定新文件名。
    pub fn session(store: &SessionStore, session: &str, name: &str) -> Result<Self, AgentError> {
        let (_, dir) = store.checked_link_session(session)?;
        let directory = Directory::open(&dir)?;
        let path = numbered(&directory.path, name, &[])?;
        Ok(Self { directory, path, session: Some(session.into()) })
    }

    /// 固定原生选择器返回的目录和文件名。
    pub fn folder(path: &Path, name: &str, store: &SessionStore) -> Result<Self, AgentError> {
        let directory = Directory::open(path)?;
        let path = numbered(&directory.path, name, &[])?;
        guard_session(store, &path)?;
        Ok(Self { directory, path, session: None })
    }

    /// 固定用户明确给出的路径。
    pub fn explicit(roots: &FileToolRoots, raw: &str, name: &str, store: &SessionStore) -> Result<Self, AgentError> {
        let target = paths::Target::inspect(&roots.resolve(raw)?)?;
        if target.directory() { return Self::folder(&target.path, name, store); }
        validate_name(target.name())?;
        if target.exists() { return Err(invalid("该路径已有文件，请选择新文件名")); }
        guard_session(store, &target.path)?;
        let parent = target.path.parent().ok_or_else(|| invalid("缺少保存目录"))?;
        Ok(Self { directory: Directory::open(parent)?, path: target.path, session: None })
    }

    /// 冻结主库受管目录及新附件文件名。
    pub fn managed(config: &Path, paper: &str, name: &str, taken: &[String]) -> Result<Self, AgentError> {
        let root = Directory::open(config)?;
        let relative = managed_summary_dir(paper)?;
        let dir = inspect_subdirs(&root.path, &relative, false)?;
        let path = numbered(&dir, name, taken)?;
        let directory = if dir.is_dir() { Directory::open(&dir)? } else { root };
        Ok(Self { directory, path, session: None })
    }

    /// 返回固定的显示路径。
    pub fn display_path(&self) -> String { paths::display_path(&self.path) }

    /// 返回已确定的新文件名。
    pub fn name(&self) -> &str { self.path.file_name().and_then(|s| s.to_str()).unwrap_or_default() }

    /// 排他发布文本并登记会话链接。
    pub fn save_output(self, store: &SessionStore, session: &str, turn: &str, body: &str, cancel: &CancelToken) -> Result<Value, AgentError> {
        let local = if let Some(owner) = &self.session {
            let (_, dir) = store.checked_link_session(session)?;
            if owner != session || self.path.parent() != Some(dir.as_path()) { return Err(invalid("保存会话身份已失效")); }
            true
        } else {
            guard_session(store, &self.path)?;
            false
        };
        let mut result = self.publish(body, cancel, false)?;
        result["saved"] = true.into();
        result["fileName"] = self.name().into();
        match store.record_file_output(session, turn, &self.path, local) {
            Ok(url) => result["openLink"] = url.into(),
            Err(err) => result["linkError"] = err.to_string().into(),
        }
        Ok(result)
    }

    /// 排他发布受管文本并返回存储路径。
    pub fn save_managed(&self, body: &str, cancel: &CancelToken) -> Result<PathBuf, AgentError> {
        self.publish(body, cancel, true)?;
        Ok(self.path.clone())
    }

    /// 审批后复核目录并拒绝覆盖并发新文件。
    fn publish(&self, body: &str, cancel: &CancelToken, create_dirs: bool) -> Result<Value, AgentError> {
        let _guard = text::WRITE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        cancel.check()?;
        self.directory.verify()?;
        let parent = self.path.parent().ok_or_else(|| invalid("缺少保存目录"))?;
        if create_dirs {
            let rel = parent.strip_prefix(&self.directory.path).map_err(|_| invalid("受管目录身份已失效"))?;
            inspect_subdirs(&self.directory.path, rel, true)?;
        }
        let target = paths::Target::inspect(&self.path)?;
        if target.exists() { return Err(invalid("审批所选文件名已被使用，请重新选择")); }
        cancel.check()?;
        text::edit(&target, &json!({}), body)
    }
}

/// 返回文献 ID 对应的受管相对目录。
pub fn managed_summary_dir(paper: &str) -> Result<PathBuf, AgentError> {
    if paper.is_empty() || paper.len() > 120 || !paths::valid_name(paper)
        || !paper.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')) {
        return Err(invalid("文献 ID 无法用于受管附件目录"));
    }
    Ok(Path::new("synced-attachments").join("items").join(paper))
}

/// 逐段校验受管目录，只在批准后创建。
fn inspect_subdirs(root: &Path, relative: &Path, create: bool) -> Result<PathBuf, AgentError> {
    let mut next = root.to_owned();
    for part in relative.components() {
        next.push(part);
        match fs::symlink_metadata(&next) {
            Ok(meta) if paths::safe_type(&meta) && meta.is_dir() => { paths::Target::inspect(&next)?; }
            Ok(_) => return Err(invalid("受管附件目录含有链接或无效类型")),
            Err(err) if err.kind() == ErrorKind::NotFound && create => {
                if let Err(fail) = fs::create_dir(&next) && fail.kind() != ErrorKind::AlreadyExists { return Err(fail.into()); }
                if !paths::Target::inspect(&next)?.directory() { return Err(invalid("受管附件目录已变更")); }
            }
            Err(err) if err.kind() == ErrorKind::NotFound => return Ok(root.join(relative)),
            Err(err) => return Err(err.into()),
        }
    }
    Ok(next)
}

/// 找到未登记且未占用的编号文件名。
fn numbered(dir: &Path, name: &str, taken: &[String]) -> Result<PathBuf, AgentError> {
    validate_name(name)?;
    let (stem, ext) = name.rsplit_once('.').ok_or_else(|| invalid("文件名缺少文本扩展名"))?;
    for seq in 1..=9999 {
        let candidate = if seq == 1 { name.to_owned() } else { format!("{stem} ({seq}).{ext}") };
        validate_name(&candidate)?;
        if taken.iter().any(|n| n.to_lowercase() == candidate.to_lowercase()) { continue; }
        let path = dir.join(candidate);
        match fs::symlink_metadata(&path) {
            Ok(_) => (),
            Err(err) if err.kind() == ErrorKind::NotFound => return Ok(path),
            Err(err) => return Err(err.into()),
        }
    }
    Err(invalid("保存目录中没有可用的文件名"))
}

/// 禁止写入受保护的会话内部文件。
fn guard_session(store: &SessionStore, path: &Path) -> Result<(), AgentError> {
    if paths::protected_session_file(store.sessions_root(), path)? { return Err(invalid("不能写入会话保留文件")); }
    Ok(())
}

/// 为已提交的主库附件登记会话回执。
pub fn record_summary_attachment(store: &SessionStore, sid: &str, turn: &str, paper: &str, attachment: &str) -> Result<String, AgentError> {
    store.record_item_output(sid, turn, paper, attachment)
}

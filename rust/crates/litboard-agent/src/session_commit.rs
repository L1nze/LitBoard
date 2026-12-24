//! 会话快照的并发校验、运行锁与终态写入。

use super::{SessionStore, lock_session_store};
use crate::error::AgentError;
use crate::session_fs::{checked_session_dir, read_json_with_backup};
use crate::session_types::{SessionDocument, SessionIndexEntry, sanitize_session_for_disk, utc_date_and_iso_now};
use std::fs::{File, OpenOptions, TryLockError};

impl SessionStore {
    /// 持有锁的窗口独占生成及历史编辑。
    pub fn try_run_lock(&self, id: &str) -> Result<File, AgentError> {
        let _guard = lock_session_store();
        let entry = self.find_entry(id)?;
        let root = self.sessions_root().canonicalize()?;
        checked_session_dir(&root, &entry)?;
        let encoded: String = id.bytes().map(|b| format!("{b:02x}")).collect();
        let path = root.join(format!(".run-{encoded}"));
        if std::fs::symlink_metadata(&path).is_ok_and(|meta| !meta.file_type().is_file()) {
            return Err(AgentError::InvalidInput("会话运行锁位置无效".into()));
        }
        let lock = OpenOptions::new().read(true).write(true).create(true).truncate(false).open(path)?;
        match lock.try_lock() {
            Ok(()) => Ok(lock),
            Err(TryLockError::WouldBlock) => Err(AgentError::SessionBusy("另一窗口正在处理该会话".into())),
            Err(TryLockError::Error(e)) => Err(e.into()),
        }
    }

    /// 只在会话内容仍是读取时的版本时写入。
    pub fn commit_if_unchanged(&self, expected: &SessionDocument, next: SessionDocument) -> Result<SessionDocument, AgentError> {
        self.commit_checked(expected, next, false)
    }

    /// 仅压缩事务可新增归档引用。
    pub(crate) fn commit_compaction(&self, expected: &SessionDocument, next: SessionDocument) -> Result<SessionDocument, AgentError> {
        self.commit_checked(expected, next, true)
    }

    /// 校验并提交同一分支的快照。
    fn commit_checked(&self, expected: &SessionDocument, next: SessionDocument, compact: bool) -> Result<SessionDocument, AgentError> {
        let _guard = lock_session_store();
        let entry = self.find_entry(&expected.id)?;
        let existing = read_json_with_backup::<SessionDocument>(&self.session_json_path(&entry.dir))?;
        if !same_conversation(expected, &existing) {
            return Err(AgentError::SessionBusy("会话已更改，请刷新后再操作".into()));
        }
        self.commit_document(entry, existing, next, compact)
    }

    /// 合并附件登记并刷新会话索引。
    pub(super) fn commit_document(&self, entry: SessionIndexEntry, existing: SessionDocument, mut next: SessionDocument, compact: bool) -> Result<SessionDocument, AgentError> {
        if !compact && (next.id != entry.id || next.plan_archives != existing.plan_archives
            || !next.messages.starts_with(&existing.messages) || next.edit_history != existing.edit_history) {
            next.plan_archives.clear();
        }
        next.id = entry.id;
        next.updated_at = utc_date_and_iso_now().1;
        next.attachments = existing.attachments;
        next.file_outputs = existing.file_outputs;
        let clean = sanitize_session_for_disk(next, 12_000);
        self.write_session_file(&entry.dir, &clean)?;
        self.upsert_index_entry(SessionIndexEntry {
            id: clean.id.clone(), title: clean.title.clone(), dir: entry.dir,
            created_at: clean.created_at.clone(), updated_at: clean.updated_at.clone(), msg_count: clean.messages.len(),
        })?;
        Ok(clean)
    }
}

/// 文件登记可独立变化，会话内容必须一致。
pub(crate) fn same_conversation(a: &SessionDocument, b: &SessionDocument) -> bool {
    a.id == b.id && a.title == b.title && a.model == b.model && a.created_at == b.created_at
        && a.forked_from == b.forked_from && a.turn_id == b.turn_id && a.streaming == b.streaming
        && a.compact_busy == b.compact_busy && a.checkpoint_phase == b.checkpoint_phase
        && a.plan_archives == b.plan_archives && a.messages == b.messages
        && a.turn_attachments == b.turn_attachments && a.edit_history == b.edit_history
}

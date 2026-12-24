//! 会话磁盘持久化引擎：`<root>/会话记录/<YYYYMMDD>/<标题 NN>/{session.json, 会话记录.md, 附件/}`。

use crate::error::AgentError;
#[path = "session_commit.rs"]
mod session_commit;
#[path = "session_reference_store.rs"]
mod reference_store;

pub(crate) use session_commit::same_conversation;

use crate::session_fs::{atomic_write_text, recycle_sessions, read_json_with_backup};
use crate::session_types::{
    SessionDocument, SessionIndex, SessionIndexEntry, generate_session_id,
    render_session_markdown, session_dir_name, session_title_from,
    utc_date_and_iso_now,
};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

static SESSION_STORE_LOCK: Mutex<()> = Mutex::new(());

/// 串行化进程内会话索引与附件登记的事务。
pub(crate) fn lock_session_store() -> MutexGuard<'static, ()> {
    SESSION_STORE_LOCK.lock().unwrap_or_else(|err| err.into_inner())
}

/// 会话磁盘存储管理器（主进程独占 `attachments` 登记）。
#[derive(Debug, Clone)]
pub struct SessionStore {
    sessions_root: PathBuf,
}

impl SessionStore {
    /// 以工作区根目录初始化存储（实际写入 `<workspace_root>/会话记录`）。
    pub fn at_workspace_root(workspace_root: &Path) -> Self {
        Self { sessions_root: workspace_root.join("会话记录") }
    }

    /// 直接以 `会话记录` 目录初始化存储。
    pub fn at_sessions_dir(sessions_root: PathBuf) -> Self {
        Self { sessions_root }
    }

    /// 返回 `会话记录` 根目录路径。
    pub fn sessions_root(&self) -> &Path {
        &self.sessions_root
    }

    /// 返回根目录 `index.json` 路径。
    pub fn index_path(&self) -> PathBuf {
        self.sessions_root.join("index.json")
    }

    /// 新建会话文档并刷新索引。
    pub fn create(&self, title_hint: &str, model: &str) -> Result<(SessionIndexEntry, SessionDocument), AgentError> {
        let _guard = lock_session_store();
        fs::create_dir_all(&self.sessions_root)?;
        let title = session_title_from(title_hint);
        let (date_dir, now_iso) = utc_date_and_iso_now();
        let rel_dir = self.reserve_dir(&date_dir, &title)?;
        let id = generate_session_id();
        let doc = SessionDocument {
            v: 1, id: id.clone(), title: title.clone(),
            created_at: now_iso.clone(), updated_at: now_iso.clone(),
            model: model.to_string(), turn_id: String::new(),
            streaming: false, compact_busy: false, checkpoint_phase: String::new(),
            forked_from: None, messages: Vec::new(), attachments: Vec::new(), file_outputs: Vec::new(),
            turn_attachments: Default::default(), edit_history: Vec::new(), plan_archives: Vec::new(),
        };
        self.write_session_file(&rel_dir, &doc)?;
        let entry = SessionIndexEntry {
            id, title, dir: rel_dir, created_at: now_iso.clone(), updated_at: now_iso, msg_count: 0,
        };
        self.upsert_index_entry(entry.clone())?;
        Ok((entry, doc))
    }

    /// 读取全部有效会话索引，若 `index.json` 缺失或损坏则全盘扫描重建。
    pub fn list(&self) -> Result<Vec<SessionIndexEntry>, AgentError> {
        let _guard = lock_session_store();
        let mut index = self.load_or_rebuild_index()?;
        let before = index.sessions.len();
        index.sessions.retain(|s| self.session_json_path(&s.dir).exists());
        if index.sessions.len() != before {
            self.write_index(&index)?;
        }
        Ok(index.sessions)
    }

    /// 读取指定会话的事实源文档（主文件损坏时自动回退 `.bak`）。
    pub fn read(&self, session_id: &str) -> Result<SessionDocument, AgentError> {
        let _guard = lock_session_store();
        let entry = self.find_entry(session_id)?;
        read_json_with_backup(&self.session_json_path(&entry.dir))
    }

    /// 以磁盘登记为准提交会话快照。
    pub fn commit(&self, session_id: &str, incoming: SessionDocument) -> Result<SessionDocument, AgentError> {
        let _guard = lock_session_store();
        let entry = self.find_entry(session_id)?;
        let existing = read_json_with_backup::<SessionDocument>(&self.session_json_path(&entry.dir))?;
        self.commit_document(entry, existing, incoming, false)
    }

    /// 重命名会话目录并同步更新 `session.json` 与 `index.json`（稳定 ID 不变）。
    pub fn rename(&self, session_id: &str, new_title: &str) -> Result<SessionIndexEntry, AgentError> {
        let _guard = lock_session_store();
        let entry = self.find_entry(session_id)?;
        let mut doc = read_json_with_backup::<SessionDocument>(&self.session_json_path(&entry.dir))?;
        let date_dir = entry.dir.split('/').next().unwrap_or("19700101");
        let title = session_title_from(new_title);
        let new_rel = self.find_free_rel_dir(date_dir, &title);
        let old_abs = self.sessions_root.join(&entry.dir);
        let new_abs = self.sessions_root.join(&new_rel);
        fs::rename(&old_abs, &new_abs)?;
        let (_, now_iso) = utc_date_and_iso_now();
        doc.title = title.clone();
        doc.updated_at = now_iso.clone();
        self.write_session_file(&new_rel, &doc)?;
        let updated = SessionIndexEntry {
            id: doc.id,
            title,
            dir: new_rel,
            created_at: doc.created_at,
            updated_at: now_iso,
            msg_count: doc.messages.len(),
        };
        self.upsert_index_entry(updated.clone())?;
        Ok(updated)
    }

    /// 移入本地回收站，索引写入失败则回滚。
    pub fn delete_many(&self, session_ids: &[String]) -> Result<usize, AgentError> {
        let _guard = lock_session_store();
        let mut index = self.load_or_rebuild_index()?;
        recycle_sessions(&self.sessions_root, &mut index, session_ids, |next| self.write_index(next))
    }

    /// 导出只读生成物 `会话记录.md`（不反向影响 `session.json`）。
    pub fn export_markdown(&self, session_id: &str) -> Result<PathBuf, AgentError> {
        let _guard = lock_session_store();
        let entry = self.find_entry(session_id)?;
        let doc = read_json_with_backup::<SessionDocument>(&self.session_json_path(&entry.dir))?;
        let md = render_session_markdown(&doc);
        let path = self.sessions_root.join(&entry.dir).join("会话记录.md");
        atomic_write_text(&path, &md)?;
        Ok(path)
    }

    /// 全盘扫描 `<YYYYMMDD>/<标题 NN>/session.json` 重建 `index.json`。
    pub fn rebuild_index(&self) -> Result<SessionIndex, AgentError> {
        let _guard = lock_session_store();
        self.rebuild_index_unlocked()
    }

    /// 已持有会话事务锁时重建索引。
    fn rebuild_index_unlocked(&self) -> Result<SessionIndex, AgentError> {
        fs::create_dir_all(&self.sessions_root)?;
        let mut sessions = Vec::new();
        for date_entry in fs::read_dir(&self.sessions_root)? {
            let date_entry = date_entry?;
            let date_name = date_entry.file_name().to_string_lossy().to_string();
            if date_name.len() != 8 || !date_name.chars().all(|c| c.is_ascii_digit()) {
                continue;
            }
            if date_entry.file_type()?.is_dir() {
                self.scan_index_date(&date_name, &date_entry.path(), &mut sessions)?;
            }
        }
        sessions.sort_by(|a, b| b.updated_at.cmp(&a.updated_at).then_with(|| a.id.cmp(&b.id)));
        let index = SessionIndex { version: 1, sessions };
        self.write_index(&index)?;
        Ok(index)
    }

    /// 扫描当天有效会话事实源。
    fn scan_index_date(&self, day: &str, path: &Path, sessions: &mut Vec<SessionIndexEntry>) -> Result<(), AgentError> {
        for sess_entry in fs::read_dir(path)? {
            let sess_entry = sess_entry?;
            if !sess_entry.file_type()?.is_dir() { continue; }
            let dir_name = sess_entry.file_name().to_string_lossy().to_string();
            let rel_dir = format!("{day}/{dir_name}");
            if let Ok(doc) = read_json_with_backup::<SessionDocument>(&self.session_json_path(&rel_dir)) {
                sessions.push(SessionIndexEntry {
                    id: doc.id,
                    title: if doc.title.is_empty() { dir_name } else { doc.title },
                    dir: rel_dir, created_at: doc.created_at, updated_at: doc.updated_at,
                    msg_count: doc.messages.len(),
                });
            }
        }
        Ok(())
    }

    /// 返回指定会话的索引条目。
    pub(crate) fn find_entry(&self, session_id: &str) -> Result<SessionIndexEntry, AgentError> {
        let index = self.load_or_rebuild_index()?;
        index
            .sessions
            .into_iter()
            .find(|s| s.id == session_id)
            .ok_or_else(|| AgentError::NotFound(format!("会话不存在：{session_id}")))
    }

    /// 在指定日期目录下排他预留空闲的 `<标题 NN>` 目录。
    pub(crate) fn reserve_dir(&self, date_dir: &str, title: &str) -> Result<String, AgentError> {
        let date_abs = self.sessions_root.join(date_dir);
        fs::create_dir_all(&date_abs)?;
        for seq in 1..1000 {
            let name = session_dir_name(title, seq);
            let candidate = date_abs.join(&name);
            match fs::create_dir(&candidate) {
                Ok(()) => return Ok(format!("{date_dir}/{name}")),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e.into()),
            }
        }
        Err(AgentError::PersistenceFailed("同日同名会话序号已耗尽".to_string()))
    }

    /// 写入指定目录的 `session.json`。
    pub(crate) fn write_session_file(&self, rel_dir: &str, doc: &SessionDocument) -> Result<(), AgentError> {
        let json = serde_json::to_string_pretty(doc)?;
        atomic_write_text(&self.session_json_path(rel_dir), &json)
    }

    /// 更新或插入单条索引记录并原子写回 `index.json`。
    pub(crate) fn upsert_index_entry(&self, entry: SessionIndexEntry) -> Result<(), AgentError> {
        let mut index = self.load_or_rebuild_index()?;
        index.sessions.retain(|s| s.id != entry.id);
        index.sessions.push(entry);
        index.sessions.sort_by(|a, b| b.updated_at.cmp(&a.updated_at).then_with(|| a.id.cmp(&b.id)));
        self.write_index(&index)
    }

    /// 返回 `session.json` 绝对路径。
    pub(crate) fn session_json_path(&self, rel_dir: &str) -> PathBuf {
        self.sessions_root.join(rel_dir).join("session.json")
    }

    /// 读取 `index.json`，损坏或缺失时自动全盘重建。
    fn load_or_rebuild_index(&self) -> Result<SessionIndex, AgentError> {
        if let Ok(index) = read_json_with_backup::<SessionIndex>(&self.index_path())
            && index.version == 1
        {
            return Ok(index);
        }
        self.rebuild_index_unlocked()
    }

    /// 原子写出 `index.json`。
    fn write_index(&self, index: &SessionIndex) -> Result<(), AgentError> {
        let json = serde_json::to_string_pretty(index)?;
        atomic_write_text(&self.index_path(), &json)
    }

    /// 寻找指定日期下尚未占用的目录相对路径。
    fn find_free_rel_dir(&self, date_dir: &str, title: &str) -> String {
        for seq in 1..1000 {
            let rel = format!("{date_dir}/{}", session_dir_name(title, seq));
            if !self.sessions_root.join(&rel).exists() {
                return rel;
            }
        }
        format!("{date_dir}/{}", session_dir_name(title, 999))
    }
}

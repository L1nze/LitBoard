//! Zotero 迁移结果的版本校验和持久化。

use super::*;

impl AppState {
    /// 将迁移恢复的文献路径与 PDF 全文页条目提交到本地库与全文检索。
    pub(super) fn commit_zotero_cloud_updates(&mut self, revision: Option<Revision>, papers: Vec<PaperSnapshot>, entries: Vec<FulltextEntry>) -> Result<Option<String>, String> {
        let revision = revision.ok_or("缺少迁移前版本")?;
        if self.workspace_revision()? != revision {
            return Err("本地文献库已修改，请重新迁移".into());
        }
        if !papers.is_empty() {
            let mut workspace = self.workspace_ref().clone();
            for updated in papers {
                let target = workspace.papers.iter_mut().find(|p| p.id == updated.id).ok_or("文献已删除")?;
                *target = updated;
            }
            if let Some(svc) = &mut self.library {
                let version = revision.1.ok_or("缺少迁移前数据库版本")?;
                svc.replace_all_if_unchanged(workspace, version).map_err(|e| e.to_string())?;
            } else {
                self.memory_ws = workspace;
            }
            self.flush_and_rebuild();
        }
        let index_error = if entries.is_empty() { None } else { self.write_migrated_fulltext(&entries).err() };
        Ok(index_error)
    }

    /// 将迁移提取的全文页写入内存或磁盘可写 `FulltextStore`。
    fn write_migrated_fulltext(&mut self, entries: &[FulltextEntry]) -> Result<(), String> {
        if self.fulltext.is_none() {
            self.fulltext = open_writable_fulltext(self.library_dir.as_deref()).map(|s| Arc::new(SharedFulltextStore::new(s)));
        }
        let shared = self.fulltext.as_ref().ok_or("无法打开全文索引库")?;
        let res = shared.with_store(|s| entries.iter().try_for_each(|entry| s.put(entry).map(|_| ())));
        if res.is_err() {
            let store = open_writable_fulltext(self.library_dir.as_deref()).ok_or("无法重开全文索引库")?;
            for entry in entries { store.put(entry).map_err(|e| e.to_string())?; }
            self.fulltext = Some(Arc::new(SharedFulltextStore::new(store)));
        }
        Ok(())
    }
}

/// 打开可写全文检索库（真实库优先读写打开 `litboard.sqlite`，否则内存建库）。
fn open_writable_fulltext(library_dir: Option<&Path>) -> Option<FulltextStore> {
    if let Some(dir) = library_dir {
        let sqlite = dir.join("litboard.sqlite");
        let conn = Connection::open_with_flags(sqlite, rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE).ok()?;
        litboard_search::init_fulltext_schema(&conn).ok()?;
        return Some(FulltextStore::from_connection(conn, false));
    }
    FulltextStore::open_in_memory().ok()
}

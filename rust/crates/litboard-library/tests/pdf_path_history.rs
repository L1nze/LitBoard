//! 受保护的 PDF 改名、持久化和文件历史回放。

use litboard_library::{HistoryReplay, PdfPathMove, WorkspaceService};
use litboard_model::PaperSnapshot;
use litboard_types::PaperId;
use serde_json::json;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

struct Fixture(PathBuf);

impl Drop for Fixture {
    /// 删除当前测试创建的临时库。
    fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); }
}

impl Fixture {
    /// 创建包含两份合成 PDF 的隔离库。
    fn new() -> Self {
        let suffix = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let fixture = Self(std::env::temp_dir().join(format!("lb-pdf-history-{}-{suffix}", std::process::id())));
        fs::create_dir(&fixture.0).unwrap();
        for n in ["a", "b"] { fs::write(fixture.path(n), format!("%PDF-1.5 synthetic {n}")).unwrap(); }
        fixture.open().replace_all(serde_json::from_value(json!({"papers": [
            {"id":"a", "title":"A", "attachments":[{"id":"aa", "kind":"pdf", "path":fixture.path("a")}]},
            {"id":"b", "title":"B", "attachments":[{"id":"bb", "kind":"pdf", "path":fixture.path("b")}]}
        ]})).unwrap()).unwrap();
        fixture
    }

    /// 重开隔离数据库的新连接。
    fn open(&self) -> WorkspaceService {
        WorkspaceService::open(&self.0, &self.0).unwrap()
    }

    /// 返回夹具内的 PDF 路径。
    fn path(&self, stem: &str) -> PathBuf { self.0.join(format!("{stem}.pdf")) }

    /// 冻结测试附件的内容与目标名称。
    fn plan(&self, id: &str, dest: &str) -> PdfPathMove {
        let from = self.path(id);
        PdfPathMove {
            paper_id: PaperId::new(id).unwrap(), attachment_id: id.repeat(2),
            digest: litboard_assets::sha256_file(&from).unwrap().0,
            from, to: self.path(dest),
        }
    }

    /// 重开库核对持久化的附件路径。
    fn paper(&self, id: &str) -> PaperSnapshot {
        self.open().workspace().papers.iter().find(|p| p.id.as_str() == id).unwrap().clone()
    }
}

/// 批量文件改名支持一次撤销重做和重开。
#[test]
fn batch_rename_undo_and_redo_move_files_and_records_together() {
    let fixture = Fixture::new();
    let mut app = fixture.open();
    assert_eq!(app.rename_pdf_paths(vec![fixture.plan("a", "first"), fixture.plan("b", "second")], 42).unwrap(), None);
    assert_paths(&fixture, [("a", "first"), ("b", "second")]);
    assert!(!fixture.path("a").exists() && !fixture.path("b").exists());
    assert_eq!(app.replay_history(true).unwrap(), HistoryReplay::Persisted(None));
    assert_paths(&fixture, [("a", "a"), ("b", "b")]);
    assert!(!fixture.path("first").exists() && !fixture.path("second").exists());
    assert_eq!(app.history_flags(), (false, true));
    assert_eq!(app.replay_history(false).unwrap(), HistoryReplay::Persisted(None));
    assert_paths(&fixture, [("a", "first"), ("b", "second")]);
    assert_eq!(fixture.open().history_flags(), (false, false));
}

/// 验证数据库和磁盘上的路径及内容相符。
fn assert_paths<const N: usize>(fixture: &Fixture, paths: [(&str, &str); N]) {
    for (id, path) in paths {
        assert_eq!(Path::new(&fixture.paper(id).attachments[0].path), fixture.path(path));
        assert_eq!(fs::read_to_string(fixture.path(path)).unwrap(), format!("%PDF-1.5 synthetic {id}"));
    }
}

/// 目标同名或原文件变化时保留现有数据。
#[test]
fn existing_target_or_changed_source_never_gets_overwritten() {
    let fixture = Fixture::new();
    let mut app = fixture.open();
    let original = fixture.plan("a", "new");
    fs::write(&original.to, "occupied").unwrap();
    assert!(app.rename_pdf_paths(vec![original.clone()], 8).is_err());
    assert_eq!(fs::read_to_string(&original.to).unwrap(), "occupied");
    assert_paths(&fixture, [("a", "a")]);
    fs::remove_file(&original.to).unwrap();
    fs::write(&original.from, "changed in another program").unwrap();
    assert!(app.rename_pdf_paths(vec![original.clone()], 8).is_err());
    assert_eq!(fs::read_to_string(&original.from).unwrap(), "changed in another program");
    assert!(!original.to.exists());
    assert_eq!(app.history_flags(), (false, false));
}

/// 写锁内发现其他文献引用同一源时回滚改名。
#[test]
fn shared_source_in_another_connection_is_retained() {
    let fixture = Fixture::new();
    let mut app = fixture.open();
    let mut remote = fixture.open();
    let mut second = fixture.paper("b");
    second.attachments[0].path = fixture.path("a").to_string_lossy().into_owned();
    remote.upsert_paper(second);
    remote.save_incremental().unwrap().into_result().unwrap();
    let error = app.rename_pdf_paths(vec![fixture.plan("a", "new")], 9).unwrap_err();
    assert!(error.to_string().contains("其他附件引用"));
    assert!(fixture.path("a").exists() && !fixture.path("new").exists());
    assert_eq!(Path::new(&fixture.paper("b").attachments[0].path), fixture.path("a"));
}

/// SQLite 部分冲突时整组改名取消并保留源文件。
#[test]
fn database_conflict_leaves_both_sources_and_remote_revision() {
    let fixture = Fixture::new();
    let mut app = fixture.open();
    let mut remote = fixture.open();
    let mut changed = fixture.paper("a");
    changed.title = "Concurrent edit".into();
    remote.upsert_paper(changed);
    remote.save_incremental().unwrap().into_result().unwrap();
    let error = app.rename_pdf_paths(vec![fixture.plan("a", "first"), fixture.plan("b", "second")], 42).unwrap_err();
    assert!(error.to_string().contains("LITBOARD_CONFLICT"));
    assert_eq!(fixture.paper("a").title, "Concurrent edit");
    assert!(!fixture.path("first").exists() && !fixture.path("second").exists());
    assert_paths(&fixture, [("a", "a"), ("b", "b")]);
    assert_eq!(app.history_flags(), (false, false));
}

/// 历史回放遇到同名时保留记录并可重新尝试。
#[test]
fn failed_history_replay_leaves_the_current_pdf_usable() {
    let fixture = Fixture::new();
    let mut app = fixture.open();
    assert_eq!(app.rename_pdf_paths(vec![fixture.plan("a", "new")], 42).unwrap(), None);
    fs::write(fixture.path("a"), "occupied during undo").unwrap();
    assert!(app.replay_history(true).is_err());
    assert_eq!(app.history_flags(), (true, false));
    assert_paths(&fixture, [("a", "new")]);
    assert_eq!(fs::read_to_string(fixture.path("a")).unwrap(), "occupied during undo");
    fs::remove_file(fixture.path("a")).unwrap();
    assert_eq!(app.replay_history(true).unwrap(), HistoryReplay::Persisted(None));
    assert_paths(&fixture, [("a", "a")]);
}

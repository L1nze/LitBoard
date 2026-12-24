//! 用两条 SQLite 连接验证自动状态提交的边界。

use litboard_db::DbError;
use litboard_library::WorkspaceService;
use litboard_model::PaperSnapshot;
use serde_json::json;
use std::path::Path;
#[path = "support/reading_library.rs"]
mod reading_library;
use reading_library::Temp;

/// 建立待阅读条目和一个独立条目。
fn setup(root: &Path) -> WorkspaceService {
    let mut service = WorkspaceService::open(root, root).unwrap();
    for id in ["reader", "other"] {
        let paper: PaperSnapshot = serde_json::from_value(json!({"id":id,"title":id,"updatedAt":1,
            "attachments":[{"id":format!("{id}-pdf"),"kind":"pdf","path":"sample.pdf"}]})).unwrap();
        service.upsert_paper(paper);
    }
    service.save_incremental().unwrap().into_result().unwrap();
    service
}

/// 自动状态提交不刷新草稿或回退最近阅读时间。
#[test]
fn status_only_commit_keeps_drafts_history_and_read_time() {
    let dir = Temp::new();
    let root = &dir.0;
    let mut service = setup(root);
    let mut other_connection = WorkspaceService::open(root, root).unwrap();
    assert!(other_connection.record_read_at("reader", 900).unwrap());
    let mut draft = service.workspace().papers.iter().find(|p| p.id.as_str() == "other").unwrap().clone();
    draft.title = "unsaved".into();
    service.upsert_paper(draft);
    let history = service.history_flags();
    assert!(service.mark_pdf_reading("reader", "reader-pdf", 5).unwrap());
    assert!(service.has_unsaved_changes());
    assert_eq!(service.history_flags(), history);
    let disk = WorkspaceService::open(root, root).unwrap();
    let reader = disk.workspace().papers.iter().find(|p| p.id.as_str() == "reader").unwrap();
    assert_eq!((reader.status.as_str(), reader.last_read_at), ("reading", Some(900)));
    assert_eq!(disk.workspace().papers.iter().find(|p| p.id.as_str() == "other").unwrap().title, "other");
    assert_eq!(service.base_signatures().papers["reader"], disk.base_signatures().papers["reader"]);
    service.save_incremental().unwrap().into_result().unwrap();
}

/// 第二连接的手工状态及同篇草稿均优先。
#[test]
fn status_update_rejects_stale_or_dirty_paper() {
    let dir = Temp::new();
    let root = &dir.0;
    let mut service = setup(root);
    let mut manual = WorkspaceService::open(root, root).unwrap();
    let mut paper = manual.workspace().papers.iter().find(|p| p.id.as_str() == "reader").unwrap().clone();
    paper.status = "reading".into();
    paper.updated_at = 10;
    manual.upsert_paper(paper);
    manual.save_incremental().unwrap().into_result().unwrap();
    assert!(matches!(service.mark_pdf_reading("reader", "reader-pdf", 11), Err(DbError::Conflict(_))));
    assert!(!service.has_unsaved_changes());
    let mut draft = service.workspace().papers.iter().find(|p| p.id.as_str() == "reader").unwrap().clone();
    draft.title = "new working title".into();
    service.upsert_paper(draft);
    assert!(!service.mark_pdf_reading("reader", "reader-pdf", 12).unwrap());
    let disk = WorkspaceService::open(root, root).unwrap();
    let reader = disk.workspace().papers.iter().find(|p| p.id.as_str() == "reader").unwrap();
    assert_eq!((reader.title.as_str(), reader.status.as_str(), reader.updated_at), ("reader", "reading", 10));
}

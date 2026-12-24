//! 自动登记边界回归，使用独立临时库和合成题录。
use litboard_app::AppState;
use litboard_library::WorkspaceService;
use litboard_model::PaperSnapshot;
use litboard_research::ResearchDb;
use litboard_ui::UiAction;
use serde_json::json;
use std::time::{Duration, Instant};

/// 驱动桌面维护队列，不依赖网络或实际用户目录。
fn settle(app: &mut AppState) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while let Some(delay) = app.poll_library_maintenance() {
        assert!(Instant::now() < deadline, "maintenance timeout");
        std::thread::sleep(delay.min(Duration::from_millis(15)));
    }
}

/// 同标题和年份的合成题录，可以独立提供不同 DOI 和作者。
fn paper(id: &str, doi: &str, author: &str) -> PaperSnapshot {
    serde_json::from_value(json!({
        "id": id, "title": "A common study title", "doi": doi,
        "year": 2025, "authors": [author]
    })).unwrap()
}

/// 首次巡检排除回收站，恢复为活跃文献后应自动登记。
#[test]
fn restoring_trash_registers_without_restart() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let mut p = paper("restored", "10.1234/restored", "A. Author");
    p.deleted_at = Some(std::time::UNIX_EPOCH.elapsed().unwrap().as_millis() as i64);
    let mut svc = WorkspaceService::open(root, root).unwrap();
    svc.upsert_paper(p.clone());
    svc.save_incremental().unwrap().into_result().unwrap();
    drop(svc);
    let mut app = AppState::open_library(root, root).unwrap();
    settle(&mut app);
    let db = ResearchDb::open(root).unwrap();
    assert_eq!(db.stats().unwrap().total, 0);
    app.dispatch(UiAction::RestorePaper(p.id));
    assert!(!app.has_unsaved_library_changes());
    settle(&mut app);
    assert_eq!(db.stats().unwrap().total, 1);
}

/// 同题不同 DOI 引入歧义时，重复检查不能新建先前已经认领的条目。
#[test]
fn repeated_registration_keeps_title_match_idempotent() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = ResearchDb::open(dir.path()).unwrap();
    let batch = [
        paper("a", "10.1234/a", "A. Author"),
        paper("b", "", "A. Author"),
        paper("c", "10.1234/c", "C. Author"),
    ];
    assert_eq!(db.register_missing(&batch).unwrap().added, 2);
    assert_eq!(db.register_missing(&batch).unwrap().added, 0);
    assert_eq!(db.stats().unwrap().total, 2);
}

/// 无外部标识的同年同题异作者是两条独立文献。
#[test]
fn registration_preserves_distinct_authors_with_same_title() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = ResearchDb::open(dir.path()).unwrap();
    let batch = [
        paper("a", "", "Alice Smith"),
        paper("b", "", "Robert Jones"),
    ];
    assert_eq!(db.register_missing(&batch).unwrap().added, 2);
    assert_eq!(db.stats().unwrap().total, 2);
}

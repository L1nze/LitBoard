//! 阅读时间独立更新与正常保存的并发回归。
#![forbid(unsafe_code)]

use litboard_db::{LibraryDb, WorkspaceDelta};
use litboard_model::PaperSnapshot;

/// 阅读时间不倒退，也不覆盖另一连接已保存的文献字段。
#[test]
fn read_time_preserves_latest_stamp_and_content() {
    let dir = std::env::temp_dir().join(format!("lb-read-time-{}-{}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
    let mut a = LibraryDb::open(&dir).unwrap();
    let mut b = LibraryDb::open(&dir).unwrap();
    let mut paper: PaperSnapshot = serde_json::from_str(r#"{"id":"p","key":"initial","title":"Initial","lastReadAt":null}"#).unwrap();
    litboard_model::normalize_paper(&mut paper);
    a.save_delta(&WorkspaceDelta { papers: vec![paper], ..Default::default() }, None).unwrap().into_result().unwrap();
    let (ws, base) = b.load_state_with_signatures().unwrap();
    assert!(a.record_read_at("p", 200).unwrap());
    assert!(b.record_read_at("p", 100).unwrap());
    let (latest, signatures) = a.load_state_with_signatures().unwrap();
    assert_eq!(latest.papers[0].last_read_at, Some(200));
    assert_eq!(signatures, base);
    let mut changed = ws.papers[0].clone();
    changed.title = "Other edit".into();
    b.save_delta(&WorkspaceDelta { papers: vec![changed], ..Default::default() }, Some(&base)).unwrap().into_result().unwrap();
    let reopened = LibraryDb::open(&dir).unwrap().load_state().unwrap();
    assert_eq!(reopened.papers[0].title, "Other edit");
    assert_eq!(reopened.papers[0].last_read_at, Some(200));
    drop((a, b));
    let _ = std::fs::remove_dir_all(&dir);
}

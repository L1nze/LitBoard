//! 模拟可见时间及标签切换，无须等待或打开窗口。

use super::*;
use litboard_library::WorkspaceService;
use litboard_model::PaperSnapshot;
use litboard_pdf_sys::{SamplePageSpec, build_sample_pdf};
use litboard_ui::UiAction;
use serde_json::json;

/// 建立具有双 PDF 附件的未读条目。
fn fixture(root: &Path) -> AppState {
    let mut paper: PaperSnapshot = serde_json::from_value(json!({"id":"p","title":"PDF timing","updatedAt":1})).unwrap();
    let bytes = build_sample_pdf("Timing", &[SamplePageSpec::new(400., 600., &["Sample text"])], &[]);
    for name in ["main", "supp"] {
        let path = root.join(format!("{name}.pdf"));
        std::fs::write(&path, &bytes).unwrap();
        paper.attachments.push(serde_json::from_value(json!({"id":name,"path":path,"kind":"pdf"})).unwrap());
    }
    let mut service = WorkspaceService::open(root, root).unwrap();
    service.upsert_paper(paper);
    service.save_incremental().unwrap().into_result().unwrap();
    AppState::open_library(root, root).unwrap()
}

/// 通过正常动作打开 PDF 并返回当前标签。
fn open(app: &mut AppState, attachment: &str) -> String {
    app.dispatch(UiAction::OpenAttachment { paper_id: PaperId::new("p").unwrap(), attachment_id: attachment.into() });
    app.view.active_tab_id.clone().unwrap()
}

/// 按虚拟秒推进阅读回调。
fn tick(app: &mut AppState, start: Instant, seconds: u64, visible: bool) -> Option<u64> {
    app.poll_pdf_reading(start + Duration::from_secs(seconds), visible).map(|d| d.as_secs())
}

/// 库、其他附件和隐藏窗口的时间不计入本附件。
#[test]
fn reader_accumulates_visible_time_per_attachment() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = fixture(dir.path());
    let start = Instant::now();
    let first = open(&mut app, "main");
    assert_eq!(tick(&mut app, start, 0, true), Some(600));
    app.dispatch(UiAction::SelectTab(None));
    assert_eq!(tick(&mut app, start, 250, true), None);
    let second = open(&mut app, "supp");
    assert_eq!(tick(&mut app, start, 850, true), Some(600));
    app.dispatch(UiAction::CloseReaderTab(second));
    assert_eq!(app.view.active_tab_id.as_deref(), Some(first.as_str()));
    assert_eq!(tick(&mut app, start, 1250, true), Some(350));
    assert_eq!(tick(&mut app, start, 1350, false), None);
    assert_eq!(tick(&mut app, start, 2000, true), Some(250));
    assert_eq!(tick(&mut app, start, 2249, true), Some(1));
    assert_eq!(app.workspace_ref().papers[0].status, "unread");
    assert_eq!(tick(&mut app, start, 2250, true), None);
    assert_eq!(app.workspace_ref().papers[0].status, "reading");
    drop(app);
    let reopened = WorkspaceService::open(dir.path(), dir.path()).unwrap();
    assert_eq!(reopened.workspace().papers[0].status, "reading");
}

/// 最小化期间缺帧，恢复后仅保留已确认时间。
#[test]
fn suspended_frame_gap_does_not_count_towards_reading() {
    for close_request in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let mut app = fixture(dir.path());
        open(&mut app, "main");
        let start = Instant::now();
        assert_eq!(app.poll_pdf_reading_frame(start, true), Some(FOREGROUND_SAMPLE));
        app.poll_pdf_reading_frame(start + FOREGROUND_SAMPLE, true);
        let restored = start + Duration::from_secs(900);
        if close_request { app.pdf_reading.pause_when_hidden(restored); }
        assert_eq!(app.poll_pdf_reading_frame(restored, true), Some(FOREGROUND_SAMPLE));
        assert_eq!(app.poll_pdf_reading(restored, true), Some(Duration::from_secs(598)));
        assert_eq!(app.workspace_ref().papers[0].status, "unread");
    }
}

/// 单次命中后逐帧复核真实条目。
#[test]
fn pdfsurface_reading_index_tracks_reorder_and_removal() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = fixture(dir.path());
    open(&mut app, "main");
    let paper = app.workspace_ref().papers[0].clone();
    app.library = None;
    app.memory_ws = crate::synthetic::build_synthetic_workspace(10_000);
    app.memory_ws.papers.push(paper);
    let start = Instant::now();
    for i in 0..120 {
        assert_eq!(app.poll_pdf_reading_frame(start + Duration::from_millis(i * 16), true), Some(FOREGROUND_SAMPLE));
    }
    assert_eq!(app.pdf_reading.paper_scans.get(), 1);
    app.memory_ws.papers.swap(0, 10_000);
    assert_eq!(tick(&mut app, start, 2, true), Some(598));
    assert_eq!(app.pdf_reading.paper_scans.get(), 2);
    app.memory_ws.papers[0].status = "reading".into();
    assert_eq!(tick(&mut app, start, 3, true), None);
    app.memory_ws.papers[0].status = "unread".into();
    app.memory_ws.papers[0].deleted_at = Some(1);
    assert_eq!(tick(&mut app, start, 4, true), None);
    app.memory_ws.papers[0].deleted_at = None;
    app.memory_ws.papers[0].attachments.clear();
    assert_eq!(tick(&mut app, start, 5, true), None);
    app.memory_ws.papers.remove(0);
    assert_eq!(tick(&mut app, start, 6, true), None);
}

/// 手工状态编辑作废原来的阅读累计。
#[test]
fn manual_status_stays_authoritative() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = fixture(dir.path());
    let start = Instant::now();
    let pid = PaperId::new("p").unwrap();
    open(&mut app, "main");
    tick(&mut app, start, 0, true);
    assert_eq!(tick(&mut app, start, 599, true), Some(1));
    app.dispatch(UiAction::SetPaperStatus(pid.clone(), "reading".into()));
    assert_eq!(tick(&mut app, start, 700, true), None);
    assert_eq!(app.workspace_ref().papers[0].status, "reading");
    app.dispatch(UiAction::SetPaperStatus(pid, "unread".into()));
    assert_eq!(tick(&mut app, start, 800, true), Some(600));
    assert_eq!(tick(&mut app, start, 900, true), Some(500));
    assert_eq!(app.workspace_ref().papers[0].status, "unread");
}

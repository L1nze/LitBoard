//! 使用隔离回环验证次实例出处分发。

use super::*;
use litboard_library::WorkspaceService;
use litboard_pdf_sys::{SamplePageSpec, build_sample_pdf};
use litboard_platform::{AcquireOutcome, acquire_or_forward};
use serde_json::json;
use std::path::Path;
use std::time::{Duration, Instant};

/// 转交系统深链并等待阅读器进入指定页。
#[test]
fn second_instance_positions_the_reader_on_page_two() {
    let evidence = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../.tmp/solFix20261224/evidence/links");
    std::fs::create_dir_all(&evidence).unwrap();
    let root = tempfile::tempdir_in(evidence.canonicalize().unwrap()).unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    let _primary = match acquire_or_forward(&root.path().join("instance"), &[], move |m| { let _ = tx.send(m); }).unwrap() {
        AcquireOutcome::Primary(guard) => guard,
        _ => panic!("隔离主实例未持有锁"),
    };
    seed(root.path());
    let mut app = LitBoardApp::open_library(root.path(), root.path()).unwrap()
        .with_second_instance_bridge(rx, Arc::new(Mutex::new(None)));
    let args = ["litboard-app".into(), "litboard://open/paper/source?attachment=pdf&page=2".into()];
    assert!(matches!(acquire_or_forward(&root.path().join("instance"), &args, |_| {}).unwrap(), AcquireOutcome::ForwardedToPrimary));
    let deadline = Instant::now() + Duration::from_secs(4);
    while !app.apply_second_instance_links() {
        assert!(Instant::now() < deadline, "主实例未收到链接");
        std::thread::sleep(Duration::from_millis(5));
    }
    let tab = &app.state.view.reader_tabs[0];
    assert_eq!((tab.page_index, tab.page_jump_input.as_str()), (1, "2"));
    assert!(tab.page_text.contains("Forwarded page two"));
}

/// 登记有可辨识正文的双页 PDF。
fn seed(root: &Path) {
    let path = root.join("sample.pdf");
    let pages = ["Forwarded page one", "Forwarded page two"].map(|text| SamplePageSpec::new(480., 640., &[text]));
    std::fs::write(&path, build_sample_pdf("Sample", &pages, &[])).unwrap();
    let mut store = WorkspaceService::open(root, root).unwrap();
    store.upsert_paper(serde_json::from_value(json!({
        "id":"source", "title":"Sample", "attachments":[{"id":"pdf", "kind":"pdf", "path":path}]
    })).unwrap());
    store.save_incremental().unwrap().into_result().unwrap();
}

//! 文献行目录附件安全收纳与重开回归。

use super::{fixtures::Desktop, processing::create_directory_link};
use litboard_app::LitBoardApp;
use litboard_ui::UiAction;
use std::{fs, path::Path};

/// 将目录落到可见文献行而非空白区。
#[test]
fn row_directory_drop_stores_snapshot_without_creating_tree() {
    let temp = tempfile::tempdir().unwrap();
    let library = temp.path().join("library");
    let source = temp.path().join("Snapshot");
    fs::create_dir_all(source.join("assets")).unwrap();
    fs::write(source.join("index.html"), "<html>Test</html>").unwrap();
    fs::write(source.join("assets/style.css"), "p { color: blue }").unwrap();
    fs::write(source.join("support.docx"), b"must remain attachment").unwrap();
    let mut desktop = Desktop::open(&library);
    desktop.app.state.dispatch(UiAction::SubmitPasteBibtex("@article{one,title={Snapshot parent}}".into()));
    desktop.render();
    let point = row_point(&desktop);
    desktop.drop_at(std::slice::from_ref(&source), point);
    desktop.render();
    desktop.drop_at(std::slice::from_ref(&source), row_point(&desktop));
    assert!(desktop.app.state.view.folders.is_empty());
    drop(desktop);
    fs::remove_dir_all(&source).unwrap();
    let reopened = LitBoardApp::open_library(&library, &library).unwrap();
    let papers = &reopened.state.view.visible_papers;
    assert_eq!(papers.len(), 1);
    assert_eq!(papers[0].attachments.len(), 1);
    let att = &papers[0].attachments[0];
    assert_eq!(att.kind, "snapshot");
    let stored = Path::new(&att.path);
    assert!(stored.starts_with(library.join("synced-attachments")));
    assert_eq!(fs::read_to_string(stored.join("assets/style.css")).unwrap(), "p { color: blue }");
    assert!(stored.join("index.html").is_file() && stored.join("support.docx").is_file());
}

/// 获取题名实际布局位置。
fn row_point(desktop: &Desktop) -> (f32, f32) {
    let tree = desktop.ctx.accessibility();
    let rect = tree.nodes.iter().filter(|(_, n)| n.label() == Some("Snapshot parent") || n.value() == Some("Snapshot parent"))
        .filter_map(|(_, n)| n.bounds()).find(|r| r.x0 > 240.0 && r.x0 < 900.0).unwrap();
    (rect.x0 as f32 + 5.0, (rect.y0 + rect.y1) as f32 / 2.0)
}

/// 链接和缓存目录整体拒绝且不留附件记录。
#[test]
fn directory_attachment_refuses_links_and_cache() {
    let temp = tempfile::tempdir().unwrap();
    let library = temp.path().join("library");
    let source = temp.path().join("Snapshot");
    let outside = temp.path().join("Outside");
    fs::create_dir_all(&source).unwrap();
    fs::create_dir_all(&outside).unwrap();
    fs::write(source.join("index.html"), "<html>Test</html>").unwrap();
    fs::write(outside.join("private.txt"), "outside").unwrap();
    let mut desktop = Desktop::open(&library);
    desktop.app.state.dispatch(UiAction::SubmitPasteBibtex("@article{one,title={Snapshot parent}}".into()));
    let pid = desktop.app.state.view.visible_papers[0].id.clone();
    let link = source.join("Link");
    let cache = source.join(".AI-CACHE");
    create_directory_link(&link, &outside);
    let action = UiAction::AttachFilesToPaper { paper_id: pid.clone(), paths: vec![source.to_string_lossy().into_owned()] };
    let message = desktop.app.state.dispatch(action.clone()).toast.unwrap();
    assert!(message.contains("链接"), "{message}");
    #[cfg(windows)]
    fs::remove_dir(&link).unwrap();
    #[cfg(unix)]
    fs::remove_file(&link).unwrap();
    fs::create_dir(&cache).unwrap();
    let message = desktop.app.state.dispatch(action).toast.unwrap();
    assert!(message.contains("缓存"), "{message}");
    assert!(desktop.app.state.view.visible_papers[0].attachments.is_empty());
    let item = library.join("synced-attachments/items").join(pid.as_str());
    assert_eq!(fs::read_dir(item).unwrap().count(), 0);
}

/// 模态详情抽屉遮挡期间不接收底层拖放。
#[test]
fn detail_drawer_blocks_directory_drop() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("Blocked");
    fs::create_dir(&source).unwrap();
    fs::write(source.join("sample.docx"), b"synthetic").unwrap();
    let mut desktop = Desktop::open(&temp.path().join("library"));
    desktop.app.state.view.detail_drawer_open = true;
    desktop.render();
    desktop.drop_at(&[source], (520.0, 450.0));
    assert!(desktop.app.state.view.folders.is_empty());
    assert!(desktop.app.state.view.visible_papers.is_empty());
}

/// 禁止把包含目标库的上级目录递归挂接。
#[test]
fn directory_attachment_rejects_source_containing_library() {
    let temp = tempfile::tempdir().unwrap();
    let library = temp.path().join("library");
    let mut desktop = Desktop::open(&library);
    desktop.app.state.dispatch(UiAction::SubmitPasteBibtex("@article{one,title={Snapshot parent}}".into()));
    let pid = desktop.app.state.view.visible_papers[0].id.clone();
    let action = UiAction::AttachFilesToPaper { paper_id: pid, paths: vec![temp.path().to_string_lossy().into_owned()] };
    let message = desktop.app.state.dispatch(action).toast.unwrap();
    assert!(message.contains("包含目标受管目录"), "{message}");
    assert!(desktop.app.state.view.visible_papers[0].attachments.is_empty());
}

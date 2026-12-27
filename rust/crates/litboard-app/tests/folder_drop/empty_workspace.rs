//! 验证空工作区接收文件和目录后的恢复行为。

use super::{AppState, Desktop, assert_imported_tree, assert_reopened_documents, prepare_mixed_source, write_pdf};
use litboard_ui::{UiAction, WorkspaceAction, WorkspaceTab};
use std::path::Path;

/// 关闭最后一个库标签，保留当前窗口。
fn close_last_tab(app: &mut AppState) {
    app.dispatch(UiAction::Workspace(WorkspaceAction::CloseFocused));
    assert!(app.view.workspace.active().is_none());
}

/// 空工作区接收侧栏空处的实际文件拖放。
#[test]
fn empty_workspace_folder_drop_reveals_imported_library() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("SourceRoot");
    let library = temp.path().join("library");
    prepare_mixed_source(&source);
    let pdf = source.join("root.pdf");
    let original = std::fs::read(&pdf).unwrap();
    let mut desktop = Desktop::open(&library);
    close_last_tab(&mut desktop.app.state);
    desktop.render();
    let (x, top) = desktop.folder_point("我的文件夹");
    desktop.drop_at(&[source], (x, top + 300.0));
    assert_eq!(desktop.app.state.view.stats.total_active, 3);
    assert!(matches!(desktop.app.state.view.workspace.active(), Some(WorkspaceTab::Library(_))));
    assert_imported_tree(&desktop.app.state);
    assert_eq!(std::fs::read(pdf).unwrap(), original);
    drop(desktop);
    assert_reopened_documents(&library);
}

/// 选择器只有选定文件夹后才打开库标签。
#[test]
fn empty_workspace_folder_picker_reveals_imported_library() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("SourceRoot");
    prepare_mixed_source(&source);
    let mut desktop = Desktop::open(&temp.path().join("library"));
    close_last_tab(&mut desktop.app.state);
    let app = &mut desktop.app.state;
    let request = app.dispatch(UiAction::RequestImportFolderDialog);
    assert!(matches!(request.file_dialog, Some(litboard_platform::DialogRequest::PickFolder)));
    app.complete_folder_import_dialog(Vec::new()).unwrap();
    assert!(app.view.workspace.active().is_none());
    app.dispatch(UiAction::RequestImportFolderDialog);
    app.complete_folder_import_dialog(vec![source]).unwrap();
    desktop.wait_for_folder_import();
    assert!(matches!(desktop.app.state.view.workspace.active(), Some(WorkspaceTab::Library(_))));
    assert_imported_tree(&desktop.app.state);
}

/// 演示窗口真实拖入目录，重拖时按指纹匹配。
#[test]
fn demo_folder_drop_imports_nested_files_for_the_session() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("SourceRoot");
    prepare_mixed_source(&source);
    std::fs::create_dir(source.join("BrokenDir")).unwrap();
    std::fs::write(source.join("BrokenDir").join("bad.epub"), b"not an EPUB").unwrap();
    let mut desktop = Desktop::demo();
    close_last_tab(&mut desktop.app.state);
    desktop.render();
    let (x, top) = desktop.folder_point("我的文件夹");
    desktop.drop_at(std::slice::from_ref(&source), (x, top + 300.0));
    assert_eq!(desktop.app.state.view.stats.total_active, 3, "{:?}", desktop.app.state.view.status_banner);
    assert!(matches!(desktop.app.state.view.workspace.active(), Some(WorkspaceTab::Library(_))));
    desktop.render();
    let blank = desktop.library_blank_point();
    desktop.drop_at(std::slice::from_ref(&source), blank);
    let view = &desktop.app.state.view;
    assert_eq!(view.visible_papers.len(), 3);
    assert!(view.status_banner.as_deref().unwrap().contains("新增 0 篇、匹配 3 篇"));
    assert!(view.status_banner.as_deref().unwrap().contains("仅在本次演示会话"));
    let root = view.folders.iter().find(|f| f.name == "SourceRoot").unwrap();
    assert!(root.parent_id.is_empty());
    assert!(view.folders.iter().any(|f| f.name == "Child" && f.parent_id == root.id));
    assert!(!view.folders.iter().any(|f| f.name == "BrokenDir"));
    for paper in &view.visible_papers {
        assert_eq!(paper.attachments.len(), 1);
        let path = Path::new(&paper.attachments[0].path);
        assert!(path.is_file() && !path.starts_with(&source));
    }
}

/// 空窗的真实拖放只为有效 PDF 打开库标签。
#[test]
fn empty_workspace_pdf_drop_only_reveals_a_successful_import() {
    let temp = tempfile::tempdir().unwrap();
    let invalid = temp.path().join("bad.epub");
    std::fs::write(&invalid, b"not an EPUB").unwrap();
    let good = temp.path().join("good.pdf");
    write_pdf(&good, "Dropped PDF");
    let mut desktop = Desktop::open(&temp.path().join("library"));
    close_last_tab(&mut desktop.app.state);
    desktop.render();
    desktop.drop_at(&[invalid], (520.0, 450.0));
    assert!(desktop.app.state.view.workspace.active().is_none());
    desktop.drop_at(&[good], (520.0, 450.0));
    assert_eq!(desktop.app.state.view.stats.total_active, 1);
    assert!(matches!(desktop.app.state.view.workspace.active(), Some(WorkspaceTab::Library(_))));
    assert_eq!(desktop.app.state.view.visible_papers[0].title, "Dropped PDF");
}

/// 从 Ctrl+O 回传路径，取消和无效文件保留空窗。
#[test]
fn empty_workspace_pdf_picker_only_reveals_a_successful_import() {
    let temp = tempfile::tempdir().unwrap();
    let invalid = temp.path().join("bad.epub");
    std::fs::write(&invalid, b"not an EPUB").unwrap();
    let good = temp.path().join("good.pdf");
    write_pdf(&good, "Picked PDF");
    let mut desktop = Desktop::open(&temp.path().join("library"));
    close_last_tab(&mut desktop.app.state);
    desktop.render();
    desktop.choose_import_files(Vec::new());
    assert!(desktop.app.state.view.workspace.active().is_none());
    desktop.choose_import_files(vec![invalid]);
    assert!(desktop.app.state.view.workspace.active().is_none());
    desktop.choose_import_files(vec![good]);
    assert_eq!(desktop.app.state.view.stats.total_active, 1);
    assert!(matches!(desktop.app.state.view.workspace.active(), Some(WorkspaceTab::Library(_))));
    assert_eq!(desktop.app.state.view.visible_papers[0].title, "Picked PDF");
}

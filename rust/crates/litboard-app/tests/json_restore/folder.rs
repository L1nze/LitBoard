//! 文件夹导入期间阻止恢复。

use super::support::{TestLibrary, assert_original};
use litboard_app::AppState;
use litboard_ui::{IntegrationAction, UiAction};
use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// 验证文件夹导入扫描和处理期间均阻止整库恢复。
#[test]
fn running_folder_import_blocks_json_restore() {
    let tmp = TestLibrary::new();
    tmp.seed();
    let source = folder_source(&tmp);
    let mut app = tmp.open();
    app.start_folder_import(vec![source.clone()], None).unwrap();
    assert_folder_import_blocks_selection(&mut app, &tmp);
    app.dispatch(UiAction::Integration(IntegrationAction::CancelFolderImport));
    assert_original(&app);
    app.import_local_files(&[tmp.backup()]);
    assert!(app.view.restore_json_prompt.is_some());
    app.start_folder_import(vec![source], None).unwrap();
    let msg = app.dispatch(UiAction::ConfirmJsonRestore).toast.unwrap();
    assert!(msg.contains("文件夹导入"), "{msg}");
    assert_original(&app);
    wait_first_document(&mut app);
    assert_folder_import_blocks_selection(&mut app, &tmp);
    app.dispatch(UiAction::Integration(IntegrationAction::CancelFolderImport));
    assert!(app.poll_folder_import().is_none());
    drop(app);
    assert_eq!(tmp.open().view.visible_papers.len(), 2);
}

/// 创建含两份PDF的目录导入样本。
fn folder_source(tmp: &TestLibrary) -> PathBuf {
    let source = tmp.0.join("import-folder");
    fs::create_dir(&source).unwrap();
    for (name, title) in [("a.pdf", "First folder document"), ("b.pdf", "Second folder document")] {
        fs::rename(tmp.pdf(name, title), source.join(name)).unwrap();
    }
    source
}

/// 核对目录导入期间选中备份时拒绝恢复预览。
fn assert_folder_import_blocks_selection(app: &mut AppState, tmp: &TestLibrary) {
    let msg = app.import_local_files(&[tmp.backup()]);
    assert!(msg.contains("文件夹导入"), "{msg}");
    assert!(app.view.restore_json_prompt.is_none());
}

/// 轮询至首篇目录文献已入库并核对导入仍进行。
fn wait_first_document(app: &mut AppState) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while app.view.visible_papers.len() == 1
        && app.view.integrations.folder_import_running && Instant::now() < deadline {
        app.poll_folder_import();
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(app.view.visible_papers.len(), 2);
    assert!(app.view.integrations.folder_import_running);
}

//! 扫描剪枝、单文件失败、冲突与取消回归。

use super::fixtures::{Desktop, write_pdf};
use litboard_app::{AppState, LitBoardApp};
use litboard_import::folder::scan_document_paths;
use litboard_ui::{IntegrationAction, UiAction};
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

/// 扫描覆盖旧版格式、链接、重复根与取消。
#[test]
fn scanner_skips_links_and_nested_roots() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("Root");
    let child = source.join("Child");
    let outside = temp.path().join("Outside");
    std::fs::create_dir_all(&child).unwrap();
    std::fs::create_dir(&outside).unwrap();
    for ext in ["PDF", "epub", "djvu", "mobi", "azw3", "doc", "docx", "odt", "rtf", "txt"] {
        std::fs::write(child.join(format!("sample.{ext}")), ext.as_bytes()).unwrap();
    }
    std::fs::write(outside.join("unexpected.pdf"), b"outside").unwrap();
    std::fs::create_dir(source.join(".hidden")).unwrap();
    std::fs::write(source.join(".hidden").join("skip.pdf"), b"hidden").unwrap();
    std::fs::write(source.join(".hidden.pdf"), b"hidden").unwrap();
    let link = source.join("Link");
    create_directory_link(&link, &outside);
    let roots = [child, source.clone(), source, link.clone(), temp.path().join("MissingSource")];
    let scan = scan_document_paths(&roots, &AtomicBool::new(false)).unwrap();
    assert_eq!(scan.documents.len(), 9);
    assert!(scan.documents.iter().all(|file| file.folders == ["Root", "Child"]));
    assert_eq!(scan.errors.len(), 1);
    assert_eq!((scan.skipped_hidden, scan.skipped_unsupported, scan.skipped_links), (2, 1, 2));
    assert!(scan.errors[0].contains("MissingSource"));
    assert!(scan_document_paths(&roots, &AtomicBool::new(true)).is_err());
    #[cfg(windows)]
    std::fs::remove_dir(&link).unwrap();
    #[cfg(unix)]
    std::fs::remove_file(&link).unwrap();
}

/// 在Windows上创建目录联接供扫描测试。
#[cfg(windows)]
pub(super) fn create_directory_link(link: &Path, outside: &Path) {
    let result = std::process::Command::new("cmd.exe").args(["/C", "mklink", "/J"])
        .arg(link).arg(outside).output().unwrap();
    assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
}

/// 在Unix上创建目录符号链接供扫描测试。
#[cfg(unix)]
pub(super) fn create_directory_link(link: &Path, outside: &Path) {
    std::os::unix::fs::symlink(outside, link).unwrap();
}

/// 损坏文档跳过，后续有效文档成功入库且空枝剪去。
#[test]
fn invalid_document_does_not_abort_batch() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("Source");
    std::fs::create_dir_all(source.join("BadBranch")).unwrap();
    std::fs::write(source.join("ignored.txt"), b"unsupported").unwrap();
    std::fs::write(source.join(".hidden.pdf"), b"hidden").unwrap();
    std::fs::write(source.join("BadBranch").join("broken.epub"), b"invalid zip").unwrap();
    write_pdf(&source.join("Z-good.pdf"), "Valid after broken");
    let mut desktop = Desktop::open(&temp.path().join("library"));
    desktop.drop_at(&[source], (520.0, 450.0));
    let view = &desktop.app.state.view;
    assert_eq!(view.visible_papers.len(), 1, "{:?}", view.status_banner);
    assert_eq!(view.folders.len(), 1);
    let summary = view.status_banner.as_deref().unwrap();
    assert!(summary.contains("失败 1 个") && summary.contains("broken.epub"), "{summary}");
    assert!(summary.contains("跳过隐藏项 1") && summary.contains("跳过不支持的文件 1"), "{summary}");
}

/// 扫描后消失的文件报错，剩余文件继续处理。
#[test]
fn disappeared_source_does_not_abort_batch() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("Source");
    let library = temp.path().join("library");
    std::fs::create_dir(&source).unwrap();
    std::fs::create_dir(&library).unwrap();
    let removed = source.join("A-missing.pdf");
    write_pdf(&removed, "Missing after scan");
    write_pdf(&source.join("Z-valid.pdf"), "Remaining article");
    let mut state = LitBoardApp::open_library(&library, &library).unwrap().state;
    state.start_folder_import(vec![source], None).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    wait_for_scan(&mut state, deadline);
    assert!(state.view.status_banner.as_deref().unwrap().contains("0/2"));
    std::fs::remove_file(removed).unwrap();
    while state.view.integrations.folder_import_running && Instant::now() < deadline {
        state.poll_folder_import();
    }
    assert!(!state.view.integrations.folder_import_running);
    assert_eq!(state.view.visible_papers.len(), 1);
    let summary = state.view.status_banner.as_deref().unwrap();
    assert!(summary.contains("失败 1 个") && summary.contains("A-missing.pdf")
        && summary.contains("读取源文件失败"), "{summary}");
}

/// 轮询目录导入直至扫描阶段结束或超时。
fn wait_for_scan(state: &mut AppState, deadline: Instant) {
    while state.view.status_banner.as_deref().is_some_and(|text| text.contains("正在扫描"))
        && Instant::now() < deadline
    {
        state.poll_folder_import();
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// 持久化冲突中止后续导入并保留其他窗口提交。
#[test]
fn persistence_conflict_stops_batch() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("Source");
    let library = temp.path().join("library");
    std::fs::create_dir(&source).unwrap();
    let duplicate = source.join("A-existing.pdf");
    write_pdf(&duplicate, "Original article");
    write_pdf(&source.join("Z-new.pdf"), "Must not be imported");
    let mut desktop = Desktop::open(&library);
    desktop.app.state.import_local_files(&[duplicate]);
    let mut other = litboard_library::WorkspaceService::open(&library, &library).unwrap();
    let mut paper = other.workspace().papers[0].clone();
    paper.title = "Other window edit".into();
    other.upsert_paper(paper);
    other.save_incremental().unwrap().into_result().unwrap();
    drop(other);
    desktop.drop_at(&[source], (520.0, 450.0));
    let summary = desktop.app.state.view.status_banner.as_deref().unwrap();
    assert!(summary.contains("已中止") && summary.contains("冲突"), "{summary}");
    assert!(desktop.app.state.has_unsaved_library_changes());
    drop(desktop);
    let reopened = LitBoardApp::open_library(&library, &library).unwrap();
    assert_eq!(reopened.state.view.visible_papers.len(), 1);
    assert_eq!(reopened.state.view.visible_papers[0].title, "Other window edit");
}

/// 扫描取消不写库，处理阶段取消保留已提交文档。
#[test]
fn cancellation_preserves_only_completed_documents() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("ImportRoot");
    let library = temp.path().join("library");
    std::fs::create_dir_all(source.join("ZChild")).unwrap();
    std::fs::create_dir_all(&library).unwrap();
    write_pdf(&source.join("A.pdf"), "First article");
    write_pdf(&source.join("ZChild").join("B.pdf"), "Second article");
    let mut state = LitBoardApp::open_library(&library, &library).unwrap().state;
    state.start_folder_import(vec![source.clone()], None).unwrap();
    assert!(state.start_folder_import(vec![source.clone()], None).unwrap_err().contains("已有目录导入任务"));
    state.dispatch(UiAction::Integration(IntegrationAction::CancelFolderImport));
    assert!(state.view.folders.is_empty() && state.view.visible_papers.is_empty());
    assert!(!state.view.integrations.folder_import_running);
    state.start_folder_import(vec![source], None).unwrap();
    wait_for_first_document(&mut state);
    assert_eq!(state.view.visible_papers.len(), 1);
    assert!(state.view.status_banner.as_deref().unwrap().contains("1/2"));
    state.dispatch(UiAction::Integration(IntegrationAction::CancelFolderImport));
    assert!(state.view.status_banner.as_deref().unwrap().contains("已取消（1/2）"));
    assert!(state.view.status_banner.as_deref().unwrap().contains("未处理 1 个"));
    assert!(state.poll_folder_import().is_none());
    drop(state);
    let reopened = LitBoardApp::open_library(&library, &library).unwrap();
    assert_eq!(reopened.state.view.visible_papers.len(), 1);
    assert_eq!(reopened.state.view.folders.len(), 1);
}

/// 轮询目录导入直至首篇文献出现或任务结束。
fn wait_for_first_document(state: &mut AppState) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while state.view.visible_papers.is_empty() && state.view.integrations.folder_import_running
        && Instant::now() < deadline
    {
        state.poll_folder_import();
        std::thread::sleep(Duration::from_millis(1));
    }
}

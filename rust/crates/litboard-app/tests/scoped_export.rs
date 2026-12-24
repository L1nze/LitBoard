//! 隔离验证文献文件导出和启动自动同步。

use litboard_app::{AppState, app_settings::{AppSettings, save_settings_atomic}};
use litboard_library::WorkspaceService;
use litboard_platform::{ClipboardAction, DialogRequest};
use litboard_ui::{ExportFormat::*, ExportTarget::*, GovAction, IntegrationAction::*, LibraryScope, UiAction};
use serde_json::json;
use std::fs;
use std::path::Path;
use std::time::Duration;

/// 准备父子目录、无目录及回收站样本。
fn sample() -> tempfile::TempDir {
    let evidence = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../.tmp/solFix20261224/evidence/exports");
    fs::create_dir_all(&evidence).unwrap();
    let root = tempfile::tempdir_in(evidence.canonicalize().unwrap()).unwrap();
    let path = root.path();
    let pdf = path.join("source.pdf");
    fs::write(&pdf, b"%PDF-1.7\nsynthetic").unwrap();
    let mut svc = WorkspaceService::open(path, path).unwrap();
    svc.replace_all(serde_json::from_value(json!({
        "folders": [{"id":"parent","name":"Parent"},{"id":"child","parentId":"parent","name":"Child"}],
        "papers": [
            {"id":"first","title":"First Paper","folderIds":["parent","child"]},
            {"id":"second","title":"Second Paper","folderIds":["child"],"lastReadAt":30,
             "attachments":[{"id":"main","kind":"pdf","path":pdf}]},
            {"id":"outside","title":"Other Paper"},
            {"id":"deleted","title":"Deleted Paper","deletedAt":50,"folderIds":["parent"]}
        ]
    })).unwrap()).unwrap();
    root
}

/// 配置自动导出并等待启动检查完成。
fn open_with_bib(root: &Path, path: &Path) -> AppState {
    let settings = AppSettings { bib_export_path: path.to_string_lossy().into_owned(), ..Default::default() };
    save_settings_atomic(root, &settings).unwrap();
    let mut app = AppState::open_library(root, root).unwrap();
    app.wait_for_background_jobs(Duration::from_secs(5));
    app
}

/// 文件选择后改变勾选，确认内容仍为原选区。
#[test]
fn checked_and_visible_exports_are_frozen() {
    let root = sample();
    let mut app = AppState::open_library(root.path(), root.path()).unwrap();
    app.dispatch(UiAction::SelectScope(LibraryScope::Unfiled));
    app.dispatch(UiAction::Governance(GovAction::SelectAllVisible));
    app.view.export_dialog_open = true;
    for (target, fmt, name) in [(Checked, Ris, "subset.ris"), (Visible, Bibtex, "subset.bib")] {
        app.view.export_target = target;
        app.dispatch(UiAction::SelectExportFormat(fmt));
        let ClipboardAction::CopyText(text) = app.dispatch(UiAction::ExecuteExport(fmt)).clipboard.unwrap();
        assert!(text.contains("Other Paper") && !text.contains("First Paper"));
        assert!(matches!(app.dispatch(UiAction::Integration(RequestLibraryExport(fmt))).file_dialog,
            Some(DialogRequest::SaveExport { .. })));
        app.dispatch(UiAction::Governance(GovAction::ClearChecked));
        app.dispatch(UiAction::SelectScope(LibraryScope::All));
        let path = root.path().join(name);
        app.dispatch(UiAction::Integration(ExportLibraryTo(fmt, path.clone())));
        assert_eq!(fs::read_to_string(path).unwrap(), text);
        app.dispatch(UiAction::SelectScope(LibraryScope::Unfiled));
    }
}

/// 菜单文件独立于筛选，子目录只计一次。
#[test]
fn folder_scope_and_row_exports() {
    let root = sample();
    let mut app = AppState::open_library(root.path(), root.path()).unwrap();
    app.dispatch(UiAction::SelectScope(LibraryScope::Unfiled));
    let row = app.view.visible_papers[0].id.clone();
    for (target, name, titles) in [
        (Folder("parent".into()), "folder.bib", vec!["First Paper", "Second Paper"]),
        (Scope(LibraryScope::Recent), "recent.bib", vec!["Second Paper"]),
        (Papers(vec![row]), "row.bib", vec!["Other Paper"]),
    ] {
        let fx = app.dispatch(UiAction::Integration(RequestScopedExport(target, Some(Bibtex))));
        assert!(fx.file_dialog.is_some(), "{:?}", fx.toast);
        let path = root.path().join(name);
        app.dispatch(UiAction::Integration(ExportLibraryTo(Bibtex, path.clone())));
        let text = fs::read_to_string(path).unwrap();
        assert_eq!(text.matches("@article").count(), titles.len(), "{text}");
        assert!(titles.iter().all(|title| text.contains(title)));
    }
    assert!(app.dispatch(UiAction::Integration(RequestScopedExport(Scope(LibraryScope::Trash), Some(Ris)))).file_dialog.is_none());
}

/// 主 PDF 清单与文本选择器独立，取消不会留下旧目标。
#[test]
fn independent_pickers_and_cancel() {
    let root = sample();
    let mut app = AppState::open_library(root.path(), root.path()).unwrap();
    let target = Folder("parent".into());
    assert!(app.dispatch(UiAction::Integration(RequestScopedExport(target.clone(), None))).open_pdf_export_dialog);
    assert!(app.dispatch(UiAction::Integration(RequestScopedExport(target, Some(Ris)))).file_dialog.is_some());
    assert!(app.dispatch(UiAction::Integration(RequestLibraryExport(Bibtex))).file_dialog.is_none());
    app.dispatch(UiAction::Integration(CancelLibraryExport));
    let no_file = root.path().join("cancelled.ris");
    app.dispatch(UiAction::Integration(ExportLibraryTo(Ris, no_file.clone())));
    assert!(!no_file.exists());
    app.dispatch(UiAction::SelectScope(LibraryScope::Trash));
    let dir = root.path().join("pdfs");
    fs::create_dir(&dir).unwrap();
    app.dispatch(UiAction::Integration(ExportPdfsTo(Some(dir.clone()))));
    app.wait_for_background_jobs(Duration::from_secs(5));
    let files: Vec<_> = fs::read_dir(dir).unwrap().map(|f| f.unwrap().path()).collect();
    assert_eq!(files.len(), 1);
    assert_eq!(fs::read(&files[0]).unwrap(), fs::read(root.path().join("source.pdf")).unwrap());
}

/// 缺失和陈旧文件补写，内容相同时保留原文件。
#[test]
fn startup_reconciles_without_rewriting_identical_bytes() {
    let root = sample();
    let path = root.path().join("library.bib");
    drop(open_with_bib(root.path(), &path));
    let expected = fs::read_to_string(&path).unwrap();
    assert!(expected.contains("First Paper") && !expected.contains("Deleted Paper"));
    fs::write(&path, "stale").unwrap();
    drop(open_with_bib(root.path(), &path));
    assert_eq!(fs::read_to_string(&path).unwrap(), expected);
    let modified = fs::metadata(&path).unwrap().modified().unwrap();
    let mut app = open_with_bib(root.path(), &path);
    assert!(app.view.settings.bib_export_status.contains("内容一致"));
    assert_eq!(fs::metadata(&path).unwrap().modified().unwrap(), modified);
    app.dispatch(UiAction::Integration(RequestScopedExport(Scope(LibraryScope::Recent), Some(Bibtex))));
    let fx = app.dispatch(UiAction::Integration(ExportLibraryTo(Bibtex, path.clone())));
    assert!(fx.toast.unwrap().contains("自动同步"));
    assert_eq!(fs::read_to_string(path).unwrap(), expected);
}

/// 选择错误格式或目录时保留原文件，启动错误可见。
#[test]
fn failed_exports_preserve_targets() {
    let root = sample();
    let db = root.path().join("litboard.sqlite");
    let mut app = open_with_bib(root.path(), &db);
    assert!(app.view.settings.bib_export_status.contains("失败"));
    let before = fs::read(&db).unwrap();
    app.dispatch(UiAction::Integration(RequestLibraryExport(Bibtex)));
    let fx = app.dispatch(UiAction::Integration(ExportLibraryTo(Bibtex, db.clone())));
    assert!(fx.toast.unwrap().contains("自动同步"));
    assert_eq!(fs::read(db).unwrap(), before);
    let invalid = root.path().join("directory.bib");
    fs::create_dir(&invalid).unwrap();
    app.dispatch(UiAction::Integration(RequestLibraryExport(Bibtex)));
    let fx = app.dispatch(UiAction::Integration(ExportLibraryTo(Bibtex, invalid.clone())));
    assert!(fx.toast.unwrap().contains("失败") && invalid.is_dir());
}

/// 损坏文献行无法启动时不得清空既有书目。
#[test]
fn corrupt_library_cannot_replace_bib() {
    let root = sample();
    let path = root.path().join("keep.bib");
    drop(open_with_bib(root.path(), &path));
    fs::write(&path, b"preserve").unwrap();
    let db = rusqlite::Connection::open(root.path().join("litboard.sqlite")).unwrap();
    db.execute("UPDATE papers SET data='{' WHERE id='first'", []).unwrap();
    drop(db);
    assert!(AppState::open_library(root.path(), root.path()).is_err());
    assert_eq!(fs::read(path).unwrap(), b"preserve");
}

//! Zotero 两种本地导入入口、核对报告和保存对话框回传的隔离测试。
#![forbid(unsafe_code)]
#[allow(dead_code)]
mod common;

use litboard_app::AppState;
use litboard_library::WorkspaceService;
use litboard_ui::{SettingsAction, UiAction};
use litboard_ui::settings_state::ZoteroReportView;
use std::path::{Path, PathBuf};

/// 创建含文献、异常附件及未转换字段的模拟Zotero库。
fn fixture(root: &Path) -> PathBuf {
    let dir = root.join("zotero");
    let sqlite = common::create_sample_zotero_sqlite(&dir);
    rusqlite::Connection::open(&sqlite).unwrap().execute_batch(
        "INSERT INTO itemTypes VALUES (2,'attachment'),(3,'note'),(4,'annotation');
         INSERT INTO items VALUES (20,1,'OTHER001'),(30,1,'BROKEN01'),(11,2,'FOUND001'),(12,2,'MISS0001'),(13,2,'REL00001'),(14,2,'BADPATH1'),(15,2,'ORPHAN01'),(16,3,'NOTE0001'),(17,2,'BADATT01'),(18,4,'ANN00001');
         INSERT INTO fields VALUES (4,'unsupportedField'),(5,'url');
         INSERT INTO itemDataValues VALUES (4,'10.1000/second'),(5,'unknown date'),(6,'source value'),(7,'https://example.invalid/paper'),(8,X'FF');
         INSERT INTO itemData VALUES (20,1,1),(20,3,4),(20,2,5),(20,4,6),(20,5,7),(30,1,8);
         INSERT INTO itemAttachments VALUES (11,10,'application/pdf','storage:present.pdf'),(12,10,'application/pdf','storage:missing.pdf'),
         (13,10,'application/pdf','attachments:relative.pdf'),(14,10,'application/pdf','storage:../escape.pdf'),(15,999,'application/pdf','storage:orphan.pdf'),(17,10,'application/pdf',X'FF');
         ALTER TABLE itemAnnotations ADD COLUMN position TEXT;
         INSERT INTO itemAnnotations VALUES (18,11,'highlight','#ffd400','excerpt','comment','2','{\"rects\":[[1,2,3,4]]}');
         INSERT INTO itemNotes VALUES (16,10,'Source note','<p><img src=\"sample.png\" /></p>');
         CREATE TABLE tags(tagID INTEGER,name TEXT); CREATE TABLE itemTags(itemID INTEGER,tagID INTEGER);
         INSERT INTO tags VALUES (1,'ZoteroTag'); INSERT INTO itemTags VALUES (10,1);"
    ).unwrap();
    let storage = dir.join("storage/FOUND001");
    std::fs::create_dir_all(&storage).unwrap();
    std::fs::write(storage.join("present.pdf"), b"synthetic PDF").unwrap();
    dir
}

/// 打开隔离应用并设置Zotero导入源目录。
fn open(root: &Path, dir: &Path) -> AppState {
    let mut app = AppState::open_library(&root.join("cfg"), &root.join("lib")).unwrap();
    app.view.settings.zotero_dir = dir.to_string_lossy().into_owned();
    app
}

/// 构造启用标签、文件夹和笔记选项的导入确认动作。
fn confirm() -> SettingsAction {
    SettingsAction::ConfirmZoteroImport { import_tags: true, import_folders: true, import_notes: true }
}

/// 将设置动作派发给应用状态。
fn dispatch(app: &mut AppState, action: SettingsAction) {
    app.dispatch(UiAction::Settings(action));
}

/// 检查报告是否包含指定类别、条目标识及原因。
fn has_issue(report: &ZoteroReportView, category: &str, key: &str, reason: &str) -> bool {
    report.rows.iter().any(|row| row.category == category && row.key == key && row.detail.contains(reason))
}

/// 核对本地导入报告的缺失、跳过、失败及未转换详情。
fn assert_local_report(report: &ZoteroReportView) {
    assert_eq!(report.operation, "local-import");
    assert_eq!(report.status, "partial");
    assert!(has_issue(report, "missing", "MISS0001", "源文件不存在"));
    assert!(has_issue(report, "missing", "REL00001", "相对路径"));
    assert!(has_issue(report, "missing", "BADPATH1", "路径非法"));
    assert!(has_issue(report, "skipped", "ORPHAN01", "父条目"));
    assert!(has_issue(report, "failed", "BROKEN01", "字段"));
    assert!(has_issue(report, "failed", "BADATT01", "字段"));
    assert!(has_issue(report, "unconverted", "ANN00001", "position"));
    assert!(has_issue(report, "unconverted", "OTHER001", "date"));
    assert!(has_issue(report, "unconverted", "OTHER001", "unsupportedField"));
    assert!(has_issue(report, "unconverted", "NOTE0001", "源 HTML"));
}

/// 重开核对独立文献身份、标签、附件路径和网址持久化。
fn assert_persisted(root: &Path) {
    let svc = WorkspaceService::open(&root.join("cfg"), &root.join("lib")).unwrap();
    let ws = svc.workspace();
    assert_eq!(ws.papers.len(), 2, "同名但 DOI 和 Zotero 键不同的文献均应保留");
    let paper = ws.papers.iter().find(|p| p.zotero_key == "ZOTKEY01").unwrap();
    assert!(paper.tags.iter().any(|tag| tag == "ZoteroTag"));
    assert_eq!(paper.attachments.len(), 4);
    for a in &paper.attachments {
        if a.zotero_key.as_deref() == Some("FOUND001") {
            assert!(Path::new(&a.path).is_file());
            assert!(Path::new(&a.path).canonicalize().unwrap().starts_with(root.join("cfg/synced-attachments").canonicalize().unwrap()));
        } else { assert!(a.path.is_empty()); }
    }
    assert_eq!(ws.papers.iter().find(|p| p.zotero_key == "OTHER001").unwrap().url, "https://example.invalid/paper");
}

/// 验证直接导入和预览确认的诊断报告及持久化结果一致。
#[test]
fn direct_and_confirmed_import_share_diagnostics_and_persistence() {
    let temp = tempfile::tempdir().unwrap();
    let dir = fixture(temp.path());
    let (a, b) = (temp.path().join("direct"), temp.path().join("preview"));
    let mut direct = open(&a, &dir);
    dispatch(&mut direct, SettingsAction::ImportZotero);
    let report = direct.view.settings.zotero_report.clone().unwrap();
    assert_local_report(&report);
    let mut preview = open(&b, &dir);
    dispatch(&mut preview, SettingsAction::ScanZoteroPreview);
    let scanned = preview.view.settings.zotero_preview.as_ref().unwrap();
    assert_eq!((scanned.new_count, scanned.dup_count, scanned.missing_count), (2, 0, 3));
    assert!(scanned.issue_count >= 4);
    assert!(preview.view.visible_papers.is_empty());
    assert!(!b.join("cfg/synced-attachments").exists());
    dispatch(&mut preview, confirm());
    assert_eq!(preview.view.settings.zotero_report.as_ref(), Some(&report));
    drop(direct);
    drop(preview);
    std::fs::rename(dir.join("storage/FOUND001/present.pdf"), dir.join("storage/FOUND001/moved.pdf")).unwrap();
    assert_persisted(&a);
    assert_persisted(&b);
}

/// 验证报告导出可取消，保存后拒绝覆盖既有文件及数据库。
#[test]
fn report_export_cancel_and_no_overwrite_are_safe() {
    let root = tempfile::tempdir().unwrap();
    let dir = fixture(root.path());
    let mut app = open(root.path(), &dir);
    dispatch(&mut app, SettingsAction::ImportZotero);
    let request = |app: &mut AppState| app.dispatch(UiAction::Settings(SettingsAction::ExportZoteroReport));
    assert_eq!(request(&mut app).settings_file_dialog.as_deref(), Some("zotero-report"));
    assert!(app.finish_zotero_report_export(None).toast.is_none());
    let path = root.path().join("report.json");
    request(&mut app);
    assert!(app.finish_zotero_report_export(Some(&path)).toast.unwrap().contains("已保存"));
    let bytes = std::fs::read(&path).unwrap();
    let report: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(report["status"], "partial");
    assert_eq!(report["counts"]["papersAdded"], 2);
    assert!(report["rows"].as_array().unwrap().iter().any(|row| row["key"] == "ORPHAN01"));
    request(&mut app);
    assert!(app.finish_zotero_report_export(Some(&path)).toast.unwrap().contains("保存失败"));
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    let db = root.path().join("lib/litboard.sqlite");
    request(&mut app);
    assert!(app.finish_zotero_report_export(Some(&db)).toast.unwrap().contains("保存失败"));
}

/// 验证取消导入或数据库提交失败均不发布成功计数。
#[test]
fn cancel_and_failed_sqlite_commit_publish_no_success_counts() {
    let root = tempfile::tempdir().unwrap();
    let dir = fixture(root.path());
    let mut app = open(root.path(), &dir);
    dispatch(&mut app, SettingsAction::ScanZoteroPreview);
    dispatch(&mut app, SettingsAction::CancelZoteroPreview);
    dispatch(&mut app, confirm());
    assert!(app.view.settings.zotero_report.is_none());
    assert!(app.view.visible_papers.is_empty());
    rusqlite::Connection::open(root.path().join("lib/litboard.sqlite")).unwrap().execute_batch(
        "CREATE TRIGGER refuse_zotero BEFORE INSERT ON papers BEGIN SELECT RAISE(ABORT,'mock write failure'); END;").unwrap();
    dispatch(&mut app, SettingsAction::ImportZotero);
    let report = app.view.settings.zotero_report.as_ref().unwrap();
    assert_eq!(report.status, "failed");
    assert!(!report.counts.iter().any(|(key, count)| key == "papersAdded" && *count > 0));
    assert!(has_issue(report, "failed", "", "未能提交"));
    assert!(!root.path().join("cfg/synced-attachments").exists());
    assert!(app.view.visible_papers.is_empty());
    drop(app);
    assert!(open(root.path(), &dir).view.visible_papers.is_empty());
}

/// 验证重新导入报告本地字段保留并补齐缺失附件。
#[test]
fn reimport_reports_preserved_local_fields_and_recovers_missing_attachment() {
    let root = tempfile::tempdir().unwrap();
    let dir = fixture(root.path());
    let mut app = open(root.path(), &dir);
    dispatch(&mut app, SettingsAction::ImportZotero);
    let missing_dir = dir.join("storage/MISS0001");
    std::fs::create_dir_all(&missing_dir).unwrap();
    std::fs::write(missing_dir.join("missing.pdf"), b"recovered synthetic PDF").unwrap();
    rusqlite::Connection::open(dir.join("zotero.sqlite")).unwrap().execute(
        "UPDATE itemDataValues SET value='Zotero changed title' WHERE valueID=1", []).unwrap();
    dispatch(&mut app, SettingsAction::ImportZotero);
    let report = app.view.settings.zotero_report.as_ref().unwrap();
    assert!(has_issue(report, "conflict", "ZOTKEY01", "title"));
    assert!(has_issue(report, "restored", "MISS0001", "补齐"));
    assert!(!report.rows.iter().any(|row| row.key == "MISS0001" && row.category == "missing"));
    drop(app);
    let svc = WorkspaceService::open(&root.path().join("cfg"), &root.path().join("lib")).unwrap();
    let paper = svc.workspace().papers.iter().find(|p| p.zotero_key == "ZOTKEY01").unwrap();
    assert_eq!(paper.title, "Zotero Imported Rust Paper");
    let att = paper.attachments.iter().find(|a| a.zotero_key.as_deref() == Some("MISS0001")).unwrap();
    assert!(Path::new(&att.path).is_file());
    assert_eq!(svc.workspace().papers.len(), 2);
}

/// 验证仅题名相同的不同Zotero身份仍独立导入。
#[test]
fn matching_title_alone_never_skips_distinct_zotero_identity() {
    let root = tempfile::tempdir().unwrap();
    let dir = fixture(root.path());
    let mut app = open(root.path(), &dir);
    app.dispatch(UiAction::SubmitPasteBibtex("@article{local,title={Zotero Imported Rust Paper},doi={10.1000/unrelated}}".into()));
    dispatch(&mut app, SettingsAction::ScanZoteroPreview);
    let preview = app.view.settings.zotero_preview.as_ref().unwrap();
    assert_eq!((preview.new_count, preview.dup_count), (2, 0));
    dispatch(&mut app, confirm());
    assert_eq!(app.view.visible_papers.len(), 3);
    drop(app);
    assert_eq!(open(root.path(), &dir).view.visible_papers.len(), 3);
}

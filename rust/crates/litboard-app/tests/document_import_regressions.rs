//! 隔离 SQLite 验证本地文档导入反馈与保存、索引的顺序。
#![forbid(unsafe_code)]

use litboard_app::AppState;
use litboard_library::WorkspaceService;
use litboard_pdf_sys::{SamplePageSpec, build_sample_pdf};
use litboard_search::FulltextStore;
use litboard_ui::UiAction;
use std::path::{Path, PathBuf};

/// 按标题和正文生成隔离导入用PDF文件。
fn pdf(dir: &Path, name: &str, lines: &[&str]) -> PathBuf {
    let path = dir.join(format!("{name}.pdf"));
    std::fs::write(&path, build_sample_pdf(name, &[SamplePageSpec::new(595.0, 842.0, lines)], &[])).unwrap();
    path
}

/// 创建根级文件夹并返回标识。
fn folder(state: &mut AppState, name: &str) -> String {
    state.dispatch(UiAction::CreateFolder { name: name.into(), parent_id: String::new() });
    state.view.folders.iter().find(|f| f.name == name).unwrap().id.clone()
}

/// 从另一连接提交标题后，旧连接添加附件必须报冲突且不能写全文索引。
#[test]
fn attachment_conflict_preserves_unsaved_state_without_indexing() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let original = pdf(root, "Original", &["Original article"]);
    let supplement = pdf(root, "Supplement", &["ConflictNeedle"]);
    let mut app = AppState::open_library(root, root).unwrap();
    app.import_local_files(&[original]);
    let id = app.view.visible_papers[0].id.clone();
    let mut other = WorkspaceService::open(root, root).unwrap();
    let mut paper = other.workspace().papers[0].clone();
    paper.title = "Other connection title".into();
    other.upsert_paper(paper);
    other.save_incremental().unwrap().into_result().unwrap();
    let fx = app.dispatch(UiAction::AttachFilesToPaper { paper_id: id.clone(), paths: vec![supplement.to_string_lossy().into_owned()] });
    let message = fx.toast.unwrap();
    assert!(message.contains("保存冲突"), "{message}");
    assert!(app.lifecycle.dirty && app.view.dirty && app.has_unsaved_library_changes());
    let row = &app.view.visible_papers[0];
    assert_eq!(row.attachments.len(), 2);
    let ft = FulltextStore::open_library(root).unwrap();
    assert!(ft.get(id.as_str(), &row.attachments[1].id, false).unwrap().is_none());
    let reopened = WorkspaceService::open(root, root).unwrap();
    assert_eq!(reopened.workspace().papers[0].title, "Other connection title");
    assert_eq!(reopened.workspace().papers[0].attachments.len(), 1);
}

/// 行附件重选无指纹的原文件时，修复受管路径且保留 ID 及索引。
#[test]
fn row_attachment_repairs_unmanaged_selected_file() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let source = pdf(root, "External", &["RowRepairNeedle"]);
    seed_legacy_attachment(root, &source);
    let mut app = AppState::open_library(root, root).unwrap();
    let id = app.view.visible_papers[0].id.clone();
    let action = UiAction::AttachFilesToPaper { paper_id: id.clone(), paths: vec![source.to_string_lossy().into_owned()] };
    let fx = app.dispatch(action.clone());
    assert_eq!(fx.toast.as_deref(), Some("已修复 1 个附件"));
    assert_eq!(app.dispatch(action).toast.as_deref(), Some("文件已在当前条目附件中"));
    drop(app);
    std::fs::rename(&source, root.join("moved.pdf")).unwrap();
    let reopened = AppState::open_library(root, root).unwrap();
    let row = &reopened.view.visible_papers[0];
    assert_eq!(row.attachments.len(), 1);
    assert_eq!(row.attachments[0].id, "old_att");
    assert!(Path::new(&row.attachments[0].path).is_file());
    assert!(FulltextStore::open_library(root).unwrap().get(id.as_str(), "old_att", false).unwrap().is_some());
}

/// 保存含无指纹外部附件的旧版文献记录。
fn seed_legacy_attachment(root: &Path, source: &Path) {
    let old_path = source.to_string_lossy().replace('\\', "/");
    let mut svc = WorkspaceService::open(root, root).unwrap();
    let mut paper: litboard_model::PaperSnapshot = serde_json::from_value(serde_json::json!({
        "id":"legacy", "title":"Legacy title", "attachments":[{"id":"old_att", "kind":"pdf", "path":old_path,"fileName":"External.pdf"}]
    })).unwrap();
    litboard_model::normalize_paper(&mut paper);
    svc.upsert_paper(paper);
    svc.save_incremental().unwrap().into_result().unwrap();
}

/// 跨目录重导同指纹及同 DOI 不同字节的版本，归属合并且保留两个附件。
#[test]
fn duplicate_documents_file_into_target_and_keep_fulltext_after_restart() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let first = pdf(root, "Initial", &["Initial article", "DOI: 10.1000/parity", "InitialIndexNeedle"]);
    let version = pdf(root, "Updated", &["Updated article", "DOI: 10.1000/parity", "VersionIndexNeedle"]);
    let mut app = AppState::open_library(root, root).unwrap();
    let a = folder(&mut app, "A");
    let b = folder(&mut app, "B");
    let c = folder(&mut app, "C");
    app.dispatch(UiAction::SelectFolder(Some(a.clone())));
    app.import_local_files(std::slice::from_ref(&first));
    let original = app.view.visible_papers[0].clone();
    app.dispatch(UiAction::SelectFolder(Some(b.clone())));
    app.import_local_files(std::slice::from_ref(&first));
    assert_eq!(app.view.visible_papers.len(), 1);
    assert_eq!(app.view.visible_papers[0].attachments, original.attachments);
    app.dispatch(UiAction::SelectFolder(Some(c.clone())));
    app.import_local_files(std::slice::from_ref(&version));
    assert_eq!(app.view.visible_papers.len(), 1);
    assert_eq!(app.view.visible_papers[0].attachments.len(), 2);
    drop(app);
    std::fs::remove_file(first).unwrap();
    std::fs::remove_file(version).unwrap();
    verify_restarted_document(root, &original.id, &[a, b, c]);
}

/// 重开验证文献身份、归属、受管附件及全文检索。
fn verify_restarted_document(root: &Path, id: &litboard_types::PaperId, folders: &[String]) {
    let mut reopened = AppState::open_library(root, root).unwrap();
    let row = &reopened.view.visible_papers[0];
    assert_eq!(&row.id, id);
    assert_eq!(row.folder_ids.len(), 3);
    assert!(folders.iter().all(|folder| row.folder_ids.contains(folder)));
    assert!(row.attachments.iter().all(|att| Path::new(&att.path).is_file()));
    reopened.dispatch(UiAction::ToggleFulltextSearch);
    for query in ["InitialIndexNeedle", "VersionIndexNeedle"] {
        reopened.dispatch(UiAction::SearchChanged(query.into()));
        assert_eq!(reopened.view.visible_papers.len(), 1, "query: {query}");
    }
}

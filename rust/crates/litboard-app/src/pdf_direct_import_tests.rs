//! 直接文档导入契约的隔离回归测试。

use super::DocumentImportResult;
use crate::state::AppState;
use litboard_library::WorkspaceService;
use litboard_pdf_sys::{SamplePageSpec, build_sample_pdf};
use litboard_search::FulltextStore;
use litboard_ui::UiAction;
use rusqlite::Connection;
use std::path::{Path, PathBuf};

/// 将指定标题和正文写为合成PDF文件。
fn pdf(root: &Path, name: &str, lines: &[&str]) -> PathBuf {
    let path = root.join(format!("{name}.pdf"));
    std::fs::write(&path, build_sample_pdf(name, &[SamplePageSpec::new(595.0, 842.0, lines)], &[])).unwrap();
    path
}

/// 创建顶层文件夹并返回标识。
fn folder(app: &mut AppState, name: &str) -> String {
    app.dispatch(UiAction::CreateFolder { name: name.into(), parent_id: String::new() });
    app.view.folders.iter().find(|f| f.name == name).unwrap().id.clone()
}

/// 直接导入按已保存的新建、匹配、挂接与新增归属统计。
#[test]
fn document_import_counts_and_offline_metadata() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let source = pdf(root, "Internal title", &[
        "Publication Title", "Authors: Alice Brown; Bob Green", "Year: 2025", "Journal: Test Journal",
        "Abstract: A local abstract.", "Second sentence.", "Keywords: test", "DOI: 10.1000/test",
        "2025.8 Vol.50 No.8", "ISSN: 1234-5678", "Pages: 101-110",
    ]);
    let revised = pdf(root, "New version", &["New version", "DOI: 10.1000/test", "NewVersionNeedle"]);
    let mut app = AppState::open_library(root, root).unwrap();
    let a = folder(&mut app, "A");
    let b = folder(&mut app, "B");
    let c = folder(&mut app, "C");
    assert_eq!(app.import_document_into(&source, Some(&a)).unwrap(), DocumentImportResult {
        added: 1, indexed: 1, ..Default::default()
    });
    assert_local_fields(&app.workspace_ref().papers[0]);
    assert_eq!(app.import_document_into(&source, Some(&b)).unwrap(), DocumentImportResult {
        matched: 1, filed: 1, ..Default::default()
    });
    assert_eq!(app.import_document_into(&source, Some(&b)).unwrap(), DocumentImportResult { matched: 1, ..Default::default() });
    assert_eq!(app.import_document_into(&revised, Some(&c)).unwrap(), DocumentImportResult {
        matched: 1, attached: 1, filed: 1, indexed: 1, ..Default::default()
    });
    assert_eq!(app.workspace_ref().papers.len(), 1);
    assert_eq!(app.workspace_ref().papers[0].attachments.len(), 2);
}

/// 核对直接导入提取的标题、作者及期刊等元数据。
fn assert_local_fields(p: &litboard_model::PaperSnapshot) {
    assert_eq!(p.title, "Publication Title");
    assert_eq!(p.authors.len(), 2);
    assert_eq!(p.year, Some(2025));
    assert_eq!(p.venue, "Test Journal");
    assert_eq!(p.abstract_text, "A local abstract. Second sentence.");
    assert_eq!((p.volume.as_str(), p.issue.as_str(), p.issn.as_str(), p.pages.as_str()), ("50", "8", "1234-5678", "101-110"));
}

/// 本地文档属性在正文无可识别标题/作者时仍生效。
#[test]
fn document_import_pdf_properties_without_visible_text() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let path = pdf(root, "Metadata title", &[]);
    let mut app = AppState::open_library(root, root).unwrap();
    app.import_document_into(&path, None).unwrap();
    let paper = &app.workspace_ref().papers[0];
    assert_eq!(paper.title, "Metadata title");
    assert_eq!(paper.authors, ["LitBoard"]);
}

/// 读取、解析、复制和提交阶段的失败可区分，失败文档不建立全文索引。
#[test]
fn document_import_failures_report_stage_and_retain_failed_commit() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let mut app = AppState::open_library(root, root).unwrap();
    assert_invalid_inputs(&mut app, root);
    let valid = pdf(root, "Valid", &["Valid title", "FailedSaveNeedle"]);
    let managed = root.join("synced-attachments");
    std::fs::write(&managed, b"block directory").unwrap();
    assert!(app.import_document_into(&valid, None).unwrap_err().contains("复制附件失败"));
    assert!(app.workspace_ref().papers.is_empty());
    std::fs::remove_file(&managed).unwrap();
    let conn = Connection::open(root.join("litboard.sqlite")).unwrap();
    conn.execute_batch("CREATE TRIGGER fail BEFORE INSERT ON papers BEGIN SELECT RAISE(ABORT,'injected save'); END").unwrap();
    assert!(app.import_document_into(&valid, None).unwrap_err().contains("保存失败"));
    assert_failed_commit(&app, root);
    conn.execute_batch("DROP TRIGGER fail").unwrap();
    let retried = app.import_document_into(&valid, None).unwrap();
    assert_eq!(retried, DocumentImportResult { matched: 1, indexed: 1, ..Default::default() });
    assert!(!app.has_unsaved_library_changes());
    let p = &app.workspace_ref().papers[0];
    assert!(FulltextStore::open_library(root).unwrap().get(p.id.as_str(), p.attachments[0].id.as_str(), false).unwrap().is_some());
}

/// 核对源文件缺失及PDF、EPUB解析失败提示。
fn assert_invalid_inputs(app: &mut AppState, root: &Path) {
    assert!(app.import_document_into(&root.join("missing.pdf"), None).unwrap_err().contains("读取源文件失败"));
    for ext in ["pdf", "epub"] {
        let invalid = root.join(format!("invalid.{ext}"));
        std::fs::write(&invalid, b"invalid document").unwrap();
        let err = app.import_document_into(&invalid, None).unwrap_err();
        assert!(err.contains("解析"), "{err}");
    }
}

/// 核对提交失败后保留附件草稿但未入库和索引。
fn assert_failed_commit(app: &AppState, root: &Path) {
    assert!(app.has_unsaved_library_changes() && app.lifecycle.dirty && app.view.dirty);
    let p = &app.workspace_ref().papers[0];
    assert!(Path::new(&p.attachments[0].path).is_file());
    let ft = FulltextStore::open_library(root).unwrap();
    assert!(ft.get(p.id.as_str(), p.attachments[0].id.as_str(), false).unwrap().is_none());
    assert!(WorkspaceService::open(root, root).unwrap().workspace().papers.is_empty());
}

/// 同 DOI 挂接遇到跨连接冲突时，不得计为成功或建立新全文索引。
#[test]
fn document_import_doi_conflict_preserves_attachment_draft() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let first = pdf(root, "First", &["Initial article", "DOI: 10.1000/directconflict"]);
    let second = pdf(root, "Second", &["Updated article", "DOI: 10.1000/directconflict", "UnsavedNeedle"]);
    let mut app = AppState::open_library(root, root).unwrap();
    app.import_document_into(&first, None).unwrap();
    let target = folder(&mut app, "Other folder");
    change_remote_title(root);
    let err = app.import_document_into(&second, Some(&target)).unwrap_err();
    assert!(err.contains("保存冲突"));
    assert!(app.has_unsaved_library_changes());
    let p = &app.workspace_ref().papers[0];
    assert_eq!(p.attachments.len(), 2);
    assert_eq!(p.folder_ids, [target]);
    let ft = FulltextStore::open_library(root).unwrap();
    assert!(ft.get(p.id.as_str(), p.attachments[1].id.as_str(), false).unwrap().is_none());
    assert!(ft.get(p.id.as_str(), p.attachments[0].id.as_str(), false).unwrap().is_some());
    let reopened = WorkspaceService::open(root, root).unwrap();
    let persisted = &reopened.workspace().papers[0];
    assert_eq!(persisted.title, "Remote title");
    assert_eq!(persisted.attachments.len(), 1);
    assert!(persisted.folder_ids.is_empty());
}

/// 通过独立连接修改并保存文献标题。
fn change_remote_title(root: &Path) {
    let mut other = WorkspaceService::open(root, root).unwrap();
    let mut changed = other.workspace().papers[0].clone();
    changed.title = "Remote title".into();
    other.upsert_paper(changed);
    other.save_incremental().unwrap().into_result().unwrap();
}

/// 索引事务失败时仍保存文档，单独统计索引错误。
#[test]
fn document_import_index_error_is_distinct_from_save_error() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let file = pdf(root, "Valid", &["IndexFailureNeedle"]);
    let mut app = AppState::open_library(root, root).unwrap();
    let conn = Connection::open(root.join("litboard.sqlite")).unwrap();
    conn.execute_batch("CREATE TRIGGER fail_index BEFORE INSERT ON pdf_text BEGIN SELECT RAISE(ABORT,'injected index'); END").unwrap();
    let result = app.import_document_into(&file, None).unwrap();
    assert_eq!(result, DocumentImportResult { added: 1, index_failed: 1, ..Default::default() });
    assert!(!app.has_unsaved_library_changes());
    assert!(app.view.status_banner.as_deref().unwrap_or_default().contains("全文索引失败"));
    let reopened = WorkspaceService::open(root, root).unwrap();
    assert_eq!(reopened.workspace().papers.len(), 1);
    assert!(Path::new(&reopened.workspace().papers[0].attachments[0].path).is_file());
    drop(reopened);
    conn.execute_batch("DROP TRIGGER fail_index").unwrap();
    assert_eq!(app.import_document_into(&file, None).unwrap(), DocumentImportResult {
        matched: 1, indexed: 1, ..Default::default()
    });
}

/// 同 DOI 只补缺元数据与真正不同的附件；改名重复文件维持原附件。
#[test]
fn repeated_pdf_merges_missing_fields_without_overwriting_user_record() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let first = pdf(root, "Original", &["Original title", "DOI: 10.1000/merge"]);
    let revised = pdf(root, "Revised", &[
        "Revised title", "DOI: 10.1000/merge", "Authors: New Author; Second Author", "Year: 2024",
        "Journal: New Journal", "Abstract: New abstract.", "Keywords: test",
    ]);
    let renamed = root.join("Renamed.pdf");
    std::fs::copy(&first, &renamed).unwrap();
    let mut app = AppState::open_library(root, root).unwrap();
    let folder_id = folder(&mut app, "Original folder");
    app.import_document_into(&first, Some(&folder_id)).unwrap();
    let original = set_user_fields(&mut app);
    let old_notes = app.workspace_ref().notes.clone();
    assert_eq!(app.import_document_into(&renamed, None).unwrap(), DocumentImportResult { matched: 1, ..Default::default() });
    assert_eq!(app.import_document_into(&revised, None).unwrap(), DocumentImportResult { matched: 1, attached: 1, indexed: 1, ..Default::default() });
    assert_preserved_fields(&app.workspace_ref().papers[0], &original);
    assert_eq!(app.workspace_ref().notes, old_notes);
    let different = pdf(root, "Different DOI", &["Original title", "DOI: 10.1000/different"]);
    assert_eq!(app.import_document_into(&different, None).unwrap().added, 1);
    assert_eq!(app.workspace_ref().papers.len(), 2);
}

/// 保存用户编辑的文献字段及批注并返回快照。
fn set_user_fields(app: &mut AppState) -> litboard_model::PaperSnapshot {
    let mut original = app.workspace_ref().papers[0].clone();
    original.title = "User title".into();
    original.creators.clear();
    original.authors = vec!["User, Alice".into()];
    original.notes = "Keep this note".into();
    original.venue = "User journal".into();
    original.pdf_annotations.push(serde_json::from_value(serde_json::json!({
        "id":"user_ann", "type":"highlight", "color":"#FFFF00", "attachmentId":original.attachments[0].id.as_str(),
        "text":"Keep annotation", "position":{"pageIndex":0,"rects":[[10.0,20.0,40.0,30.0]]}, "createdAt":1, "updatedAt":1
    })).unwrap());
    app.persist_paper(original).unwrap();
    app.workspace_ref().papers[0].clone()
}

/// 核对重导保留用户字段且补齐年份、摘要和新附件。
fn assert_preserved_fields(updated: &litboard_model::PaperSnapshot, original: &litboard_model::PaperSnapshot) {
    assert_eq!(updated.id, original.id);
    assert_eq!(updated.title, original.title);
    assert_eq!(updated.authors, original.authors);
    assert_eq!(updated.venue, original.venue);
    assert_eq!(updated.folder_ids, original.folder_ids);
    assert_eq!(updated.attachments[0], original.attachments[0]);
    assert_eq!(updated.pdf_annotations, original.pdf_annotations);
    assert_eq!(updated.attachments.len(), 2);
    assert_eq!(updated.year, Some(2024));
    assert_eq!(updated.abstract_text, "New abstract.");
}

/// BibTeX 文件附件缺指纹时重导所选文件迁移路径，保留附件和文献身份及已有元数据。
#[test]
fn bibtex_file_without_fingerprint_repairs_in_place() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let source = pdf(root, "External", &["PDF title", "Authors: Example Author", "DOI: 10.1000/bibattachment", "LegacyIndexNeedle"]);
    let before = seed_bibtex_file(root, &source);
    let mut app = AppState::open_library(root, root).unwrap();
    let folder_id = folder(&mut app, "Destination");
    let result = app.import_document_into(&source, Some(&folder_id)).unwrap();
    assert_eq!(result, DocumentImportResult { matched: 1, filed: 1, indexed: 1, ..Default::default() });
    let p = &app.workspace_ref().papers[0];
    assert_eq!(p.id, before.id);
    assert_eq!(p.title, before.title);
    assert_eq!(p.attachments.len(), 1);
    assert_eq!(p.attachments[0].id, before.attachments[0].id);
    assert!(!p.attachments[0].fingerprint.is_empty());
    assert_eq!(p.doi, "10.1000/bibattachment");
    assert_eq!(p.authors.len(), 1);
    assert!(source.is_file());
    drop(app);
    std::fs::rename(&source, root.join("moved.pdf")).unwrap();
    let reopened = AppState::open_library(root, root).unwrap();
    let p = &reopened.workspace_ref().papers[0];
    assert!(FulltextStore::open_library(root).unwrap().get(p.id.as_str(), p.attachments[0].id.as_str(), false).unwrap().is_some());
}

/// 参考文献中出现既有文献 DOI 时，仍建立独立条目；前五页的明确 DOI 可匹配。
#[test]
fn reference_doi_does_not_merge_document() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let first = pdf(root, "Original", &["Original study", "DOI: 10.1000/actual"]);
    let cited = pdf(root, "Citing", &["Independent study", "References", "DOI: 10.1000/actual"]);
    let third = root.join("third.pdf");
    let pages = [SamplePageSpec::new(595.0, 842.0, &["Cover"]), SamplePageSpec::new(595.0, 842.0, &["Preface"]),
        SamplePageSpec::new(595.0, 842.0, &["Original study", "DOI: 10.1000/actual"])];
    std::fs::write(&third, build_sample_pdf("Third page DOI", &pages, &[])).unwrap();
    let mut app = AppState::open_library(root, root).unwrap();
    app.import_document_into(&first, None).unwrap();
    assert_eq!(app.import_document_into(&cited, None).unwrap().added, 1);
    assert_eq!(app.import_document_into(&third, None).unwrap().matched, 1);
    assert_eq!(app.workspace_ref().papers.len(), 2);
}

/// 通过BibTeX导入创建未记录指纹的附件。
fn seed_bibtex_file(root: &Path, source: &Path) -> litboard_model::PaperSnapshot {
    let path = source.to_string_lossy().replace('\\', "/");
    let bib = format!("@article{{old,title={{BibTeX title}},file={{{path}}}}}");
    let mut svc = WorkspaceService::open(root, root).unwrap();
    assert_eq!(svc.import_bibtex_text(&bib).added, 1);
    svc.save_incremental().unwrap().into_result().unwrap();
    let before = svc.workspace().papers[0].clone();
    assert_eq!(before.attachments.len(), 1);
    assert!(before.attachments[0].fingerprint.is_empty());
    before
}

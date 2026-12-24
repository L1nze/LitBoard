//! 多附件全生命周期、真实 `.pdf`/`.epub` 直接导入与完整 16 字段编辑 E2E 回归测试。
//! 全部测试严格运行在 `std::env::temp_dir()` 隔离目录内，严禁触碰真实用户库。

#![forbid(unsafe_code)]

use litboard_app::AppState;
use litboard_app::attachment_ops::OsAttachmentLauncher;
use litboard_library::WorkspaceService;
use litboard_model::{AttachmentSnapshot, PaperSnapshot};
use litboard_pdf_sys::{SamplePageSpec, build_sample_pdf};
use litboard_reader_epub::{SampleEpubChapter, build_sample_epub};
use litboard_types::{AttachmentId, PaperId};
use litboard_ui::{EditPaperDraft, UiAction};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

/// 记录系统打开与文件定位调用的测试替身。
#[derive(Default)]
struct MockLauncher {
    opened: Mutex<Vec<PathBuf>>,
    revealed: Mutex<Vec<PathBuf>>,
}

impl OsAttachmentLauncher for MockLauncher {
    /// 记录外部程序打开路径。
    fn open_path(&self, path: &Path) -> Result<(), String> {
        self.opened.lock().expect("lock").push(path.to_path_buf());
        Ok(())
    }

    /// 记录文件管理器定位路径。
    fn reveal_in_folder(&self, path: &Path) -> Result<(), String> {
        self.revealed.lock().expect("lock").push(path.to_path_buf());
        Ok(())
    }
}

/// 创建隔离的临时测试目录。
fn temp_dir(tag: &str) -> PathBuf {
    let ns = SystemTime::now().duration_since(UNIX_EPOCH).expect("time").as_nanos();
    let dir = std::env::temp_dir().join(format!("litboard-att-e2e-{tag}-{}-{ns}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("mkdir");
    dir
}

/// 构造含指定正文的真实 PDF 并写入磁盘。
fn write_real_pdf(path: &Path, title: &str, lines: &[&str]) {
    let bytes = build_sample_pdf(title, &[SamplePageSpec::new(595.0, 842.0, lines)], &[("1. Intro", 0)]);
    std::fs::write(path, bytes).expect("write pdf");
}

/// 构造单条测试文献快照。
fn make_paper(id: &str, key: &str, title: &str) -> PaperSnapshot {
    let mut p: PaperSnapshot = serde_json::from_str(&format!(r#"{{"id":"{id}"}}"#)).expect("paper");
    p.key = key.into(); p.title = title.into(); p.authors = vec!["Chen, Wei".into()];
    p.year = Some(2025); p.venue = "Nature".into();
    p
}

/// 构造单条测试附件快照。
fn make_att(id: &str, kind: &str, name: &str, path: &Path, cloud_name: &str) -> AttachmentSnapshot {
    AttachmentSnapshot {
        id: AttachmentId::new(id).expect("att id"), kind: kind.into(), file_name: name.into(),
        path: path.to_string_lossy().into_owned(), fingerprint: String::new(), cloud_name: cloud_name.into(),
        sync_signature: String::new(), source_library_id: String::new(),
        zotero_key: None, cloud_hash: None, cloud_size: None, added_at: 1,
    }
}

/// 准备含双 PDF、缺失/云端附件、快照目录与 CSV 的真实库夹具。
fn setup_multi_att_fixture(dir: &Path) -> (PathBuf, PathBuf, PathBuf) {
    let (main_pdf, supp_pdf, snap_dir, csv_file) = (dir.join("main.pdf"), dir.join("supplement.pdf"), dir.join("zotero_snap"), dir.join("metrics.csv"));
    write_real_pdf(&main_pdf, "Main Doc", &["MainPaperUniqueBodyToken"]);
    write_real_pdf(&supp_pdf, "Supp Doc", &["SupplementAppendixUniqueToken"]);
    std::fs::create_dir_all(&snap_dir).expect("snap dir");
    std::fs::write(snap_dir.join("index.html"), concat!("<html><head><style>hidden</style></head><body>",
        "<script>hidden()</script><img src='https://example.com/x'><p>Snapshot</p></body></html>")).expect("snap html");
    std::fs::write(&csv_file, "a,b\n1,2\n").expect("csv");
    let mut svc = WorkspaceService::open(dir, dir).expect("open svc");
    let mut paper = make_paper("p_multi_1", "multi2025", "Multi Attachment Study");
    paper.attachments = vec![
        make_att("att_main", "pdf", "main.pdf", &main_pdf, ""),
        make_att("att_supp", "pdf", "supplement.pdf", &supp_pdf, ""),
        make_att("att_missing", "pdf", "missing.pdf", &dir.join("nope.pdf"), ""),
        make_att("att_cloud", "pdf", "cloud_only.pdf", &dir.join("absent_cloud.pdf"), "c_remote_123.pdf"),
        make_att("att_snap", "snapshot", "Webpage Snapshot", &snap_dir, ""),
        make_att("att_csv", "other", "metrics.csv", &csv_file, ""),
    ];
    svc.upsert_paper(paper);
    svc.save_incremental().expect("save");
    (main_pdf, snap_dir, csv_file)
}

/// 验证双 PDF 独立标签、缺失守卫、快照解析与外部启动器。
#[test]
fn multi_attachment_open_missing_guard_snapshot_and_external_launch_e2e() {
    let dir = temp_dir("open");
    let (main_pdf, snap_dir, csv_file) = setup_multi_att_fixture(&dir);
    let mut state = AppState::open_library(&dir, &dir).expect("open app");
    let launcher = Arc::new(MockLauncher::default());
    state.set_os_launcher(launcher.clone());
    let pid = PaperId::new("p_multi_1").expect("pid");

    let row = &state.view.visible_papers[0];
    assert!(row.attachments[0].is_local && row.attachments[0].is_primary);
    assert!(row.attachments[1].is_local && !row.attachments[1].is_primary);
    assert!(!row.attachments[2].is_local && !row.attachments[3].is_local && row.attachments[3].cloud_name == "c_remote_123.pdf");

    verify_two_pdf_tabs_and_missing_guards(&mut state, &pid);
    verify_snapshot_csv_and_reveal(&mut state, &pid, &launcher, &snap_dir, &csv_file, &main_pdf);
    drop(state);
    let _ = std::fs::remove_dir_all(&dir);
}

/// 校验双 PDF 独立标签去重及缺失/云端附件绝不合成假 PDF。
fn verify_two_pdf_tabs_and_missing_guards(state: &mut AppState, pid: &PaperId) {
    state.dispatch(UiAction::OpenAttachment { paper_id: pid.clone(), attachment_id: "att_main".into() });
    state.dispatch(UiAction::OpenAttachment { paper_id: pid.clone(), attachment_id: "att_supp".into() });
    assert_eq!(state.view.reader_tabs.len(), 2);
    assert_eq!(state.view.reader_tabs[0].title, "main.pdf");
    assert!(state.view.reader_tabs[0].page_text.contains("MainPaperUniqueBodyToken"));
    assert_eq!(state.view.reader_tabs[1].title, "supplement.pdf");
    assert!(state.view.reader_tabs[1].page_text.contains("SupplementAppendixUniqueToken"));
    state.dispatch(UiAction::OpenAttachment { paper_id: pid.clone(), attachment_id: "att_main".into() });
    assert_eq!(state.view.reader_tabs.len(), 2);
    assert_eq!(state.view.active_tab_id.as_deref(), Some(state.view.reader_tabs[0].id.as_str()));

    let fx_miss = state.dispatch(UiAction::OpenAttachment { paper_id: pid.clone(), attachment_id: "att_missing".into() });
    assert_eq!(state.view.reader_tabs.len(), 2);
    assert!(fx_miss.toast.as_deref().unwrap_or("").contains("本地附件文件不存在"));
    let fx_cloud = state.dispatch(UiAction::OpenAttachment { paper_id: pid.clone(), attachment_id: "att_cloud".into() });
    assert_eq!(state.view.reader_tabs.len(), 2);
    let msg = fx_cloud.toast.unwrap_or_default();
    assert!(msg.contains("尚未下载到本机") && msg.contains("c_remote_123.pdf"));
}

/// 校验快照解析、非 PDF 外链打开、定位与单篇全文索引。
fn verify_snapshot_csv_and_reveal(
    state: &mut AppState, pid: &PaperId, launcher: &MockLauncher, snap_dir: &Path, csv_file: &Path, main_pdf: &Path,
) {
    state.dispatch(UiAction::OpenAttachment { paper_id: pid.clone(), attachment_id: "att_snap".into() });
    let preview = state.view.reader_workbench.snapshot_preview.as_ref().expect("内置只读预览");
    assert_eq!(preview.1[0], "Snapshot");
    assert!(launcher.opened.lock().expect("lock").is_empty());
    state.dispatch(UiAction::OpenAttachmentExternal { paper_id: pid.clone(), attachment_id: Some("att_snap".into()) });
    state.dispatch(UiAction::OpenAttachment { paper_id: pid.clone(), attachment_id: "att_csv".into() });
    state.dispatch(UiAction::RevealAttachmentInFolder { paper_id: pid.clone(), attachment_id: Some("att_main".into()) });
    assert_eq!(state.view.reader_tabs.len(), 2);
    let opened = launcher.opened.lock().expect("lock");
    let entry = snap_dir.join("index.html").canonicalize().expect("快照入口的规范路径");
    assert_eq!(opened.as_slice(), &[entry, csv_file.to_path_buf()]);
    assert_eq!(launcher.revealed.lock().expect("lock")[0], main_pdf);
    let fx_start = state.dispatch(UiAction::BuildPaperFulltext(pid.clone()));
    assert!(fx_start.toast.as_deref().unwrap_or("").contains("后台开始构建"));
    let fx_ft = state.wait_for_background_jobs(std::time::Duration::from_secs(10));
    assert!(fx_ft.toast.as_deref().unwrap_or("").contains("已建 2 份"));
}

/// 验证受管收纳、SHA-256 去重、主 PDF 切换与可撤销移除。
#[test]
fn attach_managed_storage_dedupe_primary_remove_undo_and_persist_e2e() {
    let dir = temp_dir("lifecycle");
    let src_dir = dir.join("external_sources");
    std::fs::create_dir_all(&src_dir).expect("src dir");
    let (pdf1, pdf1_copy, pdf2, lnk) = (src_dir.join("first.pdf"), src_dir.join("first_dup.pdf"), src_dir.join("second.pdf"), src_dir.join("bad.lnk"));
    write_real_pdf(&pdf1, "First", &["ManagedFirstUniqueToken"]);
    std::fs::copy(&pdf1, &pdf1_copy).expect("dup copy");
    write_real_pdf(&pdf2, "Second", &["ManagedSecondUniqueToken"]);
    std::fs::write(&lnk, b"shortcut").expect("lnk");
    let mut svc = WorkspaceService::open(&dir, &dir).expect("open svc");
    svc.upsert_paper(make_paper("p_life_1", "life2025", "Lifecycle Paper"));
    svc.save_incremental().expect("save");
    drop(svc);

    let mut state = AppState::open_library(&dir, &dir).expect("open app");
    let pid = PaperId::new("p_life_1").expect("pid");
    let fx = state.dispatch(UiAction::AttachFilesToPaper {
        paper_id: pid.clone(),
        paths: vec![lnk.to_string_lossy().into_owned(), pdf1.to_string_lossy().into_owned(), pdf2.to_string_lossy().into_owned()],
    });
    assert!(fx.toast.as_deref().unwrap_or("").contains("已添加 2 个附件") && pdf1.is_file() && pdf2.is_file());
    verify_dedupe_primary_remove_and_reopen(&mut state, &pid, &pdf1_copy, &dir);
    let _ = std::fs::remove_dir_all(&dir);
}

/// 校验重复 PDF 拦截、主 PDF 切换、移除不删文件及重启持久化。
fn verify_dedupe_primary_remove_and_reopen(state: &mut AppState, pid: &PaperId, pdf1_copy: &Path, dir: &Path) {
    let atts = state.view.visible_papers[0].attachments.clone();
    assert_eq!(atts.len(), 2);
    assert!(atts[0].path.contains("synced-attachments") && atts[0].path.contains("p_life_1") && atts[0].is_primary);
    let fx_dup = state.dispatch(UiAction::AttachFilesToPaper { paper_id: pid.clone(), paths: vec![pdf1_copy.to_string_lossy().into_owned()] });
    assert_eq!(fx_dup.toast.as_deref(), Some("文件已在当前条目附件中"));

    let (second_id, second_disk) = (atts[1].id.clone(), PathBuf::from(&atts[1].path));
    state.dispatch(UiAction::SetPrimaryAttachment { paper_id: pid.clone(), attachment_id: second_id.clone() });
    assert_eq!(state.view.visible_papers[0].attachments[0].id, second_id);
    state.dispatch(UiAction::RemoveAttachment { paper_id: pid.clone(), attachment_id: second_id.clone() });
    assert!(state.view.visible_papers[0].attachments.len() == 1 && second_disk.is_file());
    state.dispatch(UiAction::Undo);
    assert_eq!(state.view.visible_papers[0].attachments.len(), 2);
    state.dispatch(UiAction::RemoveAttachment { paper_id: pid.clone(), attachment_id: second_id });
    let reopened = AppState::open_library(dir, dir).expect("reopen");
    assert_eq!(reopened.view.visible_papers[0].attachments.len(), 1);
}

/// 验证真实 `.pdf`/`.epub` 直接导入、DOI 提取、即时全文检索与去重。
#[test]
fn direct_pdf_and_epub_import_extracts_doi_indexes_fulltext_and_dedupes() {
    let dir = temp_dir("import");
    let src_dir = dir.join("imports");
    std::fs::create_dir_all(&src_dir).expect("imports dir");
    let pdf_path = src_dir.join("2401.12345_direct_study.pdf");
    write_real_pdf(&pdf_path, "Direct PDF", &["Neural Compression for Fast Indexing", "DOI: 10.1000/direct.pdf.2026.", "Body has DirectPdfFulltextNeedle."]);
    let epub_path = src_dir.join("sample_book.epub");
    let epub_bytes = build_sample_epub("Rust Academic Handbook", &[
        SampleEpubChapter { id: "ch1".into(), title: "Ch1".into(), css: String::new(), body_html: "<p>DirectEpubFulltextNeedle chapter.</p>".into() },
    ]);
    std::fs::write(&epub_path, epub_bytes).expect("write epub");

    let mut state = AppState::open_library(&dir, &dir).expect("open app");
    assert!(state.import_local_files(&[pdf_path.clone(), epub_path.clone()]).contains("新增 2 篇文献"));
    let pdf_row = state.view.visible_papers.iter().find(|p| p.doi == "10.1000/direct.pdf.2026").expect("pdf row");
    assert!(pdf_row.title == "Neural Compression for Fast Indexing" && pdf_row.attachments[0].path.contains("synced-attachments"));
    verify_direct_import_search_and_dedupe(&mut state, &[pdf_path, epub_path]);
    drop(state);
    let _ = std::fs::remove_dir_all(&dir);
}

/// 校验直导文档立即可全文检索及重复导入自动去重。
fn verify_direct_import_search_and_dedupe(state: &mut AppState, files: &[PathBuf]) {
    state.dispatch(UiAction::ToggleFulltextSearch);
    state.dispatch(UiAction::SearchChanged("DirectPdfFulltextNeedle".into()));
    assert_eq!(state.view.visible_papers.len(), 1);
    state.dispatch(UiAction::SearchChanged("DirectEpubFulltextNeedle".into()));
    assert_eq!(state.view.visible_papers.len(), 1);
    state.dispatch(UiAction::ClearAllFilters);
    assert!(state.import_local_files(files).contains("新增 0 篇文献"));
    assert_eq!(state.view.visible_papers.len(), 2);
}

/// 验证 16 字段编辑保存、空标题拦截、citekey 钉住碰撞与持久化。
#[test]
fn full_16_field_edit_citekey_pinning_collision_and_sqlite_persist_e2e() {
    let dir = temp_dir("edit16");
    let mut svc = WorkspaceService::open(&dir, &dir).expect("open svc");
    svc.upsert_paper(make_paper("p_ed_1", "alpha2025", "Original Alpha"));
    svc.upsert_paper(make_paper("p_ed_2", "taken2025", "Other Beta"));
    svc.save_incremental().expect("save");
    drop(svc);

    let mut state = AppState::open_library(&dir, &dir).expect("open app");
    let pid = PaperId::new("p_ed_1").expect("pid");
    state.dispatch(UiAction::SelectPaper(Some(pid.clone())));
    state.view.begin_inline_edit();
    assert_eq!(state.view.edit_draft.citekey, "alpha2025");

    let mut bad = state.view.edit_draft.clone();
    bad.title = "  ".into();
    assert_eq!(state.dispatch(UiAction::SavePaperEdits(bad)).toast.as_deref(), Some("标题不能为空"));
    let mut col = state.view.edit_draft.clone();
    col.citekey = "taken2025".into();
    assert!(state.dispatch(UiAction::SavePaperEdits(col)).toast.as_deref().unwrap_or("").contains("citekey 已被其他文献使用"));

    save_and_assert_all_16_fields(&mut state, &pid, &dir);
    let _ = std::fs::remove_dir_all(&dir);
}

/// 保存全部 16 字段并重启 SQLite 逐项断言落盘一致性。
fn save_and_assert_all_16_fields(state: &mut AppState, pid: &PaperId, dir: &Path) {
    state.dispatch(UiAction::SavePaperEdits(EditPaperDraft {
        paper_id: Some(pid.clone()), title: "Full 16-Field Paper".into(), authors: "Zhang, San; Li, Si".into(),
        year: "2026".into(), entry_type: "inproceedings".into(), venue: "NeurIPS".into(),
        volume: "39".into(), issue: "2".into(), pages: "101-118".into(), language: "en".into(),
        publisher: "MIT Press".into(), issn: "1234-5678".into(), isbn: "978-0-123456-47-2".into(),
        doi: "10.1000/full16.2026".into(), url: "https://example.org/paper".into(),
        citekey: "zhang2026pinned".into(), abstract_text: "Complete abstract text.".into(),
        tags: "Rust, Metadata".into(), notes: "Detailed note.".into(), more_expanded: true,
    }));
    let reopened = AppState::open_library(dir, dir).expect("reopen");
    let p = reopened.view.visible_papers.iter().find(|r| &r.id == pid).expect("reopened row");
    assert_eq!((p.title.as_str(), p.year, p.entry_type.as_str(), p.venue.as_str()), ("Full 16-Field Paper", Some(2026), "inproceedings", "NeurIPS"));
    assert_eq!((p.volume.as_str(), p.issue.as_str(), p.pages.as_str()), ("39", "2", "101-118"));
    assert_eq!((p.language.as_str(), p.publisher.as_str(), p.issn.as_str(), p.isbn.as_str()), ("en", "MIT Press", "1234-5678", "978-0-123456-47-2"));
    assert_eq!((p.doi.as_str(), p.url.as_str(), p.citekey.as_str(), p.abstract_text.as_str()), ("10.1000/full16.2026", "https://example.org/paper", "zhang2026pinned", "Complete abstract text."));
}

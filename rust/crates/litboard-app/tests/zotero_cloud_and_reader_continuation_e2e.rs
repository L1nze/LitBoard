//! 端到端测试：Zotero 云端 WebDAV PDF 迁移、阅读续读/最近阅读、扫描件 OCR 横幅、工具栏与笔记导出 Word。

#![forbid(unsafe_code)]
#[path = "zotero_cloud_and_reader_continuation_e2e/races.rs"] mod races;

use cpui::{Context, Offscreen};
use litboard_app::reader_services::apply_paper_theme_rgba;
use litboard_app::{AppState, LitBoardApp};
use litboard_library::WorkspaceService;
use litboard_model::{AttachmentSnapshot, PaperSnapshot};
use litboard_ocr::{OcrEngine, OcrError};
use litboard_pdf_sys::{SamplePageSpec, build_sample_pdf};
use litboard_reader_core::PageBitmap;
use litboard_types::{AttachmentId, PaperId};
use litboard_ui::reader_types::ReaderPaperTheme;
use litboard_ui::{LibraryScope, ReaderAction, SettingsAction, UiAction, litboard_light_theme};
use rusqlite::Connection;
use std::collections::HashMap;
use std::io::{Cursor, Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, atomic::{AtomicU64, Ordering}};
use std::time::Duration;
use zip::{CompressionMethod, ZipArchive, ZipWriter, write::SimpleFileOptions};

static SEQ: AtomicU64 = AtomicU64::new(1);

/// 创建隔离临时测试根目录（绝不触碰真实用户目录）。
fn temp_dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    let ts = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.as_nanos());
    std::env::temp_dir().join(format!("litboard-zotero-reader-e2e-{tag}-{ts}-{n}"))
}

/// 将单个 PDF 字节流打包为标准 DEFLATE `.zip` 归档。
fn build_pdf_zip(inner_name: &str, pdf_bytes: &[u8]) -> Vec<u8> {
    let mut cur = Cursor::new(Vec::new());
    let mut zw = ZipWriter::new(&mut cur);
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    zw.start_file(inner_name, opts).expect("start zip");
    zw.write_all(pdf_bytes).expect("write pdf");
    zw.finish().expect("finish zip");
    cur.into_inner()
}

/// 启动本地 `127.0.0.1:0` WebDAV 静态路由测试服务器并返回地址与请求记录。
fn spawn_zotero_webdav_server(routes: HashMap<String, Vec<u8>>, expected_reqs: usize) -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let addr = listener.local_addr().expect("addr");
    let seen = Arc::new(Mutex::new(Vec::new()));
    let seen_bg = Arc::clone(&seen);
    std::thread::spawn(move || {
        for _ in 0..expected_reqs {
            let Ok((mut stream, _)) = listener.accept() else { break };
            let mut buf = [0u8; 4096];
            let n = stream.read(&mut buf).unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]).into_owned();
            let path = req.lines().next().and_then(|l| l.split_whitespace().nth(1)).unwrap_or("/").to_owned();
            seen_bg.lock().unwrap().push(req);
            let (code, body) = routes.get(&path).map_or((404, Vec::new()), |b| (200, b.clone()));
            let head = format!("HTTP/1.1 {code} OK\r\nContent-Type: application/zip\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.write_all(&body);
        }
    });
    (format!("http://{addr}/dav"), seen)
}

/// 构造最小隔离 `zotero.sqlite`（含 1 篇论文与 1 条 PDF 附件键）。
fn seed_mock_zotero_sqlite(dir: &Path, item_key: &str, att_key: &str, doi: &str, title: &str) {
    std::fs::create_dir_all(dir).expect("mkdir zotero");
    let conn = Connection::open(dir.join("zotero.sqlite")).expect("open zotero sqlite");
    conn.execute_batch(
        "CREATE TABLE libraries(libraryID INTEGER PRIMARY KEY); CREATE TABLE itemTypes(itemTypeID INTEGER PRIMARY KEY, typeName TEXT);
         CREATE TABLE items(itemID INTEGER PRIMARY KEY, itemTypeID INTEGER, key TEXT); CREATE TABLE fields(fieldID INTEGER PRIMARY KEY, fieldName TEXT);
         CREATE TABLE itemDataValues(valueID INTEGER PRIMARY KEY, value TEXT); CREATE TABLE itemData(itemID INTEGER, fieldID INTEGER, valueID INTEGER);
         CREATE TABLE creators(creatorID INTEGER PRIMARY KEY, firstName TEXT, lastName TEXT); CREATE TABLE itemCreators(itemID INTEGER, creatorID INTEGER, orderIndex INTEGER);
         CREATE TABLE itemAttachments(itemID INTEGER PRIMARY KEY, parentItemID INTEGER, contentType TEXT, path TEXT);
         CREATE TABLE itemAnnotations(itemID INTEGER PRIMARY KEY, parentItemID INTEGER, type TEXT, color TEXT, text TEXT, comment TEXT, pageLabel TEXT);
         CREATE TABLE itemNotes(itemID INTEGER PRIMARY KEY, parentItemID INTEGER, title TEXT, note TEXT);
         INSERT INTO libraries VALUES (1); INSERT INTO itemTypes VALUES (1, 'journalArticle'), (2, 'attachment');
         INSERT INTO fields VALUES (1, 'title'), (2, 'DOI');",
    ).expect("zotero schema");
    conn.execute("INSERT INTO items VALUES (10, 1, ?1), (11, 2, ?2)", [item_key, att_key]).expect("items");
    conn.execute("INSERT INTO itemDataValues VALUES (1, ?1), (2, ?2)", [title, doi]).expect("vals");
    conn.execute("INSERT INTO itemData VALUES (10, 1, 1), (10, 2, 2)", []).expect("data");
    conn.execute("INSERT INTO itemAttachments VALUES (11, 10, 'application/pdf', 'storage:sql_cloud.pdf')", []).expect("att");
}

/// 构造带本地 PDF 附件的文献快照。
fn make_paper_with_pdf(id: &str, title: &str, pdf_path: Option<&Path>) -> PaperSnapshot {
    let mut p: PaperSnapshot = serde_json::from_str(&format!(r#"{{"id":"{id}"}}"#)).expect("paper");
    (p.key, p.title, p.year, p.venue, p.doi) = (format!("key_{id}"), title.to_owned(), Some(2026), "Nature Methods".into(), format!("10.1000/{id}"));
    (p.authors, p.notes) = (vec!["Lin, Ada".into(), "Chen, Wei".into()], "主笔记：核心实验结论已复现。".into());
    if let Some(path) = pdf_path {
        p.pdf_path = path.to_string_lossy().into_owned();
        p.pdf_file_name = path.file_name().and_then(|s| s.to_str()).unwrap_or("doc.pdf").into();
        p.attachments.push(AttachmentSnapshot {
            id: AttachmentId::new(format!("att_{id}")).expect("att"), kind: "pdf".into(),
            file_name: p.pdf_file_name.clone(), path: p.pdf_path.clone(), fingerprint: "a".repeat(64),
            cloud_name: String::new(), sync_signature: String::new(), source_library_id: String::new(),
            zotero_key: None, cloud_hash: None, cloud_size: None, added_at: 1,
        });
    }
    p
}

/// 预置 Zotero 云端迁移测试工作区与本地 `zotero.sqlite`。
fn seed_zotero_cloud_library(cfg: &Path, lib: &Path, zdir: &Path) {
    seed_mock_zotero_sqlite(zdir, "ITEM2222", "ZSQL5678", "10.1000/p_z2", "SQLite Linked Paper");
    let mut svc = WorkspaceService::open(cfg, lib).expect("open svc");
    let mut p1 = make_paper_with_pdf("p_z1", "Attachment Key Paper", None);
    p1.attachments.push(AttachmentSnapshot {
        id: AttachmentId::new("at_z_ZKEY1234").expect("att"), kind: "pdf".into(), file_name: "paper_one.pdf".into(),
        path: String::new(), fingerprint: String::new(), cloud_name: String::new(), sync_signature: String::new(),
        source_library_id: String::new(), zotero_key: Some("ZKEY1234".into()), cloud_hash: None, cloud_size: None, added_at: 1,
    });
    let mut p2 = make_paper_with_pdf("p_z2", "SQLite Linked Paper", None);
    p2.zotero_key = "ITEM2222".into();
    let mut p3 = make_paper_with_pdf("p_z3", "Missing Cloud Zip", None);
    p3.zotero_attachment_key = "MISS9999".into();
    for p in [p1, p2, p3] { svc.upsert_paper(p); }
    svc.save_incremental().expect("save");
}

/// 确定性 OCR 桩引擎（验证扫描件横幅清除与文本层写回）。
struct ScannedMockOcr;
impl OcrEngine for ScannedMockOcr {
    fn predict_page(&self, bitmap: &PageBitmap) -> Result<String, OcrError> {
        assert!(bitmap.width > 0 && bitmap.height > 0);
        Ok("ScannedOcrRecoveredText 扫描件识别成功正文".into())
    }
}

/// 验证 Zotero 云端 WebDAV `.zip` PDF 迁移、受管落盘、SQLite 持久化与全文检索。
#[test]
fn zotero_cloud_webdav_zip_migration_attaches_and_indexes_fulltext() {
    let root = temp_dir("zotero_cloud");
    let (cfg, lib, zdir) = (root.join("cfg"), root.join("lib"), root.join("zotero"));
    let pdf1 = build_sample_pdf("Cloud One", &[SamplePageSpec::new(595.0, 842.0, &["ZoteroCloudUniqueSignalToken2026"])], &[]);
    let pdf2 = build_sample_pdf("Cloud Two", &[SamplePageSpec::new(595.0, 842.0, &["ZoteroSqliteMatchedToken2026"])], &[]);
    let routes = HashMap::from([
        ("/dav/zotero/ZKEY1234.zip".into(), build_pdf_zip("dir/../paper_one.pdf", &pdf1)),
        ("/dav/zotero/ZSQL5678.zip".into(), build_pdf_zip("paper_two.pdf", &pdf2)),
    ]);
    let (base_url, seen) = spawn_zotero_webdav_server(routes, 3);
    seed_zotero_cloud_library(&cfg, &lib, &zdir);

    let mut state = AppState::open_library(&cfg, &lib).expect("open app");
    (state.view.settings.webdav_url, state.view.settings.webdav_user, state.view.settings.webdav_password_draft) = (base_url, "alice".into(), "secret".into());
    (state.view.settings.zotero_webdav_folder, state.view.settings.zotero_dir) = ("zotero".into(), zdir.to_string_lossy().into_owned());
    state.dispatch(UiAction::Settings(SettingsAction::SaveNow));
    state.dispatch(UiAction::Settings(SettingsAction::MigrateZoteroCloud));
    let msg = state.wait_for_zotero_cloud_job(Duration::from_secs(5)).expect("migration msg");
    assert!(msg.contains("成功恢复 2 份 PDF") && msg.contains("跳过 1 份"), "got: {msg}");
    assert!(seen.lock().unwrap().iter().any(|r| r.contains("Authorization: Basic ")));
    state.dispatch(UiAction::ToggleFulltextSearch);
    state.dispatch(UiAction::SearchChanged("ZoteroCloudUniqueSignalToken2026".into()));
    assert_eq!(state.view.visible_papers.len(), 1);
    drop(state);

    let reopened = AppState::open_library(&cfg, &lib).expect("reopen");
    let r1 = reopened.view.visible_papers.iter().find(|p| p.id.as_str() == "p_z1").expect("r1");
    assert!(r1.has_local_pdf && Path::new(&r1.attachments[0].path).is_file() && r1.attachments[0].path.contains("synced-attachments"));
    let _ = std::fs::remove_dir_all(&root);
}

/// 验证阅读页码/缩放续读（`readpos`）与「最近阅读」（`last_read_at`）跨重启持久化。
#[test]
fn reader_continuation_readpos_and_recent_scope_persist_across_reopen() {
    let root = temp_dir("readpos");
    std::fs::create_dir_all(&root).expect("mkdir");
    let pdf_path = root.join("three_pages.pdf");
    let pdf = build_sample_pdf("ReadPos Paper", &[
        SamplePageSpec::new(595.0, 842.0, &["Page 1 Content with enough characters to avoid scanned detection."]),
        SamplePageSpec::new(595.0, 842.0, &["Page 2 Continuation Target with ample text layer."]),
        SamplePageSpec::new(595.0, 842.0, &["Page 3 Final Section content."]),
    ], &[]);
    std::fs::write(&pdf_path, &pdf).expect("write pdf");
    let mut svc = WorkspaceService::open(&root, &root).expect("open svc");
    svc.upsert_paper(make_paper_with_pdf("p_rp_1", "ReadPos Paper", Some(&pdf_path)));
    svc.save_incremental().expect("save");
    drop(svc);

    let pid = PaperId::new("p_rp_1").expect("pid");
    let mut state = AppState::open_library(&root, &root).expect("open app");
    state.dispatch(UiAction::OpenPaperReader(pid.clone()));
    let tab_id = state.view.active_tab_id.clone().expect("tab");
    state.dispatch(UiAction::Reader(ReaderAction::JumpToPage { tab_id: tab_id.clone(), page_1based: 2 }));
    state.dispatch(UiAction::Reader(ReaderAction::SetZoom { tab_id, zoom_pct: 150 }));
    state.dispatch(UiAction::SelectScope(LibraryScope::Recent));
    assert_eq!(state.view.visible_papers.len(), 1);
    drop(state);

    let mut reopened = AppState::open_library(&root, &root).expect("reopen");
    reopened.dispatch(UiAction::SelectScope(LibraryScope::Recent));
    assert_eq!(reopened.view.visible_papers.len(), 1);
    reopened.dispatch(UiAction::OpenPaperReader(pid));
    let tab = &reopened.view.reader_tabs[0];
    assert_eq!((tab.page_index, tab.page_jump_input.as_str(), tab.zoom_pct), (1, "2", 150));
    let _ = std::fs::remove_dir_all(&root);
}

/// 验证无文本层扫描件 PDF 自动展示 OCR 横幅，执行 OCR 后清除横幅并回填正文。
#[test]
fn scanned_pdf_triggers_ocr_banner_and_ocr_clears_it() {
    let root = temp_dir("scanned");
    std::fs::create_dir_all(&root).expect("mkdir");
    let pdf_path = root.join("scan_blank.pdf");
    std::fs::write(&pdf_path, build_sample_pdf("Scanned Blank", &[SamplePageSpec::new(595.0, 842.0, &[])], &[])).expect("write scan");
    let mut svc = WorkspaceService::open(&root, &root).expect("open svc");
    svc.upsert_paper(make_paper_with_pdf("p_scan_1", "Scanned Blank", Some(&pdf_path)));
    svc.save_incremental().expect("save");
    drop(svc);

    litboard_ui::install_translations();
    let mut app = LitBoardApp::open_library(&root, &root).expect("open app");
    app.state.set_ocr_engine(Arc::new(ScannedMockOcr));
    app.state.dispatch(UiAction::OpenPaperReader(PaperId::new("p_scan_1").expect("pid")));
    let tab_id = app.state.view.active_tab_id.clone().expect("tab");
    assert!(app.state.view.reader_tabs[0].is_scanned_no_text);
    let (mut target, mut ctx) = (Offscreen::new(1280.0, 820.0, 1.0).expect("off"), Context::new(litboard_light_theme()));
    ctx.frame(&mut target, &mut app);
    app.state.dispatch(UiAction::Reader(ReaderAction::RunOcr { tab_id, full_document: true }));
    assert!(!app.state.view.reader_tabs[0].is_scanned_no_text && app.state.view.reader_tabs[0].page_text.contains("ScannedOcrRecoveredText"));
    let _ = std::fs::remove_dir_all(&root);
}

/// 校验阅读器顺时针旋转、阅读底色像素变换、适合宽度、双页并排与外部打开。
fn assert_toolbar_visual_controls(state: &mut AppState, tab_id: &str, expected_path: &Path, opened_ext: &Arc<Mutex<Vec<PathBuf>>>) {
    let (w0, h0) = state.view.reader_tabs[0].page_bitmap.as_ref().expect("bmp0").size();
    state.dispatch(UiAction::Reader(ReaderAction::RotateClockwise { tab_id: tab_id.into() }));
    assert_eq!(state.view.reader_tabs[0].page_bitmap.as_ref().expect("bmp90").size(), (h0, w0));
    state.dispatch(UiAction::Reader(ReaderAction::CyclePaperTheme { tab_id: tab_id.into() }));
    assert_eq!(state.view.reader_tabs[0].paper_theme, ReaderPaperTheme::Sepia);
    let bmp_sepia = state.view.reader_tabs[0].page_bitmap.clone().expect("sepia");
    state.dispatch(UiAction::Reader(ReaderAction::CyclePaperTheme { tab_id: tab_id.into() }));
    assert_eq!(state.view.reader_tabs[0].paper_theme, ReaderPaperTheme::NightInvert);
    assert_ne!(bmp_sepia, state.view.reader_tabs[0].page_bitmap.clone().expect("night"));
    let (mut px_s, mut px_n) = ([255u8, 255, 255, 255], [255u8, 255, 255, 255]);
    apply_paper_theme_rgba(&mut px_s, ReaderPaperTheme::Sepia);
    apply_paper_theme_rgba(&mut px_n, ReaderPaperTheme::NightInvert);
    assert_eq!((px_s, px_n), ([246, 236, 210, 255], [30, 32, 38, 255]));
    state.dispatch(UiAction::Reader(ReaderAction::FitWidth { tab_id: tab_id.into() }));
    assert_eq!(state.view.reader_tabs[0].zoom_pct, 125);
    state.dispatch(UiAction::Reader(ReaderAction::ToggleSpreadMode { tab_id: tab_id.into() }));
    assert!(state.view.reader_tabs[0].spread_two_page && state.view.reader_tabs[0].second_page_bitmap.is_some());
    state.dispatch(UiAction::Reader(ReaderAction::OpenExternalReader { tab_id: tab_id.into() }));
    assert_eq!(opened_ext.lock().unwrap().as_slice(), &[expected_path.to_path_buf()]);
}

/// 校验整篇批注生成可撤销笔记以及导出纯 Rust OOXML `.docx` 文档。
fn assert_batch_note_and_docx_export(state: &mut AppState, tab_id: &str, root: &Path) {
    state.dispatch(UiAction::Reader(ReaderAction::CreateAnnotation {
        tab_id: tab_id.into(), kind: "highlight".into(), color_hex: 0xffd400, text: "First key quote".into(), comment: "重点批注 A".into(), write_back_pdf: false,
    }));
    state.dispatch(UiAction::Reader(ReaderAction::JumpToPage { tab_id: tab_id.into(), page_1based: 2 }));
    state.dispatch(UiAction::Reader(ReaderAction::CreateAnnotation {
        tab_id: tab_id.into(), kind: "note".into(), color_hex: 0x60a5fa, text: "Second key quote".into(), comment: "重点批注 B".into(), write_back_pdf: false,
    }));
    state.dispatch(UiAction::Reader(ReaderAction::AllAnnotationsToNote { tab_id: tab_id.into() }));
    assert!(state.view.selected_paper_notes.iter().any(|n| n.title == "批注汇总 · Toolbar & Export Paper" && n.content.contains("P.1 · highlight") && n.content.contains("重点批注 B")));
    state.dispatch(UiAction::Undo);
    assert!(!state.view.selected_paper_notes.iter().any(|n| n.title == "批注汇总 · Toolbar & Export Paper"));
    state.dispatch(UiAction::Reader(ReaderAction::AllAnnotationsToNote { tab_id: tab_id.into() }));
    let docx_path = root.join("reading_notes.docx");
    state.dispatch(UiAction::Reader(ReaderAction::ExportNoteDocxTo { tab_id: tab_id.into(), path: docx_path.to_string_lossy().into_owned() }));
    let mut zip = ZipArchive::new(std::fs::File::open(&docx_path).expect("open docx")).expect("valid zip");
    let mut xml = String::new();
    zip.by_name("word/document.xml").expect("doc xml").read_to_string(&mut xml).expect("read xml");
    assert!(xml.contains("Toolbar &amp; Export Paper") && xml.contains("First key quote") && xml.contains("重点批注 B"));
}

/// 端到端验证阅读工具栏控制与批注汇总/Word `.docx` 导出全链路。
#[test]
fn reader_toolbar_rotate_theme_spread_external_and_batch_note_docx_export() {
    let root = temp_dir("toolbar_docx");
    std::fs::create_dir_all(&root).expect("mkdir");
    let pdf_path = root.join("multi.pdf");
    let pdf = build_sample_pdf("Toolbar & Export Paper", &[
        SamplePageSpec::new(595.0, 842.0, &["Page One Text for Toolbar and Export Verification"]),
        SamplePageSpec::new(595.0, 842.0, &["Page Two Text for Two-Page Spread Verification"]),
    ], &[]);
    std::fs::write(&pdf_path, &pdf).expect("write pdf");
    let mut svc = WorkspaceService::open(&root, &root).expect("open svc");
    svc.upsert_paper(make_paper_with_pdf("p_tb_1", "Toolbar & Export Paper", Some(&pdf_path)));
    svc.save_incremental().expect("save");
    drop(svc);

    let mut state = AppState::open_library(&root, &root).expect("open app");
    let opened_ext = Arc::new(Mutex::new(Vec::<PathBuf>::new()));
    let ext_clone = Arc::clone(&opened_ext);
    state.set_external_open_hook(Arc::new(move |p| { ext_clone.lock().unwrap().push(p.to_path_buf()); Ok(()) }));
    state.dispatch(UiAction::OpenPaperReader(PaperId::new("p_tb_1").expect("pid")));
    let tab_id = state.view.active_tab_id.clone().expect("tab");
    assert_toolbar_visual_controls(&mut state, &tab_id, &pdf_path, &opened_ext);
    assert_batch_note_and_docx_export(&mut state, &tab_id, &root);
    let _ = std::fs::remove_dir_all(&root);
}

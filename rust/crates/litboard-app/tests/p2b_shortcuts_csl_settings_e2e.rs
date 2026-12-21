//! P2-B 端到端测试：全局快捷键与自定义键位、Word 在线 CSL/RTF/多选器、动态翻译/Zotero 两步预览/三态云同步与离屏截图。

#![forbid(unsafe_code)]

mod common;

use common::{MockWebDavServer, render_app_png, unique_temp_dir};
use cpui::{Context, Key, Offscreen, Shortcut};
use litboard_app::AppState;
use litboard_app::live_word::{MockWordTransport, WordDocInfo};
use litboard_net::UrlPolicy;
use litboard_ui::settings_actions::SyncItemMetaView;
use litboard_ui::settings_state::ZoteroPreviewView;
use litboard_ui::shortcuts_handler::{handle_global_library_shortcuts, parse_shortcut_spec};
use litboard_ui::{
    GovAction, IntegrationAction, SettingsAction, SettingsTab, SyncConflictItemView, SyncDialogMode,
    UiAction, UiViewState, WordDocView, WordStyleOption, litboard_light_theme,
};
use rusqlite::Connection;
use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

/// 单帧快捷测试宿主。
struct ShortcutApp(UiViewState, Vec<UiAction>);
impl cpui::App for ShortcutApp {
    fn ui(&mut self, ui: &mut cpui::Ui<'_>) { handle_global_library_shortcuts(ui, &mut self.0, &mut self.1); }
}

/// 在单帧 CPUI 上下文中触发 `handle_global_library_shortcuts` 并返回收集到的动作列表。
fn run_shortcut_frame(state: &mut UiViewState, setup_input: impl FnOnce(&mut cpui::Input)) -> Vec<UiAction> {
    let mut target = Offscreen::new(800.0, 600.0, 1.0).expect("offscreen");
    let mut ctx = Context::new(litboard_light_theme());
    setup_input(&mut ctx.input);
    let mut app = ShortcutApp(state.clone(), Vec::new());
    ctx.frame(&mut target, &mut app);
    *state = app.0;
    app.1
}

/// 构造含集合、标签、附件与笔记的合成 Zotero SQLite 数据库。
fn create_rich_zotero_sqlite(dir: &Path) -> PathBuf {
    fs::create_dir_all(dir).expect("mkdir");
    let db = dir.join("zotero.sqlite");
    let conn = Connection::open(&db).expect("open");
    let sql = concat!(
        "CREATE TABLE libraries (libraryID INTEGER PRIMARY KEY);",
        "CREATE TABLE itemTypes (itemTypeID INTEGER PRIMARY KEY, typeName TEXT);",
        "CREATE TABLE items (itemID INTEGER PRIMARY KEY, itemTypeID INTEGER, key TEXT);",
        "CREATE TABLE fields (fieldID INTEGER PRIMARY KEY, fieldName TEXT);",
        "CREATE TABLE itemDataValues (valueID INTEGER PRIMARY KEY, value TEXT);",
        "CREATE TABLE itemData (itemID INTEGER, fieldID INTEGER, valueID INTEGER);",
        "CREATE TABLE deletedItems (itemID INTEGER PRIMARY KEY);",
        "CREATE TABLE creators (creatorID INTEGER PRIMARY KEY, firstName TEXT, lastName TEXT, fieldMode INTEGER DEFAULT 0);",
        "CREATE TABLE itemCreators (itemID INTEGER, creatorID INTEGER, orderIndex INTEGER);",
        "CREATE TABLE itemAttachments (itemID INTEGER, parentItemID INTEGER, contentType TEXT, path TEXT);",
        "CREATE TABLE itemAnnotations (itemID INTEGER, parentItemID INTEGER, type TEXT, color TEXT, text TEXT, comment TEXT, pageLabel TEXT);",
        "CREATE TABLE itemNotes (itemID INTEGER, parentItemID INTEGER, title TEXT, note TEXT);",
        "CREATE TABLE collections (collectionID INTEGER PRIMARY KEY, collectionName TEXT);",
        "INSERT INTO libraries VALUES (1);",
        "INSERT INTO itemTypes VALUES (1, 'journalArticle'), (2, 'attachment'), (3, 'note');",
        "INSERT INTO items VALUES (10, 1, 'ZOTNEW01'), (11, 1, 'ZOTDUP01'), (20, 2, 'ATT001'), (30, 3, 'NOTE01');",
        "INSERT INTO fields VALUES (1, 'title'), (2, 'date'), (3, 'DOI');",
        "INSERT INTO itemDataValues VALUES (1, 'Fresh Zotero Quantum Paper'), (2, '2025-05-01'), (3, '10.1000/fresh'), (4, 'Existing Local Paper');",
        "INSERT INTO itemData VALUES (10, 1, 1), (10, 2, 2), (10, 3, 3), (11, 1, 4);",
        "INSERT INTO creators VALUES (1, 'Ada', 'Lovelace', 0);",
        "INSERT INTO itemCreators VALUES (10, 1, 0), (11, 1, 0);",
        "INSERT INTO itemAttachments VALUES (20, 10, 'application/pdf', 'storage:quantum.pdf');",
        "INSERT INTO itemNotes VALUES (30, 10, 'ZotNote', 'Key equation note');",
        "INSERT INTO collections VALUES (1, 'Quantum Reading'), (2, 'Systems');"
    );
    conn.execute_batch(sql).expect("seed");
    db
}

/// 启动一次性本地 HTTP 桩以提供真实 `.csl` 样式文件并返回 `(base_url, join_handle)`。
fn spawn_local_csl_server(csl_xml: String) -> (String, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let addr = listener.local_addr().expect("addr");
    let handle = thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            let mut buf = [0u8; 1024];
            let _ = stream.read(&mut buf);
            let resp = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{csl_xml}", csl_xml.len());
            let _ = stream.write_all(resp.as_bytes());
        }
    });
    (format!("http://127.0.0.1:{}", addr.port()), handle)
}

#[test]
fn global_library_shortcuts_and_custom_keymap_persist_and_block_modals() {
    let root = unique_temp_dir("litboard-p2b-sc");
    let mut app = AppState::open_library(&root.join("cfg"), &root.join("lib")).expect("open");
    app.dispatch(UiAction::SubmitPasteBibtex(
        "@article{a2025, title={Alpha Paper}, author={Alice}, year={2025}}\n@article{b2024, title={Beta Paper}, author={Bob}, year={2024}}\n@article{c2023, title={Gamma Paper}, author={Carol}, year={2023}}".into(),
    ));
    app.view.selected_row = Some(0);
    assert!(parse_shortcut_spec("Ctrl+Shift+P").is_some());

    // j / k 移动选中行 + Shift+Down 区间多选
    let acts = run_shortcut_frame(&mut app.view, |i| i.text.push('j'));
    assert_eq!(app.view.selected_row, Some(1));
    assert!(matches!(acts.first(), Some(UiAction::SelectPaper(Some(_)))));
    let _ = run_shortcut_frame(&mut app.view, |i| i.text.push('k'));
    assert_eq!(app.view.selected_row, Some(0));
    let _ = run_shortcut_frame(&mut app.view, |i| { i.shift = true; i.push_key(Key::Down); });
    assert_eq!(app.view.gov.checked_ids.len(), 2);

    // x / s / e / Delete / Ctrl+A / / / n / ?
    assert!(matches!(run_shortcut_frame(&mut app.view, |i| i.text.push('x')).first(), Some(UiAction::Governance(GovAction::ToggleCheckPaper(_)))));
    assert!(matches!(run_shortcut_frame(&mut app.view, |i| i.text.push('s')).first(), Some(UiAction::SetPaperStatus(_, _))));
    assert!(matches!(run_shortcut_frame(&mut app.view, |i| i.text.push('e')).first(), Some(UiAction::Integration(IntegrationAction::StartBatchEnrich))));
    assert!(matches!(run_shortcut_frame(&mut app.view, |i| i.push_key(Key::Delete)).first(), Some(UiAction::Governance(GovAction::BulkSoftDelete))));
    assert!(matches!(run_shortcut_frame(&mut app.view, |i| i.push_key(Key::SelectAll)).first(), Some(UiAction::Governance(GovAction::SelectAllVisible))));
    let _ = run_shortcut_frame(&mut app.view, |i| i.text.push('/'));
    assert!(app.view.search_focused);

    // 输入框聚焦时单键必须被拦截，不得误触发打开弹窗
    let _ = run_shortcut_frame(&mut app.view, |i| i.text.push('n'));
    assert!(!app.view.add_dialog_open);
    app.view.search_focused = false;
    let _ = run_shortcut_frame(&mut app.view, |i| i.text.push('n'));
    assert!(app.view.add_dialog_open);
    app.view.add_dialog_open = false;
    let _ = run_shortcut_frame(&mut app.view, |i| i.text.push('?'));
    assert!(app.view.gov.shortcuts_open);
    app.view.gov.shortcuts_open = false;

    // 自定义组合键配置与 settings.json 持久化
    app.view.settings.shortcut_pdf_only = "Ctrl+Alt+P".into();
    app.view.settings.shortcut_bibkey = "Ctrl+Alt+B".into();
    app.dispatch(UiAction::Settings(SettingsAction::SaveNow));
    assert_eq!(run_shortcut_frame(&mut app.view, |i| i.push_shortcut(Shortcut::new('p').ctrl().alt())), vec![UiAction::SearchChanged("has:pdf".into())]);
    let _ = run_shortcut_frame(&mut app.view, |i| i.push_shortcut(Shortcut::new('b').ctrl().alt()));
    assert!(app.view.gov.bibkey_search_open);
    drop(app);
    let reopened = AppState::open_library(&root.join("cfg"), &root.join("lib")).expect("reopen");
    assert_eq!((reopened.view.settings.shortcut_pdf_only.as_str(), reopened.view.settings.shortcut_bibkey.as_str()), ("Ctrl+Alt+P", "Ctrl+Alt+B"));
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn word_online_csl_fetch_per_doc_style_rtf_and_multiselect_picker() {
    let root = unique_temp_dir("litboard-p2b-word");
    let mut app = AppState::open_library(&root.join("cfg"), &root.join("lib")).expect("open");
    app.dispatch(UiAction::SubmitPasteBibtex(
        "@article{n1, title={Quantum Core}, author={Lin, Ze and Chen, Wei}, year={2025}, journal={Nature}}\n@article{n2, title={Rust Engine}, author={Smith, Alice}, year={2024}, journal={Science}}".into(),
    ));
    let mock = Arc::new(Mutex::new(MockWordTransport {
        docs: vec![
            WordDocInfo { id: "C:\\paper-a.docx".into(), name: "paper-a.docx".into(), read_only: false },
            WordDocInfo { id: "C:\\paper-b.docx".into(), name: "paper-b.docx".into(), read_only: false },
        ], ..Default::default()
    }));
    struct SharedMock(Arc<Mutex<MockWordTransport>>);
    impl litboard_integrations::WordBridgeTransport for SharedMock {
        fn invoke(&mut self, doc: &str, cmd: litboard_integrations::WordCommand) -> Result<litboard_integrations::WordWireResponse, litboard_integrations::IntegrationError> { self.0.lock().expect("lock").invoke(doc, cmd) }
    }
    app.set_word_transport(Box::new(SharedMock(Arc::clone(&mock))));
    app.dispatch(UiAction::Integration(IntegrationAction::DetectWordDocs));

    // 默认 PublicHttpsOnly 阻止 127.0.0.1 HTTP SSRF；允许回环后缓存至 <config_dir>/csl-styles/nature.csl
    let nature_xml = fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../vendor/citeproc/styles/nature.csl")).expect("nature.csl");
    let (base_url, srv) = spawn_local_csl_server(nature_xml);
    app.set_csl_fetch_override(base_url.clone(), UrlPolicy::PublicHttpsOnly);
    assert!(app.dispatch(UiAction::Integration(IntegrationAction::FetchOnlineCslStyle("nature".into()))).toast.unwrap_or_default().contains("安全校验"));
    app.set_csl_fetch_override(base_url, UrlPolicy::HttpsOrLocalhost);
    let ok_fx = app.dispatch(UiAction::Integration(IntegrationAction::FetchOnlineCslStyle("nature".into())));
    let _ = srv.join();
    assert!(ok_fx.toast.unwrap_or_default().contains("Nature") && root.join("cfg/csl-styles/nature.csl").is_file() && app.view.integrations.word.style == WordStyleOption::CustomCsl);

    // 按文档记忆 CSL 样式：paper-a=nature(CustomCsl)，paper-b=APA 7th
    app.dispatch(UiAction::Integration(IntegrationAction::SelectWordDoc("C:\\paper-b.docx".into())));
    app.dispatch(UiAction::Integration(IntegrationAction::SelectWordStyle(WordStyleOption::Apa7)));
    app.dispatch(UiAction::Integration(IntegrationAction::SelectWordDoc("C:\\paper-a.docx".into())));
    assert_eq!(app.view.integrations.word.style, WordStyleOption::CustomCsl);
    assert!(app.settings.word_doc_styles.contains_key("C:\\paper-a.docx"));

    // 多选文献插入 + 刷新 + 参考文献均产出合法 RTF（上标 + 斜体）
    let ids: Vec<_> = app.view.visible_papers.iter().map(|p| p.id.clone()).collect();
    app.dispatch(UiAction::Integration(IntegrationAction::WordInsertSelectedCitations(ids)));
    app.dispatch(UiAction::Integration(IntegrationAction::WordRefreshCitations));
    app.dispatch(UiAction::Integration(IntegrationAction::WordInsertBibliography));
    let guard = mock.lock().expect("lock");
    let inserted = &guard.fields_by_doc["C:\\paper-a.docx"][0].1;
    assert!(inserted.starts_with(r"{\rtf1\ansi") && inserted.contains(r"\super ") && inserted.contains(r"\nosupersub"));
    assert!(guard.last_bibliography.iter().any(|b| b.contains(r"\i Nature\i0")));
    drop(guard);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn zotero_two_step_preview_wizard_and_granular_three_way_sync_plan() {
    let root = unique_temp_dir("litboard-p2b-zot-sync");
    let (cfg, lib, zot) = (root.join("cfg"), root.join("lib"), root.join("zotero"));
    create_rich_zotero_sqlite(&zot);
    let mut app = AppState::open_library(&cfg, &lib).expect("open");
    app.dispatch(UiAction::SubmitPasteBibtex("@article{dup, title={Existing Local Paper}, author={Lovelace, Ada}, year={2025}}".into()));
    app.view.settings.zotero_dir = zot.to_string_lossy().into_owned();

    // Zotero 两步向导：第 1 步只读预览
    app.dispatch(UiAction::Settings(SettingsAction::ScanZoteroPreview));
    let preview = app.view.settings.zotero_preview.clone().expect("preview");
    assert_eq!((preview.new_count, preview.dup_count, preview.att_count, preview.folder_count, preview.note_count), (1, 1, 1, 2, 1));
    assert!(preview.sample_titles.iter().any(|t| t.contains("Fresh Zotero Quantum Paper")));

    // 第 2 步确认导入（启用文件夹、关闭笔记与标签）
    app.dispatch(UiAction::Settings(SettingsAction::ConfirmZoteroImport { import_tags: false, import_folders: true, import_notes: false }));
    assert!(app.view.settings.zotero_preview.is_none());
    assert_eq!(app.view.visible_papers.len(), 2);
    assert!(app.view.folders.iter().any(|f| f.name == "Quantum Reading"));

    // 云同步三态逐项对照（保留本机 / 采用云端 / 跳过）与批量按钮
    let folder_url = "https://dav.example.com/dav/LitBoard";
    let mut remote_ws = litboard_library::WorkspaceService::open(&cfg, &lib).expect("svc").workspace().clone();
    remote_ws.papers[0].title = "Remote Edited Alpha".into(); remote_ws.papers[0].updated_at = 2000;
    remote_ws.papers[1].title = "Remote Edited Beta".into(); remote_ws.papers[1].updated_at = 2001;
    app.set_webdav_transport(Box::new(MockWebDavServer::with_remote(folder_url, &remote_ws, &[])));
    app.view.settings.webdav_url = "https://dav.example.com/dav/".into(); app.view.settings.webdav_user = "alice".into();
    app.view.settings.webdav_password_draft = "pw".into(); app.view.settings.webdav_folder = "LitBoard".into();
    app.dispatch(UiAction::Settings(SettingsAction::PrepareRemoteMerge));
    app.wait_for_background_jobs(Duration::from_secs(5));
    app.hydrate_sync_conflict_meta();
    assert!(app.view.sync_dialogs.conflicts.len() >= 2 && !app.view.sync_dialogs.item_meta.is_empty());
    let (c0, c1) = (app.view.sync_dialogs.conflicts[0].conflict_id.clone(), app.view.sync_dialogs.conflicts[1].conflict_id.clone());
    app.dispatch(UiAction::Settings(SettingsAction::SetAllConflicts { use_local: false }));
    assert!(app.view.sync_dialogs.conflicts.iter().all(|c| c.choice_local == Some(false)));
    app.dispatch(UiAction::Settings(SettingsAction::SetConflictChoice { conflict_id: c0, use_local: true }));
    app.dispatch(UiAction::Settings(SettingsAction::SetConflictSkip { conflict_id: c1.clone() }));
    assert!(app.view.sync_dialogs.skipped_ids.contains(&c1));
    app.dispatch(UiAction::Settings(SettingsAction::ApplyRemotePlan));
    app.wait_for_background_jobs(Duration::from_secs(5));
    assert!(!app.view.sync_dialogs.remote_plan_open);
    let _ = fs::remove_dir_all(&root);
}

/// 离屏渲染应用并在弹窗中部向下滚动指定像素后写出 PNG（用于直拍设置长页下方卡片）。
fn render_scrolled_dialog_png(out_path: &Path, scroll_y: f32, setup: impl FnOnce(&mut litboard_app::LitBoardApp)) {
    litboard_ui::install_translations();
    if let Some(p) = out_path.parent() { fs::create_dir_all(p).expect("dir"); }
    let mut target = Offscreen::new(1280.0, 820.0, 1.0).expect("offscreen");
    let mut app = litboard_app::LitBoardApp::with_synthetic_count(24);
    setup(&mut app);
    let mut theme = litboard_ui::theme_for_preset(app.state.view.theme_preset);
    theme.motion = 0.0;
    let mut ctx = Context::new(theme);
    ctx.frame(&mut target, &mut app);
    ctx.input.pointer = Some((640.0, 420.0));
    ctx.input.scroll = scroll_y;
    ctx.frame(&mut target, &mut app);
    ctx.input.scroll = 0.0;
    ctx.frame(&mut target, &mut app);
    let snap = target.snapshot();
    let mut enc = png::Encoder::new(std::io::BufWriter::new(fs::File::create(out_path).expect("png")), snap.width, snap.height);
    enc.set_color(png::ColorType::Rgba); enc.set_depth(png::BitDepth::Eight);
    let rgba: Vec<u8> = snap.pixels.iter().flat_map(|&p| [((p >> 16) & 0xff) as u8, ((p >> 8) & 0xff) as u8, (p & 0xff) as u8, ((p >> 24) & 0xff) as u8]).collect();
    enc.write_header().expect("hdr").write_image_data(&rgba).expect("png");
}

#[test]
fn render_p2b_visual_audit_screenshots() {
    let out = std::env::temp_dir().join("litboard-p2b-screenshots");
    render_app_png(&out.join("p2b-word-citation-picker.png"), |app| {
        let w = &mut app.state.view.integrations.word;
        w.open = true; w.connected = true;
        w.docs = vec![WordDocView { id: "C:\\manuscript.docx".into(), name: "manuscript.docx".into(), read_only: false }];
        w.selected_doc_id = "C:\\manuscript.docx".into(); w.online_csl_id_draft = "nature".into();
        w.online_csl_status = "已获取并缓存 CSL 样式「Nature」（nature）".into();
        w.cite_picker_selected = app.state.view.visible_papers.iter().take(2).map(|p| p.id.clone()).collect();
    });
    render_scrolled_dialog_png(&out.join("p2b-settings-translator-dynamic.png"), 420.0, |app| {
        app.state.view.settings_open = true; app.state.view.settings.active_tab = SettingsTab::Integrations;
        app.state.view.settings.translator_provider = "aliyun".into();
    });
    render_scrolled_dialog_png(&out.join("p2b-settings-zotero-preview.png"), 380.0, |app| {
        app.state.view.settings_open = true; app.state.view.settings.active_tab = SettingsTab::Storage;
        app.state.view.settings.zotero_dir = "C:\\Users\\Demo\\Zotero".into();
        app.state.view.settings.zotero_preview = Some(ZoteroPreviewView {
            new_count: 14, dup_count: 3, att_count: 11, folder_count: 4, note_count: 6,
            sample_titles: vec!["Attention Is All You Need".into(), "Deep Residual Learning".into()],
            import_tags: true, import_folders: true, import_notes: true,
        });
    });
    render_app_png(&out.join("p2b-sync-granular-plan.png"), |app| {
        let sd = &mut app.state.view.sync_dialogs;
        sd.remote_plan_open = true; sd.mode = SyncDialogMode::Merge; sd.title = "本机与云端同步对照".into();
        sd.summary = "共比对 12 条实体，发现 2 项差异，支持逐项三态决议。".into();
        sd.conflicts = vec![
            SyncConflictItemView { conflict_id: "papers:p1:title".into(), collection: "papers".into(), entity_id: "p1".into(), field: "title".into(), local_preview: "Local Title v2".into(), remote_preview: "Remote Title v3".into(), choice_local: Some(true) },
            SyncConflictItemView { conflict_id: "papers:p2:notes".into(), collection: "papers".into(), entity_id: "p2".into(), field: "notes".into(), local_preview: "本机实验结论笔记".into(), remote_preview: "云端同行评审备注".into(), choice_local: None },
        ];
        sd.skipped_ids.insert("papers:p2:notes".into());
        sd.item_meta.insert("papers:p1:title".into(), SyncItemMetaView { title: "Rust CPU Rendering Engine".into(), local_updated_at: "2026-12-20 14:30".into(), remote_updated_at: "2026-12-20 15:10".into(), diff_fields: vec!["title".into()] });
        sd.item_meta.insert("papers:p2:notes".into(), SyncItemMetaView { title: "Local-First Sync Engine".into(), local_updated_at: "2026-12-19 10:00".into(), remote_updated_at: "2026-12-20 09:40".into(), diff_fields: vec!["notes".into()] });
    });
    render_app_png(&out.join("p2b-shortcuts-cheatsheet.png"), |app| { app.state.view.gov.shortcuts_open = true; });
    for name in ["p2b-word-citation-picker.png", "p2b-settings-translator-dynamic.png", "p2b-settings-zotero-preview.png", "p2b-sync-granular-plan.png", "p2b-shortcuts-cheatsheet.png"] {
        assert!(fs::metadata(out.join(name)).expect("png").len() > 2000);
    }
}

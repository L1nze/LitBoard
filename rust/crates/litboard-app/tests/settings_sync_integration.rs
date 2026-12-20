//! 设置中心持久化、凭据隔离、备份恢复、全文索引、Zotero、WebDAV 同步与截图集成测试。

mod common;

use common::{MockWebDavServer, create_sample_zotero_sqlite, render_app_png, unique_temp_dir};
use cpui::{Context, Key, Offscreen};
use litboard_app::cred_vault::{
    CRED_ELSEVIER, CRED_EMBED, CRED_RANK_EASYSCHOLAR, CRED_WEBDAV_PASS, cred_ai_provider_key,
    cred_translator_key,
};
use litboard_app::settings_ops::{
    export_bibtex_to_path_op, generate_mcp_config_json, validate_backup_dir,
};
use litboard_app::{AppState, LitBoardApp};
use litboard_model::PaperSnapshot;
use litboard_ui::{
    SettingsAction, SettingsTab, SyncConflictItemView, SyncDialogMode, UiAction,
    install_translations, litboard_light_theme,
};
use std::fs;
use std::path::PathBuf;

#[test]
fn settings_persist_across_restart_and_isolate_secrets_from_json_and_backups() {
    let root = unique_temp_dir("litboard-set-persist");
    let cfg = root.join("cfg");
    let lib = root.join("lib");
    let bak = root.join("backups");
    let bib = root.join("export.bib");

    let mut state = AppState::open_library(&cfg, &lib).expect("open");
    state.view.settings.backup_dir = bak.to_string_lossy().into_owned();
    state.view.settings.backup_keep_limit = "5".into();
    state.view.settings.webdav_user = "scholar@example.com".into();
    state.view.settings.webdav_password_draft = "TOP_SECRET_WEBDAV_PASS".into();
    state.view.settings.webdav_pacing = "pro".into();
    state.view.settings.bib_export_path = bib.to_string_lossy().into_owned();
    state.view.settings.translator_provider = "deepseek".into();
    state.view.settings.translator_key_draft = "SECRET_TRANS_KEY".into();
    state.view.settings.rank_provider = "easyscholar".into();
    state.view.settings.rank_key_draft = "SECRET_RANK_KEY".into();
    state.view.settings.elsevier_key_draft = "SECRET_ELSEVIER_KEY".into();
    state.view.settings.embed_key_draft = "SECRET_EMBED_KEY".into();
    state.view.settings.providers[0].api_key_draft = "SECRET_AI_KEY".into();
    state.dispatch(UiAction::Settings(SettingsAction::AddAiProvider));
    state.dispatch(UiAction::Settings(SettingsAction::SelectThemeId("dark-tokyonight".into())));
    state.dispatch(UiAction::Settings(SettingsAction::SetFontScale(115)));
    state.dispatch(UiAction::Settings(SettingsAction::SaveNow));
    state.dispatch(UiAction::Settings(SettingsAction::CreateBackup));
    state.dispatch(UiAction::Settings(SettingsAction::ExportBibNow));
    drop(state);

    // 验证明文密钥不出现在 settings.json、导出 .bib 与备份目录任何文件中
    let settings_raw = fs::read_to_string(cfg.join("settings.json")).expect("settings.json");
    for secret in ["TOP_SECRET_WEBDAV_PASS", "SECRET_TRANS_KEY", "SECRET_RANK_KEY", "SECRET_ELSEVIER_KEY", "SECRET_EMBED_KEY", "SECRET_AI_KEY"] {
        assert!(!settings_raw.contains(secret), "secret leaked into settings.json: {secret}");
    }
    let bib_raw = fs::read_to_string(&bib).expect("bib");
    assert!(!bib_raw.contains("TOP_SECRET_WEBDAV_PASS"));
    assert!(!bak.join(".litboard-credentials.vault").exists());

    // 重启重新加载，确认设置与凭据均保留
    let reopened = AppState::open_library(&cfg, &lib).expect("reopen");
    assert_eq!(reopened.settings.backup_keep_limit, 5);
    assert_eq!(reopened.settings.webdav_user, "scholar@example.com");
    assert_eq!(reopened.settings.webdav_pacing, "pro");
    assert_eq!(reopened.settings.theme_preset, "dark-tokyonight");
    assert_eq!(reopened.settings.font_scale_pct, 115);
    assert_eq!(reopened.settings.providers.len(), 2);
    assert_eq!(reopened.credentials.get(CRED_WEBDAV_PASS).unwrap().as_deref(), Some("TOP_SECRET_WEBDAV_PASS"));
    assert_eq!(reopened.credentials.get(&cred_translator_key("deepseek")).unwrap().as_deref(), Some("SECRET_TRANS_KEY"));
    assert_eq!(reopened.credentials.get(CRED_RANK_EASYSCHOLAR).unwrap().as_deref(), Some("SECRET_RANK_KEY"));
    assert_eq!(reopened.credentials.get(CRED_ELSEVIER).unwrap().as_deref(), Some("SECRET_ELSEVIER_KEY"));
    assert_eq!(reopened.credentials.get(CRED_EMBED).unwrap().as_deref(), Some("SECRET_EMBED_KEY"));
    assert_eq!(reopened.credentials.get(&cred_ai_provider_key("openai")).unwrap().as_deref(), Some("SECRET_AI_KEY"));
    drop(reopened);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn backup_nesting_guard_restore_fulltext_zotero_mcp_and_data_move() {
    let root = unique_temp_dir("litboard-set-ops");
    let cfg = root.join("cfg");
    let lib = root.join("lib");
    let bak = root.join("bak");
    let zot = root.join("zotero");
    create_sample_zotero_sqlite(&zot);

    // 校验备份目录禁止与配置/文献库目录互相嵌套
    assert!(validate_backup_dir(&cfg.join("nested"), &cfg, &lib).is_err());
    assert!(validate_backup_dir(&lib, &cfg, &lib).is_err());
    assert!(validate_backup_dir(&root, &cfg, &lib).is_err());
    assert!(validate_backup_dir(&bak, &cfg, &lib).is_ok());

    let mut state = AppState::open_library(&cfg, &lib).expect("open");
    state.view.settings.zotero_dir = zot.to_string_lossy().into_owned();
    state.dispatch(UiAction::Settings(SettingsAction::ImportZotero));
    assert_eq!(state.view.visible_papers.len(), 1);
    assert!(state.view.visible_papers[0].title.contains("Zotero Imported Rust Paper"));

    // 备份 -> 删文献 -> 从备份恢复
    state.view.settings.backup_dir = bak.to_string_lossy().into_owned();
    state.dispatch(UiAction::Settings(SettingsAction::CreateBackup));
    assert_eq!(state.view.settings.backups.len(), 1);
    let snap_id = state.view.settings.backups[0].snapshot_id.clone();
    let pid = state.view.visible_papers[0].id.clone();
    state.dispatch(UiAction::ConfirmDeletePaper(pid));
    assert_eq!(state.view.visible_papers.len(), 0);
    state.dispatch(UiAction::Settings(SettingsAction::RestoreBackup(snap_id)));
    assert_eq!(state.view.visible_papers.len(), 1);

    // 全文索引构建与清除
    state.dispatch(UiAction::Settings(SettingsAction::BuildFulltextIndex));
    assert!(state.view.settings.pdf_index_status.contains("构建完成"));
    state.dispatch(UiAction::Settings(SettingsAction::ClearFulltextIndex));
    assert!(state.view.settings.pdf_index_status.contains("已清除"));

    // 调研库关联、BibTeX 导出与 MCP JSON 校验
    state.dispatch(UiAction::Settings(SettingsAction::RegisterLibraryResearch));
    assert!(state.view.settings.research_status.contains("已关联 1"));
    let bib_path = root.join("out.bib");
    export_bibtex_to_path_op(&litboard_model::WorkspaceSnapshot {
        papers: vec![], notes: vec![], folders: vec![], saved_searches: vec![],
        tag_colors: Default::default(), tag_color_records: vec![],
    }, &bib_path).expect("export bib");
    let mcp = generate_mcp_config_json(&lib);
    assert!(mcp.contains("litboard-mcp") && mcp.contains("litboard.sqlite"));

    // 受管配置目录搬移
    fs::create_dir_all(cfg.join("attachments")).expect("att");
    fs::write(cfg.join("attachments").join("a.pdf"), b"%PDF-1.4").expect("pdf");
    let next_cfg = root.join("cfg_moved");
    state.view.settings.config_dir = next_cfg.to_string_lossy().into_owned();
    state.dispatch(UiAction::Settings(SettingsAction::ApplyDataDirs));
    assert!(next_cfg.join("attachments").join("a.pdf").exists());
    drop(state);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn webdav_sync_conflict_resolution_and_mirror_confirm_guard() {
    let root = unique_temp_dir("litboard-set-webdav");
    let cfg = root.join("cfg");
    let lib = root.join("lib");
    let mut state = AppState::open_library(&cfg, &lib).expect("open");
    state.view.settings.webdav_url = "https://dav.example.com/dav/".into();
    state.view.settings.webdav_user = "alice".into();
    state.view.settings.webdav_password_draft = "app-pass".into();
    state.view.settings.webdav_folder = "LitBoard".into();
    state.dispatch(UiAction::Settings(SettingsAction::SaveNow));

    // 本机与远端对同一文献 p_conf 修改不同标题，触发字段级冲突
    let local_p: PaperSnapshot = serde_json::from_value(serde_json::json!({
        "id": "p_conf", "title": "Local Version Title", "updatedAt": 2000
    })).expect("local paper");
    let remote_p: PaperSnapshot = serde_json::from_value(serde_json::json!({
        "id": "p_conf", "title": "Remote Version Title", "updatedAt": 2000
    })).expect("remote paper");
    state.dispatch(UiAction::SubmitPasteBibtex(String::new()));
    let mut remote_ws = litboard_model::WorkspaceSnapshot {
        papers: vec![remote_p], notes: vec![], folders: vec![], saved_searches: vec![],
        tag_colors: Default::default(), tag_color_records: vec![],
    };
    let mut local_ws = remote_ws.clone();
    local_ws.papers[0] = local_p;
    // 将 local_ws 写入本机库并注入 MockWebDavServer
    let mut svc = litboard_library::WorkspaceService::open(&cfg, &lib).expect("svc");
    svc.replace_all(local_ws).expect("replace");
    drop(svc);
    let mut state = AppState::open_library(&cfg, &lib).expect("reopen");
    let server = MockWebDavServer::with_remote("https://dav.example.com/dav/LitBoard", &remote_ws, &[("stale.pdf", b"old")]);
    state.set_webdav_transport(Box::new(server));

    let wait = std::time::Duration::from_secs(3);
    // 测试登录 + 查看云端（后台非阻塞执行后回传）
    state.dispatch(UiAction::Settings(SettingsAction::TestWebDav));
    state.wait_for_background_jobs(wait);
    assert!(state.view.settings.webdav_test_status.contains("登录成功"));
    state.dispatch(UiAction::Settings(SettingsAction::InspectRemote));
    state.wait_for_background_jobs(wait);
    assert!(state.view.settings.remote_status.contains("1 篇文献"));

    // 对比本机与云端 -> 发现 title 冲突 -> 导出 JSON -> 选择采用云端 -> 应用同步
    state.dispatch(UiAction::Settings(SettingsAction::PrepareRemoteMerge));
    state.wait_for_background_jobs(wait);
    assert!(state.view.sync_dialogs.remote_plan_open);
    assert!(!state.view.sync_dialogs.conflicts.is_empty());
    let fx_exp = state.dispatch(UiAction::Settings(SettingsAction::ExportConflictsJson));
    assert!(fx_exp.clipboard.is_some());
    state.dispatch(UiAction::Settings(SettingsAction::ResolveAllUnresolved { use_local: false }));
    state.dispatch(UiAction::Settings(SettingsAction::ApplyRemotePlan));
    state.wait_for_background_jobs(wait);
    assert!(!state.view.sync_dialogs.remote_plan_open);
    assert_eq!(state.view.visible_papers[0].title, "Remote Version Title");

    // 以本机为准整理云端：未勾选确认前被拦阻，勾选后执行归档
    remote_ws.papers[0].title = "Remote Version Title".into();
    state.dispatch(UiAction::Settings(SettingsAction::PrepareRemoteMirror));
    state.wait_for_background_jobs(wait);
    assert_eq!(state.view.sync_dialogs.mode, SyncDialogMode::Mirror);
    assert_eq!(state.view.sync_dialogs.mirror_extras, vec!["stale.pdf".to_owned()]);
    state.dispatch(UiAction::Settings(SettingsAction::ApplyRemotePlan));
    state.wait_for_background_jobs(wait);
    assert!(state.view.sync_dialogs.plan_status.contains("整理失败"));
    state.view.sync_dialogs.mirror_confirm = true;
    state.view.sync_dialogs.mirror_cleanup = true;
    state.dispatch(UiAction::Settings(SettingsAction::ApplyRemotePlan));
    state.wait_for_background_jobs(wait);
    assert!(!state.view.sync_dialogs.remote_plan_open);
    assert!(state.view.settings.remote_status.contains("归档多余附件 1"));
    drop(state);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn offscreen_settings_tabs_and_sync_dialog_render_and_escape_cleanly() {
    let out_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/settings-screenshots");
    for (name, tab) in [
        ("settings-storage.png", SettingsTab::Storage),
        ("settings-cloud.png", SettingsTab::Cloud),
        ("settings-integrations.png", SettingsTab::Integrations),
        ("settings-prefs.png", SettingsTab::Prefs),
    ] {
        render_app_png(&out_dir.join(name), |app| {
            app.state.dispatch(UiAction::OpenSettings);
            app.state.view.settings.active_tab = tab;
        });
    }
    render_app_png(&out_dir.join("sync-conflict-dialog.png"), |app| {
        app.state.view.sync_dialogs.remote_plan_open = true;
        app.state.view.sync_dialogs.mode = SyncDialogMode::Merge;
        app.state.view.sync_dialogs.title = "本机与云端同步对照".into();
        app.state.view.sync_dialogs.summary = "共比对 12 条实体，发现 2 项字段冲突。".into();
        app.state.view.sync_dialogs.conflicts = vec![
            SyncConflictItemView {
                conflict_id: "papers:p_1:title".into(), collection: "papers".into(), entity_id: "p_1".into(),
                field: "title".into(), local_preview: "Attention Is All You Need (Local)".into(),
                remote_preview: "Attention Is All You Need (Cloud)".into(), choice_local: Some(true),
            },
            SyncConflictItemView {
                conflict_id: "papers:p_2:notes".into(), collection: "papers".into(), entity_id: "p_2".into(),
                field: "notes".into(), local_preview: "本机实验记录：收敛速度提升 15%".into(),
                remote_preview: "云端实验记录：补充消融实验结论".into(), choice_local: None,
            },
        ];
    });
    // 验证 Escape 键在快速切换设置与同步对照弹窗时零 ID 漂移
    install_translations();
    let mut target = Offscreen::new(1280.0, 820.0, 1.0).expect("offscreen");
    let mut ctx = Context::new(litboard_light_theme());
    let mut app = LitBoardApp::with_synthetic_count(12);
    for _ in 0..5 {
        app.state.dispatch(UiAction::OpenSettings);
        ctx.frame(&mut target, &mut app);
        ctx.frame(&mut target, &mut app);
        ctx.input.push_key(Key::Escape);
        ctx.frame(&mut target, &mut app);
        ctx.frame(&mut target, &mut app);
        assert!(!app.state.view.settings_open);
    }
}

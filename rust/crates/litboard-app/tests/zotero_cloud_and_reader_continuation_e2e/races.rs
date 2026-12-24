//! Zotero 云迁移与本地编辑并发时的持久化保护。

use super::*;

/// 验证Zotero云迁移不会覆盖同时发生的本地编辑。
#[test]
fn cloud_migration_does_not_replace_concurrent_local_edit() {
    let root = temp_dir("zotero_cloud_race");
    let (cfg, lib, zdir) = (root.join("cfg"), root.join("lib"), root.join("zotero"));
    let pdf = build_sample_pdf("Cloud", &[SamplePageSpec::new(595.0, 842.0, &["Concurrent migration"])], &[]);
    let routes = HashMap::from([
        ("/dav/zotero/ZKEY1234.zip".into(), build_pdf_zip("first.pdf", &pdf)),
        ("/dav/zotero/ZSQL5678.zip".into(), build_pdf_zip("second.pdf", &pdf)),
    ]);
    let (base_url, _) = spawn_zotero_webdav_server(routes, 3);
    seed_zotero_cloud_library(&cfg, &lib, &zdir);
    let mut state = AppState::open_library(&cfg, &lib).unwrap();
    state.view.settings.webdav_url = base_url;
    state.view.settings.webdav_user = "mock".into();
    state.view.settings.webdav_password_draft = "offline".into();
    state.view.settings.zotero_webdav_folder = "zotero".into();
    state.view.settings.zotero_dir = zdir.to_string_lossy().into_owned();
    state.dispatch(UiAction::Settings(SettingsAction::SaveNow));
    state.dispatch(UiAction::Settings(SettingsAction::MigrateZoteroCloud));
    state.dispatch(UiAction::SubmitPasteBibtex("@article{race,title={Concurrent Local Paper},year={2026}}".into()));
    let msg = state.wait_for_zotero_cloud_job(Duration::from_secs(5)).unwrap();
    assert!(msg.contains("本地文献库已修改"), "{msg}");
    assert_uncommitted_report(&state);
    drop(state);
    let reopened = AppState::open_library(&cfg, &lib).unwrap();
    assert!(reopened.view.visible_papers.iter().any(|p| p.title == "Concurrent Local Paper"));
    let paper = reopened.view.visible_papers.iter().find(|p| p.id.as_str() == "p_z1").unwrap();
    assert!(paper.attachments[0].path.is_empty());
    drop(reopened);
    std::fs::remove_dir_all(root).unwrap();
}

/// 核对迁移提交失败报告不计下载成功且标记未提交附件。
fn assert_uncommitted_report(state: &AppState) {
    let report = state.view.settings.zotero_report.as_ref().unwrap();
    assert_eq!(report.status, "failed");
    assert_eq!(report.counts.iter().find(|(k, _)| k == "downloaded").unwrap().1, 0);
    assert_eq!(report.rows.iter().filter(|r| !r.key.is_empty() && r.category == "not_committed").count(), 2);
    assert!(!report.rows.iter().any(|r| r.category == "restored"));
}

/// 验证云迁移报告区分已恢复、缺失和损坏压缩包。
#[test]
fn cloud_report_distinguishes_restored_missing_and_corrupt_zip() {
    let root = temp_dir("zotero_cloud_report");
    let (cfg, lib, zdir) = (root.join("cfg"), root.join("lib"), root.join("zotero"));
    let pdf = build_sample_pdf("Recovered", &[SamplePageSpec::new(595.0, 842.0, &["Recovered PDF report"])], &[]);
    let routes = HashMap::from([
        ("/dav/zotero/ZKEY1234.zip".into(), build_pdf_zip("first.pdf", &pdf)),
        ("/dav/zotero/ZSQL5678.zip".into(), b"invalid zip".to_vec()),
    ]);
    let (base_url, _) = spawn_zotero_webdav_server(routes, 3);
    seed_zotero_cloud_library(&cfg, &lib, &zdir);
    let mut state = AppState::open_library(&cfg, &lib).unwrap();
    state.view.settings.webdav_url = base_url;
    state.view.settings.webdav_user = "mock".into();
    state.view.settings.webdav_password_draft = "offline".into();
    state.view.settings.zotero_webdav_folder = "zotero".into();
    state.view.settings.zotero_dir = zdir.to_string_lossy().into_owned();
    state.dispatch(UiAction::Settings(SettingsAction::SaveNow));
    state.dispatch(UiAction::Settings(SettingsAction::MigrateZoteroCloud));
    let msg = state.wait_for_zotero_cloud_job(Duration::from_secs(5)).unwrap();
    assert!(msg.contains("成功恢复 1 份 PDF") && msg.contains("失败 1 份"), "{msg}");
    assert_cloud_report(&state);
    drop(state);
    std::fs::remove_dir_all(root).unwrap();
}

/// 核对部分成功云迁移报告中的恢复、缺失和解压错误。
fn assert_cloud_report(state: &AppState) {
    let report = state.view.settings.zotero_report.as_ref().unwrap();
    assert_eq!(report.status, "partial");
    assert!(report.rows.iter().any(|r| r.category == "restored" && r.detail.contains("提交本机库")));
    assert!(report.rows.iter().any(|r| r.category == "missing" && r.key == "MISS9999" && r.detail.contains("404")));
    assert!(report.rows.iter().any(|r| r.category == "failed" && r.detail.contains("ZIP")));
}

/// 模拟旧库坏题录和缺失的第二份PDF。
fn seed_multi_cloud(cfg: &Path, lib: &Path, zdir: &Path, primary: &Path) {
    seed_zotero_cloud_library(cfg, lib, zdir);
    let db = rusqlite::Connection::open(zdir.join("zotero.sqlite")).unwrap();
    db.execute_batch("INSERT INTO items VALUES(99,1,'BROKEN01'); INSERT INTO itemDataValues VALUES(99,X'FF'); INSERT INTO itemData VALUES(99,1,99);").unwrap();
    let mut svc = WorkspaceService::open(cfg, lib).unwrap();
    let mut paper = svc.workspace().papers.iter().find(|p| p.id.as_str() == "p_z1").unwrap().clone();
    paper.zotero_attachment_key = "ZKEY1234".into();
    paper.attachments[0].path = primary.to_string_lossy().into_owned();
    let mut other = paper.attachments[0].clone();
    other.id = AttachmentId::new("second_att").unwrap();
    other.path.clear(); other.zotero_key = Some("SECOND01".into());
    paper.attachments.push(other);
    svc.upsert_paper(paper);
    svc.save_incremental().unwrap();
}

/// 云迁移保留本地主PDF并恢复其他附件及可读旧文献。
#[test]
fn cloud_recovers_secondary_pdf_and_scans_past_bad_record() {
    let root = tempfile::tempdir().unwrap();
    let (cfg, lib, zdir) = (root.path().join("cfg"), root.path().join("lib"), root.path().join("zotero"));
    let primary = root.path().join("primary.pdf");
    std::fs::write(&primary, b"existing primary").unwrap();
    seed_multi_cloud(&cfg, &lib, &zdir, &primary);
    let pdf = build_sample_pdf("Cloud secondary", &[SamplePageSpec::new(595.,842., &["Cloud secondary test token"])], &[]);
    let routes = HashMap::from([( "/dav/zotero/SECOND01.zip".into(), build_pdf_zip("second.pdf", &pdf)),
        ("/dav/zotero/ZSQL5678.zip".into(), build_pdf_zip("legacy.pdf", &pdf))]);
    let (base_url, seen) = spawn_zotero_webdav_server(routes, 3);
    let mut app = AppState::open_library(&cfg, &lib).unwrap();
    app.view.settings.webdav_url = base_url;
    app.view.settings.webdav_user = "mock".into();
    app.view.settings.webdav_password_draft = "offline".into();
    app.view.settings.zotero_dir = zdir.to_string_lossy().into_owned();
    app.dispatch(UiAction::Settings(SettingsAction::MigrateZoteroCloud));
    let message = app.wait_for_zotero_cloud_job(Duration::from_secs(5)).unwrap();
    assert!(message.contains("成功恢复 2 份 PDF"), "{message}");
    drop(app);
    let svc = WorkspaceService::open(&cfg, &lib).unwrap();
    let paper = svc.workspace().papers.iter().find(|p| p.id.as_str() == "p_z1").unwrap();
    assert_eq!(std::fs::read(&paper.attachments[0].path).unwrap(), b"existing primary");
    assert_eq!(std::fs::read(&paper.attachments[1].path).unwrap(), pdf);
    assert!(seen.lock().unwrap().iter().all(|request| !request.contains("ZKEY1234.zip")));
}

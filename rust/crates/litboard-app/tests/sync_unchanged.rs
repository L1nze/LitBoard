//! 用拒绝整表重写的 SQLite 触发器检测无变化同步，验证外部编辑仍受保护。

#[allow(dead_code)]
mod common;
use common::MockWebDavServer;
use litboard_app::AppState;
use litboard_model::WorkspaceSnapshot;
use litboard_ui::{SettingsAction, UiAction};
use std::time::Duration;

/// 在临时库中注入持久的 WebDAV 模拟服务。
fn device(root: &std::path::Path) -> AppState {
    let mut app = AppState::open_library(&root.join("cfg"), &root.join("lib")).unwrap();
    app.view.settings.webdav_url = "https://dav.example.com/dav/".into();
    app.view.settings.webdav_user = "test".into();
    app.view.settings.webdav_password_draft = "offline".into();
    app.view.settings.webdav_folder = "LitBoard".into();
    let data = serde_json::json!({"papers":[{"id":"remote","title":"Remote study","updatedAt":1234}]});
    let remote: WorkspaceSnapshot = litboard_model::normalize_workspace(serde_json::from_value(data).unwrap());
    app.set_webdav_transport(Box::new(MockWebDavServer::with_remote("https://dav.example.com/dav/LitBoard", &remote, &[])));
    app
}

/// 执行一次双向同步并等待桌面处理结果。
fn sync(app: &mut AppState) {
    app.dispatch(UiAction::Settings(SettingsAction::RunSyncNow));
    app.wait_for_background_jobs(Duration::from_secs(10));
}

/// 无变化时不重写文献，另一连接先改库时拒绝沿用旧快照。
#[test]
fn no_op_sync_preserves_sqlite_and_rejects_stale_memory() {
    let temp = tempfile::tempdir().unwrap();
    let mut app = device(temp.path());
    sync(&mut app);
    assert_eq!(app.view.visible_papers.len(), 1);
    let db = rusqlite::Connection::open(temp.path().join("lib/litboard.sqlite")).unwrap();
    db.execute_batch("CREATE TRIGGER no_rewrite BEFORE DELETE ON papers BEGIN
        SELECT RAISE(ABORT,'unexpected rewrite'); END;").unwrap();
    sync(&mut app);
    assert!(app.view.sync_status.contains("云同步完成"), "{}", app.view.sync_status);
    db.execute_batch("UPDATE papers SET data=json_set(data,'$.title','Externally edited')").unwrap();
    sync(&mut app);
    assert!(!app.view.sync_status.contains("云同步完成"));
    drop(app);
    let fresh = device(temp.path());
    assert_eq!(fresh.view.visible_papers[0].title, "Externally edited");
}

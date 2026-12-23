//! 通过桌面应用的真实回环桥验证扩展收藏、重复归档和 SQLite 重开。
#![forbid(unsafe_code)]

use litboard_app::AppState;
use litboard_ui::UiAction;
use serde_json::{Value, json};

/// 用扩展的请求头向临时端口保存文献。
fn save(state: &mut AppState, port: u16, item: &Value) -> Value {
    let response = ureq::post(&format!("http://127.0.0.1:{port}/save"))
        .set("Origin", "chrome-extension://abcdefghijklmnop")
        .set("X-LitBoard-Token", state.bridge_manager_mut().token())
        .send_json(item).expect("extension POST /save");
    assert_eq!(response.status(), 200);
    let result: Value = response.into_json().unwrap();
    assert_eq!(result["ok"], true);
    result
}

/// 创建真实目录并取回应用生成的 ID。
fn folder(state: &mut AppState, name: &str) -> String {
    state.dispatch(UiAction::CreateFolder { name: name.into(), parent_id: String::new() });
    state.view.folders.iter().find(|f| f.name == name).unwrap().id.clone()
}

/// 复用实际网页提取和弹窗附加的字段类型。
fn metadata(folder: &str) -> Value {
    json!({
        "doi":"10.1234/check", "title":"Bridge fixture", "year":"2025",
        "authors":["Lin, Ze"], "tags":["AI","阅读"], "folderId":folder,
        "url":"https://example.org/article", "pdfUrl":"https://example.org/a.pdf",
        "detailPage":true, "venue":"Nature", "volume":"3", "issue":"2",
        "issn":"", "abstract":"Sample", "abstractFromArticle":true,
        "attachments":[{"url":"https://example.org/supp.pdf","kind":"pdf"}]
    })
}

/// 重新归档仅追加目录，保留旧字段并拒绝重复。
#[test]
fn duplicate_doi_merges_folders_and_keeps_year_after_reopen() {
    let tmp = tempfile::tempdir().unwrap();
    let mut app = AppState::open_library(tmp.path(), tmp.path()).unwrap();
    let first = folder(&mut app, "First");
    let second = folder(&mut app, "Second");
    let port = app.bridge_manager_mut().start_on_port(0).unwrap();
    let saved = save(&mut app, port, &metadata(&first));
    assert_eq!(saved["duplicated"], false);
    let again = json!({"doi":"https://doi.org/10.1234/CHECK","folderId":second,"year":""});
    for _ in 0..2 {
        let reply = save(&mut app, port, &again);
        assert_eq!(reply["id"], saved["id"]);
        assert_eq!(reply["duplicated"], true);
        app.poll_background_integrations();
    }
    app.bridge_manager_mut().stop();
    drop(app);
    let reopened = AppState::open_library(tmp.path(), tmp.path()).unwrap();
    assert_eq!(reopened.view.visible_papers.len(), 1);
    let paper = &reopened.view.visible_papers[0];
    assert_eq!(paper.year, Some(2025));
    assert_eq!(paper.title, "Bridge fixture");
    assert_eq!(paper.folder_ids, [first, second]);
    assert_eq!(paper.tags.len(), 2);
}

/// 年份各形态分别新建，避免查重掩盖解析错误。
#[test]
fn extension_year_forms_round_trip_over_http() {
    let tmp = tempfile::tempdir().unwrap();
    let mut app = AppState::open_library(tmp.path(), tmp.path()).unwrap();
    let port = app.bridge_manager_mut().start_on_port(0).unwrap();
    for (i, (year, expected)) in [
        (Some(json!("2025")), Some(2025)), (Some(json!("")), None),
        (Some(Value::Null), None), (None, None), (Some(json!(2025)), Some(2025)),
        (Some(json!("2025-03-01")), Some(2025)), (Some(json!("unknown")), None),
    ].into_iter().enumerate() {
        let title = format!("Sample {i}");
        let mut item = json!({"title": title, "doi": format!("10.1234/check{i}")});
        if let Some(value) = year { item["year"] = value; }
        assert_eq!(save(&mut app, port, &item)["duplicated"], false);
        app.poll_background_integrations();
        let paper = app.view.visible_papers.iter().find(|p| p.title == title).unwrap();
        assert_eq!(paper.year, expected);
    }
}

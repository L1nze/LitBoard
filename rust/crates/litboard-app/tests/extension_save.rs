//! 通过桌面应用的真实回环桥验证扩展收藏、重复归档和 SQLite 重开。
#![forbid(unsafe_code)]

#[path = "extension_save/background.rs"]
mod background;

use litboard_app::AppState;
use litboard_library::WorkspaceService;
use litboard_model::PaperSnapshot;
use litboard_types::PaperId;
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

/// 重复归档保留已保存年份与多目录。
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

/// 精确 DOI 补缺，同名异 DOI 独立落库。
#[test]
fn bridge_fills_missing_fields_for_exact_doi_only() {
    let tmp = tempfile::tempdir().unwrap();
    let mut app = AppState::open_library(tmp.path(), tmp.path()).unwrap();
    let first = folder(&mut app, "First");
    let second = folder(&mut app, "Second");
    let port = app.bridge_manager_mut().start_on_port(0).unwrap();
    let title = "Same title across two DOI records";
    let initial = json!({"title":title,"doi":"10.1234/bridge-a","folderId":first,"volume":"8"});
    let id = save(&mut app, port, &initial)["id"].clone();
    let later = json!({"title":"Bad title","doi":"https://doi.org/10.1234/BRIDGE-A","year":"2024",
        "venue":"Journal QA","abstract":"Supplementary abstract","authors":["Reader A"],
        "folderId":second,"volume":"20","pages":"2-4"});
    assert_eq!(save(&mut app, port, &later)["id"], id);
    let other = json!({"title":title,"doi":"10.1234/bridge-b","folderId":"missing-folder"});
    let saved = save(&mut app, port, &other);
    assert_ne!(saved["id"], id);
    assert_eq!(saved["duplicated"], false);
    app.poll_background_integrations();
    drop(app);
    let reopened = WorkspaceService::open(tmp.path(), tmp.path()).unwrap();
    let papers = &reopened.workspace().papers;
    assert_eq!(papers.len(), 2);
    let complete = papers.iter().find(|p| p.id.as_str() == id.as_str().unwrap()).unwrap();
    assert_eq!(complete.title, title);
    assert_completed_bookmark(complete, first, second);
    assert!(papers.iter().find(|p| p.doi == "10.1234/bridge-b").unwrap().folder_ids.is_empty());
}

/// 核对补齐字段与原先的卷和目录。
fn assert_completed_bookmark(paper: &PaperSnapshot, first: String, second: String) {
    assert_eq!(paper.year, Some(2024));
    assert_eq!(paper.venue, "Journal QA");
    assert_eq!(paper.abstract_text, "Supplementary abstract");
    assert_eq!(paper.authors, ["A, Reader"]);
    assert_eq!(paper.pages, "2-4");
    assert_eq!(paper.volume, "8");
    assert_eq!(paper.folder_ids, [first, second]);
}

/// 知网重抓修复已知刊名尾缀，正式摘要移除预览标记。
#[test]
fn cnki_and_preview_round_trip_over_loopback() {
    let tmp = tempfile::tempdir().unwrap();
    let mut app = AppState::open_library(tmp.path(), tmp.path()).unwrap();
    let port = app.bridge_manager_mut().start_on_port(0).unwrap();
    for (i, bad_venue) in ["甲期刊第", "甲期刊 · 查看该刊数据库收录来源 数据库"].into_iter().enumerate() {
        let doi = format!("10.1234/cnki-{i}");
        let item = json!({"title":"题录", "doi":doi, "venue":bad_venue, "abstract":"页面预览",
            "sourceMeta":{"abstractPreview":"页面预览", "unknown":"ignored"}, "translatorError":"no-meta",
            "oaUrl":"https://paper.invalid/oa"});
        let id = save(&mut app, port, &item)["id"].as_str().unwrap().to_owned();
        app.poll_background_integrations();
        let before = stored_bookmark(tmp.path(), &id);
        assert_eq!(before.source_meta.get("abstractPreview"), Some(&json!("页面预览")));
        assert_eq!(before.source_meta.len(), 1);
        let old_oa = "https://paper.invalid/oa";
        assert_eq!(before.oa_url, old_oa);
        let updated = json!({"doi":doi,"abstract":"来自文章的完整摘要。","abstractFromArticle":true,
            "venue":"甲期刊","sourceType":"translator:cnki","translatorError":"parse-failed"});
        assert_eq!(save(&mut app, port, &updated)["id"], id);
        app.poll_background_integrations();
        let after = stored_bookmark(tmp.path(), &id);
        assert_eq!(after.venue, "甲期刊");
        assert_eq!(after.abstract_text, "来自文章的完整摘要。");
        assert!(!after.source_meta.contains_key("abstractPreview"));
        assert_eq!(after.bibtex_extra["translatorError"], "no-meta");
    }
}

/// 队列里的扩展请求保留提交前已完成的用户编辑。
#[test]
fn bridge_backfill_keeps_current_user_edits() {
    let tmp = tempfile::tempdir().unwrap();
    let mut app = AppState::open_library(tmp.path(), tmp.path()).unwrap();
    let port = app.bridge_manager_mut().start_on_port(0).unwrap();
    let doi = "10.1234/edited";
    let item = json!({"title":"Page title","doi":doi,"abstract":"Page preview", "venue":"甲期刊第",
        "sourceMeta":{"abstractPreview":"Page preview"}});
    let id = save(&mut app, port, &item)["id"].as_str().unwrap().to_owned();
    app.poll_background_integrations();
    let repeat = json!({"doi":doi,"abstract":"Full text from page.","abstractFromArticle":true,
        "sourceMeta":{"abstractPreview":"Page preview"},"venue":"甲期刊","sourceType":"translator:cnki","year":2024});
    assert_eq!(save(&mut app, port, &repeat)["id"], id);
    app.dispatch(UiAction::SelectPaper(Some(PaperId::new(&id).unwrap())));
    app.view.begin_inline_edit();
    let mut draft = app.view.edit_draft.clone();
    draft.venue = "用户刊名".into();
    draft.abstract_text = "用户摘要".into();
    app.dispatch(UiAction::SavePaperEdits(draft));
    app.poll_background_integrations();
    let paper = stored_bookmark(tmp.path(), &id);
    assert_eq!(paper.venue, "用户刊名");
    assert_eq!(paper.abstract_text, "用户摘要");
    assert_ne!(paper.source_meta.get("abstractPreview"), Some(&json!(paper.abstract_text)));
    assert_eq!(paper.year, Some(2024));
}

/// 从 SQLite 重读文献快照，检查真实提交结果。
fn stored_bookmark(path: &std::path::Path, id: &str) -> PaperSnapshot {
    let service = WorkspaceService::open(path, path).unwrap();
    service.workspace().papers.iter().find(|p| p.id.as_str() == id).unwrap().clone()
}

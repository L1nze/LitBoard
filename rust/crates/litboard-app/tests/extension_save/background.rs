//! 离线模拟浏览器收藏发出后的编辑和 DOI 补全回执。

use super::{save, stored_bookmark};
use litboard_app::{AppState, live_enrich::EnrichHttpClient};
use litboard_types::PaperId;
use litboard_ui::UiAction;
use serde_json::json;
use std::path::Path;
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

const DOI: &str = "10.1234/preview-async";
const PREVIEW: &str = "The shared abstract prefix as shown on the page.";
const FULL: &str = "The shared abstract prefix continues with complete findings.";
const TIMEOUT: Duration = Duration::from_secs(5);

struct GatedLookup {
    started: mpsc::SyncSender<()>,
    release: Mutex<mpsc::Receiver<()>>,
}

impl EnrichHttpClient for GatedLookup {
    /// 仅返回挂起的合成 Crossref 回执。
    fn get_text(&self, url: &str, headers: &[(&str, &str)]) -> Result<(u16, String), String> {
        assert!(headers.is_empty());
        assert!(url.starts_with("https://api.crossref.org/works/"));
        self.started.send(()).unwrap();
        self.release.lock().unwrap().recv_timeout(TIMEOUT).unwrap();
        Ok((200, json!({"message":{"DOI":DOI,"title":["Registry fixture"],"abstract":FULL,
            "issued":{"date-parts":[[2024]]},"is-referenced-by-count":0}}).to_string()))
    }

    /// 桩禁止上传。
    fn post_text(&self, _: &str, _: &[(&str, &str)], _: &[u8]) -> Result<(u16, String), String> {
        panic!("unexpected POST")
    }
}

/// 保留原预览、同前缀编辑及清空三种场景。
#[test]
fn background_retains_user_edits_and_completes_still_current_preview() {
    for edit in [None, Some("The shared abstract prefix…"), Some("")] {
        check_completion(edit);
    }
}

/// 让用户编辑发生在发出请求和收到回执之间。
fn check_completion(edit: Option<&str>) {
    let root = tempfile::tempdir().unwrap();
    let (mut app, id, port) = prepare(root.path());
    let (started, wait_for_lookup) = mpsc::sync_channel(1);
    let (release, allow_reply) = mpsc::sync_channel(1);
    app.set_enrich_client(Arc::new(GatedLookup { started, release: Mutex::new(allow_reply) }));
    app.enable_pdf_import_enrichment();
    let repeat = save(&mut app, port, &json!({"doi":DOI}));
    assert_eq!(repeat["enrichPending"], true);
    app.poll_background_integrations();
    wait_for_lookup.recv_timeout(TIMEOUT).unwrap();
    if let Some(abstract_text) = edit { edit_abstract(&mut app, &id, abstract_text); }
    release.send(()).unwrap();
    wait_for_year(&mut app);
    let paper = stored_bookmark(root.path(), &id);
    assert_eq!(paper.abstract_text, edit.unwrap_or(FULL));
    assert_eq!(paper.citation_source, "Crossref");
    if edit.is_none() { assert!(!paper.source_meta.contains_key("abstractPreview")); }
    assert_ne!(paper.source_meta.get("abstractPreview"), Some(&json!(paper.abstract_text)));
}

/// 预存本地 PDF，后台只会做题录补全。
fn prepare(path: &Path) -> (AppState, String, u16) {
    let mut app = AppState::open_library(path, path).unwrap();
    let port = app.bridge_manager_mut().start_on_port(0).unwrap();
    let first = save(&mut app, port, &json!({"title":"Page title","doi":DOI,"abstract":PREVIEW,
        "sourceMeta":{"abstractPreview":PREVIEW}}));
    let id = first["id"].as_str().unwrap().to_owned();
    app.poll_background_integrations();
    let token = app.bridge_manager_mut().token().to_owned();
    let url = format!("http://127.0.0.1:{port}/attach-pdf?paperId={id}&fileName=local.pdf");
    let bytes = litboard_pdf_sys::build_sample_pdf("Local", &[], &[]);
    ureq::post(&url).timeout(TIMEOUT).set("Content-Type", "application/pdf")
        .set("X-LitBoard-Token", &token).send_bytes(&bytes).unwrap();
    app.poll_background_integrations();
    assert!(app.view.visible_papers[0].has_local_pdf);
    (app, id, port)
}

/// 通过正常桌面入口提交摘要编辑。
fn edit_abstract(app: &mut AppState, id: &str, value: &str) {
    app.dispatch(UiAction::SelectPaper(Some(PaperId::new(id).unwrap())));
    app.view.begin_inline_edit();
    let mut draft = app.view.edit_draft.clone();
    draft.abstract_text = value.into();
    app.dispatch(UiAction::SavePaperEdits(draft));
}

/// 以同一回执的新年份确认已完成提交。
fn wait_for_year(app: &mut AppState) {
    let end = Instant::now() + TIMEOUT;
    while app.view.visible_papers[0].year != Some(2024) {
        assert!(Instant::now() < end);
        app.poll_background_integrations();
        std::thread::sleep(Duration::from_millis(5));
    }
}

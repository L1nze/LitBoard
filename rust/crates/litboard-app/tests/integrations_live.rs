//! 外部集成真实端到端测试：127.0.0.1 扩展桥持久化、Word 协议往返、可中断批量补全、引文图 HTML 导出与弹窗离屏截图。

#![forbid(unsafe_code)]

use cpui::{Context, Offscreen};
use litboard_app::live_enrich::{EnrichHttpClient, JournalRankConfig, query_journal_rank_with_cooldown};
use litboard_app::live_word::{MockWordTransport, WordDocInfo};
use litboard_app::{AppState, LitBoardApp};
use litboard_integrations::JournalRankProvider;
use litboard_ui::{IntegrationAction, UiAction, WordStyleOption, install_translations, litboard_light_theme};
use png::{BitDepth, ColorType, Encoder};
use std::fs::{self, File};
use std::io::BufWriter;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// 构造隔离临时测试目录。
fn temp_dir(tag: &str) -> PathBuf {
    let ns = SystemTime::now().duration_since(UNIX_EPOCH).expect("time").as_nanos();
    let dir = std::env::temp_dir().join(format!("litboard-e2e-{tag}-{ns}"));
    fs::create_dir_all(&dir).expect("mkdir");
    dir
}

/// ① 验证真实 `127.0.0.1` 浏览器扩展 HTTP POST 入库 + 挂 PDF 并持久化到 SQLite。
#[test]
fn live_bridge_http_post_persists_paper_and_pdf_to_sqlite() {
    let dir = temp_dir("bridge");
    let mut state = AppState::open_library(&dir, &dir).expect("open");
    let port = state.bridge_manager_mut().start_on_port(0).expect("start bridge");
    let token = state.bridge_manager_mut().token().to_owned();
    assert!(token.len() >= 32, "token should be high-entropy");

    let agent = ureq::Agent::new();
    let unauth = agent.post(&format!("http://127.0.0.1:{port}/save")).send_string("{}");
    assert!(matches!(unauth, Err(ureq::Error::Status(401, _))));

    let save_body = r#"{"title":"Bridge Live Paper","authors":["Lin, Ze"],"year":2025,"venue":"Nature","doi":"10.1038/live-bridge"}"#;
    let resp = agent
        .post(&format!("http://127.0.0.1:{port}/save"))
        .set("X-LitBoard-Token", &token)
        .set("Content-Type", "application/json")
        .send_string(save_body)
        .expect("POST /save");
    let val: serde_json::Value = serde_json::from_str(&resp.into_string().unwrap()).unwrap();
    let pid = val["id"].as_str().expect("paper id").to_owned();
    assert_eq!(val["duplicated"], false);

    let pdf_resp = agent
        .post(&format!("http://127.0.0.1:{port}/attach-pdf?paperId={pid}&fileName=live.pdf"))
        .set("Authorization", &format!("Bearer {token}"))
        .set("Content-Type", "application/pdf")
        .send_bytes(b"%PDF-1.7\n1 0 obj<<>>endobj\n%%EOF")
        .expect("POST /attach-pdf");
    assert!(pdf_resp.into_string().unwrap().contains("\"attached\":true"));

    let toasts = state.poll_background_integrations();
    assert!(toasts.iter().any(|t| t.contains("Bridge Live Paper")));
    assert_eq!(state.view.visible_papers.len(), 1);
    assert!(state.view.visible_papers[0].has_local_pdf);
    state.bridge_manager_mut().stop();
    drop(state);

    let reopened = AppState::open_library(&dir, &dir).expect("reopen");
    assert_eq!(reopened.view.visible_papers.len(), 1);
    assert_eq!(reopened.view.visible_papers[0].title, "Bridge Live Paper");
    assert!(reopened.view.visible_papers[0].has_local_pdf);
    let _ = fs::remove_dir_all(&dir);
}

/// ② 验证 Word 写作协议往返：检测文档、只读拒绝、插入引文、刷新参考文献、Zotero 转换与解除关联。
#[test]
fn live_word_protocol_roundtrip_and_readonly_protection() {
    let dir = temp_dir("word");
    let mut state = AppState::open_library(&dir, &dir).expect("open");
    state.dispatch(UiAction::SubmitPasteBibtex(
        r#"@article{smith2025, title={Rust Citation Engine}, author={Smith, Alice}, year={2025}, journal={Science}, doi={10.1126/sci.1}}"#.into(),
    ));
    let mock = MockWordTransport {
        docs: vec![
            WordDocInfo { id: "ro.docx".into(), name: "ro.docx".into(), read_only: true },
            WordDocInfo { id: "thesis.docx".into(), name: "thesis.docx".into(), read_only: false },
        ],
        ..Default::default()
    };
    state.set_word_transport(Box::new(mock));
    state.dispatch(UiAction::Integration(IntegrationAction::DetectWordDocs));
    assert_eq!(state.view.integrations.word.docs.len(), 2);

    state.dispatch(UiAction::Integration(IntegrationAction::SelectWordDoc("ro.docx".into())));
    state.dispatch(UiAction::Integration(IntegrationAction::WordInsertCitation));
    assert!(state.view.integrations.word.is_error);
    assert!(state.view.integrations.word.status_text.contains("只读"));

    state.dispatch(UiAction::Integration(IntegrationAction::SelectWordDoc("thesis.docx".into())));
    state.dispatch(UiAction::Integration(IntegrationAction::SelectWordStyle(WordStyleOption::Apa7)));
    state.dispatch(UiAction::Integration(IntegrationAction::WordInsertCitation));
    assert!(!state.view.integrations.word.is_error);
    assert!(state.view.integrations.word.status_text.contains("Smith"));

    state.dispatch(UiAction::Integration(IntegrationAction::WordRefreshCitations));
    assert!(state.view.integrations.word.status_text.contains("更新 1 处引文"));
    state.dispatch(UiAction::Integration(IntegrationAction::WordInsertBibliography));
    assert!(state.view.integrations.word.status_text.contains("共 1 条"));
    state.dispatch(UiAction::Integration(IntegrationAction::WordUnlinkCopy));
    assert!(state.view.integrations.word.status_text.contains("thesis.docx_unlinked.docx"));
    verify_zotero_conversion_roundtrip(&dir);
    let _ = fs::remove_dir_all(&dir);
}

/// 验证 Zotero `ADDIN ZOTERO_ITEM CSL_CITATION` 域转换为 LitBoard 引文域并刷新。
fn verify_zotero_conversion_roundtrip(dir: &Path) {
    let mut state = AppState::open_library(dir, dir).expect("reopen");
    let pid = state.view.visible_papers[0].id.clone();
    state.dispatch(UiAction::SelectPaper(Some(pid)));
    let mut mock = MockWordTransport {
        docs: vec![WordDocInfo { id: "z.docx".into(), name: "z.docx".into(), read_only: false }],
        ..Default::default()
    };
    let zcode = r#" ADDIN ZOTERO_ITEM CSL_CITATION {"citationID":"c1","citationItems":[{"id":"ZK1","uris":["http://zotero.org/users/1/items/ZK1"]}]} "#;
    mock.fields_by_doc.insert("z.docx".into(), vec![(zcode.into(), "(Old)".into())]);
    state.set_word_transport(Box::new(mock));
    state.dispatch(UiAction::Integration(IntegrationAction::DetectWordDocs));
    state.dispatch(UiAction::Integration(IntegrationAction::WordConvertZotero));
    assert!(state.view.integrations.word.status_text.contains("已转换 1 处 Zotero 引文域"));
}

/// 离线模拟学术元数据与期刊分区 HTTP 客户端。
struct MockEnrichClient {
    calls: AtomicUsize,
    delay_ms: u64,
}

impl EnrichHttpClient for MockEnrichClient {
    fn get_text(&self, url: &str, _headers: &[(&str, &str)]) -> Result<(u16, String), String> {
        let idx = self.calls.fetch_add(1, Ordering::SeqCst);
        if self.delay_ms > 0 && idx > 0 {
            thread::sleep(Duration::from_millis(self.delay_ms));
        }
        if url.contains("api.crossref.org/works/10.1000") {
            let body = r#"{"message":{"DOI":"10.1000/test","title":["Enriched DOI Title"],"author":[{"given":"Ada","family":"Lovelace"}],"issued":{"date-parts":[[2024]]},"container-title":["Nature Methods"],"abstract":"<jats:p>Verified abstract text.</jats:p>"}}"#;
            return Ok((200, body.into()));
        }
        if url.contains("api.crossref.org/works?query.title=") {
            let body = format!(r#"{{"message":{{"items":[{{"DOI":"10.1000/batch-{idx}","title":["Batch Enriched {idx}"],"issued":{{"date-parts":[[2025]]}},"container-title":["ICML"],"abstract":"Abstract #{idx}"}}]}}}}"#);
            return Ok((200, body));
        }
        if url.contains("easyscholar.cc") {
            return Ok((200, r#"{"code":200,"data":{"officialRank":{"all":{"sci":"Q1","sciUp":"1区","sciif":"14.2"}}}}"#.into()));
        }
        Ok((404, "{}".into()))
    }

    fn post_text(&self, _url: &str, _headers: &[(&str, &str)], _body: &[u8]) -> Result<(u16, String), String> {
        Ok((404, "{}".into()))
    }
}

/// ③ 验证单篇 DOI 在线检索回填、可中断批量补全保留已补结果、断点续跑与期刊分区 7 天跳过。
#[test]
fn live_enrich_lookup_cancel_resume_and_journal_cooldown() {
    let dir = temp_dir("enrich");
    let mut state = AppState::open_library(&dir, &dir).expect("open");
    let client = Arc::new(MockEnrichClient { calls: AtomicUsize::new(0), delay_ms: 90 });
    state.set_enrich_client(client.clone());

    state.dispatch(UiAction::Integration(IntegrationAction::LookupAddPaperOnline("10.1000/test".into())));
    wait_until(|| { state.poll_background_integrations(); !state.view.integrations.enrich.add_lookup_busy });
    assert_eq!(state.view.add_draft.title, "Enriched DOI Title");
    assert_eq!(state.view.integrations.enrich.add_abstract, "Verified abstract text.");

    for i in 1..=4 {
        state.dispatch(UiAction::SubmitPasteBibtex(format!("@article{{p{i}, title={{Incomplete Paper {i}}}}}")));
    }
    state.dispatch(UiAction::Integration(IntegrationAction::StartBatchEnrich));
    wait_until(|| { state.poll_background_integrations(); state.view.integrations.enrich.updated >= 1 });
    state.dispatch(UiAction::Integration(IntegrationAction::CancelBatchEnrich));
    wait_until(|| { state.poll_background_integrations(); !state.view.integrations.enrich.running });

    let partial_filled = state.view.visible_papers.iter().filter(|p| !p.abstract_text.is_empty()).count();
    assert!((1..4).contains(&partial_filled), "expected partial enrichment kept, got {partial_filled}");

    state.dispatch(UiAction::Integration(IntegrationAction::StartBatchEnrich));
    wait_until(|| { state.poll_background_integrations(); !state.view.integrations.enrich.running });
    let all_filled = state.view.visible_papers.iter().filter(|p| !p.abstract_text.is_empty()).count();
    assert_eq!(all_filled, 4);

    let mut sample = litboard_app::build_synthetic_workspace(1).papers.pop().unwrap();
    sample.venue = "Nature".into();
    sample.journal_rank_checked_at = Some(1_000_000);
    let jcfg = JournalRankConfig { provider: JournalRankProvider::EasyScholar, api_key: "k".into() };
    assert!(query_journal_rank_with_cooldown(client.as_ref(), &sample, &jcfg, 1_500_000).unwrap().is_none());
    let rank = query_journal_rank_with_cooldown(client.as_ref(), &sample, &jcfg, 900_000_000).unwrap();
    assert_eq!(rank.expect("rank").jcr, "Q1");
    let _ = fs::remove_dir_all(&dir);
}

/// ④ 验证引文网络图构建、指标计算、离线自包含 HTML 快照导出与三大集成弹窗 1280×820 截图渲染。
#[test]
fn citation_graph_html_export_and_integration_dialog_screenshots() {
    install_translations();
    let dir = temp_dir("graph");
    let mut app = LitBoardApp::with_synthetic_count(24);
    app.state.dispatch(UiAction::Integration(IntegrationAction::OpenCitationGraph));
    assert!(!app.state.view.integrations.graph.nodes.is_empty());
    assert!(!app.state.view.integrations.graph.edges.is_empty());

    let html_path = dir.join("snapshot.html");
    app.state.dispatch(UiAction::Integration(IntegrationAction::ExportGraphHtmlTo(
        html_path.to_string_lossy().into_owned(),
    )));
    let html = fs::read_to_string(&html_path).expect("read html");
    assert!(html.contains("<svg id=\"svg\""));
    assert!(html.contains("const NODES="));
    assert!(!html.contains("https://cdn"), "HTML snapshot must be offline self-contained");

    let shot_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/integration-screenshots");
    fs::create_dir_all(&shot_dir).expect("shot dir");
    render_shot(&shot_dir.join("dialog-citation-graph.png"), |a| {
        a.state.dispatch(UiAction::Integration(IntegrationAction::OpenCitationGraph));
    });
    render_shot(&shot_dir.join("dialog-word-writing.png"), |a| {
        a.state.set_word_transport(Box::new(MockWordTransport {
            docs: vec![WordDocInfo { id: "paper.docx".into(), name: "Manuscript_2026.docx".into(), read_only: false }],
            ..Default::default()
        }));
        a.state.dispatch(UiAction::Integration(IntegrationAction::OpenWordDialog));
    });
    render_shot(&shot_dir.join("dialog-browser-bridge.png"), |a| {
        let _ = a.state.bridge_manager_mut().start_on_port(0);
        a.state.rebuild_projection();
        a.state.view.bridge_dialog_open = true;
    });
    let _ = fs::remove_dir_all(&dir);
}

fn wait_until(mut cond: impl FnMut() -> bool) {
    for _ in 0..100 {
        if cond() { return; }
        thread::sleep(Duration::from_millis(25));
    }
    panic!("condition timed out");
}

fn render_shot(out: &Path, setup: impl FnOnce(&mut LitBoardApp)) {
    let mut target = Offscreen::new(1280.0, 820.0, 1.0).expect("offscreen");
    let mut ctx = Context::new(litboard_light_theme());
    let mut app = LitBoardApp::with_synthetic_count(24);
    setup(&mut app);
    ctx.frame(&mut target, &mut app);
    thread::sleep(Duration::from_millis(260));
    ctx.frame(&mut target, &mut app);
    thread::sleep(Duration::from_millis(80));
    ctx.frame(&mut target, &mut app);
    let snap = target.snapshot();
    let file = File::create(out).expect("create png");
    let mut enc = Encoder::new(BufWriter::new(file), snap.width, snap.height);
    enc.set_color(ColorType::Rgba);
    enc.set_depth(BitDepth::Eight);
    let mut writer = enc.write_header().expect("header");
    let mut rgba = Vec::with_capacity(snap.pixels.len() * 4);
    for &p in &snap.pixels {
        rgba.extend_from_slice(&[((p >> 16) & 0xff) as u8, ((p >> 8) & 0xff) as u8, (p & 0xff) as u8, ((p >> 24) & 0xff) as u8]);
    }
    writer.write_image_data(&rgba).expect("write png");
}

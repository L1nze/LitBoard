//! 离线核对应用 Word 样式与文档级引文上下文。

use litboard_app::live_word::{LiveWordService, MockWordTransport, WordDocInfo};
use litboard_integrations::{IntegrationError, WordBridgeTransport, WordCommand, WordWireResponse};
use litboard_model::WorkspaceSnapshot;
use litboard_ui::{IntegrationAction, UiAction, WordStyleOption};
use litboard_ui::integration_state::{CslAction, CslTarget};
use serde_json::json;
use std::sync::{Arc, Mutex};

#[path = "citation_styles/preview.rs"]
mod preview;

/// 使用此次验证配置的隔离临时目录。
fn test_dir() -> tempfile::TempDir {
    match std::env::var_os("LITBOARD_CSL_TEST_DIR") {
        Some(path) => tempfile::tempdir_in(path).unwrap(),
        None => tempfile::tempdir().unwrap(),
    }
}

/// 验证 MLA 与 APA 的文内和书目输出不同。
#[test]
fn mla_choice_does_not_render_apa() {
    let ws = workspace();
    let (mut service, shared) = mock_word();
    let (apa, apa_bib) = render(&mut service, &shared, &ws, WordStyleOption::Apa7);
    let (mla, mla_bib) = render(&mut service, &shared, &ws, WordStyleOption::Mla9);
    assert!(apa.contains("Chen, 2024"), "{apa}");
    assert!(mla.contains("(Chen)"), "{mla}");
    assert_ne!(mla_bib, apa_bib);
}

/// 验证 Word 刷新传递页码、前后缀和作者抑制。
#[test]
fn word_refresh_preserves_field_options_and_missing_results() {
    let mut ws = workspace();
    let mut second = ws.papers[0].clone();
    second.id = litboard_types::PaperId::new("second").unwrap();
    second.title = "Second".into();
    ws.papers.push(second);
    let (mut service, shared) = mock_word();
    service.select_style(WordStyleOption::Apa7);
    let fields = vec![
        field(json!([{ "paperId": "source", "locator": "12", "label": "page", "prefix": "see", "suffix": ", quoted", "suppressAuthor": true }]), "outdated"),
        field(json!([{ "paperId": "absent" }, { "paperId": "second" }]), "keep unresolved"),
        field(json!([{ "paperId": "second", "locator": "2", "label": "chapter" }]), "outdated"),
    ];
    shared.lock().unwrap().fields_by_doc.insert("fixture.docx".into(), fields);
    let status = service.refresh_citations(&ws).unwrap();
    assert!(status.contains("更新 2 处引文（跳过 1 处异常）"), "{status}");
    let mock = shared.lock().unwrap();
    let fields = &mock.fields_by_doc["fixture.docx"];
    assert!(fields[0].1.contains("(see 2024b, p. 12, quoted)"), "{}", fields[0].1);
    assert_eq!(fields[1].1, "keep unresolved");
    assert!(fields[2].1.contains("(Chen, 2024a, Chapter 2)"), "{}", fields[2].1);
    assert!(mock.last_bibliography[0].contains("(2024a). Second."));
    assert!(mock.last_bibliography[1].contains("(2024b). Source."));
}

/// 核对文档样式在切换和重开时独立生效。
#[test]
fn word_document_style_reopens_without_overriding_default() {
    let root = test_dir();
    let mut app = open_word(root.path());
    let action = |action| UiAction::Integration(action);
    app.dispatch(action(IntegrationAction::SelectWordStyle(WordStyleOption::Ieee)));
    app.dispatch(action(IntegrationAction::SelectWordDoc("new.docx".into())));
    assert_eq!(app.view.integrations.word.style, WordStyleOption::Gbt7714);
    app.dispatch(action(IntegrationAction::Csl(CslTarget::Citation, CslAction::Select("mla".into()))));
    assert_eq!(app.view.integrations.word.style, WordStyleOption::Mla9);
    drop(app);
    let mut reopened = open_word(root.path());
    assert_eq!(reopened.view.integrations.word.style, WordStyleOption::Ieee);
    assert_eq!(reopened.view.integrations.citation.style_key, WordStyleOption::Mla9.id());
    reopened.dispatch(action(IntegrationAction::SelectWordDoc("new.docx".into())));
    assert_eq!(reopened.view.integrations.word.style, WordStyleOption::Mla9);
}

/// 打开隔离配置并检测两份模拟文档。
fn open_word(root: &std::path::Path) -> litboard_app::AppState {
    let mut app = litboard_app::AppState::open_library(&root.join("cfg"), &root.join("lib")).unwrap();
    let docs = ["fixture.docx", "new.docx"].into_iter().map(|id| WordDocInfo {
        id: id.into(), name: id.into(), read_only: false,
    }).collect();
    app.set_word_transport(Box::new(MockWordTransport { docs, ..Default::default() }));
    app.dispatch(UiAction::Integration(IntegrationAction::DetectWordDocs));
    app
}

/// 编码模拟 Word 中已有的完整或缺失引文域。
fn field(items: serde_json::Value, text: &str) -> (String, String) {
    let payload = json!({ "version": 1, "items": items });
    (format!(" ADDIN LitBoard.Citation.1 \"{payload}\""), text.into())
}

/// 构造与原版样式对照相同的题录。
fn workspace() -> WorkspaceSnapshot {
    serde_json::from_value(json!({ "papers": [{
        "id": "source", "title": "Source", "authors": ["Chen, San"],
        "year": 2024, "venue": "Archive", "language": "en", "entryType": "article",
    }] })).unwrap()
}

struct SharedWord(Arc<Mutex<MockWordTransport>>);

impl WordBridgeTransport for SharedWord {
    /// 记录应用写入的引文与书目。
    fn invoke(&mut self, doc: &str, cmd: WordCommand) -> Result<WordWireResponse, IntegrationError> {
        self.0.lock().unwrap().invoke(doc, cmd)
    }
}

/// 创建已连接的离线文档桩。
fn mock_word() -> (LiveWordService, Arc<Mutex<MockWordTransport>>) {
    let mock = MockWordTransport {
        docs: vec![WordDocInfo { id: "fixture.docx".into(), name: "fixture.docx".into(), read_only: false }],
        ..Default::default()
    };
    let shared = Arc::new(Mutex::new(mock));
    let mut service = LiveWordService::with_transport(Box::new(SharedWord(shared.clone())));
    service.detect_documents().unwrap();
    (service, shared)
}

/// 按指定样式渲染最先出现的引文。
fn render(service: &mut LiveWordService, shared: &Mutex<MockWordTransport>, ws: &WorkspaceSnapshot, style: WordStyleOption) -> (String, Vec<String>) {
    service.select_style(style);
    if shared.lock().unwrap().fields_by_doc.is_empty() {
        service.insert_citations(&ws.papers, ws).unwrap();
    } else {
        service.refresh_citations(ws).unwrap();
    }
    let mock = shared.lock().unwrap();
    (mock.fields_by_doc["fixture.docx"][0].1.clone(), mock.last_bibliography.clone())
}

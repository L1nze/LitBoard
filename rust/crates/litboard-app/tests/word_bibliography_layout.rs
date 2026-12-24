//! 离线捕获 Word 写入并与原版 CSL 书目布局比对。

use litboard_app::live_word::{LiveWordService, MockWordTransport, WordDocInfo};
use litboard_app::live_word_transport::encode_word_payload_json;
use litboard_integrations::{DocumentFieldSnapshot, IntegrationError, WordBridgeTransport, WordCommand, WordWireResponse};
use litboard_model::WorkspaceSnapshot;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

const DOC: &str = "fixture.docx";
// 原版 v1.1.0 getBibliographyFormat 的真实输出。
const V1_LAYOUTS: &str = include_str!("word_bibliography_layout/v1-layouts.json");

type Captured = Arc<Mutex<Vec<Value>>>;

struct CapturingWord {
    mock: MockWordTransport,
    writes: Captured,
}

impl WordBridgeTransport for CapturingWord {
    /// 读取隔离的模拟 Word 域。
    fn invoke(&mut self, doc: &str, command: WordCommand) -> Result<WordWireResponse, IntegrationError> {
        self.mock.invoke(doc, command)
    }

    /// 捕获实际写入命令及乐观锁快照。
    fn invoke_checked(&mut self, doc: &str, command: WordCommand, expected: &[DocumentFieldSnapshot]) -> Result<WordWireResponse, IntegrationError> {
        let mut payload: Value = serde_json::from_str(&encode_word_payload_json(doc, &command)?).unwrap();
        payload["expectedFields"] = json!(expected.iter().map(|field| (&field.code, &field.current_text)).collect::<Vec<_>>());
        self.writes.lock().unwrap().push(payload);
        self.mock.invoke_checked(doc, command, expected)
    }
}

/// 生成与旧版渲染相同的合成题录。
fn workspace() -> WorkspaceSnapshot {
    let papers: Vec<_> = (0..12).map(|i| json!({
        "id": format!("paper-{i}"), "title": format!("Source {i}"), "authors": ["Chen, San"],
        "entryType": "article", "year": 2010 + i, "venue": "Archive",
    })).collect();
    serde_json::from_value(json!({ "papers": papers })).unwrap()
}

/// 模拟与原版相同的两簇文档域。
fn word(count: usize) -> (LiveWordService, Captured) {
    let mut fields = vec![field(0..1, "old first citation")];
    if count > 1 { fields.push(field(1..count, "old second citation")); }
    with_fields(fields)
}

/// 以给定引文域启动独立的模拟文档。
fn with_fields(fields: Vec<(String, String)>) -> (LiveWordService, Captured) {
    let mock = MockWordTransport {
        docs: vec![WordDocInfo { id: DOC.into(), name: DOC.into(), read_only: false }],
        fields_by_doc: [(DOC.into(), fields)].into(),
        ..Default::default()
    };
    let writes = Captured::default();
    let mut service = LiveWordService::with_transport(Box::new(CapturingWord { mock, writes: writes.clone() }));
    service.detect_documents().unwrap();
    (service, writes)
}

/// 按旧版域格式同时保留标识与内嵌题录。
fn legacy_cluster(items: Value) -> (String, String) {
    let data = json!({"version":1,"items":items});
    (format!(" ADDIN LitBoard.Citation.1 \"{data}\" "), "previous text".into())
}

/// 库内优先，库外快照参与文内编号和整篇书目。
#[test]
fn mixed_snapshot_refresh_keeps_document_only_sources() {
    let local = json!({"paperId":"paper-0","cslItem":{"id":"paper-0","title":"Outdated","type":"book"}});
    let other = json!({"paperId":"external","id":"external","cslItem":{"id":"external","type":"article-journal",
        "title":"External study","author":[{"family":"Morris"}],"issued":{"date-parts":[[2001]]}}});
    let fields = vec![legacy_cluster(json!([other])), legacy_cluster(json!([local,other]))];
    let ws = workspace();
    let (mut service, writes) = with_fields(fields);
    service.apply_style_key("ieee");
    service.refresh_citations(&ws).unwrap();
    service.insert_bibliography(&ws).unwrap();
    let captured = writes.lock().unwrap();
    assert_eq!(captured.len(), 2);
    for output in captured.iter() {
        let entries = output["entries"].as_array().unwrap();
        assert_eq!(entries.len(), 2);
        assert!(entries[0].as_str().unwrap().contains("External study"));
        assert!(entries[1].as_str().unwrap().contains("Source 0"));
        assert!(!output["entries"].to_string().contains("Outdated"));
    }
    assert!(captured[0]["results"][0].as_str().unwrap().contains("[1]"));
    assert!(captured[0]["results"][1].as_str().unwrap().contains('2'));
    assert_eq!(captured[0]["codes"], json!(["", ""]));
    assert_eq!(ws, workspace());
}

/// 标识冲突或正文缺失时保留原引文显示。
#[test]
fn invalid_snapshot_cannot_supply_a_different_paper() {
    let wrong = json!({"paperId":"outside","cslItem":{"id":"other","type":"book","title":"Wrong paper"}});
    let empty = json!({"paperId":"empty","cslItem":{"id":"empty","type":"article-journal"}});
    let (mut service, writes) = with_fields(vec![field(0..1,"old"),legacy_cluster(json!([wrong])),legacy_cluster(json!([empty]))]);
    service.apply_style_key("ieee");
    service.refresh_citations(&workspace()).unwrap();
    let captured = writes.lock().unwrap();
    assert_eq!(captured[0]["entries"].as_array().unwrap().len(), 1);
    assert_eq!(captured[0]["results"][1], "");
    assert_eq!(captured[0]["results"][2], "");
}

/// 构造含真实库内标识的引文域。
fn field(indices: std::ops::Range<usize>, text: &str) -> (String, String) {
    let items = indices.map(|i| json!({ "paperId": format!("paper-{i}") })).collect::<Vec<_>>();
    let data = json!({ "version": 1, "items": items });
    (format!(" ADDIN LitBoard.Citation.1 \"{data}\" "), text.into())
}

/// 编码旧版布局以便对比实际请求。
fn expected_spec(layout: &Value) -> String {
    let tabs = layout["tabStops"].as_array().unwrap().iter().map(Value::to_string).collect::<Vec<_>>();
    format!("rtf,{},{},{},{},{}", layout["indent"], layout["firstLineIndent"], layout["entrySpacing"], layout["lineSpacing"], tabs.join("+"))
}

/// 复现刷新 APA 丢失悬挂缩进和双倍行距。
#[test]
fn apa_refresh_restores_hanging_indent_and_double_spacing() {
    let layouts: Vec<Value> = serde_json::from_str(V1_LAYOUTS).unwrap();
    let apa = layouts.iter().find(|row| row["id"] == "apa").unwrap();
    let (mut service, writes) = word(1);
    service.apply_style_key("apa");
    service.refresh_citations(&workspace()).unwrap();
    assert_eq!(writes.lock().unwrap()[0]["formatSpec"], expected_spec(&apa["one"]));
}

/// 验证两种书目入口的全部原版布局。
#[test]
fn both_commands_match_v1_layouts() {
    let layouts: Vec<Value> = serde_json::from_str(V1_LAYOUTS).unwrap();
    assert_eq!(layouts.len(), 11);
    let workspace = workspace();
    for row in &layouts {
        let id = row["id"].as_str().unwrap();
        for (size, count) in [("one", 1), ("many", 12)] {
            let (mut service, writes) = word(count);
            service.apply_style_key(id);
            service.refresh_citations(&workspace).unwrap();
            service.insert_bibliography(&workspace).unwrap();
            let captured = writes.lock().unwrap();
            let spec = expected_spec(&row[size]);
            assert_eq!(captured.len(), 2);
            check_write(&captured[0], "apply", id, &spec, count);
            check_write(&captured[1], "bib", id, &spec, count);
            assert_eq!(captured[0]["entries"], captured[1]["entries"], "{id} {size}");
        }
    }
}

/// 核对规格、条目片段和待更新引文字段。
fn check_write(write: &Value, op: &str, id: &str, spec: &str, count: usize) {
    assert_eq!(write["op"], op);
    assert_eq!(write["formatSpec"], spec, "{id} {op} {count}");
    let entries = write["entries"].as_array().unwrap();
    assert_eq!(entries.len(), count, "{id} {op}");
    for entry in entries {
        let entry = entry.as_str().unwrap();
        assert!(!entry.is_empty() && !entry.contains(r"{\rtf1") && !entry.contains("<div"), "{id}: {entry}");
        assert_eq!(entry.contains(r"\tab "), !spec.ends_with(','), "{id}: {entry}");
    }
    let fields = if count == 1 { 1 } else { 2 };
    assert_eq!(write["expectedFields"].as_array().unwrap().len(), fields);
    let results = write["results"].as_array().unwrap();
    if op == "apply" {
        assert_eq!(results.len(), fields);
        assert!(results.iter().all(|entry| entry.as_str().unwrap().starts_with(r"{\rtf1")));
        assert_eq!(write["codes"], json!(vec![""; fields]));
    } else {
        assert!(results.is_empty());
    }
}

/// 验证切换样式与保留零位制表符。
#[test]
fn style_switch_replaces_layout_and_keeps_margin_tab() {
    let (mut service, writes) = word(12);
    let workspace = workspace();
    let custom = tempfile::tempdir().unwrap();
    let path = custom.path().join("margin.csl");
    std::fs::write(&path, MARGIN_STYLE).unwrap();
    for id in ["chicago-author-date", "apa", "ieee"] {
        service.apply_style_key(id);
        service.refresh_citations(&workspace).unwrap();
    }
    service.set_custom_csl(path.to_string_lossy().into());
    service.insert_bibliography(&workspace).unwrap();
    service.apply_style_key("apa");
    service.refresh_citations(&workspace).unwrap();
    let writes = writes.lock().unwrap();
    let specs = ["rtf,720,-720,240,1,", "rtf,720,-720,0,2,", "rtf,504,-504,0,1,504", "rtf,0,-504,480,3,0", "rtf,720,-720,0,2,"];
    for (write, spec) in writes.iter().zip(specs) {
        assert_eq!(write["formatSpec"], spec);
    }
    assert_eq!(writes.len(), specs.len());
    check_write(&writes[3], "bib", "margin", specs[3], 12);
}

const MARGIN_STYLE: &str = r#"<style xmlns="http://purl.org/net/xbiblio/csl" version="1.0" class="in-text">
  <info><title>Synthetic Margin</title><id>urn:litboard:test:margin</id><updated>2020-01-01T00:00:00Z</updated></info>
  <citation><layout><text variable="citation-number"/></layout></citation>
  <bibliography second-field-align="margin" line-spacing="3" entry-spacing="2">
    <layout><text variable="citation-number" prefix="[" suffix="]"/><text variable="title"/></layout>
  </bibliography>
</style>"#;

/// 导出实际渲染的合成实机复验请求。
#[test]
fn capture_synthetic_word_requests() {
    let Some(dir) = std::env::var_os("LITBOARD_WORD_PAYLOAD_DIR") else { return };
    let dir = std::path::PathBuf::from(dir);
    let mut workspace = workspace();
    for paper in &mut workspace.papers {
        paper.title.push_str(" reports reproducible validation of synthetic reference data with a long title for paragraph wrapping");
    }
    for id in ["apa", "ieee"] {
        let (mut service, writes) = word(12);
        service.apply_style_key(id);
        service.refresh_citations(&workspace).unwrap();
        let writes = writes.lock().unwrap();
        let payload = serde_json::to_vec(&writes[0]).unwrap();
        std::fs::write(dir.join(format!("{id}-apply.json")), payload).unwrap();
    }
}

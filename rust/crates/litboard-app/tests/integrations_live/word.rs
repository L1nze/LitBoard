//! Word 文件选择、DOCX 无损复制与全文重编号的离线验收。

use super::{AppState, MockWordTransport, WordDocInfo, temp_dir};
use litboard_app::live_word::{LiveWordService, WordFileDialog};
use litboard_integrations::{IntegrationError, WordBridgeTransport, WordCommand, WordWireResponse};
use litboard_library::WorkspaceService;
use litboard_model::WorkspaceSnapshot;
use litboard_ui::{IntegrationAction, UiAction, WordStyleOption};
use serde_json::json;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::Path;
use std::sync::{Arc, Mutex};
use zip::write::SimpleFileOptions;

const PARTS: [&str; 3] = ["word/document.xml", "word/footnotes.xml", "word/endnotes.xml"];
const ASSET: &str = "word/media/synthetic.bin";

/// 验证已打开文档的常用写作流程。
#[test]
fn live_word_protocol_roundtrip_and_readonly_protection() {
    let dir = temp_dir("word");
    let mut state = AppState::open_library(&dir, &dir).expect("open");
    state.dispatch(UiAction::SubmitPasteBibtex(
        r#"@article{smith2025, title={Rust Citation Engine}, author={Smith, Alice}, year={2025}, journal={Science}, doi={10.1126/sci.1}}"#.into(),
    ));
    let docs = vec![doc("ro.docx", true), doc("thesis.docx", false)];
    state.set_word_transport(Box::new(MockWordTransport { docs, ..Default::default() }));
    act(&mut state, IntegrationAction::DetectWordDocs);
    assert_eq!(state.view.integrations.word.docs.len(), 2);
    act(&mut state, IntegrationAction::SelectWordDoc("ro.docx".into()));
    act(&mut state, IntegrationAction::WordInsertCitation);
    assert!(state.view.integrations.word.is_error);
    assert!(state.view.integrations.word.status_text.contains("只读"));
    act(&mut state, IntegrationAction::SelectWordDoc("thesis.docx".into()));
    act(&mut state, IntegrationAction::SelectWordStyle(WordStyleOption::Apa7));
    act(&mut state, IntegrationAction::WordInsertCitation);
    assert!(!state.view.integrations.word.is_error);
    assert!(state.view.integrations.word.status_text.contains("Smith"));
    verify_live_updates(&mut state, &dir);
    drop(state);
    fs::remove_dir_all(dir).unwrap();
}

/// 验证刷新、书目、另存窗口与路径回传。
fn verify_live_updates(state: &mut AppState, dir: &Path) {
    act(state, IntegrationAction::WordRefreshCitations);
    assert!(state.view.integrations.word.status_text.contains("更新 1 处引文"));
    act(state, IntegrationAction::WordInsertBibliography);
    assert!(state.view.integrations.word.status_text.contains("共 1 条"));
    let request = act(state, IntegrationAction::WordUnlinkCopy);
    assert!(matches!(request.word_file_dialog, Some(WordFileDialog::CopyTarget { .. })));
    act(state, IntegrationAction::WordCopyTargetPicked(Some(dir.join("custom-unlinked.docx"))));
    assert!(state.view.integrations.word.status_text.contains("custom-unlinked.docx"));
}

/// 验证转换不连接 Word 且覆盖三个故事。
#[test]
fn word_zotero_copy_preserves_unmatched_and_source() {
    let dir = temp_dir("word-zotero");
    let source = dir.join("saved-zotero.docx");
    let target = dir.join("chosen-copy.docx");
    write_docx(&source);
    let before = fs::read(&source).unwrap();
    let permissions = fs::metadata(&source).unwrap().permissions();
    let mut read_only = permissions.clone();
    read_only.set_readonly(true);
    fs::set_permissions(&source, read_only).unwrap();
    seed_library(&dir);
    let mut state = AppState::open_library(&dir, &dir).unwrap();
    state.set_word_transport(Box::new(NoWordHost));
    verify_copy_flow(&mut state, &source, &target);
    assert_eq!(fs::read(&source).unwrap(), before);
    assert!(fs::metadata(&source).unwrap().permissions().readonly());
    fs::set_permissions(&source, permissions).unwrap();
    verify_copy_parts(&source, &target);
    drop(state);
    fs::remove_dir_all(dir).unwrap();
}

/// 验证取消、同路径及目标已存在保护。
fn verify_copy_flow(state: &mut AppState, source: &Path, target: &Path) {
    assert!(act(state, IntegrationAction::WordZoteroSourcePicked(Some(source.into()))).word_file_dialog.is_none());
    assert!(matches!(act(state, IntegrationAction::WordConvertZotero).word_file_dialog, Some(WordFileDialog::ZoteroSource)));
    assert!(act(state, IntegrationAction::WordZoteroSourcePicked(None)).word_file_dialog.is_none());
    assert!(act(state, IntegrationAction::WordCopyTargetPicked(Some(target.into()))).toast.is_none());
    let begin = |state: &mut AppState| {
        act(state, IntegrationAction::WordConvertZotero);
        let request = act(state, IntegrationAction::WordZoteroSourcePicked(Some(source.into())));
        assert!(matches!(request.word_file_dialog, Some(WordFileDialog::CopyTarget { .. })));
    };
    begin(state);
    assert!(act(state, IntegrationAction::WordCopyTargetPicked(None)).toast.is_none());
    assert!(!target.exists());
    begin(state);
    assert!(act(state, IntegrationAction::WordCopyTargetPicked(Some(source.into()))).toast.unwrap().contains("已存在"));
    begin(state);
    act(state, IntegrationAction::WordCopyTargetPicked(Some(target.into())));
    assert!(!state.view.integrations.word.is_error, "{}", state.view.integrations.word.status_text);
    assert!(state.view.integrations.word.status_text.contains("已转换 3 处 Zotero 引文域"));
    assert!(state.view.integrations.word.status_text.contains("MISSING"));
    let before = fs::read(target).unwrap();
    begin(state);
    assert!(act(state, IntegrationAction::WordCopyTargetPicked(Some(target.into()))).toast.unwrap().contains("已存在"));
    assert_eq!(fs::read(target).unwrap(), before);
}

/// 比对结果样式、原引用快照及其他条目。
fn verify_copy_parts(source: &Path, target: &Path) {
    for part in PARTS {
        let converted = String::from_utf8(zip_entry(target, part)).unwrap();
        assert_eq!(converted.matches("LitBoard.Citation.1").count(), 1);
        assert_eq!(converted.matches("ZOTERO_ITEM").count(), 1);
        assert!(converted.contains("&quot;paperId&quot;:&quot;p1&quot;"));
        assert!(converted.contains("&quot;locator&quot;:&quot;23&quot;"));
        assert!(converted.contains("&quot;id&quot;:&quot;p1&quot;"));
        assert!(converted.contains("<x:i/>") && converted.contains("中文 &amp; display"));
        assert!(converted.contains(" PAGE ") && converted.contains("MISSING"));
        let original = String::from_utf8(zip_entry(source, part)).unwrap();
        let suffix = format!("<x:r><x:instrText>{}", &zotero_code(true)[..25]);
        assert_eq!(converted.rsplit_once(&suffix).unwrap().1, original.rsplit_once(&suffix).unwrap().1);
    }
    assert_eq!(zip_entry(target, ASSET), zip_entry(source, ASSET));
}

/// 验证全部无法匹配时仍可无损另存。
#[test]
fn word_zotero_without_library_key_is_byte_identical() {
    let dir = temp_dir("word-zotero-missing");
    let source = dir.join("source.docx");
    let target = dir.join("copy.docx");
    write_docx(&source);
    let mut word = LiveWordService::with_transport(Box::new(NoWordHost));
    let msg = word.convert_zotero_document(&source, &target, &serde_json::from_value(json!({})).unwrap()).unwrap();
    assert!(msg.contains("已转换 0 处") && msg.contains("ZK1"));
    assert_eq!(fs::read(&source).unwrap(), fs::read(&target).unwrap());
    fs::remove_dir_all(dir).unwrap();
}

/// 插入前置引文后重算既有编号和书目。
#[test]
fn word_insert_renumbers_and_updates_document_bibliography() {
    let ws = test_workspace();
    let shared = Arc::new(Mutex::new(FrontInsertWord::new()));
    let mut word = LiveWordService::with_transport(Box::new(SharedWord(shared.clone())));
    word.detect_documents().unwrap();
    word.insert_citations(&ws.papers[..1], &ws).unwrap();
    let mock = shared.lock().unwrap();
    let fields = &mock.0.fields_by_doc["paper.docx"];
    assert!(fields[0].1.contains("[1]") && fields[1].1.contains("[2]"));
    assert!(fields[2].1.contains("unresolved cluster"));
    assert_eq!(mock.0.last_bibliography.len(), 2);
    assert!(mock.0.last_bibliography[0].contains("Earlier"));
    assert!(mock.0.last_bibliography[1].contains("Later"));
}

/// 检索全库活跃文献并解析字段语法。
#[test]
fn word_picker_ignores_main_view_filters_and_keeps_choices() {
    let dir = temp_dir("word-picker");
    seed_library(&dir);
    let mut state = AppState::open_library(&dir, &dir).unwrap();
    state.view.visible_papers.clear();
    act(&mut state, IntegrationAction::WordSearchCitations("tag:review year>=2025".into()));
    let word = &mut state.view.integrations.word;
    assert_eq!(word.cite_picker_rows.len(), 1);
    assert_eq!(word.cite_picker_rows[0].0.as_str(), "p2");
    word.cite_picker_selected.push(word.cite_picker_rows[0].0.clone());
    act(&mut state, IntegrationAction::WordSearchCitations("Earlier 2022".into()));
    let word = &state.view.integrations.word;
    assert_eq!(word.cite_picker_rows[0].0.as_str(), "p1");
    assert_eq!(word.cite_picker_selected[0].as_str(), "p2");
    act(&mut state, IntegrationAction::WordSearchCitations("tag:(".into()));
    assert!(!state.view.integrations.word.cite_picker_hint.is_empty());
    drop(state);
    fs::remove_dir_all(dir).unwrap();
}

/// 调用应用 Word 动作入口。
fn act(state: &mut AppState, action: IntegrationAction) -> litboard_app::state::DispatchEffects {
    state.dispatch(UiAction::Integration(action))
}

/// 创建模拟打开文档。
fn doc(id: &str, read_only: bool) -> WordDocInfo { WordDocInfo { id: id.into(), name: id.into(), read_only } }

/// 准备隔离库内题录和 Zotero 键。
fn seed_library(dir: &Path) {
    WorkspaceService::open(dir, dir).unwrap().replace_all(test_workspace()).unwrap();
}

/// 返回带活动及删除题录的工作区。
fn test_workspace() -> WorkspaceSnapshot {
    serde_json::from_value(json!({"papers": [
        {"id":"p1", "title":"Earlier", "year":2022, "authors":["Alice"], "zoteroKey":"ZK1"},
        {"id":"p2", "title":"Later", "year":2025, "authors":["Bob"], "tags":["review"]},
        {"id":"trash", "title":"Trash", "year":2026, "tags":["review"], "deletedAt":100},
    ]})).unwrap()
}

/// 生成正文、脚注及尾注复杂域。
fn write_docx(path: &Path) {
    let mut docx = zip::ZipWriter::new(File::create(path).unwrap());
    let mut content_types = String::from(r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="bin" ContentType="application/octet-stream"/><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>"#);
    for (part, tag) in PARTS.into_iter().zip(["document", "footnotes", "endnotes"]) {
        let inner = format!("{}{}{}", field(" PAGE ", "7"), field(&zotero_code(false), "中文 &amp; display"), field(&zotero_code(true), "missing"));
        let body = match tag {
            "document" => format!(r#"<x:body><x:p>{inner}<x:r><x:footnoteReference x:id="1"/></x:r><x:r><x:endnoteReference x:id="1"/></x:r></x:p></x:body>"#),
            "footnotes" => format!("<x:footnote x:id=\"1\"><x:p>{inner}</x:p></x:footnote>"),
            _ => format!("<x:endnote x:id=\"1\"><x:p>{inner}</x:p></x:endnote>"),
        };
        let xml = format!(r#"<x:{tag} xmlns:x="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:other="urn:synthetic">{body}</x:{tag}>"#);
        let kind = if tag == "document" { "document.main" } else { tag };
        content_types.push_str(&format!(r#"<Override PartName="/{part}" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.{kind}+xml"/>"#));
        docx.start_file(part, SimpleFileOptions::default()).unwrap();
        docx.write_all(xml.as_bytes()).unwrap();
    }
    content_types.push_str("</Types>");
    docx.start_file("[Content_Types].xml", SimpleFileOptions::default()).unwrap();
    docx.write_all(content_types.as_bytes()).unwrap();
    write_relationships(&mut docx);
    docx.start_file(ASSET, SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated)).unwrap();
    docx.write_all(b"opaque attachment data\x00\xff").unwrap();
    docx.finish().unwrap();
}

/// 生成合成包及注释部件关系。
fn write_relationships(docx: &mut zip::ZipWriter<File>) {
    let namespace = "http://schemas.openxmlformats.org/package/2006/relationships";
    let kind = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    for (name, targets) in [
        ("_rels/.rels", vec![("officeDocument", "word/document.xml")]),
        ("word/_rels/document.xml.rels", vec![("footnotes", "footnotes.xml"), ("endnotes", "endnotes.xml")]),
    ] {
        let mut body = format!(r#"<Relationships xmlns="{namespace}">"#);
        for (id, (ty, target)) in targets.into_iter().enumerate() {
            body.push_str(&format!(r#"<Relationship Id="rId{id}" Type="{kind}/{ty}" Target="{target}"/>"#));
        }
        body.push_str("</Relationships>");
        docx.start_file(name, SimpleFileOptions::default()).unwrap();
        docx.write_all(body.as_bytes()).unwrap();
    }
}

/// 生成带实体和跨运行分片的 Zotero 域。
fn zotero_code(partial: bool) -> String {
    let mut items = vec![json!({"id":"ignored", "uris":["http://zotero.org/users/1/items/ZK1"], "locator":"23", "itemData":{"id":"ZK1", "title":"R&D"}})];
    if partial { items.push(json!({"id":"MISSING"})); }
    let code = format!(" ADDIN ZOTERO_ITEM CSL_CITATION {} ", json!({"citationID":"citation-one", "citationItems":items}));
    code.replace('&', "&amp;").replace('"', "&quot;")
}

/// 保留两个非连续指令运行和富文本结果。
fn field(code: &str, result: &str) -> String {
    let (left, right) = code.split_at(code.len().min(25));
    format!(r#"<x:r><x:fldChar x:fldCharType="begin"/></x:r><x:r><x:instrText>{left}</x:instrText></x:r><x:bookmarkStart x:id="1" x:name="marker"/><x:bookmarkEnd x:id="1"/><x:r><x:instrText>{right}</x:instrText></x:r><x:r><x:fldChar x:fldCharType="separate"/></x:r><x:r><x:rPr><x:i/></x:rPr><x:t>{result}</x:t></x:r><x:r><x:fldChar x:fldCharType="end"/></x:r>"#)
}

/// 读取归档部件用于逐字节对照。
fn zip_entry(path: &Path, name: &str) -> Vec<u8> {
    let mut archive = zip::ZipArchive::new(File::open(path).unwrap()).unwrap();
    let mut bytes = Vec::new();
    archive.by_name(name).unwrap().read_to_end(&mut bytes).unwrap();
    bytes
}

struct NoWordHost;
impl WordBridgeTransport for NoWordHost {
    /// 文件转换不应调用任何 Word 命令。
    fn invoke(&mut self, _: &str, _: WordCommand) -> Result<WordWireResponse, IntegrationError> { panic!("unexpected Word host call") }
}

struct FrontInsertWord(MockWordTransport);
impl FrontInsertWord {
    /// 预置旧引文和无法刷新簇。
    fn new() -> Self {
        let mut mock = MockWordTransport { docs: vec![doc("paper.docx", false)], ..Default::default() };
        mock.fields_by_doc.insert("paper.docx".into(), vec![
            (r#"ADDIN LitBoard.Citation.1 "{"version":1,"items":[{"paperId":"p2"}]}""#.into(), "old citation".into()),
            (r#"ADDIN LitBoard.Citation.1 "{"version":1,"items":[{"paperId":"p2"},{"paperId":"absent"}]}""#.into(), "unresolved cluster".into()),
        ]);
        Self(mock)
    }
}

impl WordBridgeTransport for FrontInsertWord {
    /// 模拟 Word 光标在正文开头插入。
    fn invoke(&mut self, doc: &str, cmd: WordCommand) -> Result<WordWireResponse, IntegrationError> {
        let insert = matches!(cmd, WordCommand::Insert { .. });
        let result = self.0.invoke(doc, cmd)?;
        if insert { self.0.fields_by_doc.get_mut(doc).unwrap().rotate_right(1); }
        Ok(result)
    }
}

struct SharedWord(Arc<Mutex<FrontInsertWord>>);
impl WordBridgeTransport for SharedWord {
    /// 共享模拟域快照和参考文献。
    fn invoke(&mut self, doc: &str, cmd: WordCommand) -> Result<WordWireResponse, IntegrationError> { self.0.lock().unwrap().invoke(doc, cmd) }
}

//! 旧会话附件、Office、EPUB、物理页及分页覆盖回归。

#[path = "vision_tools_e2e/support.rs"]
mod support;

use litboard_agent::{ApprovalLedger, PermissionMode, SessionDocument, ToolExecutionContext, ToolOutcome};
use litboard_net::{CancelToken, MockHttpClient};
use litboard_reader_core::PageBitmap;
use litboard_reader_epub::{SampleEpubChapter, build_sample_epub};
use litboard_reader_pdf::encode_rgba_to_png;
use serde_json::{Value, json};
use std::io::{Cursor, Write};
use support::{Fixture, config, push_calls, push_done, requests, run};

/// 调用注册表里的真实会话附件工具。
fn call(fixture: &Fixture, name: &str, args: Value) -> Result<Value, litboard_agent::AgentError> {
    let cancel = CancelToken::new();
    let registry = fixture.registry(&MockHttpClient::default(), &cancel);
    let mut context = ToolExecutionContext { session_id:&fixture.sid, turn_id:"reference-turn", call_id:"one",
        permission_mode:PermissionMode::Full, approvals:&mut ApprovalLedger::default(), cancel:&cancel };
    let ToolOutcome::ReadOnly(value) = registry.execute(name, &args, &mut context)? else { panic!("expected read result") };
    Ok(value)
}

/// 使用当前已锁定的 ZIP 格式构造合成 Office 文件。
fn office_zip(parts: &[(&str, &str)]) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    for (name, xml) in parts {
        zip.start_file(*name, options).unwrap();
        zip.write_all(xml.as_bytes()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

type OfficeExample = (&'static str, &'static [(&'static str, &'static str)], &'static [&'static str]);

/// 在已登记文件上验证三种 Office 格式的真实文本。
#[test]
fn office_reference_text_uses_document_parts_only() {
    let f = Fixture::open();
    let examples: &[OfficeExample] = &[
        ("office.docx", &[("word/document.xml", r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>Paper &amp; text</w:t><w:instrText>HIDDEN FIELD</w:instrText></w:r><w:r><w:tab/><w:t>valid</w:t></w:r></w:p></w:body></w:document>"#),
            ("word/media/image1.png", "DO NOT READ")], &["Paper & text\tvalid"]),
        ("office.xlsx", &[("xl/sharedStrings.xml", "<sst><si><r><t>Mix</t></r><r><t>ed</t></r></si></sst>"),
            ("xl/worksheets/sheet2.xml", r#"<worksheet><sheetData><row><c r="A1" t="s"><v>0</v></c><c r="B1" t="inlineStr"><is><t>inline</t></is></c></row></sheetData></worksheet>"#)], &["【工作表 2】", "A1=Mixed\tB1=inline"]),
        ("office.pptx", &[("ppt/slides/slide10.xml", "<p:sld xmlns:p=\"urn:p\" xmlns:a=\"urn:a\"><a:p><a:t>later</a:t></a:p></p:sld>"),
            ("ppt/slides/slide2.xml", "<p:sld xmlns:p=\"urn:p\" xmlns:a=\"urn:a\"><a:p><a:t>early</a:t></a:p></p:sld>")], &["【幻灯片 2】\nearly", "【幻灯片 10】\nlater"]),
    ];
    for (name, parts, snippets) in examples {
        let att = f.store.save_attachment(&f.sid, name, &office_zip(parts), "application/octet-stream", "Office").unwrap();
        let out = call(&f, "read_session_file", json!({"attachmentId":att.id})).unwrap();
        assert_eq!(out["attachmentId"], att.id);
        let text = out["text"].as_str().unwrap();
        assert!(!text.contains("HIDDEN FIELD") && !text.contains("DO NOT READ"));
        let positions: Vec<_> = snippets.iter().map(|part| text.find(part).unwrap()).collect();
        assert!(positions.windows(2).all(|p| p[0] < p[1]));
    }
}

/// 拒绝声明膨胀过大、越界路径及 DTD。
#[test]
fn office_reference_limits_expansion_and_rejects_dtd() {
    let f = Fixture::open();
    let massive = "x".repeat((8 * 1024 * 1024) + 1);
    for parts in [vec![("word/document.xml", massive.as_str())],
        vec![("word/document.xml", "<!DOCTYPE w:document [<!ENTITY injected 'bad'>]><w:document>&injected;</w:document>")],
        vec![("word/document.xml", "<w:document/>"), ("../outside.xml", "private")]] {
        let att = f.store.save_attachment(&f.sid, "bad.docx", &office_zip(&parts), "application/octet-stream", "Office").unwrap();
        assert!(call(&f, "read_session_file", json!({"file":att.rel_path})).is_err());
    }
}

/// 既有会话登记仍能返回真实 PDF 页和 EPUB 章节。
#[test]
fn legacy_session_and_epub_preserve_real_locations() {
    let f = Fixture::open();
    let old: Value = serde_json::from_str(include_str!("../../../fixtures/ai-session.json")).unwrap();
    let historical: SessionDocument = serde_json::from_value(old["session"].clone()).unwrap();
    assert_eq!(historical.attachments[0].id, "sa_1");
    let pdf = call(&f, "read_session_file", json!({"file":"附件\\reference.pdf"})).unwrap();
    assert_eq!(pdf["totalPages"], 2);
    assert_eq!(pdf["textPages"], json!([1,2]));
    let text = pdf["text"].as_str().unwrap();
    assert!(text.contains("【第 1 页】\nFirst page") && text.contains("【第 2 页】\nSecond page"));
    let chapters = [SampleEpubChapter::new("a", "Chapter A", "<p>initial text</p>", ""),
        SampleEpubChapter::new("b", "Chapter B", "<p>distinct research text</p>", "")];
    let epub = build_sample_epub("Legacy sample", &chapters);
    let att = f.store.save_attachment(&f.sid, "old.epub", &epub, "application/epub+zip", "EPUB").unwrap();
    let found = call(&f, "search_session_file", json!({"attachmentId":att.id,"query":"distinct research"})).unwrap();
    assert_eq!(found["hits"][0]["page"], 2);
    let body = call(&f, "read_session_file", json!({"attachmentId":att.id,"fromChar":found["hits"][0]["matchOffset"]})).unwrap();
    assert_eq!(body["kind"], "epub");
    assert!(body["text"].as_str().unwrap().starts_with("distinct research text"));
}

/// 字符偏移既支持续读，也不会被搜索结果误标为通读。
#[test]
fn escaped_text_budget_search_offsets_and_list_coverage() {
    let f = Fixture::open();
    let content = format!("{}{}", "\\\"".repeat(7000), "中 Écho 一行\n".repeat(27));
    let att = f.store.save_attachment(&f.sid, "long.txt", content.as_bytes(), "text/plain", "long").unwrap();
    let base = json!({"attachmentId":att.id,"query":"éCHO","limit":2});
    assert_search_pages(&f, base, &content);
    let http = MockHttpClient::default();
    let dialect = litboard_agent::ApiDialect::Chat;
    let mut cfg = config(&f, dialect);
    cfg.budget.tool_output_cap = 900;
    push_calls(&http, dialect, &[("read_session_file", json!({"attachmentId":att.id,"capChars":12000})),
        ("list_session_files", json!({"fromIndex":2,"limit":1}))]);
    push_done(&http, dialect);
    let result = run(&f, &http, &cfg, &CancelToken::new(), |_| {}, false);
    let receipts: Vec<Value> = result.generated_messages.iter().filter(|msg| msg.role == "tool")
        .map(|msg| { assert!(msg.content.chars().count() <= 900); serde_json::from_str(&msg.content).unwrap() }).collect();
    let size = receipts[0]["text"].as_str().unwrap().chars().count();
    assert!(size > 0 && size < 12000);
    assert_eq!(receipts[0]["nextFromChar"], size);
    let coverage = &receipts[1]["files"][0]["coverage"];
    assert_eq!(coverage["chars"], json!([[0,size]]));
    assert_eq!(coverage["textComplete"], false);
    assert_eq!(receipts[1]["files"][0]["id"], att.id);
    let list = call(&f, "list_session_files", json!({"limit":1})).unwrap();
    assert_eq!(list["nextFromIndex"], 1);
}

/// 验证精确 Unicode 偏移和搜索分页的全部命中。
fn assert_search_pages(f: &Fixture, mut args: Value, content: &str) {
    let mut offsets = Vec::new();
    loop {
        let result = call(f, "search_session_file", args.clone()).unwrap();
        for hit in result["hits"].as_array().unwrap() {
            let offset = hit["matchOffset"].as_u64().unwrap() as usize;
            assert_eq!(content.chars().skip(offset).take(4).collect::<String>(), "Écho");
            offsets.push(offset);
        }
        let Some(next) = result["nextOffset"].as_u64() else { break; };
        args["fromChar"] = json!(next);
    }
    assert_eq!(offsets.len(), 27);
    assert!(offsets.windows(2).all(|pair| pair[0] < pair[1]));
}

/// 验证跨会话、错误附件和生效的视觉附件选择。
#[test]
fn reference_image_is_only_sent_for_its_registered_identity() {
    let f = Fixture::open();
    let other = f.store.create("other", "gpt-4o").unwrap().0;
    let bmp = PageBitmap::new(1, 1, vec![0, 100, 200, 255], 1.0, 0).unwrap();
    let png = encode_rgba_to_png(&bmp).unwrap();
    let att = f.store.save_attachment(&f.sid, "uploaded.png", &png, "image/png", "photo").unwrap();
    assert!(call(&f, "read_session_file", json!({"attachmentId":att.id,"sessionId":other.id})).is_err());
    assert!(call(&f, "read_session_file", json!({"attachmentId":att.id,"file":f.file})).is_err());
    let http = MockHttpClient::default();
    let dialect = litboard_agent::ApiDialect::Chat;
    push_calls(&http, dialect, &[("read_session_file", json!({"attachmentId":att.id}))]);
    push_done(&http, dialect);
    let outcome = run(&f, &http, &config(&f, dialect), &CancelToken::new(), |_| {}, false);
    let sent = requests(&http);
    assert!(!sent[0].to_string().contains("data:image"));
    assert!(sent[1].to_string().contains("data:image/png;base64,"));
    assert_eq!(serde_json::from_str::<Value>(&outcome.generated_messages[1].content).unwrap()["attachmentId"], att.id);
}

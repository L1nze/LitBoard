//! 实际工具图片、三协议消息顺序及权限的离线验证。

#[path = "vision_tools_e2e/support.rs"]
mod support;

use base64::{Engine, engine::general_purpose::STANDARD};
use litboard_agent::{AgentRunEvent, ApiDialect, ChatMessage, ChatRequest, PermissionMode, convert_request_body};
use litboard_net::{CancelToken, MockHttpClient};
use serde_json::{Value, json};
use support::{Fixture, config, push_calls, push_done, requests, run};

/// 两个渲染入口都把顺序正确的物理页发送给模型。
#[test]
fn both_pdf_tools_send_ordered_images_to_each_protocol() {
    for dialect in [ApiDialect::Chat, ApiDialect::Responses, ApiDialect::Messages] {
        let fixture = Fixture::open();
        let http = MockHttpClient::default();
        let mut cfg = config(&fixture, dialect);
        cfg.budget.tool_output_cap = 850;
        push_calls(&http, dialect, &[
            ("render_session_pdf_pages", json!({"attachmentId":fixture.file,"pages":[2,1]})),
            ("render_pdf_pages", json!({"paperId":"pub-1","attachmentId":"supp-pdf","pages":[2,1]})),
        ]);
        push_done(&http, dialect);
        let outcome = run(&fixture, &http, &cfg, &CancelToken::new(), |event| {
            assert!(!format!("{event:?}").contains("iVBORw0KGgo"));
        }, false);
        assert!(!outcome.aborted);
        let sent = requests(&http);
        assert_eq!(sent.len(), 2);
        let media = assert_tool_order(&sent[1], dialect);
        let stored = fixture.store.read(&fixture.sid).unwrap();
        assert_eq!(stored.attachments.len(), 2);
        assert!(stored.messages.iter().all(|msg| msg.media.is_empty()));
        assert!(outcome.generated_messages.iter().all(|msg| !msg.content.contains("iVBORw0KGgo")));
        assert_media(&media, &stored.messages, &fixture);
    }
}

/// 检查调用配对和图片块的传输位置。
fn assert_tool_order(body: &Value, dialect: ApiDialect) -> Vec<&Value> {
    match dialect {
        ApiDialect::Chat => {
            let m = body["messages"].as_array().unwrap();
            assert_eq!(m[2]["tool_call_id"], "call_0");
            assert_eq!(m[3]["tool_call_id"], "call_1");
            assert_eq!(m[4]["role"], "user");
            assert_eq!(m[5]["role"], "user");
            for msg in &m[2..4] { assert_receipt(msg["content"].as_str().unwrap()); }
            m[4..6].iter().flat_map(|msg| msg["content"].as_array().unwrap().iter().skip(1)).collect()
        }
        ApiDialect::Responses => {
            let m = body["input"].as_array().unwrap();
            assert_eq!(m[3]["call_id"], "call_0");
            assert_eq!(m[4]["call_id"], "call_1");
            assert_eq!(m[5]["role"], "user");
            assert_eq!(m[6]["role"], "user");
            for msg in &m[3..5] { assert_receipt(msg["output"].as_str().unwrap()); }
            m[5..7].iter().flat_map(|msg| msg["content"].as_array().unwrap().iter().skip(1)).collect()
        }
        ApiDialect::Messages => anthropic_tool_images(body),
    }
}

/// 验证 Anthropic 图像位于对应的原生工具块内。
fn anthropic_tool_images(body: &Value) -> Vec<&Value> {
    let tools = body["messages"][2]["content"].as_array().unwrap();
    assert_eq!(tools.len(), 2);
    for (i, tool) in tools.iter().enumerate() {
        assert_eq!(tool["type"], "tool_result");
        assert_eq!(tool["tool_use_id"], format!("call_{i}"));
        assert_receipt(tool["content"][0]["text"].as_str().unwrap());
    }
    tools.iter().flat_map(|tool| tool["content"].as_array().unwrap().iter().skip(1)).collect()
}

/// 检查模型看到的是可解析的小型工具回执。
fn assert_receipt(text: &str) {
    let receipt: Value = serde_json::from_str(text).unwrap();
    assert_eq!(receipt["renderedCount"], 2);
    assert_eq!(receipt["renderedPages"], json!([2,1]));
    assert!(receipt["evidenceId"].as_str().unwrap().starts_with('c'));
    assert!(!text.contains("iVBORw0KGgo") && !text.contains("data:image"));
}

/// 核对每张图及其所属会话、附件和页码。
fn assert_media(media: &[&Value], messages: &[ChatMessage], fixture: &Fixture) {
    assert_eq!(media.len(), 8);
    let receipts = messages.iter().filter(|m| m.role == "tool")
        .map(|m| serde_json::from_str::<Value>(&m.content).unwrap()).collect::<Vec<_>>();
    assert_eq!(receipts[0]["attachmentId"], fixture.file);
    assert_eq!(receipts[1]["attachmentId"], "supp-pdf");
    assert_eq!(receipts[1]["paperId"], "pub-1");
    let (pairs, remainder) = media.as_chunks::<2>();
    assert!(remainder.is_empty());
    for (i, pair) in pairs.iter().enumerate() {
        let receipt = &receipts[i / 2];
        let img = &receipt["images"][i % 2];
        let page = [2, 1][i % 2];
        let label = pair[0]["text"].as_str().unwrap();
        assert_eq!(receipt["sessionId"], fixture.sid);
        assert_eq!(img["page"], page);
        assert!(label.contains(&fixture.sid) && label.contains(receipt["attachmentId"].as_str().unwrap()));
        assert!(label.ends_with(&format!("物理页 {page}")));
        let bytes = decode_block(pair[1]);
        let size = png_dimensions(&bytes);
        assert!(size.0.max(size.1) <= 1280);
        assert_eq!(img["width"], size.0);
        assert_eq!(img["height"], size.1);
        assert_eq!(size, [(711, 1280), (765, 990), (875, 500), (625, 750)][i]);
    }
}

/// 解包三种协议中的 PNG 字节。
fn decode_block(block: &Value) -> Vec<u8> {
    let data = match block["type"].as_str().unwrap() {
        "image_url" => block["image_url"]["url"].as_str().unwrap().strip_prefix("data:image/png;base64,").unwrap(),
        "input_image" => block["image_url"].as_str().unwrap().strip_prefix("data:image/png;base64,").unwrap(),
        "image" => { assert_eq!(block["source"]["media_type"], "image/png"); block["source"]["data"].as_str().unwrap() },
        _ => panic!("unexpected media block"),
    };
    STANDARD.decode(data).unwrap()
}

/// 验证 PNG 头、像素数据及结束块。
fn png_dimensions(bytes: &[u8]) -> (u32, u32) {
    assert_eq!(&bytes[..16], b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR");
    let (mut cursor, mut image_data) = (8, false);
    while cursor < bytes.len() {
        let length = u32::from_be_bytes(bytes[cursor..cursor + 4].try_into().unwrap()) as usize;
        let kind = &bytes[cursor + 4..cursor + 8];
        cursor += 12 + length;
        assert!(cursor <= bytes.len());
        image_data |= kind == b"IDAT" && length != 0;
        if kind == b"IEND" { assert_eq!(cursor, bytes.len()); break; }
    }
    assert!(image_data && bytes.ends_with(b"IEND\xaeB\x60\x82"));
    (u32::from_be_bytes(bytes[16..20].try_into().unwrap()), u32::from_be_bytes(bytes[20..24].try_into().unwrap()))
}

/// 拒绝许可和不支持视觉时不发送任何图片。
#[test]
fn vision_capability_and_permission_gate_the_request() {
    for (model, permission, approve, hint) in [("gpt-4o", PermissionMode::Auto, false, "用户拒绝"),
        ("deepseek-chat", PermissionMode::Full, false, "图片理解"),
        ("gpt-4o", PermissionMode::Auto, true, "image_url")] {
        let fixture = Fixture::open();
        let http = MockHttpClient::default();
        let mut cfg = config(&fixture, ApiDialect::Chat);
        cfg.model = model.into();
        cfg.permission_mode = permission;
        push_calls(&http, ApiDialect::Chat, &[("render_session_pdf_pages", json!({"file":fixture.file,"pages":[1]}))]);
        push_done(&http, ApiDialect::Chat);
        let result = run(&fixture, &http, &cfg, &CancelToken::new(), |_| {}, approve);
        assert!(!result.aborted);
        let requests = requests(&http);
        let wire = requests[1].to_string();
        assert!(wire.contains(hint));
        assert_eq!(wire.contains("iVBORw0KGgo"), approve);
        if model == "deepseek-chat" { assert!(!requests[0]["tools"].to_string().contains("render_session_pdf_pages")); }
    }
}

/// 工具取消后保留检查点且不发送未完成批次的图片。
#[test]
fn cancellation_prevents_followup_with_images() {
    let fixture = Fixture::open();
    let http = MockHttpClient::default();
    let cfg = config(&fixture, ApiDialect::Chat);
    let cancel = CancelToken::new();
    push_calls(&http, ApiDialect::Chat, &[("render_session_pdf_pages", json!({"file":fixture.file,"pages":[1,2]}))]);
    let result = run(&fixture, &http, &cfg, &cancel, |event| {
        if matches!(event, AgentRunEvent::ToolCallFinished { .. }) { cancel.cancel(); }
    }, false);
    assert!(result.aborted);
    assert_eq!(http.recorded_requests().len(), 1);
    assert_eq!(fixture.store.read(&fixture.sid).unwrap().attachments.len(), 2);
}

/// 旧截图内联回执不会再次发出图片字节。
#[test]
fn legacy_inline_images_are_removed_from_requests() {
    let legacy = [json!({"images":[{"page":1,"base64":"LEAK_MARKER","dataUrl":"LEAK_MARKER"}]}).to_string(),
        "{\"images\":[{\"dataUrl\":\"LEAK_MARKER".into()];
    for content in legacy {
        let req = ChatRequest { messages: vec![ChatMessage { role:"tool".into(), content,
            name:Some("render_pdf_pages".into()), ..Default::default() }], ..Default::default() };
        for dialect in [ApiDialect::Chat, ApiDialect::Responses, ApiDialect::Messages] {
            assert!(!convert_request_body(&req, dialect).to_string().contains("LEAK_MARKER"));
        }
    }
}

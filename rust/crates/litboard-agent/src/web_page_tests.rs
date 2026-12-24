//! 学术网页工具离线回归。
use super::*;
use crate::{ApprovalLedger, PermissionMode, ToolExecutionContext, ToolOutcome, ToolRegistry};
use litboard_net::MockHttpClient;

/// 构造不访问网络的响应。
fn response(status: u16, body: &str) -> HttpResponse {
    HttpResponse { status, headers: Default::default(), body: body.as_bytes().to_vec() }
}

/// 读取中文长页，续读不发请求也不重复归档。
#[test]
fn web_snapshot_continuation() {
    let http = MockHttpClient::default();
    let html = format!("<head><title>测试</title></head><script>secret()</script><p>{}</p>", "文".repeat(6001));
    http.push_response(Ok(response(200, &html)));
    let cache = Cache::default();
    let mut args = json!({"url":"https://arxiv.org/abs/1234.5678","paperId":"p1"});
    let first = fetch(&http, &cache, &args, "s1", &CancelToken::new()).unwrap();
    assert_eq!(first["title"], "测试");
    assert_eq!(first["text"], "文".repeat(4000));
    assert_eq!(first["nextOffset"], 4000);
    assert_eq!(first["body"], "文".repeat(6001));
    args["offset"] = first["nextOffset"].clone();
    let second = fetch(&http, &cache, &args, "s1", &CancelToken::new()).unwrap();
    assert_eq!(second["text"], "文".repeat(2001));
    assert!(second["nextOffset"].is_null() && second["body"].is_null());
    assert_eq!(http.recorded_requests().len(), 1);
    assert!(cache.lookup("s2", args["url"].as_str().unwrap()).is_none());
}

/// 错误响应和越域跳转均不得进入缓存。
#[test]
fn web_snapshot_rejects_bad_responses() {
    let url = "https://arxiv.org/abs/1234.5678";
    for body in [r#"{"errors":[{"message":"失败"}],"text":"bad"}"#, r#"{"text":"bad","final_url":"https://example.com/"}"#] {
        let http = MockHttpClient::default();
        http.push_response(Ok(response(200, body)));
        assert!(download(&http, url, &CancelToken::new()).is_err());
    }
    let http = MockHttpClient::default();
    for location in ["/step", "//example.com/blocked"] {
        let mut redirect = response(302, "");
        redirect.headers.insert("location".into(), location.into());
        http.push_response(Ok(redirect));
    }
    assert!(download(&http, url, &CancelToken::new()).is_err());
    assert_eq!(http.recorded_requests().len(), 2);
    assert_eq!(http.recorded_requests()[1].url, "https://arxiv.org/step");
}

/// 自动模式未批准时禁止归档和联网。
#[test]
fn web_snapshot_requires_approval() {
    let mut registry = ToolRegistry::default();
    registry.register_read_tool("fetch_page", "网页", true, false, |_, _| panic!("未批准时不得抓取"));
    registry.mark_web_page();
    let mut ctx = ToolExecutionContext { session_id:"s1", turn_id:"t", call_id:"c", permission_mode:PermissionMode::Auto,
        approvals:&mut ApprovalLedger::default(), cancel:&CancelToken::new() };
    for arg in [json!({"paperId":"p1"}), json!({"sessionId":"s1"}), json!({"saveToSession":true})] {
        assert!(matches!(registry.execute("fetch_page", &arg, &mut ctx), Err(AgentError::ApprovalRequired { .. })));
    }
    assert!(matches!(registry.execute("fetch_page", &json!({"sessionId":"s2"}), &mut ctx), Err(AgentError::CrossSessionForbidden(_))));
    registry.register_read_tool("fetch_page", "网页", true, false, |_, _| Ok(json!({"body":"正文"})));
    registry.mark_web_page();
    ctx.permission_mode = PermissionMode::Full;
    let result = registry.execute("fetch_page", &json!({"sessionId":"s1"}), &mut ctx).unwrap();
    assert!(matches!(result, ToolOutcome::DomainCommand { .. }));
}

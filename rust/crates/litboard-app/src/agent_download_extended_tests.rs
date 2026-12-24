//! LitMCP 兼容入口与共享候选源接线验证。
use super::*;

/// 验证兼容下载入口采用会话域命令并拒绝项目落盘。
#[test]
fn litmcp_download_alias_executes_same_session_domain_with_project_guard() {
    use litboard_agent::{ApprovalLedger, ToolExecutionContext, ToolOutcome, ToolRegistry, register_download_tools};
    let (_dir, mut app) = fixture();
    seed_works(&app, &[research_work("W123456", "10.1000/first")]);
    let (entry, _) = app.agent_store.create("Alias", "mock").unwrap();
    let mut registry = ToolRegistry::default();
    register_download_tools(&mut registry);
    let http = MockHttpClient::default();
    let cancel = CancelToken::new();
    let mut ledger = ApprovalLedger::default();
    let mut ctx = ToolExecutionContext { session_id: &entry.id, turn_id: "test-turn", call_id: "test-alias", permission_mode: PermissionMode::Auto, approvals: &mut ledger, cancel: &cancel };
    let args = json!({"work_ids":"W123456"});
    assert!(registry.execute("download_pdf", &args, &mut ctx).is_err());
    ctx.permission_mode = PermissionMode::Full;
    let ToolOutcome::DomainCommand { command, .. } = registry.execute("download_pdf", &json!({"work_ids":"W123456","save_to_project":true}), &mut ctx).unwrap() else { panic!("domain command required") };
    let rejected = PreparedDownloads::prepare(&command, app.research_db.as_deref(), &http, &PdfAccess::default(), &cancel, || PermissionMode::Full, false);
    assert!(rejected.err().unwrap().contains("仅支持保存到当前会话"));
    assert!(http.recorded_requests().is_empty());
    let ToolOutcome::DomainCommand { command, .. } = registry.execute("download_pdf", &args, &mut ctx).unwrap() else { panic!("domain command required") };
    http.push_response(Ok(pdf_response()));
    let files = PreparedDownloads::prepare(&command, app.research_db.as_deref(), &http, &PdfAccess::default(), &cancel, || PermissionMode::Full, false).unwrap();
    app.permission_mode = PermissionMode::Full;
    let result = app.commit_agent_downloads(&entry.id, files, &cancel, false).unwrap();
    assert_eq!(result["ok"], true, "{result}");
    assert_eq!(result["results"][0]["workId"], "W123456");
    assert_eq!(app.workspace_ref().papers.len(), 1);
    assert_eq!(app.agent_store.read(&entry.id).unwrap().attachments.len(), 1);
}

/// 验证逗号分隔下载报告缺失文献并复用候选源解析。
#[test]
fn compatible_csv_download_reports_missing_work_and_uses_shared_resolution() {
    let (_dir, mut app) = fixture();
    let mut work = research_work("W123456", "10.1000/first");
    work.oa_url.clear();
    seed_works(&app, &[work]);
    let (entry, _) = app.agent_store.create("CSV", "mock").unwrap();
    let cmd = CommandEnvelope::new(RequestId::new("csv-test").unwrap(), "library:download-pdfs", JsonPayload::new(json!({"tool":"download_pdf","args":{"work_ids":"W123456, W999999"}}).to_string()));
    let http = MockHttpClient::default();
    http.push_response(Ok(HttpResponse { status:200, headers:Default::default(), body:json!({"id":"W123456","doi":"10.1000/first","locations":[{"pdf_url":"https://repository.example/open.pdf"}]}).to_string().into_bytes() }));
    http.push_response(Ok(pdf_response()));
    let cancel = CancelToken::new();
    let files = PreparedDownloads::prepare(&cmd, app.research_db.as_deref(), &http, &PdfAccess::default(), &cancel, || PermissionMode::Auto, true).unwrap();
    let result = app.commit_agent_downloads(&entry.id, files, &cancel, true).unwrap();
    assert_eq!(result["ok"], false);
    assert_eq!(result["count"], 1);
    let items = result["results"].as_array().unwrap();
    assert!(items.iter().any(|row| row["workId"] == "W999999" && row["ok"] == false));
    assert!(items.iter().any(|row| row["workId"] == "W123456" && row["source"] == "openalex" && row["ok"] == true));
    assert_eq!(http.recorded_requests().len(), 2);
    assert_eq!(app.workspace_ref().papers.len(), 1);
}

/// 验证模型可见的兼容下载工具参数及默认值。
#[test]
fn litmcp_download_alias_schema_is_model_visible() {
    let definitions = litboard_agent::research_tool_definitions();
    let alias = definitions.iter().find(|definition| definition.name == "download_pdf").unwrap();
    assert_eq!(alias.parameters["required"], json!(["work_ids"]));
    assert_eq!(alias.parameters["properties"]["save_to_project"]["default"], false);
    assert!(alias.parameters["properties"].get("output_dir").is_none());
    assert!(definitions.iter().any(|definition| definition.name == "download_pdfs"));
}

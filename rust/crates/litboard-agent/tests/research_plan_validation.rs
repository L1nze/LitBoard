//! 调研计划依赖与会话证据回归。

use litboard_agent::{ChatMessage, SessionStore, ToolCall, ToolFunctionCall, validate_plan_update};
use litboard_agent::plan::{PlanStepStatus, register_session_plan_tools, restore_session_plan};
use serde_json::{Value, json};
use std::{fs, path::PathBuf, sync::{Arc, Mutex}};

#[path = "research_plan_validation/runtime.rs"]
mod runtime;

/// 未完成的依赖与循环必须拒绝。
#[test]
fn rejects_unfinished_and_cyclic_dependencies() {
    let mut plan = json!({"goal":"核对结果","steps":[
        {"id":"read","content":"读原文","status":"pending"},
        {"id":"verify","content":"核对实验","status":"in_progress","dependsOn":["read"]}
    ]});
    assert!(validate_plan_update(&plan, &[]).is_err());
    plan["steps"][1]["status"] = json!("pending");
    plan["steps"][0]["dependsOn"] = json!(["verify"]);
    assert!(validate_plan_update(&plan, &[]).is_err());
}

/// 孤立工具回执不能作为当前会话证据。
#[test]
fn rejects_orphan_evidence_receipts() {
    let receipt = ChatMessage {
        role: "tool".into(), name: Some("find_literature".into()),
        tool_call_id: Some("foreign_call".into()), content: "{\"ok\":true}".into(),
        ..Default::default()
    };
    let plan = json!({"goal":"核对结果","steps":[
        {"content":"检索文献","status":"completed","evidenceIds":["c1"]}
    ]});
    assert!(validate_plan_update(&plan, &[receipt]).is_err());
}

/// 只接受同轮成功且配对的工具结果。
#[test]
fn rejects_cancelled_failed_and_wrong_turn_evidence() {
    let plan = json!({"goal":"核对结果","steps":[{"content":"检索","status":"completed","evidenceCallIds":["call_real"]}]});
    for body in [json!({"cancelled":true}), json!({"status":"interrupted"}), json!({"ok":false}),
        json!({"results":[{"status":"failed"}]}), json!({"renderedPages":[],"failures":["unreadable"]})]
    {
        assert!(validate_plan_update(&plan, &pair("call_real", "search_library", body)).is_err());
    }
    let mut messages = pair("call_real", "search_library", json!({"count":0}));
    assert!(validate_plan_update(&plan, &messages).is_ok());
    messages[1].turn_id = Some("other-turn".into());
    assert!(validate_plan_update(&plan, &messages).is_err());
    assert!(validate_plan_update(&plan, &[]).is_err());
}

/// 拒绝跨会话附件并在重开时撤销失效完成状态。
#[test]
fn restores_only_registered_live_artifacts() {
    let tmp = Temp::new();
    let store = SessionStore::at_workspace_root(&tmp.0);
    let (session, mut doc) = store.create("plan", "mock").unwrap();
    let (other, _) = store.create("other", "mock").unwrap();
    let record = store.save_attachment(&session.id, "report.md", b"evidence", "text/markdown", "report").unwrap();
    store.save_attachment(&other.id, "report.md", b"different", "text/markdown", "report").unwrap();
    let proposal = json!({"goal":"结果","steps":[
        {"id":"source","content":"登记证据","status":"completed","artifacts":[record.rel_path]},
        {"id":"check","content":"核对证据","status":"in_progress","dependsOn":["source"]}
    ]});
    let value = submit(&store, &session.id, &proposal).unwrap();
    assert!(submit(&store, &other.id, &value["plan"]).is_err());
    doc.messages = pair("plan", "update_research_plan", value);
    store.commit(&session.id, doc).unwrap();
    let reopen = || restore_session_plan(&store, &session.id, &store.read(&session.id).unwrap().messages).unwrap();
    assert_eq!(reopen().steps[0].status, PlanStepStatus::Completed);
    assert_eq!(reopen().steps[1].status, PlanStepStatus::InProgress);
    let (_, path) = store.registered_attachment(&session.id, &record.id).unwrap();
    fs::remove_file(path).unwrap();
    assert!(reopen().steps.iter().all(|step| step.status == PlanStepStatus::Blocked));
    assert!(submit(&store, &session.id, &proposal).is_err());
}

/// 以实际会话注册和校验计划产物。
fn submit(store: &SessionStore, session: &str, args: &Value) -> Result<Value, litboard_agent::AgentError> {
    use litboard_agent::{ApprovalLedger, PermissionMode, ToolExecutionContext, ToolOutcome, ToolRegistry};
    let mut registry = ToolRegistry::default();
    register_session_plan_tools(&mut registry, Arc::new(Mutex::new(None)), Arc::new(Mutex::new(Vec::new())), store.clone());
    let mut ctx = ToolExecutionContext { session_id: session, turn_id: "turn", call_id: "plan", permission_mode: PermissionMode::Full,
        cancel: &litboard_net::CancelToken::new(), approvals: &mut ApprovalLedger::default() };
    let ToolOutcome::ReadOnly(value) = registry.execute("update_research_plan", args, &mut ctx)? else { panic!() };
    Ok(value)
}

/// 构造同轮工具调用及其唯一回执。
fn pair(id: &str, tool: &str, result: Value) -> Vec<ChatMessage> {
    vec![ChatMessage { role: "assistant".into(), turn_id: Some("turn".into()), tool_calls: vec![ToolCall {
        id: id.into(), function: ToolFunctionCall { name: tool.into(), arguments: "{}".into() }, ..Default::default()
    }], ..Default::default() }, ChatMessage { role: "tool".into(), name: Some(tool.into()), tool_call_id: Some(id.into()),
        content: result.to_string(), turn_id: Some("turn".into()), ..Default::default() }]
}

struct Temp(PathBuf);

impl Temp {
    /// 创建隔离的普通系统临时目录。
    fn new() -> Self {
        let id = litboard_agent::session_types::generate_session_id();
        let path = std::env::temp_dir().join(format!("litboard-plan-{id}"));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for Temp {
    /// 移除本用例的文件。
    fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); }
}

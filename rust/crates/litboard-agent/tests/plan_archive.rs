//! 当前会话压缩后恢复计划与证据的独立回归。

use litboard_agent::{ChatMessage, CheckpointManager, SessionStore, compact_session_with_archive};
use litboard_agent::plan::{PlanStepStatus, ResearchPlan, restore_session_plan};
use serde_json::{Value, json};

struct Fixture {
    dir: std::path::PathBuf,
    store: SessionStore,
    id: String,
}

impl Drop for Fixture {
    /// 删除本用例创建的临时目录。
    fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.dir); }
}

impl Fixture {
    /// 创建隔离会话和实际计划回执。
    fn new(whole: bool, result: Value) -> Self {
        let dir = std::env::temp_dir().join(litboard_agent::session_types::generate_session_id());
        std::fs::create_dir(&dir).unwrap();
        let store = SessionStore::at_workspace_root(&dir);
        let (entry, mut doc) = store.create("plan", "mock").unwrap();
        doc.messages = vec![user(&"旧对话".repeat(3000))];
        doc.messages.extend(pair("real_search", "search_library", result));
        if !whole { doc.messages.push(user("新计划")); }
        doc.messages.extend(pair("plan_call", "update_research_plan", receipt("real_search")));
        doc.messages.extend([user("新问题"), user("最近问题")]);
        store.commit(&entry.id, doc).unwrap();
        Self { dir, store, id: entry.id }
    }

    /// 在运行锁中实际归档并压缩。
    fn compress(&self, keep: usize) -> String {
        let (archive, result) = compact_session_with_archive(&self.store, &self.id, keep).unwrap().unwrap();
        assert!(result.after_tokens < result.before_tokens);
        archive.id
    }

    /// 在当前会话中续写或改写消息。
    fn change(&self, edit: impl FnOnce(&mut Vec<ChatMessage>)) {
        let mut doc = self.store.read(&self.id).unwrap();
        edit(&mut doc.messages);
        self.store.commit(&self.id, doc).unwrap();
    }

    /// 从新的存储实例恢复会话。
    fn reopen(&self) -> Option<ResearchPlan> {
        let store = SessionStore::at_workspace_root(&self.dir);
        let doc = CheckpointManager::new(store.clone()).load_and_recover(&self.id).unwrap().document;
        restore_session_plan(&store, &doc.id, &doc.messages)
    }
}

/// 生成普通用户消息。
fn user(text: &str) -> ChatMessage {
    ChatMessage { role: "user".into(), content: text.into(), ..Default::default() }
}

/// 生成配对的实际工具消息。
fn pair(id: &str, name: &str, result: Value) -> Vec<ChatMessage> {
    serde_json::from_value(json!([
        {"role":"assistant","turnId":"t","tool_calls":[{"id":id,"function":{"name":name,"arguments":"{}"}}]},
        {"role":"tool","turnId":"t","name":name,"tool_call_id":id,"content":result.to_string()}
    ])).unwrap()
}

/// 生成带前置依赖的计划更新。
fn receipt(id: &str) -> Value {
    json!({"ok":true,"plan":{"goal":"调研","steps":[
        {"id":"search","content":"检索","status":"completed","evidenceCallIds":[id]},
        {"id":"verify","content":"核对","dependsOn":["search"],"status":"in_progress"}
    ]}})
}

/// 整份计划归档后恢复最近合法更新。
#[test]
fn whole_plan() {
    let f = Fixture::new(true, json!({"count":1}));
    let before = f.reopen().unwrap();
    f.compress(2);
    let after = f.reopen().expect("整份计划归档后丢失");
    assert_eq!(after, before);
}

/// 仅前置证据进入归档时保留依赖。
#[test]
fn evidence_only() {
    let f = Fixture::new(false, json!({"count":1}));
    assert_eq!(f.reopen().unwrap().steps[0].status, PlanStepStatus::Completed);
    f.compress(4);
    let after = f.reopen().unwrap();
    assert_eq!(after.steps[0].status, PlanStepStatus::Completed);
    assert_eq!(after.steps[1].status, PlanStepStatus::InProgress);
}

/// 第二次压缩仍能核验前一份归档。
#[test]
fn two_rounds() {
    let f = Fixture::new(false, json!({"count":1}));
    let original = f.reopen().unwrap();
    f.compress(4);
    f.change(|m| m.extend([user(&"新对话".repeat(3000)), user("当前问题"), user("补充")]));
    f.compress(2);
    assert_eq!(f.reopen().unwrap(), original);
    let current = f.store.read(&f.id).unwrap();
    assert_eq!(current.plan_archives.len(), 2);
    assert!(!current.messages.iter().any(|m| m.role == "tool"));
}

/// 拒绝旧分支、重写历史和显式清除。
#[test]
fn branch_edits_and_clear() {
    let f = Fixture::new(true, json!({"count":1}));
    f.compress(2);
    let old = f.store.read(&f.id).unwrap();
    let (branch, mut doc) = f.store.fork(&f.id, None, None).unwrap();
    assert!(doc.plan_archives.is_empty());
    doc.plan_archives = old.plan_archives.clone();
    let saved = f.store.commit(&branch.id, doc).unwrap();
    assert!(restore_session_plan(&f.store, &branch.id, &saved.messages).is_none());
    assert!(f.reopen().is_some());
    f.change(|m| m[1].content = "改写前缀".into());
    assert!(f.reopen().is_none());
    f.store.commit(&f.id, old).unwrap();
    assert!(f.reopen().is_none());
    let g = Fixture::new(true, json!({"count":1}));
    g.compress(2);
    let mut cleared = g.store.read(&g.id).unwrap();
    cleared.plan_archives.clear();
    g.store.commit(&g.id, cleared).unwrap();
    assert!(g.reopen().is_none());
}

/// 拒绝被替换、删除或跨会话复制的归档。
#[test]
fn rejects_changed_or_deleted_archive() {
    let f = Fixture::new(true, json!({"count":1}));
    let id = f.compress(2);
    let mut archive = f.store.read(&id).unwrap();
    archive.messages[2].content = json!({"count":2}).to_string();
    f.store.commit(&id, archive).unwrap();
    assert!(f.reopen().is_none());
    let g = Fixture::new(false, json!({"count":1}));
    let id = g.compress(4);
    g.store.fork(&id, None, None).unwrap();
    g.store.delete_many(&[id]).unwrap();
    assert_eq!(g.reopen().unwrap().steps[0].status, PlanStepStatus::Blocked);
}

/// 失效附件使完成项及依赖受阻。
#[test]
fn attachment_disappears() {
    let f = Fixture::new(true, json!({"count":1}));
    let record = f.store.save_attachment(&f.id, "proof.md", b"evidence", "text/markdown", "proof").unwrap();
    let (_, path) = f.store.registered_attachment(&f.id, &record.id).unwrap();
    let mut plan = receipt("real_search");
    plan["plan"]["steps"][0]["artifacts"] = json!([record.id]);
    f.change(|m| m[4].content = plan.to_string());
    f.compress(2);
    assert_eq!(f.reopen().unwrap().steps[0].status, PlanStepStatus::Completed);
    std::fs::remove_file(path).unwrap();
    assert!(f.reopen().unwrap().steps.iter().all(|step| step.status == PlanStepStatus::Blocked));
}

/// 失败、取消与中断均不能成为证据。
#[test]
fn invalid_receipts() {
    for result in [json!({"ok":false}), json!({"cancelled":true}), json!({"error":"bad"}),
        json!({"status":"interrupted"}), json!("执行中断，结果未确认")]
    {
        let f = Fixture::new(true, result);
        f.compress(2);
        assert!(f.reopen().unwrap().steps.iter().all(|s| s.status == PlanStepStatus::Blocked));
    }
}

/// 仅接受实际配对且按序出现的证据。
#[test]
fn invalid_pairs_and_order() {
    for edit in [0, 1, 2, 3] {
        let f = Fixture::new(true, json!({"count":1}));
        f.change(|m| match edit {
            0 => m[2].turn_id = Some("wrong".into()),
            1 => m[2].name = Some("wrong".into()),
            2 => m[1].tool_calls[0].id = "different".into(),
            _ => { m[1..5].rotate_left(2); }
        });
        if edit == 2 {
            assert!(compact_session_with_archive(&f.store, &f.id, 2).is_err());
            assert_eq!(f.store.list().unwrap().len(), 1);
        } else { f.compress(2); }
        assert_eq!(f.reopen().unwrap().steps[0].status, PlanStepStatus::Blocked);
    }
}

/// 最新成功计划优先于旧计划和失败回执。
#[test]
fn latest_legal_plan() {
    let f = Fixture::new(true, json!({"count":1}));
    f.compress(2);
    let mut latest = receipt("real_search");
    latest["plan"]["goal"] = json!("新计划");
    f.change(|m| {
        m.extend(pair("new", "update_research_plan", latest));
        m.extend(pair("cancelled", "update_research_plan", json!({"ok":true,"cancelled":true,"plan":receipt("real_search")["plan"]})));
    });
    assert_eq!(f.reopen().unwrap().goal, "新计划");
    assert_eq!(f.reopen().unwrap().steps[0].status, PlanStepStatus::Completed);
}

/// 重开后的读取与更新也复核归档证据。
#[test]
fn plan_tools_after_reopen() {
    use litboard_agent::{ApprovalLedger, PermissionMode, ToolExecutionContext, ToolOutcome, ToolRegistry};
    use std::sync::{Arc, Mutex};
    let f = Fixture::new(true, json!({"count":1}));
    f.compress(2);
    let doc = f.store.read(&f.id).unwrap();
    let mut tools = ToolRegistry::default();
    let history = Arc::new(Mutex::new(doc.messages));
    let plan = Arc::new(Mutex::new(f.reopen()));
    litboard_agent::plan::register_session_plan_tools(&mut tools, plan, history, f.store.clone());
    let mut ctx = ToolExecutionContext { session_id: &f.id, turn_id: "new", call_id: "r", permission_mode: PermissionMode::Full,
        cancel: &litboard_net::CancelToken::new(), approvals: &mut ApprovalLedger::default() };
    let ToolOutcome::ReadOnly(read) = tools.execute("read_research_plan", &json!({}), &mut ctx).unwrap() else { panic!() };
    assert_eq!(read["steps"][0]["status"], "completed");
    assert!(tools.execute("update_research_plan", &read, &mut ctx).is_ok());
    assert!(tools.execute("update_research_plan", &receipt("other")["plan"], &mut ctx).is_err());
}

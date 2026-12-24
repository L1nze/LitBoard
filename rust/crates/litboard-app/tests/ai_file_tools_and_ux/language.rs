//! 用同一份合成会话验证两种语言下的助手和外部工具。
use super::{bound, click, panel, render};
use litboard_ui::{AgentAction, AgentApprovalView, UiAction, UiLanguage};

#[test]
/// 切换语种后仍只拒绝当前审批。
fn bilingual_assistant_approval() {
    let (mut app, mut ctx, mut target) = panel();
    let agent = &mut app.state.agent;
    agent.messages.clear();
    agent.sessions = vec![litboard_ui::AgentSessionSummaryView {
        id: "offscreen".into(), title: "学术文献调研会话".into(),
        msg_count: 0, updated_at: String::new(),
    }];
    agent.pending_approval = Some(AgentApprovalView {
        id: "approval-1".into(), tool: "edit_file".into(),
        summary: "文献.md".into(), diff: vec!["+ 清空".into()],
    });
    agent.pending_steering = vec!["清空".into()];
    for (lang, deny, approve, clear) in [
        (UiLanguage::ZhCn, "拒绝", "批准本次", "清空"),
        (UiLanguage::EnUs, "Deny", "Approve once", "Clear"),
    ] {
        app.state.language = lang;
        render(&mut app, &mut ctx, &mut target);
        let nodes = &ctx.accessibility().nodes;
        let left = bound(nodes, deny);
        let right = bound(nodes, approve);
        assert!(left.x1 <= right.x0 && right.x1 <= 1280.0);
        assert!(bound(nodes, clear).width() > 0.0);
    }
    click(&mut app, &mut ctx, &mut target, "Deny", None);
    assert!(matches!(&app.actions[..], [UiAction::Agent(AgentAction::DenyToolCall(id))] if id == "approval-1"));
    assert_eq!(app.state.agent.sessions[0].title, "学术文献调研会话");
    assert_eq!(app.state.agent.pending_steering, ["清空"]);
}

#[test]
/// 在同一窗口切换外部工具按钮语种。
fn bilingual_tool_buttons() {
    let (mut app, mut ctx, mut target) = panel();
    app.state.integrations.word.open = true;
    render(&mut app, &mut ctx, &mut target);
    bound(&ctx.accessibility().nodes, "检测 Word");
    app.state.language = UiLanguage::EnUs;
    render(&mut app, &mut ctx, &mut target);
    let nodes = &ctx.accessibility().nodes;
    for label in ["Detect Word", "Insert bibliography", "Unlink and save a copy", "Get style"] {
        let rect = bound(nodes, label);
        assert!(rect.width() > 0.0 && rect.x1 <= 1280.0, "{label} {rect:?}");
    }
    app.state.integrations.word.open = false;
    app.state.graph_view.open = true;
    render(&mut app, &mut ctx, &mut target);
    bound(&ctx.accessibility().nodes, "Back to library");
    bound(&ctx.accessibility().nodes, "Color by year");
    app.state.language = UiLanguage::ZhCn;
    render(&mut app, &mut ctx, &mut target);
    bound(&ctx.accessibility().nodes, "返回文献库");
}

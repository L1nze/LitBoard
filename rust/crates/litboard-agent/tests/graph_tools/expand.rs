//! 显式联网补库需真实审批，构图始终离线。
use super::*;
use litboard_agent::{PermissionMode,permissions::ApprovalGrant};
use litboard_net::HttpResponse;

/// 缺失引用经批准后补库，重新构图得到新增真实边。
#[test]
fn approved_expansion_fills_missing_reference_only() {
    let h=fixture();
    let mut ledger=ApprovalLedger::default();
    let args=json!({"workIds":["W900"]});
    let original=h.call_ask("build_graph",args.clone(),&mut ledger).unwrap();
    assert_eq!(original["nodeCount"],3);
    assert!(matches!(h.call("graph_expand_references",args.clone(),PermissionMode::Auto,&mut ledger),Err(AgentError::ApprovalRequired{..})));
    assert!(h.http.recorded_requests().is_empty());
    ledger.grant(ApprovalGrant{session_id:h.session.clone(),turn_id:"turn".into(),call_id:"call".into(),tool_name:"graph_expand_references".into()});
    h.http.push_response(Ok(HttpResponse{status:200,headers:Default::default(),body:json!({"id":"https://openalex.org/W7777","title":"Real referenced source","referenced_works":["https://openalex.org/W900"]}).to_string().into_bytes()}));
    let receipt=h.call("graph_expand_references",args.clone(),PermissionMode::Auto,&mut ledger).unwrap();
    assert_eq!(receipt["stored"],1);
    let graph=h.call_ask("build_graph",args,&mut ledger).unwrap();
    assert_eq!(graph["nodeCount"],4);
    let slot=h.graph.lock().unwrap();
    let edges=&slot.as_ref().unwrap().edges;
    assert!(edges.iter().any(|e|e.from=="W900" && e.to=="W7777"));
    assert!(edges.iter().any(|e|e.from=="W7777" && e.to=="W900"));
    assert_eq!(h.http.recorded_requests().len(),1);
}

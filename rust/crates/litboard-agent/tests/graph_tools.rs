//! LitMCP 引文图工具真实注册与调研库隔离回归。

use litboard_agent::{AgentError, ApprovalLedger, research_tool_definitions};
use litboard_research::ResearchWork;
use serde_json::{Value, json};

#[path = "graph_tools/harness.rs"]
mod harness;
use harness::{Harness, fixture, work};
#[path = "graph_tools/visualize.rs"]
mod visualize;
#[path = "graph_tools/expand.rs"]
mod expand;

/// 明确选区直接构建诱导图并核对宿主注册。
#[test]
fn definitions_and_direct_selected_induced_graph() {
    let h = fixture();
    assert_registered(&h);
    let mut ledger = ApprovalLedger::default();
    let report = h
        .call_ask(
            "graph_analyze",
            json!({"work_ids":"https://openalex.org/W900,W901,W902,missing"}),
            &mut ledger,
        )
        .unwrap();
    assert_eq!(report["nodeCount"], 3);
    assert_eq!(report["edgeCount"], 1);
    assert_eq!(report["weakComponents"], 2);
    assert_eq!(report["isolatedNodes"], 1);
    assert_eq!(report["missing"], json!(["missing"]));
    assert_eq!(report["resolvedAliases"][0]["workId"], "W900");
    assert_eq!(report["rankings"]["inDegree"]["items"][0]["id"], "W901");
    let slot = h.graph.lock().unwrap();
    assert_eq!(slot.as_ref().unwrap().meta.depth, 0);
    assert!(!slot.as_ref().unwrap().nodes.iter().any(|n| n.id == "W999"));
    assert!(h.http.recorded_requests().is_empty());
}

/// 核对四个工具的模型定义和权限策略。
fn assert_registered(h: &Harness) {
    for name in [
        "build_graph",
        "graph_analyze",
        "graph_neighbors",
        "graph_visualize",
    ] {
        assert!(research_tool_definitions().iter().any(|d| d.name == name));
        let spec = h.registry.spec_of(name).unwrap();
        assert!(!spec.policy.is_network);
        assert_eq!(spec.policy.is_write, name == "graph_visualize");
    }
}

/// 跨分页读取种子，并验证新旧建图参数兼容。
#[test]
fn build_graph_uses_real_seed_aliases_past_first_page_and_preserves_legacy() {
    let h = fixture();
    let mut ledger = ApprovalLedger::default();
    let report = h
        .call_ask(
            "build_graph",
            json!({"seedIds":["doi:10.1234/seed","W950","absent"],"depth":1}),
            &mut ledger,
        )
        .unwrap();
    assert_eq!(report["seedCount"], 1);
    assert_eq!(report["nodeCount"], 2);
    assert_eq!(report["missing"], json!(["absent"]));
    assert_eq!(report["resolvedAliases"].as_array().unwrap().len(), 2);
    let graph = h.graph.lock().unwrap().clone().unwrap();
    assert!(graph.nodes.iter().any(|n| n.id == "W900" && n.seed));
    assert!(graph.nodes.iter().any(|n| n.id == "W901" && !n.seed));
    assert_legacy_build(&h, &mut ledger);
    assert_eq!(h.attachments(), 0);
}

/// 验证旧数组参数及新蛇形参数的深度和上限。
fn assert_legacy_build(h: &Harness, ledger: &mut ApprovalLedger) {
    let report = h
        .call_ask("build_graph", json!({"workIds":["W902"],"depth":0}), ledger)
        .unwrap();
    assert_eq!(report["nodeCount"], 1);
    let report = h
        .call_ask(
            "build_graph",
            json!({"seed_ids":["W900"],"max_nodes":20,"depth":2}),
            ledger,
        )
        .unwrap();
    assert_eq!(report["nodeCount"], 3);
}

/// 未建立共享图时验证邻接范围、孤立节点和方向校验。
#[test]
fn neighbors_before_build_supports_both_scopes_isolates_and_direction() {
    let h = fixture();
    let mut ledger = ApprovalLedger::default();
    assert!(h.graph.lock().unwrap().is_none());
    assert_neighbors_scopes(&h, &mut ledger);
    let legacy = h
        .call_ask(
            "graph_neighbors",
            json!({"workIds":["W900","W901"],"direction":"in"}),
            &mut ledger,
        )
        .unwrap();
    assert!(legacy["out"].is_null());
    assert_eq!(legacy["in"]["count"], 2);
    assert!(h.graph.lock().unwrap().is_none());
    assert!(
        h.call_ask(
            "graph_neighbors",
            json!({"work_ids":"W900","direction":"sideways"}),
            &mut ledger
        )
        .is_err()
    );
}

/// 分别核对全库邻居和所选诱导邻接的计数及缺失项。
fn assert_neighbors_scopes(h: &Harness, ledger: &mut ApprovalLedger) {
    let result = h
        .call_ask(
            "graph_neighbors",
            json!({"workId":"10.1234/seed","direction":"both"}),
            ledger,
        )
        .unwrap();
    assert_eq!(result["scope"], "library");
    assert_eq!(result["referencesInGraph"], json!(["W901"]));
    assert_eq!(result["citedByInGraph"], json!(["W999"]));
    assert_eq!(result["out"]["externalNotInLibrary"], 1);
    let other = h
        .call_ask(
            "graph_neighbors",
            json!({"work_ids":"W900,W901,W902,missing","direction":"out"}),
            ledger,
        )
        .unwrap();
    assert_eq!(other["scope"], "selected");
    assert!(other["in"].is_null());
    assert_eq!(other["out"]["count"], 1);
    assert_eq!(other["out"]["outsideSelection"], 1);
    assert_eq!(other["neighbors"][2]["out"]["count"], 0);
    assert_eq!(other["missing"], json!(["missing"]));
}

/// 完整分析 130 篇并核对有向链的中介度。
#[test]
fn graph_analyze_full_selected_set_and_directed_betweenness() {
    let mut rows: Vec<_> = (1..=130)
        .map(|i| work(&format!("W{i}"), &format!("Selected {i}"), i, &[]))
        .collect();
    rows[0].refs = vec!["W2".into()];
    rows[1].refs = vec!["W3".into()];
    let h = Harness::new(&rows);
    let mut ledger = ApprovalLedger::default();
    let ids: Vec<_> = rows.iter().map(|w| w.id.clone()).collect();
    let value = h
        .call_ask("graph_analyze", json!({"work_ids":ids}), &mut ledger)
        .unwrap();
    assert_eq!(value["nodeCount"], 130);
    assert_eq!(value["hiddenNodes"], 0);
    assert_eq!(value["weakComponents"], 128);
    assert_eq!(value["isolatedNodes"], 127);
    assert_eq!(value["rankings"]["betweenness"]["items"][0]["id"], "W2");
    assert!(value.to_string().chars().count() <= 11_500);
    assert_eq!(
        h.db.with_db(|db| db.get_works(&["W130".into()]).unwrap())
            .len(),
        1
    );
}

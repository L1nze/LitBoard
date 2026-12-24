//! 实际审批、会话附件和独立 HTML 数据转义回归。

use super::*;

/// 验证宿主授权、附件登记及审批消费。
#[test]
fn export_requires_real_approval_and_rejects_paths_and_cross_session() {
    let h = fixture();
    let mut ledger = ApprovalLedger::default();
    let args = json!({"work_ids":"W900,W901,W902","approved":true});
    assert_export_denials(&h, &mut ledger, &args);
    h.grant(&mut ledger);
    let receipt = h.export(args.clone(), &mut ledger).unwrap();
    assert_eq!(receipt["nodeCount"], 3);
    assert_eq!(receipt["offline"], true);
    assert_attachment(&h, &receipt);
    assert!(!ledger.is_granted(&h.session, "turn", "call", "graph_visualize"));
    assert!(matches!(
        h.export(args, &mut ledger),
        Err(AgentError::ApprovalRequired { .. })
    ));
    assert_eq!(h.attachments(), 1);
    assert!(h.http.recorded_requests().is_empty());
}

/// 检查模型伪造审批、跨会话和任意路径均不写附件。
fn assert_export_denials(h: &Harness, ledger: &mut ApprovalLedger, args: &Value) {
    assert!(matches!(
        h.export(args.clone(), ledger),
        Err(AgentError::ApprovalRequired { .. })
    ));
    assert_eq!(h.attachments(), 0);
    h.grant(ledger);
    let wrong = json!({"work_ids":"W900","sessionId":"not-current"});
    assert!(matches!(
        h.export(wrong, ledger),
        Err(AgentError::CrossSessionForbidden(_))
    ));
    let forbidden = json!({"work_ids":"W900","output_dir":"../outside"});
    assert!(h.export(forbidden, ledger).is_err());
    assert_eq!(h.attachments(), 0);
}

/// 核对当前会话内登记的相对路径、ID、类型及文件存在性。
fn assert_attachment(h: &Harness, receipt: &Value) {
    let file = receipt["file"].as_str().unwrap();
    assert!(file.starts_with("附件/") && file.ends_with(".html"));
    assert!(!file.contains(".."));
    let doc = h.store.read(&h.session).unwrap();
    assert_eq!(doc.attachments[0].rel_path, file);
    assert_eq!(
        doc.attachments[0].id,
        receipt["attachmentId"].as_str().unwrap()
    );
    assert_eq!(doc.attachments[0].mime, "text/html");
    assert!(h.session_dir.join(file).is_file());
}

/// 从导出 HTML 提取内嵌的 JSON 图数据。
fn graph_data(html: &str) -> Value {
    let marker = "<script type=\"application/json\" id=\"graph-data\">";
    let data = html
        .split_once(marker)
        .unwrap()
        .1
        .split_once("</script>")
        .unwrap()
        .0;
    serde_json::from_str(data).unwrap()
}

/// 验证恶意题录仅作为数据展示，单文件支持离线交互。
#[test]
fn html_is_single_file_safe_data_and_offline_interactive() {
    let hostile = hostile_work();
    let h = Harness::new(&[hostile.clone(), work("W801", "Second", 5, &[])]);
    let mut ledger = ApprovalLedger::default();
    h.grant(&mut ledger);
    let receipt = h
        .export(json!({"work_ids":"W800,W801,missing"}), &mut ledger)
        .unwrap();
    let html =
        std::fs::read_to_string(h.session_dir.join(receipt["file"].as_str().unwrap())).unwrap();
    assert_safe_html(&html);
    assert_hostile_data(&graph_data(&html), &hostile);
    assert_eq!(receipt["bytes"], html.len());
}

/// 构造包含脚本、HTML 特殊字符与凭据哨兵的合成题录。
fn hostile_work() -> ResearchWork {
    let mut hostile = work(
        "W800",
        "</script><script>globalThis.injection=true</script>",
        50,
        &["W801"],
    );
    hostile.authors[0].name = "<img src=x onerror=alert(1)>".into();
    hostile.abstract_text = "A& B <b>not markup</b> \u{2028} \u{2029}".into();
    hostile.oa_url = "https://example.invalid/pdf?secretKey=PRIVATE_CREDENTIAL_SENTINEL".into();
    hostile.page_url = "https://example.invalid?token=PRIVATE_CREDENTIAL_SENTINEL".into();
    hostile
}

/// 确认导出无敏感 URL、HTML 注入或外部资源，但保留交互逻辑。
fn assert_safe_html(html: &str) {
    assert!(!html.contains("PRIVATE_CREDENTIAL_SENTINEL"));
    assert!(!html.contains("MAIN LIBRARY SENTINEL"));
    assert!(!html.contains("</script><script>globalThis.injection"));
    assert!(!html.contains("<img src=x onerror"));
    assert!(
        !html.contains("<script src=") && !html.contains("<link rel=") && !html.contains("fetch(")
    );
    assert!(
        html.contains("connect-src 'none'")
            && html.contains("pointermove")
            && html.contains("addEventListener('wheel'")
            && html.contains("textContent")
    );
}

/// 校验图数据还原原始题录、引用边及缺失统计。
fn assert_hostile_data(data: &Value, hostile: &ResearchWork) {
    assert_eq!(data["nodes"].as_array().unwrap().len(), 2);
    assert_eq!(data["nodes"][0]["title"], hostile.title);
    assert_eq!(data["nodes"][0]["authors"][0], hostile.authors[0].name);
    assert_eq!(data["edges"][0], json!({"from":"W800","to":"W801"}));
    assert_eq!(data["missing"], 1);
}

/// 验证重要节点截取且取消导出不创建额外附件。
#[test]
fn visualization_caps_important_nodes_cancel_never_creates_attachment() {
    let rows: Vec<_> = (1..=130)
        .map(|i| work(&format!("W{i}"), &format!("Paper {i}"), i, &[]))
        .collect();
    let h = Harness::new(&rows);
    let mut ledger = ApprovalLedger::default();
    let args = json!({"work_ids":rows.iter().map(|w|w.id.clone()).collect::<Vec<_>>()});
    h.grant(&mut ledger);
    let receipt = h.export(args.clone(), &mut ledger).unwrap();
    assert_eq!(receipt["nodeCount"], 120);
    assert_eq!(receipt["totalNodes"], 130);
    assert_eq!(receipt["hiddenNodes"], 10);
    assert_visualized_nodes(&h, &receipt);
    h.grant(&mut ledger);
    h.cancel.cancel();
    assert!(matches!(
        h.export(args, &mut ledger),
        Err(AgentError::Cancelled)
    ));
    assert_eq!(h.attachments(), 1);
}

/// 检查实际附件中的节点截取顺序。
fn assert_visualized_nodes(h: &Harness, receipt: &Value) {
    let data = graph_data(
        &std::fs::read_to_string(h.session_dir.join(receipt["file"].as_str().unwrap())).unwrap(),
    );
    assert_eq!(data["nodes"].as_array().unwrap().len(), 120);
    assert!(
        data["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n["id"] == "W130")
    );
    assert!(
        !data["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n["id"] == "W1")
    );
}

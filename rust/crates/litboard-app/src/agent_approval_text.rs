//! 仅处理宿主生成的审批说明，保留路径和原始参数。

/// 翻译工具固定前缀，遇到未知格式时保留原始说明。
pub(super) fn describe(tool: &str, summary: String) -> String {
    let Some(details) = summary.strip_prefix(tool).and_then(|text| text.strip_prefix('（')) else {
        return summary;
    };
    let reason = match tool {
        "edit_file" => details.strip_prefix("写入本地路径 ").map(|rest| format!("(Write to local path {rest}")),
        "read_file" | "search_files" => details.strip_prefix("访问本地路径 ").map(|rest| format!("(Access local path {rest}")),
        _ => None,
    };
    let description = reason.or_else(|| {
        [
            ("涉及敏感写入或正式文献库变更）：", "Sensitive write or library change: "),
            ("当前处于「请求批准」模式）：", "Approval requested in Ask mode: "),
            ("将指定附件的图像交给当前模型）：", "Send images from the specified attachment to the current model: "),
        ].into_iter().find_map(|(zh, en)| details.strip_prefix(zh).map(|rest| format!("{en}{rest}")))
    });
    description.unwrap_or(summary)
}

#[test]
/// 路径与参数即使包含同样的提示也保持原文。
fn approval_preserves_user_text() {
    let path = "D:/写入本地路径 目录/文献.md";
    let args = "{\"text\":\"涉及敏感写入或正式文献库变更\"}";
    let original = format!("edit_file（写入本地路径 {path}）：{args}");
    assert_eq!(describe("edit_file", original), format!("(Write to local path {path}）：{args}"));
    assert_eq!(describe("edit_file", args.into()), args);
}

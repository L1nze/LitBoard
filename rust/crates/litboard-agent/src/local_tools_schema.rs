//! 本地文献库工具 JSON Schema 定义（供模型工具调用声明使用）。

use crate::convert::ToolDefinition;
use serde_json::{Value, json};

/// 构造单个工具定义条目。
fn tool_def(name: &str, description: &str, parameters: Value) -> ToolDefinition {
    ToolDefinition { name: name.into(), description: description.into(), parameters }
}

/// 返回全部 4 个本地只读文献库工具定义。
fn read_tool_definitions() -> Vec<ToolDefinition> {
    vec![
        tool_def("search_library", "按关键词、标签、阅读状态或年份检索本地文献库，返回匹配文献摘要列表。", json!({
            "type": "object",
            "properties": {
                "query": { "type": "string", "description": "标题/作者/摘要/期刊关键词" },
                "tag": { "type": "string", "description": "按标签过滤" },
                "status": { "type": "string", "enum": ["unread", "reading"] },
                "year": { "type": "integer", "description": "按发表年份过滤" },
                "limit": { "type": "integer", "description": "最大返回条数（默认 10，上限 30）" }
            }
        })),
        tool_def("get_paper_detail", "读取指定文献的完整元数据、摘要、标签、文件夹、附件、批注与阅读笔记。", json!({
            "type": "object", "required": ["paperId"],
            "properties": { "paperId": { "type": "string", "description": "文献 ID" } }
        })),
        tool_def("read_paper_fulltext", "按页码区间与 fromChar 字符偏移分页续读文献全文（基于 FulltextStore）。", json!({
            "type": "object", "required": ["paperId"],
            "properties": {
                "paperId": { "type": "string" }, "attachmentId": { "type": "string" },
                "fromPage": { "type": "integer" }, "toPage": { "type": "integer" },
                "fromChar": { "type": "integer" }, "capChars": { "type": "integer" }
            }
        })),
        tool_def("list_folders_and_tags", "列出本地文献库中的全部目录树节点与常用标签及其命中文献数。", json!({
            "type": "object", "properties": {}
        })),
    ]
}

/// 返回全部 3 个本地写入类工具定义（均走权限审批与 `CommandEnvelope`）。
fn write_tool_definitions() -> Vec<ToolDefinition> {
    vec![
        tool_def("update_paper_tags", "增删或替换指定文献的标签集合（写入操作，按权限模式需用户审批）。", json!({
            "type": "object", "required": ["paperId"],
            "properties": {
                "paperId": { "type": "string" },
                "addTags": { "type": "array", "items": { "type": "string" } },
                "removeTags": { "type": "array", "items": { "type": "string" } },
                "setTags": { "type": "array", "items": { "type": "string" } }
            }
        })),
        tool_def("append_paper_note", "向指定文献追加 Markdown 阅读笔记（写入操作，按权限模式需用户审批）。", json!({
            "type": "object", "required": ["paperId", "content"],
            "properties": {
                "paperId": { "type": "string" },
                "title": { "type": "string" },
                "content": { "type": "string" }
            }
        })),
        tool_def("set_paper_status", "修改指定文献阅读状态为 unread 或 reading（写入操作，按权限模式需用户审批）。", json!({
            "type": "object", "required": ["paperId", "status"],
            "properties": {
                "paperId": { "type": "string" },
                "status": { "type": "string", "enum": ["unread", "reading"] }
            }
        })),
    ]
}

/// 返回下发给 LLM 的全部 7 个本地文献库工具 Schema 定义（4 只读 + 3 写入）。
pub fn local_tool_definitions() -> Vec<ToolDefinition> {
    let mut defs = read_tool_definitions();
    defs.extend(write_tool_definitions());
    defs
}

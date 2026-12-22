//! 声明本地文件工具的模型参数。

use crate::ToolDefinition;
use serde_json::{Value, json};

/// 返回本地文件工具的模型定义。
pub fn file_tool_definitions() -> Vec<ToolDefinition> {
    vec![
        definition("search_files", "检索本地文件名和 UTF-8 正文。path 可用文档、桌面、相对路径或绝对路径。", json!({
            "path": {"type": "string"}, "glob": {"type": "string"},
            "pattern": {"type": "string"}, "literal": {"type": "boolean"},
            "ignoreCase": {"type": "boolean"},
            "limit": {"type": "integer", "minimum": 1, "maximum": 100, "default": 40}
        })),
        definition("read_file", "读取本地 UTF-8 文本或列目录，也可用 paperId 和 attachmentId 读取文本附件。用 nextOffset 续读，保留 revision 用于修改。", json!({
            "path": {"type": "string"}, "offset": {"type": "integer", "minimum": 0},
            "paperId": {"type": "string"}, "attachmentId": {"type": "string"}
        })),
        definition("edit_file", "创建本地文本或精确替换一处已读片段。修改须带 read_file 返回的 revision 和唯一 oldText。桌面示例：桌面/报告.txt。成功后使用返回的 Markdown link。", json!({
            "path": {"type": "string"}, "useSessionFolder": {"type": "boolean"},
            "fileName": {"type": "string"}, "newText": {"type": "string"},
            "oldText": {"type": "string"}, "revision": {"type": "string"},
            "contentFrom": {"type": "string", "enum": ["previous_answer"]}
        })),
    ]
}

/// 封装工具参数对象。
fn definition(name: &str, description: &str, properties: Value) -> ToolDefinition {
    ToolDefinition { name: name.into(), description: description.into(),
        parameters: json!({ "type": "object", "properties": properties }) }
}

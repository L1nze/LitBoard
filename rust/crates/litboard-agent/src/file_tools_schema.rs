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
        definition("edit_file", "新建文本或精确替换已读片段。总结先完整展示并等明确保存请求。用户同意后可传已核验的 paperId 挂为文献附件，或省略目的地交由用户选目录。上一份答复可用 contentFrom。修改须带 revision 和唯一 oldText。成功后使用实际返回的 openLink。", json!({
            "path": {"type": "string"}, "useSessionFolder": {"type": "boolean"},
            "paperId": {"type": "string"}, "operation": {"type":"string", "enum":["create","replace"]},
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

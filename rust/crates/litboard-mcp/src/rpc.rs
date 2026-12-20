//! MCP stdio JSON-RPC 2.0 调度器：支持 `initialize`、`tools/list`、`tools/call` 与 `ping`。

use crate::McpError;
use crate::bibtex::export_bibtex;
use crate::catalog::{get_paper, search_papers};
use crate::reading::{read_paper_pages, search_fulltext};
use crate::store::McpLibraryStore;
use serde_json::{Value, json};
use std::io::{BufRead, Write};

/// 对齐 MCP 协议版本。
pub const MCP_PROTOCOL_VERSION: &str = "2024-11-05";

/// 返回全部注册的只读 MCP 工具定义列表。
pub fn tool_definitions() -> Vec<Value> {
    vec![
        json!({
            "name": "search_papers",
            "description": "按关键词、年份与标签分页检索本地文献元数据（支持 cursor/offset 与 limit）。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string" },
                    "yearFrom": { "type": "integer" },
                    "yearTo": { "type": "integer" },
                    "tag": { "type": "string" },
                    "cursor": { "type": "string" },
                    "offset": { "type": "integer", "minimum": 0 },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 100 }
                }
            }
        }),
        json!({
            "name": "get_paper",
            "description": "按 ID 或 citekey 读取文献详情、附件与关联笔记，支持 deferredFields 续读。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "id": { "type": "string" },
                    "citekey": { "type": "string" },
                    "field": { "type": "string" },
                    "fromChar": { "type": "integer", "minimum": 0 }
                }
            }
        }),
        json!({
            "name": "read_paper_pages",
            "description": "按 1 基页码读取已索引全文，支持 fromChar/charOffset/charTotal 无损续读。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "paperId": { "type": "string" },
                    "attachmentId": { "type": "string" },
                    "fromPage": { "type": "integer", "minimum": 1 },
                    "toPage": { "type": "integer", "minimum": 1 },
                    "fromChar": { "type": "integer", "minimum": 0 }
                },
                "required": ["paperId"]
            }
        }),
        json!({
            "name": "search_fulltext",
            "description": "在已索引全文中检索短语并返回 1 基页码位置与片段。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string" },
                    "cursor": { "type": "string" },
                    "offset": { "type": "integer", "minimum": 0 },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 100 }
                },
                "required": ["query"]
            }
        }),
        json!({
            "name": "export_bibtex",
            "description": "按 ID/citekey 或整库分页导出 BibTeX（支持 cursor/offset 与 fromChar 续传）。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "ids": { "type": "array", "items": { "type": "string" } },
                    "cursor": { "type": "string" },
                    "offset": { "type": "integer", "minimum": 0 },
                    "fromChar": { "type": "integer", "minimum": 0 },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 100 }
                }
            }
        }),
    ]
}

/// 绑定只读存储的 MCP JSON-RPC 2.0 服务端。
pub struct McpServer<S: McpLibraryStore> {
    store: S,
    version: String,
}

impl<S: McpLibraryStore> McpServer<S> {
    /// 创建 MCP 服务端实例。
    pub fn new(store: S) -> Self {
        Self { store, version: env!("CARGO_PKG_VERSION").to_owned() }
    }

    /// 处理单条 JSON-RPC 2.0 消息；通知类消息返回 `None`。
    pub fn handle_message(&self, msg: &Value) -> Option<Value> {
        let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
        let id = msg.get("id");
        if method == "notifications/initialized" {
            return None;
        }
        let response = match method {
            "initialize" => Ok(json!({
                "protocolVersion": MCP_PROTOCOL_VERSION,
                "capabilities": { "tools": {} },
                "serverInfo": { "name": "litboard-mcp", "version": self.version }
            })),
            "ping" => Ok(json!({})),
            "tools/list" => Ok(json!({ "tools": tool_definitions() })),
            "tools/call" => self.dispatch_tool_call(msg.get("params")),
            _ => {
                return id.map(|req_id| {
                    json!({
                        "jsonrpc": "2.0",
                        "id": req_id,
                        "error": { "code": -32601, "message": format!("Method not found: {method}") }
                    })
                });
            }
        };
        let req_id = id?;
        Some(match response {
            Ok(result) => json!({ "jsonrpc": "2.0", "id": req_id, "result": result }),
            Err(err) => json!({
                "jsonrpc": "2.0",
                "id": req_id,
                "error": { "code": -32000, "message": err.to_string() }
            }),
        })
    }

    /// 执行单个 `tools/call` 工具调用并包装为 MCP text content。
    fn dispatch_tool_call(&self, params: Option<&Value>) -> Result<Value, McpError> {
        let name = params
            .and_then(|p| p.get("name"))
            .and_then(Value::as_str)
            .unwrap_or("");
        let empty = json!({});
        let args = params.and_then(|p| p.get("arguments")).unwrap_or(&empty);
        let data = match name {
            "search_papers" => search_papers(&self.store, args)?,
            "get_paper" => get_paper(&self.store, args)?,
            "read_paper_pages" => read_paper_pages(&self.store, args)?,
            "search_fulltext" => search_fulltext(&self.store, args)?,
            "export_bibtex" => export_bibtex(&self.store, args)?,
            _ => return Err(McpError::UnknownTool(name.to_owned())),
        };
        let text = serde_json::to_string_pretty(&data)
            .map_err(|e| McpError::Storage(e.to_string()))?;
        Ok(json!({ "content": [{ "type": "text", "text": text }] }))
    }
}

/// 在任意 `BufRead` / `Write` 双向流上运行 JSON-RPC 2.0 行协议循环（每行一条 JSON）。
pub fn serve_stdio<S: McpLibraryStore, R: BufRead, W: Write>(
    server: &McpServer<S>,
    reader: R,
    mut writer: W,
) -> std::io::Result<()> {
    for line_res in reader.lines() {
        let line = line_res?;
        if line.trim().is_empty() {
            continue;
        }
        let reply = match serde_json::from_str::<Value>(&line) {
            Ok(msg) => server.handle_message(&msg),
            Err(_) => Some(json!({
                "jsonrpc": "2.0",
                "id": null,
                "error": { "code": -32700, "message": "Parse error" }
            })),
        };
        if let Some(resp) = reply {
            writeln!(writer, "{}", serde_json::to_string(&resp).unwrap_or_default())?;
            writer.flush()?;
        }
    }
    Ok(())
}

//! MCP stdio JSON-RPC 2.0 调度与有界工具结果。

use crate::McpError;
use crate::bibtex::export_bibtex;
use crate::budget::{MAX_RESPONSE_BYTES, budget_error, fits_response};
use crate::catalog::{get_paper, search_papers};
use crate::reading::{read_paper_pages, search_fulltext};
use crate::store::McpLibraryStore;
use serde_json::{Value, json};
use std::io::{BufRead, Write};

pub use crate::tool_schema::tool_definitions;

/// 对齐 MCP 协议版本。
pub const MCP_PROTOCOL_VERSION: &str = "2024-11-05";

/// 绑定只读存储的 MCP 服务端。
pub struct McpServer<S: McpLibraryStore> {
    store: S,
    version: String,
}

impl<S: McpLibraryStore> McpServer<S> {
    /// 创建 MCP 服务端实例。
    pub fn new(store: S) -> Self {
        Self { store, version: env!("CARGO_PKG_VERSION").to_owned() }
    }

    /// 调度单条请求并忽略通知。
    pub fn handle_message(&self, msg: &Value) -> Option<Value> {
        let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
        if method == "notifications/initialized" {
            return None;
        }
        let id = msg.get("id")?;
        let response = match method {
            "initialize" => Ok(json!({
                "protocolVersion":MCP_PROTOCOL_VERSION, "capabilities":{"tools":{}},
                "serverInfo":{"name":"litboard-mcp", "version":self.version}
            })),
            "ping" => Ok(json!({})),
            "tools/list" => Ok(json!({"tools":tool_definitions()})),
            "tools/call" => self.dispatch_tool_call(msg.get("params")),
            _ => return Some(rpc_error(id, -32601, format!("Method not found: {method}"))),
        };
        Some(match response {
            Ok(result) => json!({"jsonrpc":"2.0", "id":id, "result":result}),
            Err(err) => rpc_error(id, -32000, err.to_string()),
        })
    }

    /// 执行只读工具并以文本包装结果。
    fn dispatch_tool_call(&self, params: Option<&Value>) -> Result<Value, McpError> {
        let name = params.and_then(|p| p.get("name")).and_then(Value::as_str).unwrap_or("");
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
        if !fits_response(&data) {
            return Err(budget_error("工具结果超出字节预算"));
        }
        let text = serde_json::to_string_pretty(&data).map_err(|e| McpError::Storage(e.to_string()))?;
        Ok(json!({"content":[{"type":"text", "text":text}]}))
    }
}

/// 生成有界错误体并保留请求标识。
fn rpc_error(id: &Value, code: i32, message: String) -> Value {
    let mut error = json!({"code":code, "message":message});
    if error.to_string().len() > MAX_RESPONSE_BYTES {
        error["message"] = json!("错误信息超出字节预算");
    }
    json!({"jsonrpc":"2.0", "id":id, "error":error})
}

/// 在读写流上运行逐行 JSON-RPC 协议。
pub fn serve_stdio<S: McpLibraryStore, R: BufRead, W: Write>(server: &McpServer<S>, reader: R, mut writer: W) -> std::io::Result<()> {
    for line_res in reader.lines() {
        let line = line_res?;
        if line.trim().is_empty() {
            continue;
        }
        let reply = match serde_json::from_str::<Value>(&line) {
            Ok(msg) => server.handle_message(&msg),
            Err(_) => Some(rpc_error(&Value::Null, -32700, "Parse error".into())),
        };
        if let Some(resp) = reply {
            writeln!(writer, "{resp}")?;
            writer.flush()?;
        }
    }
    Ok(())
}

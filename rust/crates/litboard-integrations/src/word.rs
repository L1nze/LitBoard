//! Word 引文桥接协议：兼容 `word/wordbridge.js` v3 行协议、LitBoard 与 Zotero 引文域解析。

use crate::IntegrationError;
use crate::base64::{decode_str, encode_str};
pub use crate::word_types::{
    BibliographyFieldPayload, CitationFieldPayload, CitationItemPayload, WORD_PROTOCOL_VERSION,
    WordCommand, WordWireResponse,
};
use serde_json::Value;

/// 将命令组装为 `word/wordbridge.js` v3 请求行 `REQ|b64(reqId)|b64(sessId)|b64(docId)|b64(line)`。
pub fn encode_wire_request(
    request_id: &str,
    session_id: &str,
    document_id: &str,
    command: &WordCommand,
) -> String {
    let line = compose_command_line(command);
    format!(
        "REQ|{}|{}|{}|{}",
        encode_str(request_id),
        encode_str(session_id),
        encode_str(document_id),
        encode_str(&line)
    )
}

/// 将 `WordCommand` 编码为 `wordbridge.js` 内层分派行。
fn compose_command_line(cmd: &WordCommand) -> String {
    match cmd {
        WordCommand::Ping => "PING".into(),
        WordCommand::Info => "INFO".into(),
        WordCommand::Fields { document_id } => format!("FIELDS|{}", encode_str(document_id)),
        WordCommand::Unlink { document_id } => format!("UNLINK|{}", encode_str(document_id)),
        WordCommand::Insert { payload_json, rendered_text } => {
            format!("INSERT|{}|{}", encode_str(payload_json), encode_str(rendered_text))
        }
        WordCommand::Apply { document_id, results, bibliography, codes, format_spec } => {
            let join_b64 = |items: &[String]| {
                items.iter().map(|s| encode_str(s)).collect::<Vec<_>>().join(";")
            };
            format!(
                "APPLY|{}|{}|{}|{}|{}",
                encode_str(document_id),
                join_b64(results),
                join_b64(bibliography),
                join_b64(codes),
                format_spec
            )
        }
        WordCommand::Bib { entries, format_spec } => {
            let encoded = entries.iter().map(|s| encode_str(s)).collect::<Vec<_>>().join(";");
            format!("BIB|{encoded}|{format_spec}")
        }
    }
}

/// 解码 `word/wordbridge.js` 的 v3 响应行（`RES|...`）或兼容旧行（`OK|...`/`ERR|...`）。
pub fn decode_wire_response(line: &str) -> Result<WordWireResponse, IntegrationError> {
    let trimmed = line.trim_end_matches(['\r', '\n']);
    if let Some(rest) = trimmed.strip_prefix("RES|") {
        let fields: Vec<&str> = rest.split('|').collect();
        if fields.len() < 5 {
            return Err(IntegrationError::WordBridge("Word 响应帧字段不足".into()));
        }
        return Ok(WordWireResponse {
            ok: fields[0] == "1",
            request_id: decode_str(fields[1])?,
            session_id: decode_str(fields[2])?,
            result: decode_str(fields[3])?,
            error: decode_str(fields[4])?,
            legacy: false,
        });
    }
    decode_legacy_response(trimmed)
}

/// 解码旧版 `OK|rest` 或 `ERR|b64(msg)` 响应。
fn decode_legacy_response(line: &str) -> Result<WordWireResponse, IntegrationError> {
    let (head, rest) = line.split_once('|').unwrap_or((line, ""));
    match head {
        "OK" => Ok(WordWireResponse {
            ok: true,
            request_id: String::new(),
            session_id: String::new(),
            result: rest.to_owned(),
            error: String::new(),
            legacy: true,
        }),
        "ERR" => Ok(WordWireResponse {
            ok: false,
            request_id: String::new(),
            session_id: String::new(),
            result: String::new(),
            error: decode_str(rest).unwrap_or_else(|_| rest.to_owned()),
            legacy: true,
        }),
        _ => Err(IntegrationError::WordBridge(format!("无法识别的 Word 响应：{line}"))),
    }
}

/// 解析 `ADDIN LitBoard.Citation.1 "{...}"` 引文域指令。
pub fn parse_citation_field_code(code: &str) -> Result<CitationFieldPayload, IntegrationError> {
    let body = strip_addin_wrapper(code, "LitBoard.Citation.1")?;
    let payload: CitationFieldPayload = serde_json::from_str(body)
        .map_err(|e| IntegrationError::Decode(format!("引文域 JSON 无效：{e}")))?;
    if payload.version != 1 {
        return Err(IntegrationError::Decode(format!("不支持的引文域版本：{}", payload.version)));
    }
    Ok(payload)
}

/// 格式化 `ADDIN LitBoard.Citation.1 "{...}"` 域指令文本。
pub fn format_citation_field_code(payload: &CitationFieldPayload) -> Result<String, IntegrationError> {
    let json = serde_json::to_string(payload)
        .map_err(|e| IntegrationError::Decode(e.to_string()))?;
    Ok(format!(" ADDIN LitBoard.Citation.1 \"{json}\""))
}

/// 解析 `ADDIN LitBoard.Bibliography.1 "<b64-or-json>"` 参考文献域指令。
pub fn parse_bibliography_field_code(code: &str) -> Result<BibliographyFieldPayload, IntegrationError> {
    let body = strip_addin_wrapper(code, "LitBoard.Bibliography.1")?;
    let json_text = if body.trim_start().starts_with('{') {
        body.to_owned()
    } else {
        decode_str(body)?
    };
    serde_json::from_str(&json_text)
        .map_err(|e| IntegrationError::Decode(format!("参考文献域 JSON 无效：{e}")))
}

/// 格式化 `ADDIN LitBoard.Bibliography.1 "<b64-json>"` 域指令（兼容 `wordbridge.js` ES3 格式）。
pub fn format_bibliography_field_code(
    payload: &BibliographyFieldPayload,
) -> Result<String, IntegrationError> {
    let json = serde_json::to_string(payload)
        .map_err(|e| IntegrationError::Decode(e.to_string()))?;
    Ok(format!(" ADDIN LitBoard.Bibliography.1 \"{}\"", encode_str(&json)))
}

/// 将 Zotero `ADDIN ZOTERO_ITEM CSL_CITATION {...}` 域转换为 LitBoard 引文载荷。
pub fn convert_zotero_field_code(
    code: &str,
    resolve_zotero_key: impl Fn(&str) -> Option<String>,
) -> Result<CitationFieldPayload, IntegrationError> {
    let trimmed = code.trim();
    let rest = trimmed
        .strip_prefix("ADDIN")
        .map(str::trim_start)
        .and_then(|s| s.strip_prefix("ZOTERO_ITEM"))
        .map(str::trim_start)
        .and_then(|s| s.strip_prefix("CSL_CITATION"))
        .map(str::trim)
        .ok_or_else(|| IntegrationError::Decode("不是有效的 Zotero 引文域".into()))?;
    let data: Value = serde_json::from_str(rest)
        .map_err(|e| IntegrationError::Decode(format!("Zotero 引文 JSON 无效：{e}")))?;
    let items = data
        .get("citationItems")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|item| map_zotero_citation_item(item, &resolve_zotero_key))
        .collect();
    Ok(CitationFieldPayload {
        version: 1,
        zotero_citation_id: data.get("citationID").and_then(Value::as_str).map(str::to_owned),
        items,
    })
}

/// 映射单条 Zotero `citationItems` 项。
fn map_zotero_citation_item(
    item: &Value,
    resolve_key: &impl Fn(&str) -> Option<String>,
) -> CitationItemPayload {
    let zkey = extract_zotero_item_key(item);
    let paper_id = zkey.as_deref().and_then(resolve_key).unwrap_or_default();
    CitationItemPayload {
        paper_id,
        locator: item.get("locator").and_then(Value::as_str).unwrap_or("").to_owned(),
        label: item.get("label").and_then(Value::as_str).unwrap_or("").to_owned(),
        prefix: item.get("prefix").and_then(Value::as_str).unwrap_or("").to_owned(),
        suffix: item.get("suffix").and_then(Value::as_str).unwrap_or("").to_owned(),
        suppress_author: item.get("suppress-author").and_then(Value::as_bool).unwrap_or(false),
        csl_item: item.get("itemData").cloned(),
    }
}

/// 从 Zotero `uris` 或 `id` 中提取条目键。
fn extract_zotero_item_key(item: &Value) -> Option<String> {
    if let Some(uris) = item.get("uris").and_then(Value::as_array) {
        for uri in uris.iter().filter_map(Value::as_str) {
            if let Some((_, key)) = uri.trim_end_matches('/').rsplit_once("/items/")
                && !key.is_empty()
            {
                return Some(key.to_owned());
            }
        }
    }
    item.get("id").and_then(Value::as_str).map(str::to_owned)
}

/// 提取 `ADDIN <marker> "<body...>"` 内部的引号载荷。
fn strip_addin_wrapper<'a>(code: &'a str, marker: &str) -> Result<&'a str, IntegrationError> {
    let trimmed = code.trim();
    let rest = trimmed
        .strip_prefix("ADDIN")
        .map(str::trim_start)
        .and_then(|s| s.strip_prefix(marker))
        .map(str::trim)
        .ok_or_else(|| IntegrationError::Decode(format!("域指令缺少 {marker} 前缀")))?;
    rest.strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .ok_or_else(|| IntegrationError::Decode("域指令载荷缺少起止双引号".into()))
}

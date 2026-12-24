//! Word 写作底层传输后端：经 UTF-8 JSON 临时文件传参的 Windows PowerShell COM 桥接与内存 Mock 实现。

#[path = "word_copy.rs"]
mod word_copy;
use crate::live_word::WordDocInfo;
use litboard_integrations::{DocumentFieldSnapshot, IntegrationError, WordBridgeTransport, WordCommand, WordWireResponse};
use serde::Serialize;
use std::collections::BTreeMap;
#[cfg(windows)]
#[path = "word_powershell.rs"]
mod powershell;
use std::path::Path;

/// 传递给 PowerShell COM 桥的零注入 UTF-8 JSON 参数载荷。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PsWordPayload {
    #[doc = "操作名（ping/info/fields/insert/apply/bib/unlink）。"] pub op: String,
    #[doc = "目标文档完整路径或名称。"] pub document_id: String,
    #[doc = "引文域 JSON 载荷文本。"] pub payload_json: String,
    #[doc = "渲染引文文本。"] pub rendered_text: String,
    #[doc = "逐域回写的引文载荷。"] pub codes: Vec<String>,
    #[doc = "批量刷新结果列表。"] pub results: Vec<String>,
    #[doc = "参考文献条目列表。"] pub entries: Vec<String>,
    #[doc = "参考文献段落排版。"] pub format_spec: String,
    #[doc = "写入前校验的引文原值。"] pub expected_fields: Option<Vec<(String, String)>>,
    #[doc = "解除关联选择的副本路径。"] pub output_path: Option<String>,
}

/// 将 Word 命令安全编码为 UTF-8 JSON。
pub fn encode_word_payload_json(
    document_id: &str,
    command: &WordCommand,
) -> Result<String, IntegrationError> {
    encode_word_payload(&build_word_payload(document_id, command))
}

/// 编码实际桥接载荷。
fn encode_word_payload(payload: &PsWordPayload) -> Result<String, IntegrationError> {
    serde_json::to_string(payload)
        .map_err(|e| IntegrationError::WordBridge(format!("编码 Word 参数 JSON 失败：{e}")))
}

/// 构造结构化 Word 命令载荷。
fn build_word_payload(document_id: &str, command: &WordCommand) -> PsWordPayload {
    let mut p = PsWordPayload {
        op: String::new(),
        document_id: document_id.to_owned(),
        payload_json: String::new(),
        rendered_text: String::new(),
        results: Vec::new(), codes: Vec::new(),
        entries: Vec::new(), format_spec: String::new(), expected_fields: None, output_path: None,
    };
    match command {
        WordCommand::Ping => p.op = "ping".into(),
        WordCommand::Info => p.op = "info".into(),
        WordCommand::Fields { document_id } => { p.op = "fields".into(); p.document_id = document_id.clone(); }
        WordCommand::Insert { payload_json, rendered_text } => {
            p.op = "insert".into(); p.payload_json = payload_json.clone(); p.rendered_text = rendered_text.clone();
        }
        WordCommand::Apply { document_id, results, bibliography, codes, format_spec } => {
            p.codes = codes.clone();
            p.op = "apply".into(); p.document_id = document_id.clone();
            p.results = results.clone(); p.entries = bibliography.clone(); p.format_spec = format_spec.clone();
        }
        WordCommand::Bib { entries, format_spec } => {
            p.op = "bib".into(); p.entries = entries.clone(); p.format_spec = format_spec.clone();
        }
        WordCommand::Unlink { document_id } => { p.op = "unlink".into(); p.document_id = document_id.clone(); }
    }
    p
}

/// 真实 Windows PowerShell COM 桥接传输（静态脚本 + UTF-8 JSON 临时文件传参，免宏零注入）。
#[derive(Debug, Default)]
pub struct PowerShellWordTransport;

impl WordBridgeTransport for PowerShellWordTransport {
    /// 执行默认 Word 命令。
    fn invoke(&mut self, document_id: &str, command: WordCommand) -> Result<WordWireResponse, IntegrationError> {
        send_word_payload(&build_word_payload(document_id, &command))
    }

    /// 写入前发送原引文快照。
    fn invoke_checked(&mut self, document_id: &str, command: WordCommand, expected: &[DocumentFieldSnapshot]) -> Result<WordWireResponse, IntegrationError> {
        let mut payload = build_word_payload(document_id, &command);
        payload.expected_fields = Some(expected.iter().map(|f| (f.code.clone(), f.current_text.clone())).collect());
        send_word_payload(&payload)
    }

    /// 只解除用户选择的新副本。
    fn unlink_to(&mut self, document_id: &str, target: &Path) -> Result<WordWireResponse, IntegrationError> {
        let mut payload = build_word_payload(document_id, &WordCommand::Unlink { document_id: document_id.into() });
        payload.output_path = Some(target.to_string_lossy().into_owned());
        send_word_payload(&payload)
    }
}

/// 在支持的平台执行 Word 载荷。
fn send_word_payload(payload: &PsWordPayload) -> Result<WordWireResponse, IntegrationError> {
    let json = encode_word_payload(payload)?;
    #[cfg(windows)]
    return powershell::invoke(&json);
    #[cfg(not(windows))]
    {
        let _ = json;
        Err(IntegrationError::WordBridge("Word COM 自动化仅支持 Windows 桌面版 Microsoft Word".into()))
    }
}

/// 可测试内存 Word 传输桩（支持多文档、只读拦截、插入/刷新/参考文献/解除关联/Zotero 转换）。
#[derive(Debug, Default)]
pub struct MockWordTransport {
    #[doc = "模拟已打开文档集合。"] pub docs: Vec<WordDocInfo>,
    #[doc = "按文档 ID 存储的域 `(code, result)` 列表。"] pub fields_by_doc: BTreeMap<String, Vec<(String, String)>>,
    #[doc = "最近写入的参考文献表条目。"] pub last_bibliography: Vec<String>,
    #[doc = "已解除关联的文档 ID 记录。"] pub unlinked_docs: Vec<String>,
}

impl MockWordTransport {
    /// 判断指定文档是否被标记为只读/受保护。
    fn is_read_only(&self, doc_id: &str) -> bool {
        self.docs.iter().any(|d| d.id == doc_id && d.read_only)
    }

    /// 处理批量刷新写回请求。
    fn apply_fields(&mut self, doc_id: String, results: Vec<String>, bibliography: Vec<String>, codes: Vec<String>) -> WordWireResponse {
        if self.is_read_only(&doc_id) {
            return wire_err("DOC_READONLY".into(), false);
        }
        let entry = self.fields_by_doc.entry(doc_id).or_default();
        for (i, text) in results.into_iter().enumerate() {
            if let Some(slot) = entry.get_mut(i) {
                if !text.is_empty() { slot.1 = text; }
                if let Some(c) = codes.get(i).filter(|s| !s.is_empty()) {
                    slot.0 = format!(" ADDIN LitBoard.Citation.1 \"{c}\"");
                }
            }
        }
        self.last_bibliography = bibliography;
        wire_ok("APPLIED".into(), false)
    }
}

impl WordBridgeTransport for MockWordTransport {
    /// 执行模拟 Word 指令。
    fn invoke(&mut self, document_id: &str, command: WordCommand) -> Result<WordWireResponse, IntegrationError> {
        match command {
            WordCommand::Ping => Ok(wire_ok("PONG".into(), false)),
            WordCommand::Info => Ok(wire_ok(serde_json::to_string(&self.docs).unwrap_or_else(|_| "[]".into()), false)),
            WordCommand::Fields { document_id } => {
                let list = self.fields_by_doc.get(&document_id).cloned().unwrap_or_default();
                Ok(wire_ok(serde_json::to_string(&list).unwrap_or_else(|_| "[]".into()), false))
            }
            WordCommand::Insert { payload_json, rendered_text } => {
                if self.is_read_only(document_id) { return Ok(wire_err("DOC_READONLY".into(), false)); }
                let code = format!(" ADDIN LitBoard.Citation.1 \"{payload_json}\"");
                self.fields_by_doc.entry(document_id.to_owned()).or_default().push((code, rendered_text));
                Ok(wire_ok("INSERTED".into(), false))
            }
            WordCommand::Apply { document_id, results, bibliography, codes, .. } => {
                Ok(self.apply_fields(document_id, results, bibliography, codes))
            }
            WordCommand::Bib { entries, .. } => {
                self.last_bibliography = entries;
                Ok(wire_ok("BIB_UPDATED".into(), false))
            }
            WordCommand::Unlink { document_id } => Ok(self.unlink_copy(&document_id, None)),
        }
    }

    /// 模拟按指定路径另存副本。
    fn unlink_to(&mut self, document_id: &str, target: &Path) -> Result<WordWireResponse, IntegrationError> {
        Ok(self.unlink_copy(document_id, Some(target)))
    }

    /// 模拟写回时的引文冲突检查。
    fn invoke_checked(&mut self, document_id: &str, command: WordCommand, expected: &[DocumentFieldSnapshot]) -> Result<WordWireResponse, IntegrationError> {
        let fields = self.fields_by_doc.get(document_id).map_or(&[][..], Vec::as_slice);
        if fields.len() != expected.len() || fields.iter().zip(expected).any(|((code, text), f)| *code != f.code || *text != f.current_text) {
            return Ok(wire_err("FIELDS_CHANGED".into(), false));
        }
        self.invoke(document_id, command)
    }
}

/// 生成成功协议响应。
fn wire_ok(result: String, legacy: bool) -> WordWireResponse {
    WordWireResponse { ok: true, request_id: String::new(), session_id: String::new(), result, error: String::new(), legacy }
}

/// 生成失败协议响应。
fn wire_err(error: String, legacy: bool) -> WordWireResponse {
    WordWireResponse { ok: false, request_id: String::new(), session_id: String::new(), result: String::new(), error, legacy }
}

/// 将底层 COM/协议错误码转换为易懂中文引导提示。
pub(crate) fn friendly_word_error(raw: &str) -> String {
    if raw.contains("SAVE_SOURCE_FIRST") { "无法读取当前编辑内容的完整快照，请先在 Word 中保存文档。".into() }
    else if raw.contains("COPY_EXISTS") { "副本目标已存在，请选择新的文件路径。".into() }
    else if raw.contains("COPY_SOURCE_PASSWORD") { "源文档有打开或修改密码保护，已停止解除关联。".into() }
    else if raw.contains("COPY_TARGET_REPARSE") { "副本暂存路径包含联接点或符号链接，请选择实际目录。".into() }
    else if raw.contains("COPY_TARGET_FORMAT") { "请选择与源文档格式相同的副本扩展名。".into() }
    else if raw.contains("COPY_TARGET_REQUIRED") || raw.contains("COPY_TARGET_INVALID") { "请为副本选择有效的本地保存路径。".into() }
    else if raw.contains("COPY_OPEN_FAILED") { "Word 无法打开独立副本，请确认源文档格式和保护设置。".into() }
    else if raw.contains("COPY_SAVE_FAILED") || raw.contains("COPY_UNLINK_FAILED") { "Word 未完成解除关联或保存，未发布副本。".into() }
    else if raw.contains("FIELDS_CHANGED") || raw.contains("DOC_CONFLICT") { "Word 文档或引文在操作期间已变化，请确认目标并重试。".into() }
    else if raw.contains("WORD_NOT_RUNNING") { "未检测到运行中的 Microsoft Word（请先打开 Word 桌面版文档后再试）。".into() }
    else if raw.contains("DOC_READONLY") { "文档处于只读或受保护视图，无法修改；请先点击「启用编辑」或另存为副本。".into() }
    else if raw.contains("DOC_NOT_FOUND") { "目标文档已关闭或未找到，请点击「检测 Word」刷新列表。".into() }
    else { raw.to_owned() }
}

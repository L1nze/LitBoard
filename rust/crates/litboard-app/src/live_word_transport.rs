//! Word 写作底层传输后端：经 UTF-8 JSON 临时文件传参的 Windows PowerShell COM 桥接与内存 Mock 实现。

#[path = "word_copy.rs"]
mod word_copy;
use crate::live_word::WordDocInfo;
use litboard_integrations::{IntegrationError, WordBridgeTransport, WordCommand, WordWireResponse};
use serde::Serialize;
use std::collections::BTreeMap;
use std::time::Duration;
#[cfg(target_os = "windows")]
use std::fs;
#[cfg(target_os = "windows")]
use std::path::PathBuf;
#[cfg(target_os = "windows")]
use std::process::Command;
#[cfg(target_os = "windows")]
use std::sync::atomic::{AtomicU64, Ordering};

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
}

/// 将 `WordCommand` 序列化为安全 UTF-8 JSON 载荷（彻底避免脚本字符串拼接与注入）。
pub fn encode_word_payload_json(
    document_id: &str,
    command: &WordCommand,
) -> Result<String, IntegrationError> {
    let payload = build_word_payload(document_id, command);
    serde_json::to_string(&payload)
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
        entries: Vec::new(),
    };
    match command {
        WordCommand::Ping => p.op = "ping".into(),
        WordCommand::Info => p.op = "info".into(),
        WordCommand::Fields { document_id } => { p.op = "fields".into(); p.document_id = document_id.clone(); }
        WordCommand::Insert { payload_json, rendered_text } => {
            p.op = "insert".into(); p.payload_json = payload_json.clone(); p.rendered_text = rendered_text.clone();
        }
        WordCommand::Apply { document_id, results, bibliography, codes, .. } => {
            p.codes = codes.clone();
            p.op = "apply".into(); p.document_id = document_id.clone();
            p.results = results.clone(); p.entries = bibliography.clone();
        }
        WordCommand::Bib { entries, .. } => { p.op = "bib".into(); p.entries = entries.clone(); }
        WordCommand::Unlink { document_id } => { p.op = "unlink".into(); p.document_id = document_id.clone(); }
    }
    p
}

/// 真实 Windows PowerShell COM 桥接传输（静态脚本 + UTF-8 JSON 临时文件传参，免宏零注入）。
#[derive(Debug, Default)]
pub struct PowerShellWordTransport;

impl WordBridgeTransport for PowerShellWordTransport {
    fn invoke(&mut self, document_id: &str, command: WordCommand) -> Result<WordWireResponse, IntegrationError> {
        #[cfg(not(target_os = "windows"))]
        {
            let _ = (document_id, command);
            return Err(IntegrationError::WordBridge("Word COM 自动化仅支持 Windows 桌面版 Microsoft Word".into()));
        }
        #[cfg(target_os = "windows")]
        run_powershell_word_command(document_id, &command)
    }
}

/// 临时 JSON 参数文件 RAII 守卫，确保命令结束后必定清理磁盘文件。
#[cfg(target_os = "windows")]
struct TempJsonGuard(PathBuf);

#[cfg(target_os = "windows")]
impl TempJsonGuard {
    /// 将 UTF-8 JSON 写入隔离临时文件并返回自动清理守卫。
    fn create(json: &str) -> Result<Self, IntegrationError> {
        static SEQ: AtomicU64 = AtomicU64::new(1);
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("litboard-word-{}-{n}.json", std::process::id()));
        fs::write(&path, json.as_bytes())
            .map_err(|e| IntegrationError::WordBridge(format!("写入临时参数文件失败：{e}")))?;
        Ok(Self(path))
    }
}

#[cfg(target_os = "windows")]
impl Drop for TempJsonGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

/// 静态无插值 PowerShell COM 脚本：通过 `$env:LITBOARD_WORD_JSON` 读取 UTF-8 JSON 并安全分派（支持 RTF 富文本域写入）。
#[cfg(target_os = "windows")]
const PS_WORD_BRIDGE_SCRIPT: &str = r#"$ErrorActionPreference='Stop'
function Set-RangeRtfOrText($rng, [string]$val) {
  if ($val -like '{\rtf*') {
    $tmp = [System.IO.Path]::ChangeExtension([System.IO.Path]::GetTempFileName(), '.rtf')
    try { [System.IO.File]::WriteAllText($tmp, $val, [System.Text.Encoding]::ASCII); $rng.Text = ''; $rng.InsertFile($tmp) }
    finally { if (Test-Path $tmp) { Remove-Item -LiteralPath $tmp -Force -ErrorAction SilentlyContinue } }
  } else { $rng.Text = $val }
}
[Console]::OutputEncoding = [Text.Encoding]::UTF8
$p = Get-Content -LiteralPath $env:LITBOARD_WORD_JSON -Raw -Encoding UTF8 | ConvertFrom-Json
try { $w = [Runtime.InteropServices.Marshal]::GetActiveObject('Word.Application') } catch { Write-Error 'WORD_NOT_RUNNING'; exit 1 }
if ($p.op -eq 'ping') { Write-Output 'PONG'; exit 0 }
if ($p.op -eq 'info') {
  $arr = @(); foreach ($d in $w.Documents) { $arr += [PSCustomObject]@{ id=$d.FullName; name=$d.Name; readOnly=([bool]$d.ReadOnly -or $d.ProtectionType -ne -1) } }
  ConvertTo-Json -Compress -InputObject $arr; exit 0
}
$d = ($w.Documents | Where-Object { $_.FullName -eq $p.documentId -or $_.Name -eq $p.documentId } | Select-Object -First 1)
if (-not $d) { Write-Error 'DOC_NOT_FOUND'; exit 1 }
if ($p.op -eq 'fields') {
  $out = @(); foreach ($f in $d.Fields) { $c = $f.Code.Text; if ($c -match 'LitBoard\.Citation\.1|ZOTERO_ITEM') { $out += ,@($c, $f.Result.Text) } }
  ConvertTo-Json -Compress -InputObject $out; exit 0
}
if ($d.ReadOnly -or $d.ProtectionType -ne -1) { Write-Error 'DOC_READONLY'; exit 1 }
$u = $w.UndoRecord
if ($p.op -eq 'insert') {
  $d.Activate(); $u.StartCustomRecord('LitBoard Insert')
  $code = ' ADDIN LitBoard.Citation.1 "' + $p.payloadJson + '" '
  $f = $w.Selection.Fields.Add($w.Selection.Range, -1, $code, $false)
  Set-RangeRtfOrText $f.Result ([string]$p.renderedText); $u.EndCustomRecord(); Write-Output 'OK'
} elseif ($p.op -eq 'apply') {
  $rs = @($p.results); $cs = @($p.codes)
  $fields = @($d.Fields | Where-Object { $_.Code.Text -match 'LitBoard\.Citation\.1|ZOTERO_ITEM' })
  if ($rs.Count -ne $fields.Count -or $cs.Count -ne $fields.Count) { throw 'FIELDS_CHANGED' }
  $u.StartCustomRecord('LitBoard Refresh')
  try {
    for ($i = 0; $i -lt $fields.Count; $i++) {
      $f = $fields[$i]
      if ($cs[$i]) { $f.Code.Text = ' ADDIN LitBoard.Citation.1 "' + $cs[$i] + '" ' }
      if ($rs[$i]) { Set-RangeRtfOrText $f.Result ([string]$rs[$i]) }
    }
  } finally { $u.EndCustomRecord() }
  Write-Output 'APPLIED'
} elseif ($p.op -eq 'bib') {
  $u.StartCustomRecord('LitBoard Bib'); $r = $d.Content; $r.Collapse(0)
  $es = @($p.entries); $isRtf = ($es.Count -gt 0 -and ($es[0] -match '\\i |\\super |\\uc0\\u|\\tab '))
  if ($isRtf) { Set-RangeRtfOrText $r ('{\rtf1\ansi\deff0 ' + ($es -join '\par ') + '}') } else { $r.InsertAfter("`r`n" + ($es -join "`r`n")) }
  $u.EndCustomRecord(); Write-Output 'BIB_OK'
} elseif ($p.op -eq 'unlink') {
  Unlink-CitationCopy $w $d
}"#;

/// 以静态脚本及独立参数文件调用 Word。
#[cfg(target_os = "windows")]
fn run_powershell_word_command(document_id: &str, command: &WordCommand) -> Result<WordWireResponse, IntegrationError> {
    let json = encode_word_payload_json(document_id, command)?;
    let guard = TempJsonGuard::create(&json)?;
    use base64::Engine;
    let script = format!("{}{}", word_copy::COPY_SCRIPT, PS_WORD_BRIDGE_SCRIPT);
    let bytes: Vec<_> = script.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let encoded = base64::engine::general_purpose::STANDARD.encode(bytes);
    let out = Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-EncodedCommand", &encoded])
        .env("LITBOARD_WORD_JSON", &guard.0)
        .output()
        .map_err(|e| IntegrationError::WordBridge(format!("无法启动 PowerShell COM 桥：{e}")))?;
    let stdout = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    let stderr = String::from_utf8_lossy(&out.stderr).trim().to_owned();
    if !out.status.success() {
        let err = if stderr.is_empty() { stdout } else { stderr };
        return Ok(wire_err(friendly_word_error(&err), true));
    }
    Ok(wire_ok(stdout, true))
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
            WordCommand::Unlink { document_id } => Ok(self.unlink_copy(&document_id)),
        }
    }
}

fn wire_ok(result: String, legacy: bool) -> WordWireResponse {
    WordWireResponse { ok: true, request_id: String::new(), session_id: String::new(), result, error: String::new(), legacy }
}

fn wire_err(error: String, legacy: bool) -> WordWireResponse {
    WordWireResponse { ok: false, request_id: String::new(), session_id: String::new(), result: String::new(), error, legacy }
}

/// 校验并规范化 Zotero CSL 样式 ID（严禁路径穿越与非法字符）。
pub(crate) fn sanitize_csl_style_id(raw: &str) -> Result<String, String> {
    let id = raw.trim().trim_end_matches(".csl");
    let valid = !id.is_empty() && id.len() <= 100 && id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'));
    if !valid { return Err("无效的 CSL 样式 ID（仅允许字母、数字、短横线与下划线）".into()); }
    Ok(id.to_owned())
}

/// 发起带超时的 HTTPS 请求下载 `.csl` XML 文本。
pub(crate) fn fetch_csl_http(url: &str) -> Result<String, String> {
    let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(12)).build();
    let resp = agent.get(url).set("Accept", "application/xml, text/xml, */*").call()
        .map_err(|e| format!("拉取在线 CSL 样式失败：{e}"))?;
    resp.into_string().map_err(|e| format!("读取在线 CSL 响应失败：{e}"))
}

/// 将底层 COM/协议错误码转换为易懂中文引导提示。
pub(crate) fn friendly_word_error(raw: &str) -> String {
    if raw.contains("SAVE_SOURCE_FIRST") { "请先在 Word 中保存当前文档，再生成解除关联副本。".into() }
    else if raw.contains("COPY_EXISTS") { "副本已存在，请移走已有副本后重试。".into() }
    else if raw.contains("WORD_NOT_RUNNING") { "未检测到运行中的 Microsoft Word（请先打开 Word 桌面版文档后再试）。".into() }
    else if raw.contains("DOC_READONLY") { "文档处于只读或受保护视图，无法修改；请先点击「启用编辑」或另存为副本。".into() }
    else if raw.contains("DOC_NOT_FOUND") { "目标文档已关闭或未找到，请点击「检测 Word」刷新列表。".into() }
    else { raw.to_owned() }
}

//! Word 写作底层传输后端：Windows PowerShell COM 桥接与可测试内存 Mock 传输实现。

use crate::live_word::{WordDocInfo, friendly_word_error};
use litboard_integrations::{IntegrationError, WordBridgeTransport, WordCommand, WordWireResponse};
use std::collections::BTreeMap;
#[cfg(target_os = "windows")]
use std::process::Command;

/// 真实 Windows PowerShell COM 桥接传输（免安装插件、免宏）。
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

/// 执行单条 PowerShell COM 桥接命令并归一化结果与只读错误。
#[cfg(target_os = "windows")]
fn run_powershell_word_command(document_id: &str, command: &WordCommand) -> Result<WordWireResponse, IntegrationError> {
    let script = build_ps_script(document_id, command);
    let out = Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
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

/// 为指定 `WordCommand` 生成安全转义的 PowerShell COM 脚本文本。
#[cfg(target_os = "windows")]
fn build_ps_script(doc_id: &str, cmd: &WordCommand) -> String {
    let esc = |s: &str| s.replace('\'', "''");
    let pre = "$ErrorActionPreference='Stop'; try { $w=[Runtime.InteropServices.Marshal]::GetActiveObject('Word.Application') } catch { Write-Error 'WORD_NOT_RUNNING'; exit 1 }; ";
    let find_doc = |id: &str| format!("$d=($w.Documents | Where-Object {{ $_.FullName -eq '{}' -or $_.Name -eq '{}' }} | Select-Object -First 1); if(-not $d){{ Write-Error 'DOC_NOT_FOUND'; exit 1 }}; ", esc(id), esc(id));
    let guard_rw = "if($d.ReadOnly -or $d.ProtectionType -ne -1){ Write-Error 'DOC_READONLY'; exit 1 }; ";
    match cmd {
        WordCommand::Ping => format!("{pre} Write-Output 'PONG'"),
        WordCommand::Info => format!("{pre} $arr=@(); foreach($d in $w.Documents){{ $arr += [PSCustomObject]@{{ id=$d.FullName; name=$d.Name; readOnly=([bool]$d.ReadOnly -or $d.ProtectionType -ne -1) }} }}; ConvertTo-Json -Compress -InputObject $arr"),
        WordCommand::Fields { document_id } => format!("{pre}{} $out=@(); foreach($f in $d.Fields){{ $c=$f.Code.Text; if($c -match 'LitBoard\\.Citation\\.1|ZOTERO_ITEM'){{ $out += ,@($c, $f.Result.Text) }} }}; ConvertTo-Json -Compress -InputObject $out", find_doc(document_id)),
        WordCommand::Insert { payload_json, rendered_text } => format!("{pre}{}{guard_rw} $d.Activate(); $u=$w.UndoRecord; $u.StartCustomRecord('LitBoard Insert'); $f=$w.Selection.Fields.Add($w.Selection.Range, -1, ' ADDIN LitBoard.Citation.1 \"{}\" ', $false); $f.Result.Text='{}'; $u.EndCustomRecord(); Write-Output 'OK'", find_doc(doc_id), esc(payload_json), esc(rendered_text)),
        WordCommand::Apply { document_id, results, .. } => {
            let res_json = serde_json::to_string(results).unwrap_or_else(|_| "[]".into());
            format!("{pre}{}{guard_rw} $rs=ConvertFrom-Json '{}'; $u=$w.UndoRecord; $u.StartCustomRecord('LitBoard Refresh'); $i=0; foreach($f in $d.Fields){{ if($f.Code.Text -match 'LitBoard\\.Citation\\.1|ZOTERO_ITEM' -and $i -lt $rs.Count){{ $f.Result.Text=$rs[$i]; $i++ }} }}; $u.EndCustomRecord(); Write-Output 'APPLIED'", find_doc(document_id), esc(&res_json))
        }
        WordCommand::Bib { entries, .. } => format!("{pre}{}{guard_rw} $u=$w.UndoRecord; $u.StartCustomRecord('LitBoard Bib'); $r=$d.Content; $r.Collapse(0); $r.InsertAfter(\"`r`n\" + '{}'); $u.EndCustomRecord(); Write-Output 'BIB_OK'", find_doc(doc_id), esc(&entries.join("\r\n"))),
        WordCommand::Unlink { document_id } => format!("{pre}{}{guard_rw} $u=$w.UndoRecord; $u.StartCustomRecord('LitBoard Unlink'); foreach($f in @($d.Fields)){{ if($f.Code.Text -match 'LitBoard\\.'){{ $f.Unlink() }} }}; $u.EndCustomRecord(); Write-Output ($d.Name + '_unlinked.docx')", find_doc(document_id)),
    }
}

/// 可测试内存 Word 传输桩（支持多文档、只读拦截、插入/刷新/参考文献/解除关联/Zotero 转换）。
#[derive(Debug, Default)]
pub struct MockWordTransport {
    /// 模拟已打开文档集合。
    pub docs: Vec<WordDocInfo>,
    /// 按文档 ID 存储的域 `(code, result)` 列表。
    pub fields_by_doc: BTreeMap<String, Vec<(String, String)>>,
    /// 最近写入的参考文献表条目。
    pub last_bibliography: Vec<String>,
    /// 已解除关联的文档 ID 记录。
    pub unlinked_docs: Vec<String>,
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
                slot.1 = text;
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
    fn invoke(&mut self, document_id: &str, command: WordCommand) -> Result<WordWireResponse, IntegrationError> {
        match command {
            WordCommand::Ping => Ok(wire_ok("PONG".into(), false)),
            WordCommand::Info => Ok(wire_ok(serde_json::to_string(&self.docs).unwrap_or_else(|_| "[]".into()), false)),
            WordCommand::Fields { document_id } => {
                let list = self.fields_by_doc.get(&document_id).cloned().unwrap_or_default();
                Ok(wire_ok(serde_json::to_string(&list).unwrap_or_else(|_| "[]".into()), false))
            }
            WordCommand::Insert { payload_json, rendered_text } => {
                if self.is_read_only(document_id) {
                    return Ok(wire_err("DOC_READONLY".into(), false));
                }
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
            WordCommand::Unlink { document_id } => {
                self.fields_by_doc.entry(document_id.clone()).or_default().clear();
                self.unlinked_docs.push(document_id.clone());
                Ok(wire_ok(format!("{document_id}_unlinked.docx"), false))
            }
        }
    }
}

/// 构造成功 `WordWireResponse`。
fn wire_ok(result: String, legacy: bool) -> WordWireResponse {
    WordWireResponse { ok: true, request_id: String::new(), session_id: String::new(), result, error: String::new(), legacy }
}

/// 构造失败 `WordWireResponse`。
fn wire_err(error: String, legacy: bool) -> WordWireResponse {
    WordWireResponse { ok: false, request_id: String::new(), session_id: String::new(), result: String::new(), error, legacy }
}

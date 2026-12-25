//! Windows Word 桥的静态脚本与独立参数文件。

use super::{IntegrationError, WordWireResponse, wire_err, wire_ok};
use std::fs;
use std::process::Command;

const WORD_COMMANDS: &str = include_str!("word_commands.ps1");
const WORD_FIELDS: &str = include_str!("word_fields.ps1");
const WORD_FLAT_OPC: &str = include_str!("word_flat_opc.ps1");
const WORD_COPY: &str = include_str!("word_copy.ps1");
const BOOTSTRAP: &str = r#"$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
$script = [IO.File]::ReadAllText($env:LITBOARD_WORD_SCRIPT)
. ([scriptblock]::Create($script))
$request = [IO.File]::ReadAllText($env:LITBOARD_WORD_JSON) | ConvertFrom-Json
try { $word = [Runtime.InteropServices.Marshal]::GetActiveObject('Word.Application') }
catch { throw 'WORD_NOT_RUNNING' }
Invoke-WordCommand $word $request
"#;

/// 执行桥接命令并返回协议响应。
pub(super) fn invoke(payload: &str) -> Result<WordWireResponse, IntegrationError> {
    let dir = tempfile::tempdir().map_err(io_error)?;
    let script = dir.path().join("bridge.ps1");
    let args = dir.path().join("args.json");
    fs::write(&script, bridge_script()).map_err(io_error)?;
    fs::write(&args, payload).map_err(io_error)?;
    let result = Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", BOOTSTRAP])
        .env_remove("PSModulePath")
        .env("LITBOARD_WORD_SCRIPT", script)
        .env("LITBOARD_WORD_JSON", args)
        .env("LITBOARD_WORD_TEMP", dir.path())
        .output()
        .map_err(io_error)?;
    let stdout = String::from_utf8_lossy(&result.stdout).trim().to_owned();
    if !result.status.success() {
        let stderr = String::from_utf8_lossy(&result.stderr);
        return Ok(wire_err(if stderr.trim().is_empty() { stdout } else { stderr.trim().to_owned() }, true));
    }
    Ok(wire_ok(stdout, true))
}

/// 拼接生产脚本供调用和离线测试。
fn bridge_script() -> String { [WORD_COMMANDS, WORD_FIELDS, WORD_FLAT_OPC, WORD_COPY].join("\n") }

/// 添加桥接文件或进程错误上下文。
fn io_error(err: std::io::Error) -> IntegrationError {
    IntegrationError::WordBridge(format!("Word PowerShell 桥接失败：{err}"))
}

#[cfg(test)]
#[path = "word_bridge_tests.rs"]
mod tests;

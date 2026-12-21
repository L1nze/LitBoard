//! Word 仅操作独立临时副本，关闭成功后发布。
#![forbid(unsafe_code)]

#[cfg(target_os = "windows")]
pub(super) const COPY_SCRIPT: &str = r#"
function Save-UnlinkedCopy($copy) {
  if ($copy.ReadOnly -or $copy.ProtectionType -ne -1) { throw 'DOC_READONLY' }
  for ($i = $copy.Fields.Count; $i -ge 1; $i--) {
    $field = $copy.Fields.Item($i)
    if ($field.Code.Text -match 'LitBoard\.') { $field.Unlink() }
  }
  foreach ($field in $copy.Fields) { if ($field.Code.Text -match 'LitBoard\.') { throw 'COPY_UNLINK_FAILED' } }
  $copy.Save()
  if (!$copy.Saved) { throw 'COPY_SAVE_FAILED' }
}
function Unlink-CitationCopy($word, $source) {
  if (!$source.Saved -or !$source.Path) { throw 'SAVE_SOURCE_FIRST' }
  $src = [IO.Path]::GetFullPath($source.FullName)
  $ext = [IO.Path]::GetExtension($src)
  $target = [IO.Path]::Combine($source.Path, ([IO.Path]::GetFileNameWithoutExtension($src) + '_unlinked' + $ext))
  if ([IO.File]::Exists($target)) { throw 'COPY_EXISTS' }
  $stage = [IO.Path]::Combine($source.Path, ('LitBoard-' + [guid]::NewGuid() + $ext))
  $copy = $null
  [IO.File]::Copy($src, $stage, $false)
  try {
    $security = $word.AutomationSecurity
    try {
      $word.AutomationSecurity = 3
      $opened = $word.Documents.Open($stage, $false, $false, $false)
      if (!$opened -or $opened.FullName -ne $stage -or $opened.FullName -eq $src) { throw 'COPY_OPEN_FAILED' }
      $copy = $opened
    } finally { $word.AutomationSecurity = $security }
    Save-UnlinkedCopy $copy
    $copy.Close(0); $copy = $null
    [IO.File]::Move($stage, $target)
  } finally {
    if ($copy) { $copy.Close(0) }
    if ([IO.File]::Exists($stage)) { [IO.File]::Delete($stage) }
  }
  Write-Output $target
}
"#;

use super::{MockWordTransport, WordWireResponse, wire_err, wire_ok};
use std::fs::File;
use std::path::Path;

impl MockWordTransport {
    /// 绝对路径使用独立文件，虚拟文档只复制域。
    pub(super) fn unlink_copy(&mut self, id: &str) -> WordWireResponse {
        if self.is_read_only(id) { return wire_err("DOC_READONLY".into(), false); }
        if !self.docs.iter().any(|d| d.id == id) { return wire_err("DOC_NOT_FOUND".into(), false); }
        let src = Path::new(id);
        let target = if src.is_absolute() {
            let Some(stem) = src.file_stem() else { return wire_err("文档路径无效".into(), false) };
            let ext = src.extension().unwrap_or_default().to_string_lossy();
            src.with_file_name(format!("{}_unlinked.{ext}", stem.to_string_lossy())).to_string_lossy().into_owned()
        } else { format!("{id}_unlinked.docx") };
        if self.fields_by_doc.contains_key(&target) { return wire_err("COPY_EXISTS".into(), false); }
        if src.is_absolute() && let Err(e) = copy_file(id, &target) {
            return wire_err(format!("复制文档失败：{e}"), false);
        }
        let mut fields = self.fields_by_doc.get(id).cloned().unwrap_or_default();
        fields.retain(|(code, _)| !code.contains("LitBoard."));
        self.fields_by_doc.insert(target.clone(), fields);
        self.unlinked_docs.push(target.clone());
        wire_ok(target, false)
    }
}

/// 排他创建模拟副本，拒绝覆盖既有文件。
fn copy_file(id: &str, target: &str) -> std::io::Result<()> {
    let mut src = File::open(id)?;
    let mut dst = File::create_new(target)?;
    if let Err(e) = std::io::copy(&mut src, &mut dst).and_then(|_| dst.sync_all()) {
        drop(dst);
        let _ = std::fs::remove_file(target);
        return Err(e);
    }
    Ok(())
}

#[cfg(all(test, windows))]
const MOCK_WORD: &str = r#"
$ErrorActionPreference = 'Stop'
$root = $env:LB_WORD_MOCK
$src = [IO.Path]::Combine($root, 'doc.docx')
$original = [pscustomobject]@{ Saved=$true; Path=$root; FullName=$src }
$word = [pscustomobject]@{ AutomationSecurity=1; Documents=[pscustomobject]@{} }
$word.Documents | Add-Member ScriptMethod Open {
  param($path)
  if ($path -eq $original.FullName -or [IO.File]::ReadAllText($path) -ne 'original') { throw 'bad copy' }
  $field = [pscustomobject]@{ Code=[pscustomobject]@{ Text='LitBoard.Citation.1' } }
  $field | Add-Member ScriptMethod Unlink { $this.Code.Text = 'unlinked' }
  $fields = [pscustomobject]@{ Count=1; Entry=$field }
  $fields | Add-Member ScriptMethod Item { return $this.Entry }
  $doc = [pscustomobject]@{ FullName=$path; Fields=$fields; ProtectionType=-1; ReadOnly=$false; Saved=$false }
  $doc | Add-Member ScriptMethod Save {
    if ($script:failSave) { throw 'mock save error' }
    [IO.File]::WriteAllText($this.FullName, $this.Fields.Entry.Code.Text); $this.Saved = $true
  }
  $doc | Add-Member ScriptMethod Close { $script:closed = $true }
  return $doc
}
$script:failSave = $true
try { Unlink-CitationCopy $word $original; throw 'false success' } catch { if ($_ -notmatch 'mock save error') { throw } }
if (!$script:closed -or [IO.Directory]::GetFiles($root).Length -ne 1) { throw 'failed copy left behind' }
$script:failSave = $false; $script:closed = $false
Unlink-CitationCopy $word $original
if (!$script:closed -or $word.AutomationSecurity -ne 1) { throw 'cleanup failed' }
"#;

/// 用模拟对象验证实际脚本的副本及失败清理。
#[cfg(all(test, windows))]
#[test]
fn powershell_copy_never_edits_original() {
    use base64::Engine;
    use std::fs;
    let root = std::env::temp_dir().join(format!("word-mock-{}-{}", std::process::id(), crate::actions_library::now_millis()));
    fs::create_dir(&root).unwrap();
    fs::write(root.join("doc.docx"), "original").unwrap();
    let script = format!("{COPY_SCRIPT}{MOCK_WORD}");
    let bytes: Vec<_> = script.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let encoded = base64::engine::general_purpose::STANDARD.encode(bytes);
    let out = std::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-EncodedCommand", &encoded])
        .env("LB_WORD_MOCK", &root).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(fs::read_to_string(root.join("doc.docx")).unwrap(), "original");
    assert_eq!(fs::read_to_string(root.join("doc_unlinked.docx")).unwrap(), "unlinked");
    fs::remove_dir_all(root).unwrap();
}

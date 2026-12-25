# 使用 Windows 文件共享与模拟 Word 验证副本发布。
# 在仓库根目录用 ReadAllText 载入 UTF-8 脚本。
param([string]$CopyScript, [ValidateSet('all', 'reader', 'collision', 'writer-readable')][string]$Case = 'all')
$ErrorActionPreference = 'Stop'
$repo = if ($PSScriptRoot) { [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../../../..')) } else { (Get-Location).Path }
if (!$CopyScript) { $CopyScript = Join-Path $repo 'rust/crates/litboard-app/src/word_copy.ps1' }
. ([scriptblock]::Create([IO.File]::ReadAllText($CopyScript)))
$evidence = Join-Path $repo '.tmp/solFix20261224/evidence/wordcopy'
$root = [IO.Directory]::CreateDirectory((Join-Path $evidence ('case-' + [guid]::NewGuid().ToString('N')))).FullName

# 只返回模拟文档的受管域集合。
function Get-StoryFields($doc) { $doc.Fields }

# 验证模拟文档允许修改。
function Assert-WordWritable($doc) { if ($doc.ReadOnly) { throw 'DOC_READONLY' } }

# 比对模拟状态或文件内容。
function Assert-Equal($actual, $expected, [string]$label) {
  if ($actual -cne $expected) { throw "$label expected '$expected', got '$actual'" }
}

# 验证错误且拒绝假成功。
function Assert-Throws([scriptblock]$operation, [string]$message) {
  try { $null = & $operation; throw 'unexpected success' }
  catch { if ($_ -notmatch [regex]::Escape($message)) { throw } }
}

# 在实际重试间隔释放人工锁。
function Start-Sleep([int]$Milliseconds) {
  Assert-Equal $Milliseconds 100 'restart delay'
  $script:waits++
  if ($script:mode -in @('transient', 'transient-range')) { $script:held.Dispose(); $script:held = $null }
  else { Microsoft.PowerShell.Utility\Start-Sleep -Milliseconds $Milliseconds }
}

# 使用 .NET SHA256 取散列并模拟复制中写入。
function Get-WordFileHash([string]$LiteralPath, $InputStream) {
  $sha = [Security.Cryptography.SHA256]::Create()
  try {
    if ($LiteralPath) {
      $stream = [IO.File]::OpenRead($LiteralPath)
      try { return [BitConverter]::ToString($sha.ComputeHash($stream)).Replace('-', '') } finally { $stream.Dispose() }
    }
    $result = [BitConverter]::ToString($sha.ComputeHash($InputStream)).Replace('-', '')
    if ($script:mode -eq 'mutating' -and $script:held -and $InputStream.Name -eq $script:savedPath) {
      $script:held.WriteByte(88)
      $script:held.Flush()
      $script:held.Dispose()
      $script:held = $null
    }
    $result
  } finally { $sha.Dispose() }
}

# 模拟保存、字段解除和后台句柄。
function New-StubCopy([string]$path) {
  $field = [pscustomobject]@{ Code=[pscustomobject]@{ Text='ADDIN LitBoard.Citation.1 "paper"' }; Result='[1]' }
  $field | Add-Member ScriptMethod Unlink { $this.Code.Text = 'plain' }
  $doc = [pscustomobject]@{ FullName=$path; Saved=$true; ReadOnly=$false; Fields=@($field); SaveFormat=$script:saveFormat }
  if ($script:mode -eq 'clean') { $doc.Fields = @() }
  $doc | Add-Member ScriptMethod SaveAs2 { param($path, $format) Set-StubSavedCopy $this $path $format }
  $doc | Add-Member ScriptMethod Close {
    param($saveChanges)
    Assert-Equal $saveChanges 0 'copy close mode'
    $script:closes++
    if ($script:mode -in @('fail-close', 'fail-close-after-save')) { throw 'synthetic close failed' }
    if ($script:mode -ne 'still-open') { $null = $script:hostWord.Documents.Remove($this) }
    if ($script:savedPath) { Set-ClosedFileState $script:savedPath }
  }
  $doc
}

# 模拟 Word 将结果写到不同的文件。
function Set-StubSavedCopy($doc, [string]$path, [int]$format) {
  Assert-Equal $format $script:saveFormat 'preserved save format'
  if ($path -eq $doc.FullName) { throw 'SaveAs must use a new path' }
  if ($script:mode -in @('fail-save', 'fail-close-after-save')) { throw 'synthetic save failed' }
  $script:savedPath = $path
  $doc.FullName = $path
  if ($script:mode -eq 'unsaved-flag') { $doc.Saved = $false; return }
  if ($script:mode -in @('unchanged', 'clean')) {
    [IO.File]::Copy($script:snapshotPath, $path)
    return
  }
  if ($doc.Fields[0].Code.Text -ne 'plain') { throw 'managed field was not unlinked' }
  [IO.File]::WriteAllText($path, ('plain ' + $doc.Fields[0].Result))
  if ($script:mode -eq 'field-restored') { $doc.Fields[0].Code.Text = 'ADDIN LitBoard.Citation.1 "restored"' }
}

# 模拟关闭后锁及并发目标占用。
function Set-ClosedFileState([string]$path) {
  if ($script:mode -eq 'reader') {
    $script:held = [IO.File]::Open($path, 'Open', 'Read', 'Read')
  } elseif ($script:mode -in @('writer-readable', 'mutating', 'transient-range')) {
    $script:held = [IO.File]::Open($path, 'Open', 'ReadWrite', 'ReadWrite')
    if ($script:mode -eq 'transient-range') { $script:held.Lock(0, 4) }
  } elseif ($script:mode -in @('transient', 'writer')) {
    $script:held = [IO.File]::Open($path, 'Open', 'ReadWrite', 'None')
  } elseif ($script:mode -eq 'target-race') {
    [IO.File]::WriteAllText($script:target, 'existing rival')
    $script:held = [IO.File]::Open($script:target, 'Open', 'Read', 'None')
  } elseif ($script:mode -eq 'empty') {
    [IO.File]::WriteAllBytes($path, [byte[]]@())
  }
}

# 模拟按文件名识别已打开文档。
function New-StubWord($original) {
  $docs = [Collections.Generic.List[object]]::new()
  $docs.Add($original)
  Add-Member -InputObject $docs NoteProperty Original $original
  Add-Member -InputObject $docs ScriptMethod Open {
    param($path)
    Assert-Equal $script:hostWord.AutomationSecurity 3 'macro suppression at open'
    if ([IO.Path]::GetFileName($path) -ieq $this.Original.Name) { return $this.Original }
    $script:snapshotPath = $path
    Assert-Equal ([IO.File]::ReadAllText($path)) $script:expectedSnapshot 'input snapshot content'
    $doc = New-StubCopy $path
    $this.Add($doc)
    $doc
  }
  [pscustomobject]@{ Documents=$docs; AutomationSecurity=1 }
}

# 核对发布结果和关闭次数。
function Assert-Published($result, [string]$target) {
  Assert-Equal $result $target 'published path'
  $expected = if ($script:mode -eq 'clean') { $script:expectedSnapshot } else { 'plain [1]' }
  Assert-Equal ([IO.File]::ReadAllText($target)) $expected 'published bytes'
  Assert-Equal $script:closes 1 'copied document closed once'
  Assert-Equal $script:hostWord.AutomationSecurity 1 'automation security restored'
}

# 配置模拟源的文件格式与预期快照。
function New-CopyCaseSource([string]$path, [string]$text) {
  [IO.File]::WriteAllText($path, $text)
  $extension = [IO.Path]::GetExtension($path)
  $script:saveFormat = @{'.doc'=0; '.docm'=13; '.docx'=12}[$extension]
  $script:expectedSnapshot = $text
  [pscustomobject]@{
    Name=[IO.Path]::GetFileName($path); Path=[IO.Path]::GetDirectoryName($path); FullName=$path
    Saved=$true; SaveFormat=$script:saveFormat; HasVBProject=($extension -eq '.docm')
  }
}

# 执行一个隔离的副本场景。
function Test-CopyCase([string]$mode, [string]$sourceName, [string]$expectedError = '') {
  $caseDir = [IO.Directory]::CreateDirectory((Join-Path $root $mode)).FullName
  $src = Join-Path $caseDir $sourceName
  $sourceText = if ($mode -eq 'clean') { 'original plain [1]' } else { 'original managed [1]' }
  $original = New-CopyCaseSource $src $sourceText
  $script:mode = $mode; $script:closes = 0; $script:waits = 0; $script:held = $null; $script:snapshotPath = $null; $script:savedPath = $null
  $script:target = Join-Path $caseDir ('output' + [IO.Path]::GetExtension($src))
  $script:hostWord = New-StubWord $original
  try {
    if ($expectedError) { Assert-Throws { Unlink-CitationCopy $script:hostWord $original $script:target } $expectedError }
    else { Assert-Published (Unlink-CitationCopy $script:hostWord $original $script:target) $script:target }
  } finally { if ($script:held) { $script:held.Dispose() } }
  Assert-Equal ([IO.File]::ReadAllText($src)) $sourceText 'original content'
  Assert-Equal $original.FullName $src 'original identity'
  if ($expectedError) { Assert-Equal $script:closes 1 'failure closes only the copy' }
  if ($mode -eq 'target-race') { Assert-Equal ([IO.File]::ReadAllText($script:target)) 'existing rival' 'target was not replaced' }
  elseif ($expectedError) { Assert-Equal (Test-Path -LiteralPath $script:target) $false 'failure did not publish' }
  if ($mode -in @('reader', 'writer', 'writer-readable')) {
    Assert-Equal (Test-Path -LiteralPath $script:savedPath) $true 'locked staging file retained'
  } else {
    Assert-Equal ([IO.Directory]::GetDirectories($caseDir).Count) 0 'staging paths cleaned'
  }
  if ($mode -in @('transient', 'transient-range')) { Assert-Equal $script:waits 1 'transient lock retried' }
  if ($mode -eq 'writer' -and ($script:waits -lt 1 -or $script:waits -gt 25)) { throw 'writer retry count out of bounds' }
  "Passed $mode"
}

# 拒绝会丢失宏的 DOCX 路径。
function Test-MacroDocxRejection {
  $src = Join-Path $root 'macro-disguised.docx'
  $original = New-CopyCaseSource $src 'original macro'
  $original.HasVBProject = $true
  $target = Join-Path $root 'macro-copy.docx'
  Assert-Throws { Unlink-CitationCopy $null $original $target } 'macro-enabled document'
  $original.HasVBProject = $false; $original.SaveFormat = 13
  Assert-Throws { Unlink-CitationCopy $null $original $target } 'macro-enabled document'
  Assert-Equal (Test-Path -LiteralPath $target) $false 'macro was not published as DOCX'
  'Passed macro-disguised'
}

try {
  if ($Case -in @('all', 'reader')) { Test-CopyCase reader 'original.doc' }
  if ($Case -in @('all', 'collision')) { Test-CopyCase collision 'SOURCE.DOC' }
  if ($Case -in @('all', 'writer-readable')) { Test-CopyCase writer-readable 'original.doc' }
  if ($Case -eq 'all') {
    Test-CopyCase transient 'original.doc'
    Test-CopyCase transient-range 'original.doc'
    Test-CopyCase writer 'original.doc' 'COPY_SAVE_FAILED'
    Test-CopyCase target-race 'original.doc' 'COPY_EXISTS'
    Test-CopyCase fail-save 'original.doc' 'synthetic save failed'
    Test-CopyCase fail-close 'original.doc' 'synthetic close failed'
    Test-CopyCase fail-close-after-save 'original.doc' 'synthetic save failed'
    Test-CopyCase unsaved-flag 'original.doc' 'COPY_SAVE_FAILED'
    Test-CopyCase unchanged 'original.doc' 'COPY_SAVE_FAILED'
    Test-CopyCase empty 'original.doc' 'COPY_SAVE_FAILED'
    Test-CopyCase field-restored 'original.doc' 'COPY_UNLINK_FAILED'
    Test-CopyCase still-open 'original.doc' 'staging document is still open'
    Test-CopyCase mutating 'original.doc' 'COPY_SAVE_FAILED'
    Test-CopyCase clean 'original.doc'
    Test-CopyCase legacy 'original.doc'
    Test-CopyCase macro-format 'original.docm'
    Test-MacroDocxRejection
  }
} finally { [IO.Directory]::Delete($root, $true) }

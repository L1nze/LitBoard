# 保存源文档的独立快照并仅解除副本中的域。

# 验证目标路径和源文档扩展名。
function Resolve-UnlinkTarget($source, [string]$requestedPath) {
  $extension = if ($source.Path) { [IO.Path]::GetExtension($source.FullName) } else { '.docx' }
  if (!$requestedPath) {
    if (!$source.Path) { throw 'COPY_TARGET_REQUIRED' }
    $name = [IO.Path]::GetFileNameWithoutExtension($source.FullName) + '_unlinked' + $extension
    $requestedPath = [IO.Path]::Combine($source.Path, $name)
  }
  if (![IO.Path]::IsPathRooted($requestedPath) -or [IO.Path]::GetFileName($requestedPath).Contains(':')) {
    throw 'COPY_TARGET_INVALID'
  }
  $target = [IO.Path]::GetFullPath($requestedPath)
  if ([IO.Path]::GetExtension($target) -ne $extension) { throw 'COPY_TARGET_FORMAT' }
  if ($source.Path -and $target -eq [IO.Path]::GetFullPath($source.FullName)) { throw 'COPY_EXISTS' }
  if (Test-Path -LiteralPath $target) { throw 'COPY_EXISTS' }
  $target
}

# 排他创建并按字节复制已保存源文件。
function Copy-SavedWordSnapshot([string]$source, [string]$stage, $created) {
  $share = [IO.FileShare]::ReadWrite -bor [IO.FileShare]::Delete
  $inputFile = [IO.File]::Open($source, [IO.FileMode]::Open, [IO.FileAccess]::Read, $share)
  try {
    $outputFile = [IO.File]::Open($stage, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write, [IO.FileShare]::None)
    $created.Add($stage)
    try { $inputFile.CopyTo($outputFile) } finally { $outputFile.Dispose() }
  } finally { $inputFile.Dispose() }
}

# 生成与源文档名称不同的独立暂存路径。
function New-WordStagePath([string]$folder, [string]$extension, [string]$sourceName) {
  do { $name = [guid]::NewGuid().ToString('N') + $extension }
  while ([string]::Equals($name, $sourceName, [StringComparison]::OrdinalIgnoreCase))
  [IO.Path]::Combine($folder, $name)
}

# 识别可无损转换的普通无宏 DOCX。
function Test-PlainWordDocx($source, [string]$extension) {
  if ($extension -ne '.docx') { return $false }
  if ($source.HasVBProject -or $source.SaveFormat -eq 13) {
    throw 'COPY_SAVE_FAILED: macro-enabled document requires a macro-enabled extension'
  }
  !$source.Path -or $source.SaveFormat -in @(12, 16)
}

# 复制旧格式和特殊格式的已保存文件。
function New-WordSnapshot($source, [string]$folder, [string]$extension, $created) {
  if (!$source.Saved -or !$source.Path) { throw 'SAVE_SOURCE_FIRST' }
  $before = Get-Item -LiteralPath $source.FullName
  $stage = New-WordStagePath $folder $extension $source.Name
  Copy-SavedWordSnapshot $source.FullName $stage $created
  $after = Get-Item -LiteralPath $source.FullName
  if (!$source.Saved -or $before.Length -ne $after.Length -or $before.LastWriteTimeUtc -ne $after.LastWriteTimeUtc) {
    throw 'DOC_CONFLICT'
  }
  $stage
}

# 直接从普通 DOCX 当前快照生成副本。
function New-FlatDocxSnapshot($source, [string]$folder, $created) {
  try { $snapshot = [string]$source.WordOpenXML } catch { $snapshot = '' }
  if (!$snapshot.Trim()) {
    if ($source.Saved -and $source.Path) { throw 'COPY_SAVE_FAILED: Word did not provide a snapshot' }
    throw 'SAVE_SOURCE_FIRST'
  }
  $stage = New-WordStagePath $folder '.docx' $source.Name
  Write-FlatWordCopy $snapshot $stage $created
  $stage
}

# 验证文件及其父目录均为普通路径。
function Assert-PlainWordStage([string]$stage) {
  Assert-PlainCopyDirectory ([IO.Path]::GetDirectoryName($stage))
  $attributes = [IO.File]::GetAttributes($stage)
  if ($attributes -band ([IO.FileAttributes]::Directory -bor [IO.FileAttributes]::ReparsePoint)) {
    throw 'COPY_TARGET_REPARSE'
  }
}

# 禁用宏，仅打开已验证的副本路径。
function Open-WordSnapshot($word, [string]$stage) {
  Assert-PlainWordStage $stage
  $security = $word.AutomationSecurity
  $missing = [Type]::Missing
  try {
    $word.AutomationSecurity = 3
    $doc = $word.Documents.Open($stage, $false, $false, $false, $missing, $missing, $false, $missing, $missing, $missing, $missing, $false)
    if (!$doc -or $doc.FullName -ne $stage) { throw 'COPY_OPEN_FAILED' }
    $doc
  } finally { $word.AutomationSecurity = $security }
}

# 判断是否是 LitBoard 引文或书目域。
function Test-LitWordInstruction([string]$instruction) {
  $instruction -match '^\s*ADDIN\s+LitBoard\.(?:Citation|Bibliography)\.1(?:\s|$)'
}

# 查找副本正文和注释中的受管域。
function Get-LitLinks($doc) {
  Get-StoryFields $doc | Where-Object { Test-LitWordInstruction $_.Code.Text }
}

# 解除副本中的受管域并返回数量。
function Remove-LitLinks($doc) {
  $fields = @(Get-LitLinks $doc)
  for ($i = $fields.Count - 1; $i -ge 0; $i--) { $fields[$i].Unlink() }
  if (Get-LitLinks $doc) { throw 'COPY_UNLINK_FAILED' }
  $fields.Count
}

# 从根目录逐级拒绝重解析点。
function Assert-PlainCopyDirectory([string]$path) {
  if (![IO.Path]::IsPathRooted($path) -or [IO.Path]::GetFullPath($path) -ne $path) { throw 'COPY_TARGET_INVALID' }
  $parents = [Collections.Generic.Stack[IO.DirectoryInfo]]::new()
  for ($dir = [IO.DirectoryInfo]::new($path); $dir; $dir = $dir.Parent) { $parents.Push($dir) }
  foreach ($dir in $parents) {
    $attrs = [IO.File]::GetAttributes($dir.FullName)
    if (($attrs -band [IO.FileAttributes]::ReparsePoint) -or !($attrs -band [IO.FileAttributes]::Directory)) {
      throw 'COPY_TARGET_REPARSE'
    }
  }
}

# 仅清理已知的普通临时文件和空目录。
function Clear-WordStage([string]$folder, $created) {
  foreach ($path in $created) {
    if ([IO.Path]::GetDirectoryName($path) -ne $folder) { continue }
    try {
      Assert-PlainCopyDirectory $folder
      $attrs = [IO.File]::GetAttributes($path)
      if (!($attrs -band ([IO.FileAttributes]::ReparsePoint -bor [IO.FileAttributes]::Directory))) { [IO.File]::Delete($path) }
    } catch { }
  }
  try {
    Assert-PlainCopyDirectory $folder
    [IO.Directory]::Delete($folder, $false)
  } catch { }
}

# 另存为独立文件并核对格式、位置与域。
function Save-UnlinkedSnapshot($copy, [string]$snapshot, [string]$extension, [string]$sourceName, $created) {
  $format = $copy.SaveFormat
  if ($null -eq $format) { throw 'COPY_SAVE_FAILED' }
  $stage = New-WordStagePath ([IO.Path]::GetDirectoryName($snapshot)) $extension $sourceName
  if (Test-Path -LiteralPath $stage) { throw 'COPY_EXISTS' }
  $created.Add($stage)
  $copy.SaveAs2($stage, [int]$format)
  if (!$copy.Saved -or $copy.FullName -ne $stage) { throw 'COPY_SAVE_FAILED' }
  if (Get-LitLinks $copy) { throw 'COPY_UNLINK_FAILED' }
  $stage
}

# 只重试系统报告的共享冲突或区域锁。
function Invoke-WordStageRetry([scriptblock]$operation) {
  for ($attempt = 0; ; $attempt++) {
    try { return (& $operation) }
    catch {
      $errorCode = $_.Exception.GetBaseException().HResult -band 0xffff
      if ($errorCode -notin @(32, 33)) { throw }
      if ($attempt -ge 20) { throw 'COPY_SAVE_FAILED: staging file is still locked' }
      Start-Sleep -Milliseconds 100
    }
  }
}

# 以共享方式打开已验证的保存产物。
function Open-WordStageRead([string]$stage) {
  Assert-PlainWordStage $stage
  $share = [IO.FileShare]::ReadWrite -bor [IO.FileShare]::Delete
  [IO.File]::Open($stage, 'Open', 'Read', $share)
}

# 用 .NET SHA256 计算文件或流摘要，不依赖外部 PSModulePath 中的 Get-FileHash。
function Get-WordFileHash([string]$LiteralPath, $InputStream) {
  $sha = [Security.Cryptography.SHA256]::Create()
  try {
    if ($LiteralPath) {
      $stream = [IO.File]::OpenRead($LiteralPath)
      try { $bytes = $sha.ComputeHash($stream) } finally { $stream.Dispose() }
    } else {
      $bytes = $sha.ComputeHash($InputStream)
    }
    [BitConverter]::ToString($bytes).Replace('-', '')
  } finally { $sha.Dispose() }
}

# 复读保存产物并校验内容与元数据。
function Assert-WordStageStable([string]$stage, $initial, [string]$digest) {
  $verify = Open-WordStageRead $stage
  try {
    if ((Get-WordFileHash -InputStream $verify) -ne $digest) { throw 'COPY_SAVE_FAILED' }
  } finally { $verify.Dispose() }
  $latest = Get-Item -LiteralPath $stage
  if ($initial.Length -ne $latest.Length -or $initial.LastWriteTimeUtc -ne $latest.LastWriteTimeUtc) {
    throw 'COPY_SAVE_FAILED'
  }
}

# 校验复制前后读取的副本字节一致。
function Copy-StableWordStage([string]$stage, [string]$before, $outputFile) {
  Assert-PlainWordStage $stage
  $initial = Get-Item -LiteralPath $stage
  $inputFile = Open-WordStageRead $stage
  try {
    if (!$inputFile.Length -or $inputFile.Length -ne $initial.Length) { throw 'COPY_SAVE_FAILED' }
    $digest = Get-WordFileHash -InputStream $inputFile
    if ($digest -eq $before) { throw 'COPY_SAVE_FAILED' }
    $inputFile.Position = 0
    $outputFile.Position = 0
    $outputFile.SetLength(0)
    $inputFile.CopyTo($outputFile)
    $outputFile.Flush()
    $outputFile.Position = 0
    if ($outputFile.Length -ne $initial.Length -or (Get-WordFileHash -InputStream $outputFile) -ne $digest) {
      throw 'COPY_SAVE_FAILED'
    }
    Assert-WordStageStable $stage $initial $digest
  } finally { $inputFile.Dispose() }
}

# 生成与 Word 文件句柄独立的发布副本。
function New-WordPublishStage([string]$stage, [string]$before, $created) {
  $folder = [IO.Path]::GetDirectoryName($stage)
  $path = New-WordStagePath $folder ([IO.Path]::GetExtension($stage))
  Assert-PlainCopyDirectory $folder
  $outputFile = [IO.File]::Open($path, 'CreateNew', 'ReadWrite', 'None')
  $created.Add($path)
  try { Invoke-WordStageRetry { Copy-StableWordStage $stage $before $outputFile } }
  finally { $outputFile.Dispose() }
  $path
}

# 确认 Word 未继续打开本次副本路径。
function Assert-WordSnapshotClosed($word, [string]$snapshot, [string]$stage) {
  foreach ($doc in $word.Documents) {
    if ($doc.FullName -in @($snapshot, $stage)) { throw 'COPY_SAVE_FAILED: staging document is still open' }
  }
}

# 仅打开并关闭属于本次操作的副本。
function Edit-WordSnapshot($word, $source, [string]$folder, [string]$extension, $created) {
  $snapshot = New-WordSnapshot $source $folder $extension $created
  $before = Get-WordFileHash -LiteralPath $snapshot
  $copy = Open-WordSnapshot $word $snapshot
  try {
    Assert-WordWritable $copy
    if (!(Remove-LitLinks $copy)) { $before = $null }
    $stage = Save-UnlinkedSnapshot $copy $snapshot $extension $source.Name $created
  } catch {
    try { $copy.Close(0) } catch { }
    throw
  }
  $copy.Close(0)
  Assert-WordSnapshotClosed $word $snapshot $stage
  New-WordPublishStage $stage $before $created
}

# 移动独立暂存文件并保留并发目标。
function Publish-WordStage([string]$stage, [string]$target) {
  Invoke-WordStageRetry {
    Assert-PlainWordStage $stage
    if (Test-Path -LiteralPath $target) { throw 'COPY_EXISTS' }
    try { [IO.File]::Move($stage, $target) }
    catch { if (Test-Path -LiteralPath $target) { throw 'COPY_EXISTS' }; throw }
  }
}

# 保存副本并以无覆盖方式发布。
function Unlink-CitationCopy($word, $source, [string]$requestedPath) {
  Assert-WordWritable $source
  if ($source.HasPassword -or $source.WriteReserved) { throw 'COPY_SOURCE_PASSWORD' }
  $target = Resolve-UnlinkTarget $source $requestedPath
  $ext = [IO.Path]::GetExtension($target)
  $parent = [IO.Path]::GetDirectoryName($target)
  Assert-PlainCopyDirectory $parent
  $folder = [IO.Path]::Combine($parent, ('LitBoard-' + [guid]::NewGuid()))
  $null = New-Item -ItemType Directory -Path $folder -ErrorAction Stop
  $created = [Collections.Generic.List[string]]::new()
  try {
    Assert-PlainCopyDirectory $folder
    $stage = if (Test-PlainWordDocx $source $ext) { New-FlatDocxSnapshot $source $folder $created }
             else { Edit-WordSnapshot $word $source $folder $ext $created }
    Publish-WordStage $stage $target
    $null = $created.Remove($stage)
  } finally { Clear-WordStage $folder $created }
  $target
}

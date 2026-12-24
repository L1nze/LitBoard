# Word 命令分派与复杂域操作。
# 收集正文、脚注和尾注中的域。
function Get-StoryFields($doc) {
  foreach ($type in @(1, 2, 3)) {
    if ($type -eq 2 -and $doc.Footnotes.Count -eq 0) { continue }
    if ($type -eq 3 -and $doc.Endnotes.Count -eq 0) { continue }
    $range = $doc.StoryRanges.Item($type)
    while ($null -ne $range) {
      $fields = $range.Fields
      for ($i = 1; $i -le $fields.Count; $i++) { $fields.Item($i) }
      $range = $range.NextStoryRange
    }
  }
}

# 只识别 LitBoard 的引文域。
function Get-CitationFields($doc) {
  foreach ($field in (Get-StoryFields $doc)) {
    if ($field.Code.Text -match '^\s*ADDIN\s+LitBoard\.Citation\.1(?:\s|$)') { $field }
  }
}

# 比对读取时的域快照。
function Assert-FieldSnapshot($fields, $expected) {
  if ($null -eq $expected) { return }
  if ($expected.Count -ne $fields.Count) { throw 'FIELDS_CHANGED' }
  for ($i = 0; $i -lt $fields.Count; $i++) {
    if (![string]::Equals($fields[$i].Code.Text, $expected[$i][0], [StringComparison]::Ordinal) -or
        ![string]::Equals($fields[$i].Result.Text, $expected[$i][1], [StringComparison]::Ordinal)) {
      throw 'FIELDS_CHANGED'
    }
  }
}

# 以完整标识匹配唯一已打开文档。
function Find-WordDocument($word, [string]$id) {
  $matches = @($word.Documents | Where-Object { $_.FullName -eq $id })
  if ($matches.Count -gt 1) { throw 'DOC_CONFLICT' }
  if ($matches.Count -ne 1) { throw 'DOC_NOT_FOUND' }
  $matches[0]
}

# 拒绝只读及受保护文档写入。
function Assert-WordWritable($doc) {
  if ($doc.ReadOnly -or $doc.ProtectionType -ne -1) { throw 'DOC_READONLY' }
}

# 阻止同一会话的桥接写入重叠。
function Invoke-WordWrite($word, $doc, $request) {
  $mutex = [Threading.Mutex]::new($false, 'Local\LitBoard.WordWrite')
  $locked = $false
  try {
    try { $locked = $mutex.WaitOne(0) }
    catch [Threading.AbandonedMutexException] { $locked = $true }
    if (!$locked) { throw 'DOC_CONFLICT' }
    Invoke-WordWriteRecord $word $doc $request
  } finally {
    if ($locked) { $mutex.ReleaseMutex() }
    $mutex.Dispose()
  }
}

# 校验后执行单条受管撤销记录。
function Invoke-WordWriteRecord($word, $doc, $request) {
  Assert-WordWritable $doc
  $fields = @()
  if ($request.op -in @('apply', 'bib')) {
    $fields = @(Get-CitationFields $doc)
    Assert-FieldSnapshot $fields $request.expectedFields
  }
  if ($request.op -eq 'apply' -and ($fields.Count -ne $request.results.Count -or $fields.Count -ne $request.codes.Count)) {
    throw 'FIELDS_CHANGED'
  }
  if ($request.op -eq 'bib' -and !$request.entries.Count) { return 'OK' }
  $undo = $word.UndoRecord
  if ($undo.IsRecordingCustomRecord) { throw 'DOC_CONFLICT' }
  $undo.StartCustomRecord('LitBoard ' + $request.op)
  try {
    if ($request.op -eq 'insert') { Insert-CitationField $word $doc $request }
    else {
      # 书目写入失败时，现有引文尚未修改。
      if ($request.entries.Count) { Update-LitBibliography $doc $request }
      if ($request.op -eq 'apply') { Write-CitationFields $fields $request }
    }
    Show-LitResults $word $doc
  } finally { $undo.EndCustomRecord() }
  'OK'
}

# 提供命令入口供实际桥与离线桩执行。
function Invoke-WordCommand($word, $request) {
  if ($request.op -eq 'ping') { return 'PONG' }
  if ($request.op -eq 'info') {
    $docs = @(foreach ($doc in $word.Documents) {
      [pscustomobject]@{ id=$doc.FullName; name=$doc.Name; readOnly=([bool]$doc.ReadOnly -or $doc.ProtectionType -ne -1) }
    })
    return ConvertTo-Json -Compress -InputObject $docs
  }
  $doc = Find-WordDocument $word $request.documentId
  switch ($request.op) {
    'fields' {
      $results = @(foreach ($field in (Get-CitationFields $doc)) { ,@([string]$field.Code.Text, [string]$field.Result.Text) })
      return ConvertTo-Json -Compress -InputObject $results
    }
    'unlink' { return Unlink-CitationCopy $word $doc $request.outputPath }
    { $_ -in @('insert', 'apply', 'bib') } { return Invoke-WordWrite $word $doc $request }
    default { throw 'WORD_COMMAND_UNKNOWN' }
  }
}

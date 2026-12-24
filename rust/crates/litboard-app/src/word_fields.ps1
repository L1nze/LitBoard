# Word 域结果、RTF 与书目段落写入。
# 创建复杂域占位并设置指令。
function Add-LitField($range, [string]$code) {
  # Word 2016 先建立 QUOTE 结果，再设置 ADDIN 指令。
  $field = $range.Fields.Add($range, 35, 'PLACEHOLDER', $true)
  $field.Code.Text = $code
  $field
}

# 导入 RTF 时保留原结果域绑定。
function Insert-LitRtf($range, [string]$rtf) {
  $rtf = [regex]::Replace($rtf, '\}\s*\z', '\nosupersub}')
  $tempRoot = if ($env:LITBOARD_WORD_TEMP) { $env:LITBOARD_WORD_TEMP } else { [IO.Path]::GetTempPath() }
  $path = [IO.Path]::Combine($tempRoot, ('LitBoard-' + [guid]::NewGuid() + '.rtf'))
  try {
    [IO.File]::WriteAllText($path, $rtf, [Text.Encoding]::ASCII)
    $range.InsertFile($path, [Type]::Missing, $false, $false, $false)
  } finally { [IO.File]::Delete($path) }
}

# 从同一故事读取域前的字体。
function Get-FieldFont($field) {
  $probe = $field.Code.Duplicate
  if ($probe.Start -gt 1) {
    $start = $probe.Start - 2
    try {
      $probe.SetRange($start, $start + 1)
      if ($probe.Font.Name -and $probe.Font.Size -lt 999999) {
        return @{ Name=$probe.Font.Name; Size=$probe.Font.Size }
      }
    } catch { }
  }
  @{ Name=$field.Result.Font.Name; Size=$field.Result.Font.Size }
}

# 写入域结果并去除额外段落标记。
function Set-LitFieldResult($field, [string]$value) {
  if (!$value.StartsWith('{\rtf', [StringComparison]::Ordinal)) {
    $field.Result.Text = $value
    return
  }
  $font = Get-FieldFont $field
  Insert-LitRtf $field.Result $value
  $tail = $field.Result.Duplicate
  if ($tail.End -gt $tail.Start) {
    $tail.Collapse(0)
    $null = $tail.MoveStart(1, -1)
    if ($tail.Text -eq "`r") { $tail.Text = '' }
  }
  $result = $field.Result
  if ($font.Name) { $result.Font.Name = $font.Name }
  if ($font.Size -gt 0 -and $font.Size -lt 999999) { $result.Font.Size = $font.Size }
}

# 将光标移出引文，恢复普通输入格式。
function Move-AfterLitField($word, $field) {
  $range = $field.Result.Duplicate
  $end = $range.End
  $range.Collapse(0)
  $range.Select()
  $caret = $word.Selection
  for ($i = 0; $i -lt 2 -and $caret.Range.Start -le $end; $i++) { $null = $caret.MoveRight(1, 1, 0) }
  $font = Get-FieldFont $field
  if ($font.Name) { $caret.Font.Name = $font.Name }
  if ($font.Size -gt 0 -and $font.Size -lt 999999) { $caret.Font.Size = $font.Size }
  $caret.Font.Superscript = 0
  $caret.Font.Subscript = 0
}

# 激活目标后创建引文并恢复光标。
function Insert-CitationField($word, $doc, $request) {
  $doc.Activate()
  if ($word.ActiveDocument.FullName -ne $doc.FullName) { throw 'DOC_CONFLICT' }
  $code = ' ADDIN LitBoard.Citation.1 "' + $request.payloadJson + '" '
  $field = Add-LitField $word.Selection.Range $code
  Set-LitFieldResult $field $request.renderedText
  Move-AfterLitField $word $field
}

# 只写入检索后确认匹配的引文域。
function Write-CitationFields($fields, $request) {
  for ($i = 0; $i -lt $fields.Count; $i++) {
    $field = $fields[$i]
    if ($request.codes[$i]) {
      $code = ' ADDIN LitBoard.Citation.1 "' + $request.codes[$i] + '" '
      if ($field.Code.Text.Trim() -cne $code.Trim()) { $field.Code.Text = $code }
    }
    if ($request.results[$i]) { Set-LitFieldResult $field $request.results[$i] }
  }
}

# 在目标窗口显示域结果并保护编辑光标。
function Show-LitResults($word, $doc) {
  if ($doc.ActiveWindow) { $doc.ActiveWindow.View.ShowFieldCodes = $false }
  if ($word.ActiveDocument.FullName -ne $doc.FullName) { return }
  $caret = $word.Selection.Range
  foreach ($field in (Get-CitationFields $doc)) {
    $result = $field.Result
    if ($caret.InStory($result) -and $caret.Start -ge $result.Start -and $caret.Start -le $result.End) {
      Move-AfterLitField $word $field
      return
    }
  }
}

# 应用 twips 缩进、行距及制表位。
function Set-BibliographyFormat($range, $spec) {
  if ($spec.Count -lt 5) { return }
  $format = $range.ParagraphFormat
  $format.LeftIndent = [double]$spec[1] / 20
  $format.FirstLineIndent = [double]$spec[2] / 20
  $format.SpaceAfter = [double]$spec[3] / 20
  if ([double]$spec[4] -gt 1) {
    $format.LineSpacingRule = 5
    $format.LineSpacing = [double]$spec[4] * 12
  } elseif ([double]$spec[4] -eq 1) { $format.LineSpacingRule = 0 }
  if ($spec.Count -ge 6) {
    $format.TabStops.ClearAll()
    if ($spec[5]) {
      foreach ($stop in $spec[5].Split('+')) { $null = $format.TabStops.Add([double]$stop / 20) }
    }
  }
}

# 寻找正文独立段落中的书目域。
function Find-BibliographyField($doc, $managed) {
  $probe = $doc.Content.Duplicate
  foreach ($field in $managed) {
    $result = $field.Result
    if ($result.StoryType -ne 1) { continue }
    $start = $result.Paragraphs.Item(1).Range.Start
    $fieldStart = $field.Code.Start - 1
    if ($fieldStart -lt $start) { continue }
    $probe.SetRange($start, $fieldStart)
    if (!($probe.Text -replace '[\x13\x14\x15\r]', '')) { return $field }
  }
}

# 在正文末尾单起一段放置书目。
function New-BibliographyRange($doc) {
  $range = $doc.Content.Duplicate
  $tail = $range.End - 1
  $needsBreak = $false
  if ($tail -gt $range.Start) {
    $range.SetRange($tail - 1, $tail)
    $needsBreak = $range.Text -ne "`r"
  }
  $range.SetRange($tail, $tail)
  if ($needsBreak) {
    $range.InsertParagraphBefore()
    $tail = $doc.Content.End - 1
    $range.SetRange($tail, $tail)
  }
  $range
}

# 更新或创建唯一可刷新书目域。
function Update-LitBibliography($doc, $request) {
  $spec = ([string]$request.formatSpec).Split(',')
  $data = ConvertTo-Json -InputObject @{version=1; entries=@($request.entries)} -Compress
  $payload = [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes($data))
  $code = ' ADDIN LitBoard.Bibliography.1 "' + $payload + '" '
  $managed = @(Get-StoryFields $doc | Where-Object { $_.Code.Text -match '^\s*ADDIN\s+LitBoard\.Bibliography\.1(?:\s|$)' })
  $field = Find-BibliographyField $doc $managed
  if ($null -eq $field) { $field = Add-LitField (New-BibliographyRange $doc) $code }
  elseif ($field.Code.Text.Trim() -cne $code.Trim()) { $field.Code.Text = $code }
  $body = if ($spec[0] -eq 'rtf') { '{\rtf1\ansi\deff0 ' + ($request.entries -join '\par ') + '}' }
          else { $request.entries -join "`r" }
  Set-LitFieldResult $field $body
  Set-BibliographyFormat $field.Result $spec
  foreach ($duplicate in $managed) {
    if (![object]::ReferenceEquals($duplicate, $field)) { $duplicate.Delete() }
  }
}

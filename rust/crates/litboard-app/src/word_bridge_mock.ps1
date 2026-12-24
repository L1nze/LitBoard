# 以模拟 Word 对象执行生产命令和副本脚本。
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$env:LITBOARD_WORD_TEMP = $env:LB_WORD_MOCK
$tokens = $errors = $null
$bridge = [IO.File]::ReadAllText($env:LB_WORD_SCRIPT)
$ast = [Management.Automation.Language.Parser]::ParseInput($bridge, [ref]$tokens, [ref]$errors)
if ($errors) { throw ($errors -join "`n") }
. ([scriptblock]::Create($ast.Extent.Text))
$null = [Management.Automation.Language.Parser]::ParseInput($env:LB_WORD_BOOTSTRAP, [ref]$tokens, [ref]$errors)
if ($errors) { throw ($errors -join "`n") }

# 构造带可修改排版的模拟范围。
function New-FakeRange([string]$text, [int]$story) {
  $fmt = [pscustomobject]@{LeftIndent=0; FirstLineIndent=0; SpaceAfter=0; LineSpacingRule=0; LineSpacing=0; TabStops=[pscustomobject]@{Values=@()}}
  $fmt.TabStops | Add-Member ScriptMethod ClearAll { $this.Values = @() }
  $fmt.TabStops | Add-Member ScriptMethod Add { param($value) $this.Values += $value }
  $font = [pscustomobject]@{Name='Synthetic Font'; Size=13; Superscript=1; Subscript=1}
  $range = [pscustomobject]@{Text=$text; StoryType=$story; Start=10; End=20; Font=$font; ParagraphFormat=$fmt; Paragraphs=[pscustomobject]@{} }
  $range.Paragraphs | Add-Member NoteProperty Anchor 1
  $range.Paragraphs | Add-Member ScriptMethod Item { param($index) [pscustomobject]@{ Range=[pscustomobject]@{Start=$this.Anchor} } }
  $range | Add-Member ScriptProperty Duplicate { New-FakeRange $this.Text $this.StoryType }
  $range | Add-Member ScriptMethod SetRange { param($start, $end) $this.Start=$start; $this.End=$end }
  $range | Add-Member ScriptMethod Collapse { param($direction) $this.Start=$this.End }
  $range | Add-Member ScriptMethod MoveStart { param($unit, $count) $this.Start += $count; $this.Text="`r" }
  $range | Add-Member ScriptMethod InStory { param($other) $this.StoryType -eq $other.StoryType }
  $range | Add-Member ScriptMethod Select {
    $this | Add-Member -Force NoteProperty Fields $script:word.ActiveDocument.StoryRanges.List[$this.StoryType].Fields
    $script:word.Selection.Range=$this
  }
  $range | Add-Member ScriptMethod InsertFile {
    param($path)
    if (!$this.Text) { throw 'RTF import lost its field binding' }
    $rtf = [IO.File]::ReadAllText($path)
    if (!$rtf.Contains('\nosupersub}')) { throw 'RTF lost its reset' }
    $this.Font.Name='Imported Font'; $this.Font.Size=9
    $this.Text = $rtf
  }
  $range
}

# 生成可删除和解除关联的模拟域。
function New-FakeField($fields, [string]$code, [string]$text) {
  $field = [pscustomobject]@{Code=(New-FakeRange $code $fields.Story); Result=(New-FakeRange $text $fields.Story); Owner=$fields}
  $field | Add-Member ScriptMethod Delete { $null = $this.Owner.List.Remove($this) }
  $field | Add-Member ScriptMethod Unlink { $this.Code.Text = 'unlinked' }
  $fields.List.Add($field)
  $field
}

# 生成支持按顺序存取的域集合。
function New-FakeFields([int]$story) {
  $fields = [pscustomobject]@{Story=$story; List=[Collections.Generic.List[object]]::new()}
  $fields | Add-Member ScriptProperty Count { $this.List.Count }
  $fields | Add-Member ScriptMethod Item { param($i) $this.List[$i - 1] }
  $fields | Add-Member ScriptMethod Add {
    param($range, $type, $placeholder, $format)
    if ($type -ne 35 -or !$format) { throw 'incorrect field creation' }
    $new = New-FakeField $this ('QUOTE ' + $placeholder) $placeholder
    if ($range.Content) { Set-FakeFieldAnchor $new $range.Start $range.Start }
    if ($script:insertFirst -and $this.Story -eq 1) { $null = $this.List.Remove($new); $this.List.Insert(0, $new) }
    $new
  }
  $fields
}

# 生成不涉及 Office 的模拟文档。
function New-FakeDocument($name) {
  $stories = @(@{}, @{Fields=(New-FakeFields 1); NextStoryRange=$null}, @{Fields=(New-FakeFields 2); NextStoryRange=$null}, @{Fields=(New-FakeFields 3); NextStoryRange=$null})
  $range = New-FakeRange "manuscript`r`r" 1
  $range.Start = 0; $range.End = $range.Text.Length
  $range | Add-Member NoteProperty Fields $stories[1].Fields
  $range | Add-Member NoteProperty AddedParagraphs 0
  $range | Add-Member -Force ScriptProperty Duplicate { New-FakeBodyRange $this }
  $doc = [pscustomobject]@{Name=[IO.Path]::GetFileName($name); FullName=$name; Path=[IO.Path]::GetDirectoryName($name); Saved=$true;
    ProtectionType=-1; ReadOnly=$false; HasPassword=$false; WriteReserved=$false; Footnotes=@(1); Endnotes=@(1); StoryRanges=[pscustomobject]@{List=$stories}; Content=$range;
    ActiveWindow=[pscustomobject]@{ View=[pscustomobject]@{ ShowFieldCodes=$true } }; WordOpenXML='<synthetic-snapshot>unsaved</synthetic-snapshot>' }
  $doc.StoryRanges | Add-Member ScriptMethod Item { param($i) $this.List[$i] }
  $doc | Add-Member ScriptMethod Range { param($start, $end) throw "Argument: '1' should be a System.Management.Automation.PSReference. Use [ref]." }
  $doc | Add-Member ScriptMethod Activate { $script:word.ActiveDocument=$this }
  $doc | Add-Member ScriptMethod Save {
    if ($script:failSave) { throw 'mock save error' }
    if (Get-CitationFields $this) { throw 'copy has remaining citations' }
    if ($this.StoryRanges.List[3].Fields.List[0].Code.Text -ne 'unlinked') { throw 'copy has remaining endnote bibliography' }
    [IO.File]::WriteAllText($this.FullName, ('unlinked:' + $script:snapshotText)); $this.Saved = $true
    if ($script:leaveExtraFile) {
      $script:stagedPath = [IO.Path]::GetDirectoryName($this.FullName)
      [IO.File]::WriteAllText([IO.Path]::Combine($script:stagedPath, 'source.xml'), 'keep')
    }
  }
  $doc | Add-Member ScriptMethod SaveAs2 { param($path, $format) $this.FullName=$path; $this.Save() }
  $doc | Add-Member ScriptMethod Close { $script:closed=$true }
  $doc
}

# 比对模拟操作结果。
function Assert-Equal($actual, $expected, [string]$label) {
  if ($actual -cne $expected) { throw "$label expected '$expected', got '$actual'" }
}

# 核对失败状态和错误标识。
function Assert-Throws([scriptblock]$operation, [string]$message) {
  try { & $operation; throw 'false success' }
  catch { if ($_ -notmatch [regex]::Escape($message)) { throw } }
}

# 构造带重复书目和三个故事的模拟 Word。
function New-TestWord($path) {
  $doc = New-FakeDocument $path
  $null = New-FakeField $doc.StoryRanges.List[2].Fields ' ADDIN LitBoard.Citation.1 "foot" ' 'old foot'
  $null = New-FakeField $doc.StoryRanges.List[3].Fields ' ADDIN LitBoard.Citation.1 "end" ' 'old end'
  $null = New-FakeField $doc.StoryRanges.List[1].Fields ' ADDIN LitBoard.Citation.1 "body" ' 'old body'
  $null = New-FakeField $doc.StoryRanges.List[1].Fields ' ADDIN ZOTERO_ITEM CSL_CITATION {} ' 'unmanaged Zotero'
  $bib = New-FakeField $doc.StoryRanges.List[1].Fields ' ADDIN LitBoard.Bibliography.1 "old" ' 'old bibliography'
  Set-FakeFieldAnchor $bib ($doc.Content.End - 1) ($doc.Content.End - 1)
  $null = New-FakeField $doc.StoryRanges.List[1].Fields ' ADDIN LitBoard.Bibliography.1 "duplicate" ' 'duplicate bibliography'
  $undo = [pscustomobject]@{Open=0}
  $undo | Add-Member ScriptProperty IsRecordingCustomRecord { $this.Open -gt 0 }
  $undo | Add-Member ScriptMethod StartCustomRecord { param($label) $this.Open += 1 }
  $undo | Add-Member ScriptMethod EndCustomRecord { $this.Open -= 1 }
  $selection = [pscustomobject]@{Range=$doc.Content; Font=$doc.Content.Font}
  $selection | Add-Member ScriptMethod MoveRight { param($unit, $count, $extend) $this.Range.Start += $count }
  [pscustomobject]@{Documents=@($doc); UndoRecord=$undo; Selection=$selection; ActiveDocument=$doc}
}

# 核对故事顺序、RTF 更新及写入冲突。
function Test-Refresh($word, $path) {
  $doc = $word.ActiveDocument
  $body = $doc.StoryRanges.List[1].Fields.List[0]
  $foot = $doc.StoryRanges.List[2].Fields.List[0]
  $end = $doc.StoryRanges.List[3].Fields.List[0]
  $f = ConvertFrom-Json (Invoke-WordCommand $word @{op='fields'; documentId=$path})
  Assert-Equal (($f | ForEach-Object { $_[1] }) -join ',') 'old body,old foot,old end' 'story order'
  $apply = @{op='apply'; documentId=$path; expectedFields=$f; results=@('{\rtf one}', '{\rtf two}', '{\rtf three}'); codes=@('', '', ''); entries=@('English entry', '{\i Journal}'); formatSpec='rtf,360,-360,40,2,360+720'}
  $body.Result.Text='conflicting change'
  Assert-Throws { Invoke-WordCommand $word $apply } 'FIELDS_CHANGED'
  Assert-Equal $foot.Result.Text 'old foot' 'conflict made no edits'
  $body.Result.Text='old body'
  $doc.ReadOnly=$true
  Assert-Throws { Invoke-WordCommand $word $apply } 'DOC_READONLY'
  $doc.ReadOnly=$false
  $null = Invoke-WordCommand $word $apply
  if ($foot.Result.Text -notmatch 'two' -or $end.Result.Text -notmatch 'three') { throw 'missing note update' }
  Assert-Equal $body.Result.Font.Name 'Synthetic Font' 'restored font'
  Assert-Equal $body.Result.Font.Size 13 'restored size'
}

# 核对书目幂等及光标移位。
function Test-BibliographyAndInsert($word, $path) {
  $doc = $word.ActiveDocument
  $bib = @(Get-StoryFields $doc | Where-Object { $_.Code.Text -match 'LitBoard.Bibliography' })
  Assert-Equal $bib.Count 1 'duplicate bibliography cleanup'
  if (!$bib[0].Result.Text.StartsWith('{\rtf') -or !$bib[0].Result.Text.Contains('English entry\par {\i Journal}')) { throw 'bibliography RTF routing failed' }
  Assert-Equal $bib[0].Result.ParagraphFormat.FirstLineIndent -18 'hanging indent'
  Assert-Equal $bib[0].Result.ParagraphFormat.SpaceAfter 2 'paragraph spacing'
  Assert-Equal ($bib[0].Result.ParagraphFormat.TabStops.Values -join ',') '18,36' 'tab stops'
  $request = @{op='bib'; documentId=$path; entries=@('revised'); formatSpec='rtf,0,0,0,1,'}
  $null = Invoke-WordCommand $word $request
  Assert-Equal (@(Get-StoryFields $doc | Where-Object { $_.Code.Text -match 'LitBoard.Bibliography' }).Count) 1 'repeat bibliography'
  if (!$bib[0].Result.Text.Contains('revised')) { throw 'old bibliography not replaced' }
  $script:insertFirst=$true
  $null = Invoke-WordCommand $word @{op='insert'; documentId=$path; payloadJson='{}'; renderedText='{\rtf {\super [1]}}'}
  Assert-Equal $word.Selection.Font.Superscript 0 'cleared typing superscript'
  Assert-Equal $word.Selection.Range.Start 21 'caret outside the field'
  Assert-Equal $doc.ActiveWindow.View.ShowFieldCodes $false 'show results'
  Assert-Equal $word.UndoRecord.Open 0 'close undo record'
}

# 构造只能打开临时副本的模拟 Word。
function New-CopyWord($src) {
  $word=[pscustomobject]@{AutomationSecurity=1; Documents=[pscustomobject]@{Original=$src}}
  $word.Documents | Add-Member ScriptMethod Open {
    param($path)
    if ($path -eq $this.Original) { throw 'opened actual source' }
    Assert-Equal ([IO.Path]::GetExtension($path)) '.docx' 'strict DOCX uses the original format'
    $script:snapshotText=[IO.File]::ReadAllText($path)
    $doc=New-FakeDocument $path
    $doc | Add-Member NoteProperty SaveFormat 24
    $null=New-FakeField $doc.StoryRanges.List[1].Fields 'ADDIN LitBoard.Citation.1 "body"' 'body'
    $null=New-FakeField $doc.StoryRanges.List[2].Fields 'ADDIN LitBoard.Citation.1 "foot"' 'foot'
    $null=New-FakeField $doc.StoryRanges.List[3].Fields 'ADDIN LitBoard.Bibliography.1 "end"' 'end'
    $doc.Saved=$false
    $doc
  }
  $word
}

# 核对已保存副本和失败清理。
function Test-SavedCopy($word, $original, $root) {
  $original | Add-Member NoteProperty SaveFormat 24
  $custom=[IO.Path]::Combine($root, 'custom.docx')
  $script:failSave=$true
  Assert-Throws { Unlink-CitationCopy $word $original $custom } 'mock save error'
  if (!$script:closed -or (Test-Path -LiteralPath $custom) -or [IO.Directory]::GetDirectories($root).Count) { throw 'failure left a copy behind' }
  $script:failSave=$false; $script:closed=$false
  $saved=Unlink-CitationCopy $word $original
  Assert-Equal ([IO.File]::ReadAllText($saved)) 'unlinked:original' 'saved copy'
  Assert-Equal $script:closed $true 'close copied document'
  Assert-Equal $word.AutomationSecurity 1 'restore macro settings'
}

# 核对未保存快照和冲突保护。
function Test-UnsavedCopy($word, $original, $root, $src) {
  $custom=[IO.Path]::Combine($root, 'custom.docx')
  $original.Saved=$false
  $original.SaveFormat=12
  $marker = 'unlinked:<synthetic-snapshot>unsaved</synthetic-snapshot>'
  $original.WordOpenXML=New-FakeFlatOpc $marker
  $dirty=Unlink-CitationCopy $word $original $custom
  $story = Read-FlatWordXml ([Text.Encoding]::UTF8.GetString((Read-TestDocxPart $dirty 'word/document.xml')).TrimStart([char]0xfeff))
  Assert-Equal ($story.GetElementsByTagName('w:t')[1].InnerText) $marker 'dirty snapshot'
  Assert-Equal (@($story.GetElementsByTagName('w:fldSimple')).Count) 1 'only the unrelated simple field remains'
  Assert-Equal ([IO.File]::ReadAllText($src)) 'original' 'original bytes'
  Assert-Equal $original.FullName $src 'original identity'
  Assert-Equal $original.Saved $false 'original saved flag'
  Assert-Throws { Unlink-CitationCopy $word $original $custom } 'COPY_EXISTS'
  Assert-Throws { Unlink-CitationCopy $word $original $src } 'COPY_EXISTS'
  $untitled=New-FakeDocument 'Document1'
  $untitled.Saved=$false
  $untitled.WordOpenXML=New-FakeFlatOpc 'untitled result'
  $untitledTarget=[IO.Path]::Combine($root, 'first-save-copy.docx')
  $null=Unlink-CitationCopy $word $untitled $untitledTarget
  Assert-Equal $untitled.FullName 'Document1' 'untitled document identity'
  $untitled.WordOpenXML=''
  Assert-Throws { Unlink-CitationCopy $word $untitled ([IO.Path]::Combine($root, 'missing-snapshot.docx')) } 'SAVE_SOURCE_FIRST'
  $original.HasPassword=$true
  Assert-Throws { Unlink-CitationCopy $word $original ([IO.Path]::Combine($root, 'protected.docx')) } 'COPY_SOURCE_PASSWORD'
  $original.HasPassword=$false
  $original.ReadOnly=$true
  Assert-Throws { Unlink-CitationCopy $word $original $custom } 'DOC_READONLY'
}

# 验证暂存清理避开联接点和未知文件。
function Test-CopyCleanupBoundary($word, $original, [string]$root) {
  $other = [IO.Path]::Combine($root, 'protected')
  $null = [IO.Directory]::CreateDirectory($other)
  $sentinel = [IO.Path]::Combine($other, 'source.docx')
  [IO.File]::WriteAllText($sentinel, 'must remain')
  $junction = [IO.Path]::Combine($root, 'redirect')
  $null = New-Item -ItemType Junction -Path $junction -Target $other
  try {
    Assert-Throws { Assert-PlainCopyDirectory $junction } 'COPY_TARGET_REPARSE'
    Clear-WordStage $junction @([IO.Path]::Combine($junction, 'source.docx'))
    Assert-Equal ([IO.File]::ReadAllText($sentinel)) 'must remain' 'junction sentinel'
  } finally { [IO.Directory]::Delete($junction, $false) }
  $target = [IO.Path]::Combine($root, 'published.docx')
  $script:leaveExtraFile = $true
  $result = Unlink-CitationCopy $word $original $target
  $script:leaveExtraFile = $false
  Assert-Equal $result $target 'success despite nonempty staging directory'
  Assert-Equal ([IO.File]::ReadAllText($target)) 'unlinked:original' 'published output'
  Assert-Equal ([IO.File]::ReadAllText([IO.Path]::Combine($script:stagedPath, 'source.xml'))) 'keep' 'unknown file preserved'
}

$root = $env:LB_WORD_MOCK
$path = [IO.Path]::Combine($root, 'synthetic.docx')
$script:word = New-TestWord $path
Test-Refresh $word $path
Test-BibliographyAndInsert $word $path
$script:insertFirst = $false
Test-BibliographyRanges $path
$src = [IO.Path]::Combine($root, 'original.docx')
[IO.File]::WriteAllText($src, 'original')
$original = New-FakeDocument $src
$copyHost = New-CopyWord $src
Test-SavedCopy $copyHost $original $root
Test-CopyCleanupBoundary $copyHost $original $root
Test-UnsavedCopy $copyHost $original $root $src
'Word bridge offline contract passed'

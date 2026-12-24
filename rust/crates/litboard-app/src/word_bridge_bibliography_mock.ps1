# 严格模拟正文范围、书目定位与写入保护。
# 模拟有独立端点和共享正文的范围。
function New-FakeBodyRange($content) {
  $range = [pscustomobject]@{Start=$content.Start; End=$content.End; Content=$content; Fields=$content.Fields}
  $range | Add-Member ScriptProperty Text { $this.Content.Text.Substring($this.Start, $this.End - $this.Start) }
  $range | Add-Member ScriptMethod SetRange {
    param([int]$start, [int]$end)
    if ($start -lt $this.Content.Start -or $end -gt $this.Content.End -or $start -gt $end) { throw 'invalid body range' }
    $this.Start = $start; $this.End = $end
  }
  $range | Add-Member ScriptMethod InsertParagraphBefore {
    if ($this.Start -ne $this.End -or $this.Start -ne ($this.Content.End - 1)) { throw 'paragraph inserted outside body tail' }
    $this.Content.Text = $this.Content.Text.Insert($this.Start, "`r")
    $this.Content.End += 1
    $this.Content.AddedParagraphs += 1
  }
  $range
}

# 绑定模拟域的正文位置和段首。
function Set-FakeFieldAnchor($field, [int]$start, [int]$paragraphStart) {
  $field.Code.Start = $start + 1
  $field.Result.Start = $start + 6
  $field.Result.Paragraphs.Anchor = $paragraphStart
}

# 重置书目域并设置合成正文。
function Set-TestBibliographyBody($word, [string]$text) {
  $doc = $word.ActiveDocument
  foreach ($field in @(Get-StoryFields $doc | Where-Object { $_.Code.Text -match 'LitBoard.Bibliography' })) { $field.Delete() }
  $doc.Content.Text = $text
  $doc.Content.End = $text.Length
}

# 验证不同文末结构与重复写入。
function Test-NewBibliography($path, [string]$text, [int]$paragraphs) {
  $script:word = New-TestWord $path
  Set-TestBibliographyBody $word $text
  $doc = $word.ActiveDocument
  $snapshot = ConvertFrom-Json (Invoke-WordCommand $word @{op='fields'; documentId=$path})
  $apply = @{op='apply'; documentId=$path; expectedFields=$snapshot; results=@('[2]', 'foot', 'end'); codes=@('', '', ''); entries=@('Entry 1', 'Entry 2'); formatSpec='plain,360,-360,40,2,360+720'}
  Assert-Equal (Invoke-WordCommand $word $apply) 'OK' 'create bibliography'
  $bib = $doc.Content.Fields.List[2]
  Assert-Equal $bib.Result.Text "Entry 1`rEntry 2" 'plain bibliography paragraphs'
  Assert-Equal $doc.Content.Text ($text + ("`r" * $paragraphs)) 'body paragraph preserved'
  Assert-Equal $doc.Content.AddedParagraphs $paragraphs 'new bibliography paragraph'
  Assert-Equal $doc.Content.Fields.List[0].Result.Text '[2]' 'updated body'
  Assert-Equal $doc.StoryRanges.List[2].Fields.List[0].Result.Text 'foot' 'updated footnote'
  Assert-Equal $doc.StoryRanges.List[3].Fields.List[0].Result.Text 'end' 'updated endnote'
  $request = @{op='bib'; documentId=$path; entries=@('Revised'); formatSpec='plain,360,-360,40,1,360'}
  Assert-Equal (Invoke-WordCommand $word $request) 'OK' 'repeat bibliography'
  Assert-Equal $doc.Content.Fields.Count 3 'one bibliography remains'
  Assert-Equal $bib.Result.Text 'Revised' 'same bibliography revised'
  Assert-Equal $doc.Content.AddedParagraphs $paragraphs 'repeat added no paragraph'
}

# 验证旧粘连书目迁往正文独立段。
function Test-JammedBibliography($path) {
  $script:word = New-TestWord $path
  Set-TestBibliographyBody $word "Text [1]`r"
  $doc = $word.ActiveDocument
  $jammed = New-FakeField $doc.Content.Fields ' ADDIN LitBoard.Bibliography.1 "jammed" ' 'old entries'
  Set-FakeFieldAnchor $jammed 8 0
  $null = New-FakeField $doc.StoryRanges.List[2].Fields ' ADDIN LitBoard.Bibliography.1 "foot" ' 'note entries'
  $request = @{op='bib'; documentId=$path; entries=@('New entries'); formatSpec='plain,0,0,0,1,'}
  Assert-Equal (Invoke-WordCommand $word $request) 'OK' 'replace jammed bibliography'
  Assert-Equal $doc.Content.Fields.Count 3 'jammed bibliography removed'
  Assert-Equal $doc.StoryRanges.List[2].Fields.Count 1 'only citation remains in footnote'
  Assert-Equal $doc.Content.Text "Text [1]`r`r" 'adjacent main text preserved'
  Assert-Equal $doc.Content.Fields.List[2].Result.Text 'New entries' 'new bibliography content'
}

# 拒绝冲突和空请求，保留已有编辑。
function Test-BibliographyGuards($path) {
  $script:word = New-TestWord $path
  $doc = $word.ActiveDocument
  $snapshot = Invoke-WordCommand $word @{op='fields'; documentId=$path}
  $apply = @{op='apply'; documentId=$path; expectedFields=(ConvertFrom-Json $snapshot); results=@('new body', 'new foot', 'new end'); codes=@('{}', '', ''); entries=@('entry'); formatSpec='plain,0,0,0,1,'}
  Assert-Equal (Invoke-WordCommand $word @{op='bib'; documentId=$path; entries=@()}) 'OK' 'cancelled bibliography'
  $word.UndoRecord.Open = 1
  Assert-Throws { Invoke-WordCommand $word $apply } 'DOC_CONFLICT'
  Assert-Equal $word.UndoRecord.Open 1 'leave prior undo record open'
  $word.UndoRecord.Open = 0
  $foot = $doc.StoryRanges.List[2].Fields.List[0]
  $foot.Result.Text = 'concurrent footnote edit'
  Assert-Throws { Invoke-WordCommand $word $apply } 'FIELDS_CHANGED'
  $foot.Result.Text = 'old foot'
  Assert-Equal (Invoke-WordCommand $word @{op='fields'; documentId=$path}) $snapshot 'cancel and conflict preserve fields'
  Assert-Equal $doc.Content.Fields.Count 4 'cancel and conflict preserve bibliography'
  Assert-Equal $doc.Content.AddedParagraphs 0 'cancel and conflict preserve body'
  Assert-Equal $doc.ActiveWindow.View.ShowFieldCodes $true 'cancel and conflict preserve view'
}

# 模拟书目写失败并核对引文无改动。
function Test-BibliographyFailure($path) {
  $script:word = New-TestWord $path
  $doc = $word.ActiveDocument
  $doc.Content.Fields.List[2].Result | Add-Member -Force ScriptMethod InsertFile { throw 'mock bibliography import failure' }
  $snapshot = Invoke-WordCommand $word @{op='fields'; documentId=$path}
  $apply = @{op='apply'; documentId=$path; expectedFields=(ConvertFrom-Json $snapshot); results=@('new body', 'new foot', 'new end'); codes=@('{}', '', ''); entries=@('entry'); formatSpec='rtf,0,0,0,1,'}
  Assert-Throws { Invoke-WordCommand $word $apply } 'mock bibliography import failure'
  Assert-Equal (Invoke-WordCommand $word @{op='fields'; documentId=$path}) $snapshot 'bibliography failure preserves citation fields'
  Assert-Equal $doc.Content.Fields.Count 4 'bibliography failure preserves existing fields'
  Assert-Equal $doc.Content.Fields.List[3].Result.Text 'duplicate bibliography' 'cleanup waits for successful write'
  Assert-Equal $word.UndoRecord.Open 0 'failure closes its own undo record'
}

# 运行严格书目对象回归。
function Test-BibliographyRanges($path) {
  Test-NewBibliography $path "manuscript`r" 1
  Test-NewBibliography $path "manuscript`r`r" 0
  Test-NewBibliography $path "`r" 0
  Test-JammedBibliography $path
  Test-BibliographyGuards $path
  Test-BibliographyFailure $path
}

# 离线验证普通 DOCX 无需在 Word 中打开暂存文件。
$ErrorActionPreference = 'Stop'
$repo = if ($PSScriptRoot) { [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../../../..')) } else { (Get-Location).Path }
foreach ($name in @('word_copy.ps1', 'word_flat_opc.ps1')) {
  . ([scriptblock]::Create([IO.File]::ReadAllText((Join-Path $repo "rust/crates/litboard-app/src/$name"))))
}
. ([scriptblock]::Create([IO.File]::ReadAllText((Join-Path $repo 'rust/crates/litboard-app/tests/word_flat_opc_fixture.ps1'))))
$root = [IO.Directory]::CreateDirectory((Join-Path $repo ('.tmp/solFix20261224/evidence/wordcopy/flat-' + [guid]::NewGuid().ToString('N')))).FullName

# 核对模拟源可写。
function Assert-WordWritable($doc) { if ($doc.ReadOnly) { throw 'DOC_READONLY' } }

# 比较预期值与实际值。
function Assert-Equal($actual, $expected, [string]$label) {
  if ($actual -cne $expected) { throw "$label expected '$expected', got '$actual'" }
}

# 解析生成文档的指定 XML 部件。
function Read-PublishedWordXml([string]$path, [string]$name) {
  $encoded = [Text.Encoding]::UTF8.GetString((Read-TestDocxPart $path $name))
  Read-FlatWordXml ($encoded.TrimStart([char]0xfeff))
}

# 核对解除后的结果文本、样式和无关域。
function Assert-PublishedStories([string]$path) {
  $body = Read-PublishedWordXml $path 'word/document.xml'
  Assert-Equal (($body.GetElementsByTagName('w:t') | ForEach-Object { $_.InnerText }) -join '|') 'before |[1]| after|source entry|8|other field|external link' 'body results'
  Assert-Equal ($body.GetElementsByTagName('w:vertAlign')[0].GetAttribute('w:val')) 'superscript' 'superscript style'
  Assert-Equal ($body.GetElementsByTagName('w:i').Count) 1 'italic style'
  Assert-Equal ($body.GetElementsByTagName('w:fldSimple').Count) 1 'only unrelated simple field remains'
  Assert-Equal ($body.GetElementsByTagName('w:fldSimple')[0].GetAttribute('w:instr')) ' PAGE ' 'unrelated simple field'
  Assert-Equal ($body.GetElementsByTagName('w:fldChar').Count) 3 'only unrelated complex field remains'
  Assert-Equal ($body.GetElementsByTagName('w:instrText')[0].InnerText) ' ADDIN ZOTERO_ITEM CSL_CITATION {} ' 'unrelated complex field'
  $foot = Read-PublishedWordXml $path 'word/footnotes.xml'
  Assert-Equal ($foot.GetElementsByTagName('w:t')[0].InnerText) 'footnote result' 'footnote text'
  Assert-Equal ($foot.GetElementsByTagName('w:fldSimple').Count) 0 'footnote field removed'
  $end = Read-PublishedWordXml $path 'word/endnotes.xml'
  Assert-Equal ($end.GetElementsByTagName('w:t')[0].InnerText) 'endnote result' 'endnote text in marker run'
  Assert-Equal ($end.GetElementsByTagName('w:fldChar').Count) 0 'endnote field removed'
}

# 使用系统包读取器核对附件与关系。
function Assert-PublishedPackage([string]$path) {
  Add-Type -AssemblyName WindowsBase
  $package = [IO.Packaging.Package]::Open($path, 'Open', 'Read')
  try {
    $main = @($package.GetRelationships())[0]
    Assert-Equal $main.TargetUri.OriginalString 'word/document.xml' 'root relationship'
    $uri = [IO.Packaging.PackUriHelper]::CreatePartUri([uri]::new('word/document.xml', [UriKind]::Relative))
    $part = $package.GetPart($uri)
    Assert-Equal $part.ContentType 'application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml' 'main content type'
    $link = $part.GetRelationship('rId2')
    Assert-Equal $link.TargetMode 'External' 'external relationship mode'
    Assert-Equal $link.TargetUri.OriginalString 'https://example.invalid/unchanged' 'external URI preserved'
    $uri = [IO.Packaging.PackUriHelper]::CreatePartUri([uri]::new('word/media/file%20name.bin', [UriKind]::Relative))
    $attachment = $package.GetPart($uri)
    Assert-Equal $attachment.ContentType 'application/octet-stream' 'attachment content type'
  } finally { $package.Close() }
  Assert-Equal ([Convert]::ToBase64String((Read-TestDocxPart $path 'word/media/file%20name.bin'))) 'AQID/w==' 'attachment bytes'
}

# 返回可模拟保存的普通 DOCX 源。
function New-TestFlatSource([string]$snapshot) {
  [pscustomobject]@{ Name='Document1'; Path=''; FullName='Document1'; WordOpenXML=$snapshot; Saved=$false; SaveFormat=16 }
}

# 在同一源会话中连续发布并保留原文件。
function Test-FlatCopyTwice {
  $original = New-TestFlatSource (New-FakeFlatOpc '[1]')
  $first = Join-Path $root 'first.docx'
  Assert-Equal (Unlink-CitationCopy $null $original $first) $first 'publish before saving'
  Assert-Equal $original.FullName 'Document1' 'untitled identity'
  $original.Name = 'source.docx'; $original.Path = $root; $original.FullName = Join-Path $root $original.Name; $original.Saved = $true
  [IO.File]::WriteAllText($original.FullName, 'original source bytes')
  $lock = [IO.File]::Open($original.FullName, 'Open', 'ReadWrite', 'None')
  try {
    $second = Join-Path $root 'second.docx'
    Assert-Equal (Unlink-CitationCopy $null $original $second) $second 'publish after saving'
    $digest = (Get-FileHash -LiteralPath $second).Hash
    try { $null = Unlink-CitationCopy $null $original $second; throw 'overwrote existing copy' }
    catch { if ($_ -notmatch 'COPY_EXISTS') { throw } }
    Assert-Equal ((Get-FileHash -LiteralPath $second).Hash) $digest 'existing copy preserved'
  } finally { $lock.Dispose() }
  Assert-Equal ([IO.File]::ReadAllText($original.FullName)) 'original source bytes' 'original preserved'
  Assert-Equal $original.Saved $true 'original saved status'
  foreach ($path in @($first, $second)) { Assert-PublishedStories $path; Assert-PublishedPackage $path }
  'Passed Flat OPC single-session copy twice'
}

# 确认坏快照失败且未发布或留下暂存。
function Assert-RejectedFlatCopy([string]$snapshot, [string]$match) {
  $source = New-TestFlatSource $snapshot
  $target = Join-Path $root 'rejected.docx'
  try { $null = Unlink-CitationCopy $null $source $target; throw 'unsafe snapshot published' }
  catch { if ($_ -notmatch $match) { throw } }
  Assert-Equal (Test-Path -LiteralPath $target) $false 'invalid output absent'
  Assert-Equal ([IO.Directory]::GetDirectories($root).Count) 0 'temporary paths removed'
}

# 拒绝外部解析、路径歧义及无效文档内容。
function Test-RejectedFlatCopies {
  $valid = New-FakeFlatOpc '[1]'
  Assert-RejectedFlatCopy ('<!DOCTYPE pkg:package SYSTEM "https://example.invalid/forbidden">' + $valid) 'DTD'
  Assert-RejectedFlatCopy ($valid.Replace('/word/media/file%20name.bin', '/word/../outside.bin')) 'invalid package part name'
  Assert-RejectedFlatCopy ($valid.Replace('/word/media/file%20name.bin', '/WORD/DOCUMENT.XML')) 'duplicate package part'
  Assert-RejectedFlatCopy ($valid.Replace('Target="word/document.xml"', 'Target="word/missing.xml"')) 'invalid root relationship'
  Assert-RejectedFlatCopy ($valid.Replace('application/octet-stream', 'application/vnd.ms-office.vbaProject')) 'unsupported package part'
  Assert-RejectedFlatCopy ($valid.Replace('AQID/w==', 'invalid!')) 'base-64'
  Assert-RejectedFlatCopy ($valid.Replace('w:fldCharType="end"/></w:r></w:p></w:endnote>', 'w:fldCharType="separate"/></w:r></w:p></w:endnote>')) 'incomplete field'
  'Passed Flat OPC malformed package and external resolution checks'
}

# 核对复杂域结果中的嵌套域及跨段结果。
function Test-NestedFlatField {
  $story = @'
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
 <w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText> ADDIN LitBoard.Bibliography.1 "bib" </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>item</w:t></w:r></w:p>
 <w:p><w:r><w:fldChar w:fldCharType="begin"/><w:instrText> REF chapter </w:instrText><w:fldChar w:fldCharType="separate"/><w:t>3</w:t><w:fldChar w:fldCharType="end"/></w:r><w:fldSimple w:instr=' ADDIN LitBoard.Citation.1 "nested" '><w:r><w:t>ref</w:t></w:r></w:fldSimple><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>
</w:body></w:document>
'@
  $document = Read-FlatWordXml $story
  Edit-FlatWordStories $document.DocumentElement 'document'
  Assert-Equal ($document.GetElementsByTagName('w:p').Count) 2 'result paragraphs preserved'
  Assert-Equal ($document.GetElementsByTagName('w:fldChar').Count) 3 'nested unrelated field retained'
  Assert-Equal ($document.GetElementsByTagName('w:instrText')[0].InnerText) ' REF chapter ' 'nested instruction preserved'
  Assert-Equal ($document.GetElementsByTagName('w:fldSimple').Count) 0 'nested managed field removed'
  Assert-Equal (($document.GetElementsByTagName('w:t') | ForEach-Object { $_.InnerText }) -join '|') 'item|3|ref' 'nested results preserved'
  'Passed Flat OPC nested and cross-paragraph fields'
}

try {
  Test-FlatCopyTwice
  Test-RejectedFlatCopies
  Test-NestedFlatField
} finally { [IO.Directory]::Delete($root, $true) }

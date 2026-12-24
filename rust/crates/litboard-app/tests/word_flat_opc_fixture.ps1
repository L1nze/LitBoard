# 构造完全合成的 Word Flat OPC 测试快照。

# 提供简单域、拆分复杂域和无关域的快照。
function New-FakeFlatOpc([string]$body) {
  $text = [Security.SecurityElement]::Escape($body)
  @"
<?mso-application progid="Word.Document"?>
<pkg:package xmlns:pkg="http://schemas.microsoft.com/office/2006/xmlPackage">
 <pkg:part pkg:name="/_rels/.rels" pkg:contentType="application/vnd.openxmlformats-package.relationships+xml"><pkg:xmlData>
  <Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>
 </pkg:xmlData></pkg:part>
 <pkg:part pkg:name="/word/document.xml" pkg:contentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"><pkg:xmlData>
  <w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><w:body>
   <w:p><w:r><w:t>before </w:t></w:r><w:fldSimple w:instr=' ADDIN LitBoard.Citation.1 "old" '><w:r><w:rPr><w:vertAlign w:val="superscript"/></w:rPr><w:t>$text</w:t></w:r></w:fldSimple><w:r><w:t> after</w:t></w:r></w:p>
   <w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText> ADDIN Lit</w:instrText></w:r><w:r><w:instrText>Board.Bibliography.1 "id" </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:rPr><w:i/></w:rPr><w:t>source entry</w:t></w:r><w:fldSimple w:instr=" PAGE "><w:r><w:t>8</w:t></w:r></w:fldSimple><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>
   <w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText> ADDIN ZOTERO_ITEM CSL_CITATION {} </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>other field</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>
   <w:p><w:hyperlink r:id="rId2"><w:r><w:t>external link</w:t></w:r></w:hyperlink></w:p>
  </w:body></w:document>
 </pkg:xmlData></pkg:part>
 <pkg:part pkg:name="/word/_rels/document.xml.rels" pkg:contentType="application/vnd.openxmlformats-package.relationships+xml"><pkg:xmlData>
  <Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink" Target="https://example.invalid/unchanged" TargetMode="External"/><Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/footnotes" Target="footnotes.xml"/><Relationship Id="rId4" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/endnotes" Target="endnotes.xml"/></Relationships>
 </pkg:xmlData></pkg:part>
 <pkg:part pkg:name="/word/footnotes.xml" pkg:contentType="application/vnd.openxmlformats-officedocument.wordprocessingml.footnotes+xml"><pkg:xmlData>
  <w:footnotes xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:footnote w:id="1"><w:p><w:fldSimple w:instr=' ADDIN LitBoard.Citation.1 "foot" '><w:r><w:t>footnote result</w:t></w:r></w:fldSimple></w:p></w:footnote></w:footnotes>
 </pkg:xmlData></pkg:part>
 <pkg:part pkg:name="/word/endnotes.xml" pkg:contentType="application/vnd.openxmlformats-officedocument.wordprocessingml.endnotes+xml"><pkg:xmlData>
  <w:endnotes xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:endnote w:id="1"><w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText> ADDIN LitBoard.Bibliography.1 "end" </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/><w:t>endnote result</w:t><w:fldChar w:fldCharType="end"/></w:r></w:p></w:endnote></w:endnotes>
 </pkg:xmlData></pkg:part>
 <pkg:part pkg:name="/word/media/file%20name.bin" pkg:contentType="application/octet-stream"><pkg:binaryData>AQID/w==</pkg:binaryData></pkg:part>
</pkg:package>
"@
}

# 读取测试 DOCX 中的单个包部件。
function Read-TestDocxPart([string]$path, [string]$name) {
  Add-Type -AssemblyName System.IO.Compression
  $file = [IO.File]::OpenRead($path)
  try {
    $zip = [IO.Compression.ZipArchive]::new($file, 'Read', $true)
    try {
      $entry = $zip.GetEntry($name)
      if (!$entry) { throw "Missing package entry: $name" }
      $stream = $entry.Open()
      try {
        $bytes = [IO.MemoryStream]::new()
        try { $stream.CopyTo($bytes); return ,$bytes.ToArray() } finally { $bytes.Dispose() }
      } finally { $stream.Dispose() }
    } finally { $zip.Dispose() }
  } finally { $file.Dispose() }
}

# 将 Word 的 Flat OPC 快照打包，并保留引文和书目的显示结果。

# 在禁用外部解析的情况下读取快照。
function Read-FlatWordXml([string]$text) {
  $settings = [Xml.XmlReaderSettings]::new()
  $settings.DtdProcessing = [Xml.DtdProcessing]::Prohibit
  $settings.XmlResolver = $null
  $document = [Xml.XmlDocument]::new()
  $document.PreserveWhitespace = $true
  $document.XmlResolver = $null
  $inputText = [IO.StringReader]::new($text)
  $reader = [Xml.XmlReader]::Create($inputText, $settings)
  try { $document.Load($reader) } finally { $reader.Dispose(); $inputText.Dispose() }
  return ,$document
}

# 将仍生效的命名空间保留在迁移后的节点上。
function Copy-FlatWordNamespaces($source, $element) {
  $ns = 'http://www.w3.org/2000/xmlns/'
  foreach ($attribute in $source.Attributes) {
    if ($attribute.NamespaceURI -eq $ns -and !$element.GetAttributeNode($attribute.LocalName, $ns)) {
      $null = $element.Attributes.Append($element.OwnerDocument.ImportNode($attribute, $true))
    }
  }
}

# 记录复杂域的代码和边界节点。
function Update-FlatWordField($node, $stack, $fields) {
  switch ($node.GetAttribute('fldCharType', $node.NamespaceURI)) {
    'begin' {
      if ($stack.Count -and !$stack.Peek().Separated) { $stack.Peek().Unsafe = $true }
      $markers = [Collections.Generic.List[Xml.XmlElement]]::new()
      $markers.Add($node)
      $stack.Push(@{ Code=[Text.StringBuilder]::new(); Separated=$false; Unsafe=$false; Markers=$markers })
    }
    'separate' {
      if (!$stack.Count) { return }
      $field = $stack.Peek()
      if ($field.Separated) { $field.Unsafe = $true }
      $field.Separated = $true
      $field.Markers.Add($node)
    }
    'end' {
      if (!$stack.Count) { return }
      $field = $stack.Pop()
      if (Test-LitWordInstruction ($field.Code.ToString())) {
        if ($field.Unsafe) { throw 'COPY_UNLINK_FAILED: ambiguous field instructions' }
        $field.Markers.Add($node)
        $fields.Add($field)
      }
    }
  }
}

# 扫描故事内含拆分代码或嵌套结果的域。
function Get-FlatWordFields($story, $ns) {
  $stack = [Collections.Generic.Stack[object]]::new()
  $fields = [Collections.Generic.List[object]]::new()
  foreach ($node in $story.SelectNodes('.//w:r/*[not(self::w:rPr) and not(ancestor::w:txbxContent)]', $ns)) {
    if ($node.NamespaceURI -eq $ns.LookupNamespace('w') -and $node.LocalName -eq 'fldChar') {
      Update-FlatWordField $node $stack $fields
    } elseif ($stack.Count -and !$stack.Peek().Separated) {
      $field = $stack.Peek()
      if ($node.NamespaceURI -eq $ns.LookupNamespace('w') -and $node.LocalName -eq 'instrText') {
        $null = $field.Code.Append($node.InnerText)
        $field.Markers.Add($node)
      } else { $field.Unsafe = $true }
    }
  }
  foreach ($field in $stack) {
    if (Test-LitWordInstruction ($field.Code.ToString())) { throw 'COPY_UNLINK_FAILED: incomplete field' }
  }
  $fields.ToArray()
}

# 移除简单域外层，保留原有结果节点。
function Remove-FlatWordSimpleField($field) {
  $parent = $field.ParentNode
  while ($field.FirstChild) {
    $node = $field.FirstChild
    if ($node -is [Xml.XmlElement]) { Copy-FlatWordNamespaces $field $node }
    $null = $parent.InsertBefore($node, $field)
  }
  $null = $parent.RemoveChild($field)
}

# 解除指定故事的域并复核清除结果。
function Remove-FlatWordStoryLinks($story, $ns) {
  $wordNs = $ns.LookupNamespace('w')
  $simple = './/w:fldSimple[not(ancestor::w:txbxContent)]'
  foreach ($field in @($story.SelectNodes($simple, $ns))) {
    if (Test-LitWordInstruction ($field.GetAttribute('instr', $wordNs))) { Remove-FlatWordSimpleField $field }
  }
  foreach ($field in (Get-FlatWordFields $story $ns)) {
    foreach ($node in $field.Markers) { $null = $node.ParentNode.RemoveChild($node) }
  }
  if (Get-FlatWordFields $story $ns) { throw 'COPY_UNLINK_FAILED' }
  foreach ($field in $story.SelectNodes($simple, $ns)) {
    if (Test-LitWordInstruction ($field.GetAttribute('instr', $wordNs))) { throw 'COPY_UNLINK_FAILED' }
  }
}

# 只处理正文、单个脚注和单个尾注。
function Edit-FlatWordStories($root, [string]$story) {
  $wordNs = 'http://schemas.openxmlformats.org/wordprocessingml/2006/main'
  if ($root.NamespaceURI -ne $wordNs -or $root.LocalName -ne $story) { throw 'COPY_SAVE_FAILED: invalid Word story' }
  $ns = [Xml.XmlNamespaceManager]::new($root.OwnerDocument.NameTable)
  $ns.AddNamespace('w', $wordNs)
  $paths = @{ document='w:body'; footnotes='w:footnote'; endnotes='w:endnote' }
  $stories = $root.SelectNodes($paths[$story], $ns)
  if ($story -eq 'document' -and $stories.Count -ne 1) { throw 'COPY_SAVE_FAILED: invalid Word body' }
  foreach ($item in $stories) { Remove-FlatWordStoryLinks $item $ns }
}

# 验证包部件名并保留原始 URI。
function Get-FlatWordPartName($part, [string]$pkg) {
  $name = $part.GetAttribute('name', $pkg)
  $decoded = [uri]::UnescapeDataString($name)
  if ($name -notmatch '^/[^/]+(?:/[^/]+)*$' -or $name -match '[\\:?#\x00-\x20]|%(?![0-9a-f]{2})' -or
      $name -match '%(?:2f|5c)' -or $decoded -match '[\x00-\x1f]|(?:^|/)\.{1,2}(?:/|$)' -or
      $decoded -ieq '/[Content_Types].xml') {
    throw 'COPY_SAVE_FAILED: invalid package part name'
  }
  $name
}

# 识别包内 XML 或二进制部件。
function Get-FlatWordPart($part, [string]$pkg) {
  $name = Get-FlatWordPartName $part $pkg
  $type = $part.GetAttribute('contentType', $pkg)
  if (!$type -or $type -match 'vbaProject|digital-signature' -or $name -match '^/_xmlsignatures/|/vbaProject(?:Signature)?\.bin$') {
    throw 'COPY_SAVE_FAILED: unsupported package part'
  }
  $data = @($part.SelectNodes('*'))
  if ($data.Count -ne 1 -or $data[0].NamespaceURI -ne $pkg) { throw 'COPY_SAVE_FAILED: invalid package data' }
  $xml = $null
  $binary = $null
  if ($data[0].LocalName -eq 'xmlData') {
    $elements = @($data[0].SelectNodes('*'))
    if ($elements.Count -ne 1) { throw 'COPY_SAVE_FAILED: invalid package XML' }
    $xml = $elements[0]
    for ($node = $xml.ParentNode; $node -is [Xml.XmlElement]; $node = $node.ParentNode) {
      Copy-FlatWordNamespaces $node $xml
    }
  } elseif ($data[0].LocalName -eq 'binaryData') { $binary = $data[0] }
  else { throw 'COPY_SAVE_FAILED: unsupported package data' }
  [pscustomobject]@{ Name=$name; Type=$type; Xml=$xml; Binary=$binary }
}

# 校验主关系和正文部件一致。
function Assert-FlatWordRoot($relationships, [string]$main) {
  $relsNs = 'http://schemas.openxmlformats.org/package/2006/relationships'
  if (!$relationships -or $relationships.NamespaceURI -ne $relsNs -or $relationships.LocalName -ne 'Relationships') {
    throw 'COPY_SAVE_FAILED: missing root relationships'
  }
  $type = 'http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument'
  $links = @($relationships.GetElementsByTagName('Relationship', $relsNs) | Where-Object { $_.GetAttribute('Type') -eq $type })
  if ($links.Count -ne 1 -or $links[0].GetAttribute('TargetMode') -eq 'External' -or
      ('/' + $links[0].GetAttribute('Target').TrimStart('/')) -cne $main) {
    throw 'COPY_SAVE_FAILED: invalid root relationship'
  }
}

# 核对根关系部件及目标。
function Assert-FlatWordPackage($parts, [string]$main) {
  if (!$main -or !$parts.ContainsKey('/_rels/.rels')) { throw 'COPY_SAVE_FAILED: incomplete Word package' }
  $relationships = $parts['/_rels/.rels']
  if ($relationships.Type -ne 'application/vnd.openxmlformats-package.relationships+xml') {
    throw 'COPY_SAVE_FAILED: invalid root relationship content type'
  }
  Assert-FlatWordRoot $relationships.Xml $main
}

# 验证包结构并处理三个 Word 故事。
function Get-FlatWordParts([string]$snapshot) {
  $pkg = 'http://schemas.microsoft.com/office/2006/xmlPackage'
  $base = 'application/vnd.openxmlformats-officedocument.wordprocessingml.'
  $document = Read-FlatWordXml $snapshot
  $root = $document.DocumentElement
  if ($root.NamespaceURI -ne $pkg -or $root.LocalName -ne 'package') { throw 'COPY_SAVE_FAILED: invalid Flat OPC package' }
  $parts = [Collections.Generic.Dictionary[string,object]]::new([StringComparer]::OrdinalIgnoreCase)
  $main = $null
  foreach ($entry in $root.SelectNodes('*')) {
    if ($entry.NamespaceURI -ne $pkg -or $entry.LocalName -ne 'part') { throw 'COPY_SAVE_FAILED: invalid package part' }
    $part = Get-FlatWordPart $entry $pkg
    if ($parts.ContainsKey($part.Name)) { throw 'COPY_SAVE_FAILED: duplicate package part' }
    $parts.Add($part.Name, $part)
    switch ($part.Type) {
      ($base + 'document.main+xml') {
        if ($main) { throw 'COPY_SAVE_FAILED: multiple document parts' }
        $main = $part.Name
        Edit-FlatWordStories $part.Xml 'document'
      }
      ($base + 'footnotes+xml') { Edit-FlatWordStories $part.Xml 'footnotes' }
      ($base + 'endnotes+xml') { Edit-FlatWordStories $part.Xml 'endnotes' }
    }
  }
  Assert-FlatWordPackage $parts $main
  return ,$parts
}

# 写入包内 XML 或原始二进制内容。
function Write-FlatWordPart($zip, $part) {
  $entry = $zip.CreateEntry($part.Name.Substring(1))
  $stream = $entry.Open()
  try {
    if ($part.Xml) {
      $writer = [Xml.XmlWriter]::Create($stream)
      try {
        foreach ($node in $part.Xml.ParentNode.ChildNodes) { $node.WriteTo($writer) }
      } finally { $writer.Dispose() }
    } else {
      $bytes = [Convert]::FromBase64String($part.Binary.InnerText)
      $stream.Write($bytes, 0, $bytes.Length)
    }
  } finally { $stream.Dispose() }
}

# 生成所有部件的内容类型清单。
function Write-FlatWordTypes($zip, $parts) {
  $typesNs = 'http://schemas.openxmlformats.org/package/2006/content-types'
  $stream = $zip.CreateEntry('[Content_Types].xml').Open()
  try {
    $writer = [Xml.XmlWriter]::Create($stream)
    try {
      $writer.WriteStartElement('Types', $typesNs)
      foreach ($part in $parts.Values) {
        $writer.WriteStartElement('Override', $typesNs)
        $writer.WriteAttributeString('PartName', $part.Name)
        $writer.WriteAttributeString('ContentType', $part.Type)
        $writer.WriteEndElement()
      }
      $writer.WriteEndElement()
    } finally { $writer.Dispose() }
  } finally { $stream.Dispose() }
}

# 排他写入并复核新生成的 DOCX 包。
function Write-FlatWordCopy([string]$snapshot, [string]$stage, $created) {
  try { $parts = Get-FlatWordParts $snapshot }
  catch { throw "COPY_SAVE_FAILED: $($_.Exception.Message)" }
  Add-Type -AssemblyName System.IO.Compression
  Assert-PlainCopyDirectory ([IO.Path]::GetDirectoryName($stage))
  $file = [IO.File]::Open($stage, 'CreateNew', 'ReadWrite', 'None')
  $created.Add($stage)
  try {
    $zip = [IO.Compression.ZipArchive]::new($file, 'Create', $true)
    try {
      Write-FlatWordTypes $zip $parts
      foreach ($part in $parts.Values) { Write-FlatWordPart $zip $part }
    } finally { $zip.Dispose() }
    $file.Flush($true)
    $file.Position = 0
    $zip = [IO.Compression.ZipArchive]::new($file, 'Read', $true)
    try {
      if ($zip.Entries.Count -ne ($parts.Count + 1) -or !$zip.GetEntry('[Content_Types].xml')) { throw 'COPY_SAVE_FAILED' }
      foreach ($part in $parts.Values) {
        if (!$zip.GetEntry($part.Name.Substring(1))) { throw 'COPY_SAVE_FAILED' }
      }
    } finally { $zip.Dispose() }
  } finally { $file.Dispose() }
}

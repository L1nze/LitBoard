<# 在隔离 Git 目录验证 quick-xml 变更检查。 #>
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$evidence = Join-Path $root '.tmp/solFix20261224/evidence/xmllint'
$fixture = Join-Path $evidence ('fixture-' + [guid]::NewGuid().ToString('N'))
$word = 'rust/crates/litboard-app/src/word_zotero_xml.rs'
$cfi = 'rust/crates/litboard-reader-epub/src/cfi_legacy.rs'

# 将样例写入隔离目录。
function Write-RustFixture([string]$Name, [string]$Content) {
    $path = Join-Path $fixture $Name
    [void][IO.Directory]::CreateDirectory((Split-Path -Parent $path))
    [IO.File]::WriteAllText($path, ($Content -replace '\r\n', "`n") + "`n")
}

# 核对报错数量和具体行号。
function Assert-RustLint([string]$Case, [string]$Base, [string[]]$Expected) {
    $output = @()
    $failure = $null
    try { & $lint -BaseRef $Base | ForEach-Object { $output += $_ } }
    catch { $failure = $_ }
    if ($output.Count -ne [Math]::Max(1, $Expected.Count) -or [bool]$failure -ne [bool]$Expected.Count) {
        throw "$Case 输出不符。$output $failure"
    }
    foreach ($at in $Expected) {
        if (!($output -clike "$at quick-xml*使用字符串*")) { throw "$Case 缺少 $at。$output" }
    }
    Write-Output "$Case 通过"
}

[void][IO.Directory]::CreateDirectory((Join-Path $fixture 'scripts'))
Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'lint-rust-changes.ps1') -Destination (Join-Path $fixture 'scripts')
Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'lint-rust-quick-xml.ps1') -Destination (Join-Path $fixture 'scripts')
$lint = Join-Path $fixture 'scripts/lint-rust-changes.ps1'
& git -C $fixture init --quiet --template=
if ($LASTEXITCODE) { throw '无法创建隔离 Git 目录' }
& git -C $fixture config --local core.autocrlf false
if ($LASTEXITCODE) { throw '无法配置隔离 Git 目录' }
$empty = & git -C $fixture write-tree
if ($LASTEXITCODE) { throw '无法获取空基准' }

$wordText = @'
//! Word XML 回归样例。
use quick_xml::{NsReader, events::{BytesStart, Event}, name::ResolveResult};
const WORD_NS: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const STRICT_NS: &str = "http://purl.oclc.org/ooxml/wordprocessingml/main";

/// 识别 Word 命名空间。
fn is_word(ns: ResolveResult<'_>) -> bool {
    matches!(ns, ResolveResult::Bound(uri) if uri.as_ref() == WORD_NS || uri.as_ref() == STRICT_NS)
}

/// 识别正文及复杂域。
fn convert_story(reader: &mut NsReader<&[u8]>, story: usize) -> bool {
    let (_, event) = reader.read_resolved_event().unwrap();
    match event {
        Event::Start(tag) if tag.local_name().as_ref() == "fldChar" => true,
        Event::Start(tag) if tag.local_name().as_ref() == "instrText" => true,
        Event::Start(tag) => {
            let expected = ["document", "footnotes", "endnotes"];
            if tag.local_name().as_ref() != expected[story] { return false; }
            tag.local_name().as_ref().as_bytes() == b"document"
        }
        _ => false,
    }
}

/// 匹配复杂域的属性。
fn track_field(reader: &NsReader<&[u8]>, tag: &BytesStart<'_>) {
    for attr in tag.attributes() {
        let attr = attr.unwrap();
        let (ns, name) = reader.resolver().resolve_attribute(attr.key);
        if name.as_ref() != "fldCharType" || !is_word(ns) { continue; }
        match attr.value.as_ref() {
            "begin" => (),
            "separate" => {
                match b"bytes" { b"bytes" => (), _ => () }
            }
            "end" => (),
            _ => (),
        }
    }
}
'@
$cfiText = @'
//! EPUB CFI 回归样例。
use quick_xml::events::BytesStart;

/// 识别隐藏元素并解码标识。
fn push_element(tag: &BytesStart<'_>, other: &other_xml::BytesStart<'_>, wrapper: &TagWrapper<'_>, raw_bytes: &[u8]) {
    // matches!(tag.local_name().as_ref(), b"head");
    /* 外层 /* 内层 */ matches!(tag.local_name().as_ref(), b"head"); */
    let _normal = "matches!(tag.local_name().as_ref(), b\"head\")";
    let _raw = r##"示例
        matches!(tag.local_name().as_ref(), b"head");
        tag.local_name().as_ref() == b"head";
    "##;
    let _quote = '"';
    let _bytes = b"example // text \"";
    let _bytes = br#"matches!(tag.local_name().as_ref(), b"head")"#;
    let _split = matches!(tag.local_name().as_ref().as_bytes(), b"head");
    let _other = matches!(other.local_name().as_ref(), b"head") || matches!(wrapper.tag.local_name().as_ref(), b"head");
    let _raw_input = std::str::from_utf8(raw_bytes);
    let _arg = tag.try_get_attribute("id").ok().flatten().map(|a| decode_html_entities(&a.value));
    let _hidden = matches!(tag.local_name().as_ref(), "head" | "script" | "style" | "svg");
}

/// 其他 XML 接口可继续使用字节。
fn other_parser(tag: &other_xml::BytesStart<'_>) -> bool {
    matches!(tag.local_name().as_ref(), b"head")
}
'@
Write-RustFixture $word $wordText
Write-RustFixture $cfi $cfiText
Write-RustFixture 'rust/crates/other/src/cfi_legacy.rs' ($cfiText.Replace('quick_xml', 'other_xml').Replace('"head" | "script"', 'b"head" | b"script"'))
Assert-RustLint '正确写法与无关字节' $empty @()
& git -C $fixture add -- rust
if ($LASTEXITCODE) { throw '无法暂存隔离样例' }
$base = & git -C $fixture write-tree
if ($LASTEXITCODE) { throw '无法保存样例基准' }

$wordBad = $wordText.Replace(': &str = "http', ': &[u8] = b"http').Replace('["document", "footnotes", "endnotes"]', '[b"document", b"footnotes", b"endnotes"]')
$wordBad = $wordBad.Replace('== "fldChar"', '== b"fldChar"').Replace('== "instrText"', '== b"instrText"').Replace('!= "fldCharType"', '!= b"fldCharType"')
$wordBad = $wordBad.Replace('"begin" =>', 'b"begin" =>').Replace('"separate" =>', 'b"separate" =>').Replace('"end" =>', 'b"end" =>')
$cfiBad = $cfiText.Replace('.map(|a| decode_html_entities(&a.value))', '.and_then(|a| std::str::from_utf8(&a.value).ok().map(decode_html_entities))')
$cfiBad = $cfiBad.Replace('"head" | "script" | "style" | "svg"', 'b"head" | b"script" | b"style" | b"svg"')
Write-RustFixture $word $wordBad
Write-RustFixture $cfi $cfiBad
$expected = @(foreach ($line in 3, 4, 15, 16, 18, 31, 33, 34, 37) { "$word 第 $line 行" })
$expected += "$cfi 第 19 行", "$cfi 第 20 行"
Assert-RustLint '两次日志中的旧写法' $base $expected

& git -C $fixture add -- rust
if ($LASTEXITCODE) { throw '无法暂存历史错误样例' }
$history = & git -C $fixture write-tree
if ($LASTEXITCODE) { throw '无法保存历史错误基准' }
Write-RustFixture $cfi ($cfiBad + "`n// 只改无关行。")
Assert-RustLint '忽略历史未改行' $history @()

Write-RustFixture $word $wordText
$cfiOther = $cfiBad.Replace('use quick_xml::events::BytesStart;', 'use quick_xml::Reader; use other_xml::BytesStart;')
Write-RustFixture $cfi $cfiOther
Assert-RustLint '同文件改用不同 XML 接口' $base @()

Write-RustFixture $word ($wordBad.Replace('uri.as_ref() ==', 'uri.as_ref().as_bytes() ==').Replace('as_ref() != expected', 'as_ref().as_bytes() != expected').Replace('as_ref() == b', 'as_ref().as_bytes() == b').Replace('as_ref() != b', 'as_ref().as_bytes() != b').Replace('match attr.value.as_ref() {', 'match attr.value.as_ref().as_bytes() {'))
Write-RustFixture $cfi ($cfiBad.Replace('from_utf8(&a.value)', 'from_utf8(a.value.as_bytes())').Replace('as_ref(), b"head" | b"script"', 'as_ref().as_bytes(), b"head" | b"script"'))
Assert-RustLint '显式字节转换' $base @()

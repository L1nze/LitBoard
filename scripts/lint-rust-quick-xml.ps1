<# 检查 Word 与 EPUB 两处 quick-xml 0.42 字符串接口的已知回退。 #>

# 屏蔽注释和字面量内容，保留字节串标记和行号。
function ConvertTo-LitboardXmlLintCode([string[]]$Lines) {
    $lexemes = @'
(?x)
  //[^\r\n]*
| /\*(?>[^*/]+|/(?!\*)|\*(?!/)|(?<nest>/\*)|(?<-nest>\*/))*(?(nest)(?!))\*/
| (?<!\w)(?:(?<byte>b)|c)?r(?<hash>\#*)"[\s\S]*?"\k<hash>
| (?:(?<!\w)(?:(?<byte>b)|c))?"(?:\\[\s\S]|[^"\\])*"
| (?:\bb)?'(?:[^'\\\r\n]|\\(?:u\{[\da-fA-F_]+\}|x[\da-fA-F]{2}|[^\r\n]))'
'@
    return [regex]::Replace(($Lines -join "`n"), $lexemes, {
        param($token)
        $masked = [regex]::Replace($token.Value, '[^\n]', ' ')
        if ($token.Value.StartsWith('/')) { return $masked }
        $marker = if ($token.Groups['byte'].Success) { [char]1 } else { [char]2 }
        return $marker + $masked.Substring(1)
    })
}

# 命中变更区间时输出触及的行号。
function Add-LitboardXmlLintIssue($Context, [int]$Start, [int]$Length) {
    $first = 1 + [regex]::Matches($Context.Code.Substring(0, $Start), "`n").Count
    $last = $first + [regex]::Matches($Context.Code.Substring($Start, $Length), "`n").Count
    if ($null -ne $Context.Touched) {
        $line = $first..$last | Where-Object { $Context.Touched.Contains($_) } | Select-Object -First 1
        if ($null -eq $line) { return $false }
    } else { $line = $first }
    [void]$Context.Issues.Add("$($Context.Name) 第 $line 行 quick-xml 0.42 的 XML 名称和属性请使用字符串")
    return $true
}

# 检查存进常量或数组的字节串比较。
function Test-LitboardXmlByteReference($Context, [string]$Declaration, [string]$Comparison, [switch]$Local) {
    $comparisonMatch = [regex]::Match($Context.Body, $Comparison)
    if (!$comparisonMatch.Success) { return }
    $declarationCode = if ($Local) { $Context.Body } else { $Context.Code }
    $declarationMatch = [regex]::Match($declarationCode, $Declaration)
    if (!$declarationMatch.Success) { return }
    $offset = if ($Local) { $Context.Offset } else { 0 }
    if (!(Add-LitboardXmlLintIssue $Context ($offset + $declarationMatch.Index) $declarationMatch.Length)) {
        [void](Add-LitboardXmlLintIssue $Context ($Context.Offset + $comparisonMatch.Index) $comparisonMatch.Length)
    }
}

# 检查属性值 match 的外层分支。
function Test-LitboardXmlAttributeArms($Context, [string]$Value) {
    $block = '\{(?>[^{}]+|(?<depth>\{)|(?<-depth>\}))*(?(depth)(?!))\}'
    $match = [regex]::Match($Context.Body, '\bmatch\s+' + $Value + '\s*(?<arms>' + $block + ')')
    if (!$match.Success) { return }
    $arms = $match.Groups['arms']
    $top = [regex]::Replace($arms.Value.Substring(1, $arms.Length - 2), $block, {
        param($nested)
        return ([regex]::Replace($nested.Value.Substring(0, $nested.Length - 1), '[^\n]', ' ') + '}')
    })
    $pattern = '(?m)(?:^|[,}])\s*\|?\s*(?:[\x01\x02]\s*\|\s*)*(?<byte>\x01)(?=\s*(?:[|]|=>|if\b))'
    foreach ($arm in [regex]::Matches($top, $pattern)) {
        $byte = $arm.Groups['byte']
        [void](Add-LitboardXmlLintIssue $Context ($Context.Offset + $arms.Index + 1 + $byte.Index) 1)
    }
}

# 检查 Word 的两个命名空间常量。
function Test-LitboardXmlNamespaces($Context, [string]$AsRef, [string]$Compare) {
    foreach ($ns in 'WORD_NS', 'STRICT_NS') {
        $decl = '(?m)^const\s+' + $ns + '\s*:\s*&\s*\[\s*u8\s*\]'
        $use = '(?s)\bResolveResult\s*::\s*Bound\s*\(\s*uri\s*\)\s+if\b.*?(?<!\.\s*)\buri' + $AsRef + $Compare + $ns + '\b(?!\s*\.)'
        Test-LitboardXmlByteReference $Context $decl $use
    }
}

# 检查两处解析函数中的字符串接口。
function Test-LitboardXmlFunction($Context, [string]$Symbol) {
    $asRef = '\s*\.\s*as_ref\s*\(\s*\)'
    $localName = '(?<!\.\s*)\btag\s*\.\s*local_name\s*\(\s*\)' + $asRef
    $compare = '\s*(?:==|!=)\s*'
    $literal = $compare + '\x01(?=\s*(?:[,;{})]|=>|&&|\|\||\z))'
    $patterns = switch ($Symbol) {
        'is_word' { Test-LitboardXmlNamespaces $Context $asRef $compare }
        'convert_story' {
            $decl = '\blet\s+expected\s*=\s*\[\s*(?:\x02\s*,\s*)*\x01'
            Test-LitboardXmlByteReference $Context $decl ($localName + $compare + 'expected\s*\[\s*story\s*\](?!\s*\.)') -Local
            $localName + $literal
        }
        'track_field' {
            Test-LitboardXmlAttributeArms $Context ('(?<!\.\s*)\battr\s*\.\s*value' + $asRef)
            '(?<!\.\s*)\bname' + $asRef + $literal
        }
        'push_element' {
            if ($Context.Body -cnotmatch '\A[^\{]*\btag\s*:\s*&\s*BytesStart\b') { break }
            '\bmatches!\s*\(\s*' + $localName + '\s*,\s*\|?\s*(?:[\x01\x02]\s*\|\s*)*\x01(?=\s*[|)])'
            '(?<!\.\s*)\btag\s*\.\s*try_get_attribute\s*\(\s*\x02\s*\)(?:\s*\.\s*(?:ok|flatten)\s*\(\s*\))*\s*\.\s*(?:map|and_then)\s*\(\s*\|\s*(\w+)\s*\|\s*std::str::from_utf8\s*\(\s*&\s*\1\s*\.\s*value\s*\)'
        }
    }
    foreach ($pattern in $patterns) {
        foreach ($match in [regex]::Matches($Context.Body, $pattern)) {
            [void](Add-LitboardXmlLintIssue $Context ($Context.Offset + $match.Index) $match.Length)
        }
    }
}

# 只查两次回退所在模块和函数。
function Test-LitboardQuickXml([string]$Name, [string[]]$Lines, $Touched, $Issues) {
    $symbols = switch -CaseSensitive ($Name) {
        'rust/crates/litboard-app/src/word_zotero_xml.rs' { 'is_word|convert_story|track_field' }
        'rust/crates/litboard-reader-epub/src/cfi_legacy.rs' { 'push_element' }
        default { return }
    }
    $code = ConvertTo-LitboardXmlLintCode $Lines
    if ($code -cnotmatch '(?m)^\s*use\s+quick_xml\s*::[^;]*\bBytesStart\s*[,};]') { return }
    $context = @{ Name = $Name; Code = $code; Touched = $Touched; Issues = $Issues }
    $masked = $code -split "`n"
    $offset = 0
    for ($i = 0; $i -lt $masked.Count; $i++) {
        if ($masked[$i] -cmatch ('^(?:pub\(super\) )?fn (' + $symbols + ')\b')) {
            $symbol = $Matches[1]
            $end = Get-LitboardFunctionEnd $masked $i ''
            if ($end -ge $i) {
                $context.Body = $masked[$i..$end] -join "`n"
                $context.Offset = $offset
                Test-LitboardXmlFunction $context $symbol
            }
        }
        $offset += 1 + $masked[$i].Length
    }
}

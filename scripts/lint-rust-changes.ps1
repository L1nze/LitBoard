<# 检查本轮 Rust 变更的结构与已知 XML 接口回退。 #>
param([string]$BaseRef = 'HEAD')
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..')).Path
$changes = @{}
$violations = [Collections.Generic.List[string]]::new()
. (Join-Path $PSScriptRoot 'lint-rust-quick-xml.ps1')

# 仅读取文件名和改动区间，避免按文件重复调用 Git。
function Get-LitboardRustChanges {
    $diff = git -C $root -c core.quotepath=false diff --unified=0 --no-color --ignore-space-at-eol $BaseRef -- 'rust/*.rs'
    if ($LASTEXITCODE -ne 0) { throw '无法读取 Rust 变更' }
    $path = $null
    foreach ($line in $diff) {
        if ($line -match '^\+\+\+ b/(.+\.rs)$') {
            $path = $Matches[1]
            $changes[$path] = [Collections.Generic.HashSet[int]]::new()
        } elseif ($path -and $line -match '^@@ .*?\+(\d+)(?:,(\d+))? @@') {
            $start = [int]$Matches[1]
            $count = if ($Matches[2]) { [int]$Matches[2] } else { 1 }
            for ($i = $start; $i -lt $start + $count; $i++) { [void]$changes[$path].Add($i) }
        }
    }
    $added = git -C $root -c core.quotepath=false ls-files --others --exclude-standard -- 'rust/*.rs'
    if ($LASTEXITCODE -ne 0) { throw '无法读取新增 Rust 文件' }
    foreach ($path in $added) { $changes[$path] = $null }
}

# 按相同缩进的结束括号定位函数，跳过无实现的 trait 声明。
function Get-LitboardFunctionEnd([string[]]$Lines, [int]$Start, [string]$Indent) {
    $open = $false
    for ($i = $Start; $i -lt $Lines.Count; $i++) {
        $line = $Lines[$i].TrimEnd()
        if (!$open -and $line.EndsWith(';')) { return -1 }
        if (!$open -and $line.Contains('{')) {
            $open = $true
            if ($line.EndsWith('}')) { return $i }
        }
        if ($open -and $line -eq ($Indent + '}')) { return $i }
    }
    return -1
}

# 在恢复动作测试中排除早已失效的删除时间。
function Test-LitboardTrashFixture([string[]]$Body, [string]$At) {
    $text = $Body -join "`n"
    if ($text -notmatch '(?:UiAction::RestorePaper|GovAction::BulkRestore)\b') { return }
    if ($text -match '(?i)(expired|retention|permanently_hidden|过期|保留期)') { return }
    if ($text -match '(?:"deletedAt"\s*:\s*\d{1,12}\s*[,}]|\.deleted_at\s*=\s*Some\(\s*\d{1,12}\s*\))') {
        $violations.Add("$At 恢复测试请使用保留期内的实际毫秒时间，避免固定小数值导致条目过期")
    }
}

# 检查变更的结构、回收站样例及 XML 接口。
function Test-LitboardSource([string]$Name) {
    $file = Join-Path $root $Name
    if (!(Test-Path -LiteralPath $file -PathType Leaf)) { return }
    $lines = [IO.File]::ReadAllLines($file)
    $touched = $changes[$Name]
    Test-LitboardQuickXml $Name $lines $touched $violations
    if ($lines.Count -gt 300) { $violations.Add("$Name 超过 300 行") }
    for ($i = 0; $i -lt $lines.Count; $i++) {
        if ($lines[$i] -notmatch '^(\s*)(?:pub(?:\([^\)]+\))? )?(?:async )?fn (\w+)') { continue }
        $symbol = $Matches[2]
        $end = Get-LitboardFunctionEnd $lines $i $Matches[1]
        if ($end -lt 0) { continue }
        if ($null -ne $touched -and !$touched.Overlaps([int[]](($i+1)..($end+1)))) { continue }
        $at = "$Name 第 $($i+1) 行 $symbol"
        if ($Name -like 'rust/crates/litboard-app/tests/*') {
            Test-LitboardTrashFixture $lines[$i..$end] $at
        }
        if ($end - $i -ge 30) { $violations.Add("$at 超过 30 行") }
        $j = $i - 1
        while ($j -ge 0 -and $lines[$j].TrimStart().StartsWith('#[')) { $j-- }
        if ($j -lt 0 -or !$lines[$j].TrimStart().StartsWith('///')) { $violations.Add("$at 缺少函数说明") }
    }
}

Get-LitboardRustChanges
foreach ($item in $changes.Keys) { Test-LitboardSource $item }
if ($violations.Count) {
    $violations | Sort-Object | Write-Output
    throw "发现 $($violations.Count) 项 Rust 变更问题"
}
Write-Output "已检查 $($changes.Count) 个变更的 Rust 文件"

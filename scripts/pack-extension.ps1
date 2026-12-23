# 从 Rust 应用清单获取版本，直接压缩仓库中的浏览器扩展。
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$manifest = Join-Path $root 'rust\crates\litboard-app\Cargo.toml'
$source = Join-Path $root 'extension'
$dist = Join-Path $root 'dist'

# 只接受应用包的三段版本号。
$toml = Get-Content -LiteralPath $manifest -Encoding UTF8 -Raw
$package = [regex]::Match($toml, '(?ms)^\[package\]\s*$(.*?)(?=^\[|\z)').Groups[1].Value
if ($package -notmatch '(?m)^version\s*=\s*"(\d+\.\d+\.\d+)"\s*(?:#.*)?$') {
    throw "Invalid application version in $manifest"
}
$target = Join-Path $dist "LitBoard-Extension-$($Matches[1]).zip"
foreach ($file in 'manifest.json', 'js\translators.js') {
    if (!(Test-Path -LiteralPath (Join-Path $source $file) -PathType Leaf)) {
        throw "Missing extension file $file"
    }
}
New-Item -ItemType Directory -Force -Path $dist | Out-Null
Compress-Archive -Path (Join-Path $source '*') -DestinationPath $target -Force
Write-Output "Extension packed -> $target"

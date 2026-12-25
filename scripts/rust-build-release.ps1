<#
.SYNOPSIS
从 Cargo 读取版本，验证 Rust 主程序，生成安装包及 SHA256SUMS.txt。
#>
param(
  [switch]$SkipBuild,
  [switch]$SkipSmoke
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
$manifest = Join-Path $root "rust\Cargo.toml"
$exePath = Join-Path $root "rust\target\release\litboard-app.exe"
$nsiPath = Join-Path $root "rust\packaging\litboard.nsi"
$distDir = Join-Path $root "dist"

# 仅读取应用包的三段数字版本。
function Get-AppVersion([string]$path) {
  $inPackage = $false
  foreach ($line in Get-Content -LiteralPath $path -Encoding UTF8) {
    if ($line -match '^\s*\[') {
      $inPackage = $line -cmatch '^\s*\[package\]\s*(?:#.*)?$'
    } elseif ($inPackage -and $line -cmatch '^\s*version\s*=\s*"([^"]*)"\s*(?:#.*)?$') {
      $value = $Matches[1]
      if ($value -notmatch '^\d+\.\d+\.\d+$') { throw "无效的应用版本：$value" }
      return $value
    }
  }
  throw "未找到 [package] 的三段版本号：$path"
}

$version = Get-AppVersion (Join-Path $root "rust\crates\litboard-app\Cargo.toml")
$setupOut = Join-Path $distDir "LitBoard-Setup-$version-x64.exe"
$sumsOut = Join-Path $distDir "SHA256SUMS.txt"

# 查找系统或缓存里的 NSIS 编译器。
function Find-MakeNsis {
  $cmd = Get-Command makensis.exe -ErrorAction SilentlyContinue
  if ($cmd) { return $cmd.Source }
  foreach ($fixed in @("C:\Program Files (x86)\NSIS\makensis.exe", "C:\Program Files\NSIS\makensis.exe")) {
    if (Test-Path $fixed) { return $fixed }
  }
  $ebCache = Join-Path $env:LOCALAPPDATA "electron-builder\Cache"
  if (Test-Path $ebCache) {
    $hit = Get-ChildItem $ebCache -Recurse -Filter "makensis.exe" -ErrorAction SilentlyContinue |
      Where-Object { $_.Directory.Name -ne "Bin" } | Select-Object -First 1
    if ($hit) { return $hit.FullName }
  }
  throw "未找到 makensis.exe，请先安装 NSIS 或将其加入 PATH。"
}

# 读取 PE 子系统标识。
function Get-PeSubsystem([string]$path) {
  $bytes = [System.IO.File]::ReadAllBytes($path)
  $peOffset = [BitConverter]::ToInt32($bytes, 0x3C)
  return [BitConverter]::ToUInt16($bytes, $peOffset + 24 + 68)
}

# 在空目录验证单文件程序启动。
function Invoke-ReleaseSmoke([string]$srcExe) {
  $tmp = Join-Path $env:TEMP ("litboard-release-smoke-" + [Guid]::NewGuid())
  New-Item -ItemType Directory -Force -Path $tmp | Out-Null
  $roaming, $local = $env:APPDATA, $env:LOCALAPPDATA
  try {
    $env:APPDATA = $env:LOCALAPPDATA = $tmp
    $isolated = Join-Path $tmp "LitBoard.exe"
    Copy-Item -Force $srcExe $isolated
    $outFile = Join-Path $tmp "smoke.out"
    $errFile = Join-Path $tmp "smoke.err"
    $p = Start-Process -WindowStyle Hidden -FilePath $isolated -ArgumentList "--smoke" -WorkingDirectory $tmp `
      -Wait -PassThru -RedirectStandardOutput $outFile -RedirectStandardError $errFile
    $text = if (Test-Path $outFile) { Get-Content $outFile -Raw -Encoding UTF8 } else { "" }
    if ($p.ExitCode -ne 0 -or (ConvertFrom-Json -InputObject $text).interactionsOk -ne $true) {
      $errText = if (Test-Path $errFile) { Get-Content $errFile -Raw -Encoding UTF8 } else { "" }
      throw "Release --smoke 校验失败 (exit=$($p.ExitCode)): $text $errText"
    }
    return $text.Trim()
  } finally {
    $env:APPDATA, $env:LOCALAPPDATA = $roaming, $local
    Remove-Item -Recurse -Force -LiteralPath $tmp -ErrorAction SilentlyContinue
  }
}

# 限定发布目录及每个产物，拒绝重解析点和多链接文件。
function Assert-ReleasePath([string]$path) {
  $dir = [IO.Path]::GetFullPath($distDir)
  $file = [IO.Path]::GetFullPath($path)
  if ([IO.Path]::GetDirectoryName($file) -cne $dir) { throw "发布路径越界：$path" }
  foreach ($item in @($dir, $file)) {
    if (-not (Test-Path -LiteralPath $item)) { continue }
    $info = Get-Item -LiteralPath $item -Force
    if (($info.Attributes -band [IO.FileAttributes]::ReparsePoint) -or $info.LinkType) {
      throw "发布路径包含链接：$item"
    }
    if ($item -eq $file -and $info.PSIsContainer) { throw "产物路径为目录：$item" }
  }
}

# 用 .NET SHA256 计算文件十六进制摘要，避免受外部 PSModulePath 影响。
function Get-Sha256Hex([string]$path) {
  $sha = [Security.Cryptography.SHA256]::Create()
  try {
    $stream = [IO.File]::OpenRead($path)
    try { return ([BitConverter]::ToString($sha.ComputeHash($stream)).Replace('-', '')).ToLowerInvariant() }
    finally { $stream.Dispose() }
  } finally { $sha.Dispose() }
}

# 为产物生成无 BOM 的 LF 清单并逐项复核。
function Write-ReleaseSums([string[]]$packages, [string]$path, [string]$version) {
  $lines = foreach ($package in $packages) {
    Assert-ReleasePath $package
    $hash = Get-Sha256Hex $package
    "$hash  $([IO.Path]::GetFileName($package))"
  }
  $utc = [DateTime]::UtcNow.ToString("yyyy-MM-ddTHH:mm:ssZ", [Globalization.CultureInfo]::InvariantCulture)
  $text = @(
    "# LitBoard $version — SHA-256 校验和"
    "# 生成时间: $utc"
    "# 构建环境: Windows x64 · Rust native single-file · NSIS"
    "# 核对方式（PowerShell）: Get-FileHash <文件> -Algorithm SHA256"
    "# 核对方式（Linux/macOS）: sha256sum -c SHA256SUMS.txt"
    ""
    $lines
    ""
  ) -join "`n"
  $utf8 = [Text.UTF8Encoding]::new($false)
  Assert-ReleasePath $path
  [IO.File]::WriteAllText($path, $text, $utf8)
  $saved = $utf8.GetString([IO.File]::ReadAllBytes($path))
  if ($saved -cne $text) { throw "校验文件回读失败：$path" }
  foreach ($package in $packages) {
    Assert-ReleasePath $package
    $hash = Get-Sha256Hex $package
    if (($saved -split "`n") -cnotcontains "$hash  $([IO.Path]::GetFileName($package))") {
      throw "产物校验失败：$package"
    }
  }
  return $lines
}

if (-not $SkipBuild) {
  & cargo build --release --manifest-path $manifest -p litboard-app
  if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
}
if (-not (Test-Path $exePath)) { throw "缺少发布主程序：$exePath" }

$subsystem = Get-PeSubsystem $exePath
if ($subsystem -ne 2) { throw "litboard-app.exe PE 子系统为 $subsystem，预期为 2（GUI 无黑框）" }

$exeInfo = Get-Item -LiteralPath $exePath
$productVersion = $exeInfo.VersionInfo.ProductVersion
if ($productVersion -notin @($version, "$version.0")) {
  throw "主程序 ProductVersion 为 $productVersion，预期 $version 或 $version.0"
}

$smokeJson = "skipped"
if (-not $SkipSmoke) { $smokeJson = Invoke-ReleaseSmoke $exePath }

foreach ($package in @($setupOut, $sumsOut)) { Assert-ReleasePath $package }
New-Item -ItemType Directory -Force -Path $distDir | Out-Null
Assert-ReleasePath $setupOut
$makensis = Find-MakeNsis
Write-Output ("Using makensis: {0}" -f $makensis)
& $makensis "/INPUTCHARSET" "UTF8" "/WX" "/DAPP_VERSION=$version" "/DOUT_FILE=$setupOut" $nsiPath
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
if (-not (Test-Path $setupOut)) { throw "未生成安装包：$setupOut" }

$setupInfo = Get-Item -LiteralPath $setupOut
$hash = Write-ReleaseSums @($setupOut) $sumsOut $version
$pruneScript = Join-Path $PSScriptRoot "rust-prune-target.ps1"
& $pruneScript -FailIfOverLimit
Write-Output "=== LitBoard Rust Windows Installer Ready ==="
Write-Output "Version   : $version"
Write-Output ("Installer : {0}" -f $setupInfo.FullName)
Write-Output ("Size      : {0:F2} MB ({1:N0} bytes)" -f ($setupInfo.Length / 1MB), $setupInfo.Length)
Write-Output "Checksums : $sumsOut"
Write-Output "SHA-256   : $hash"
Write-Output ("Payload   : LitBoard.exe {0:F2} MB (PE_SUBSYSTEM={1})" -f ($exeInfo.Length / 1MB), $subsystem)
Write-Output "Smoke     : $smokeJson"

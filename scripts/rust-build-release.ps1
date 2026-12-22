<#
.SYNOPSIS
构建 LitBoard 纯 Rust 单文件 Windows 安装程序（dist\LitBoard-Rust-Setup.exe，不产出便携包与 SHA256SUMS.txt）。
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
$setupOut = Join-Path $distDir "LitBoard-Rust-Setup.exe"

# 查找系统或本机缓存中的 NSIS 编译器 makensis.exe。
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

# 读取 PE Optional Header 子系统标识（2 = Windows GUI 无黑框）。
function Get-PeSubsystem([string]$path) {
  $bytes = [System.IO.File]::ReadAllBytes($path)
  $peOffset = [BitConverter]::ToInt32($bytes, 0x3C)
  return [BitConverter]::ToUInt16($bytes, $peOffset + 24 + 68)
}

# 隔离空目录运行无黑框 Release --smoke，验证无外部 DLL 也可独立启动。
function Invoke-ReleaseSmoke([string]$srcExe) {
  $tmp = Join-Path $env:TEMP ("litboard-release-smoke-" + $PID)
  New-Item -ItemType Directory -Force -Path $tmp | Out-Null
  try {
    $isolated = Join-Path $tmp "LitBoard.exe"
    Copy-Item -Force $srcExe $isolated
    $outFile = Join-Path $tmp "smoke.out"
    $errFile = Join-Path $tmp "smoke.err"
    $p = Start-Process -FilePath $isolated -ArgumentList "--smoke" -WorkingDirectory $tmp `
      -Wait -PassThru -RedirectStandardOutput $outFile -RedirectStandardError $errFile
    $text = if (Test-Path $outFile) { Get-Content $outFile -Raw } else { "" }
    if ($p.ExitCode -ne 0 -or ($text -notmatch '"interactionsOk"\s*:\s*true')) {
      $errText = if (Test-Path $errFile) { Get-Content $errFile -Raw } else { "" }
      throw "Release --smoke 校验失败 (exit=$($p.ExitCode)): $text $errText"
    }
    return $text.Trim()
  } finally {
    Remove-Item -Recurse -Force $tmp -ErrorAction SilentlyContinue
  }
}

if (-not $SkipBuild) {
  & cargo build --release --manifest-path $manifest -p litboard-app
  if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
}
if (-not (Test-Path $exePath)) { throw "缺少发布主程序：$exePath" }

$subsystem = Get-PeSubsystem $exePath
if ($subsystem -ne 2) { throw "litboard-app.exe PE 子系统为 $subsystem，预期为 2（GUI 无黑框）" }

$smokeJson = ""
if (-not $SkipSmoke) { $smokeJson = Invoke-ReleaseSmoke $exePath }

New-Item -ItemType Directory -Force -Path $distDir | Out-Null
$makensis = Find-MakeNsis
Write-Output ("Using makensis: {0}" -f $makensis)
& $makensis "/INPUTCHARSET" "UTF8" $nsiPath
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
if (-not (Test-Path $setupOut)) { throw "未生成安装包：$setupOut" }

$setupInfo = Get-Item $setupOut
$exeInfo = Get-Item $exePath
$pruneScript = Join-Path $PSScriptRoot "rust-prune-target.ps1"
if (Test-Path $pruneScript) { & $pruneScript }
Write-Output "=== LitBoard Rust Windows Installer Ready ==="
Write-Output ("Installer : {0}" -f $setupInfo.FullName)
Write-Output ("Size      : {0:F2} MB ({1:N0} bytes)" -f ($setupInfo.Length / 1MB), $setupInfo.Length)
Write-Output ("Payload   : LitBoard.exe {0:F2} MB (PE_SUBSYSTEM={1})" -f ($exeInfo.Length / 1MB), $subsystem)
if ($smokeJson) { Write-Output ("Smoke     : {0}" -f $smokeJson) }

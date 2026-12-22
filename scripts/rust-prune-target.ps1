<#
.SYNOPSIS
清理 rust\target 下过期的工作区历史构建哈希、测试临时可执行/符号文件与旧 incremental 会话，保留第三方依赖热缓存并校验体积上限。
#>
param(
  [int]$KeepLatestPerCrate = 1,
  [double]$MaxTargetGB = 8.0,
  [switch]$FailIfOverLimit
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
$targetDir = Join-Path $root "rust\target"
if (-not (Test-Path $targetDir)) { exit 0 }

# 计算目录总字节数。
function Get-DirBytes([string]$path) {
  if (-not (Test-Path $path)) { return 0L }
  $sum = (Get-ChildItem -Path $path -Recurse -File -ErrorAction SilentlyContinue |
    Measure-Object -Property Length -Sum).Sum
  if ($null -eq $sum) { return 0L } else { return [int64]$sum }
}

# 清理单个 profile 目录下的旧工作区哈希、测试二进制目录与旧 incremental 会话。
function Prune-ProfileDir([string]$profileDir, [int]$keep) {
  if (-not (Test-Path $profileDir)) { return 0 }
  $removed = 0
  $buildDir = Join-Path $profileDir "build"
  if (Test-Path $buildDir) {
    $wsCrates = Get-ChildItem $buildDir -Directory |
      Where-Object { $_.Name -like "litboard-*" -or $_.Name -eq "xtask" }
    foreach ($crate in $wsCrates) {
      $hashes = @(Get-ChildItem $crate.FullName -Directory | Sort-Object LastWriteTime -Descending)
      $kept = 0
      foreach ($h in $hashes) {
        $outDir = Join-Path $h.FullName "out"
        $isTestBin = $false
        if (Test-Path $outDir) {
          $exes = @(Get-ChildItem $outDir -Filter "*.exe" -File -ErrorAction SilentlyContinue |
            Where-Object { $_.Name -notin @("litboard-app.exe", "litboard-mcp.exe", "xtask.exe") })
          if ($exes.Count -gt 0) { $isTestBin = $true }
        }
        if ($isTestBin -or $kept -ge $keep) {
          Remove-Item -LiteralPath $h.FullName -Recurse -Force -ErrorAction SilentlyContinue
          $removed++
        } else {
          $kept++
        }
      }
    }
  }
  $incDir = Join-Path $profileDir "incremental"
  if (Test-Path $incDir) {
    $groups = Get-ChildItem $incDir -Directory | Group-Object { ($_.Name -split "-")[0] }
    foreach ($g in $groups) {
      $old = @($g.Group | Sort-Object LastWriteTime -Descending | Select-Object -Skip $keep)
      foreach ($d in $old) {
        Remove-Item -LiteralPath $d.FullName -Recurse -Force -ErrorAction SilentlyContinue
        $removed++
      }
    }
  }
  return $removed
}

$beforeBytes = Get-DirBytes $targetDir
$removedCount = 0
$removedCount += Prune-ProfileDir (Join-Path $targetDir "debug") $KeepLatestPerCrate
$removedCount += Prune-ProfileDir (Join-Path $targetDir "release") $KeepLatestPerCrate

# 清理遗留在 rust\target 根目录的临时截图目录。
foreach ($shotDir in (Get-ChildItem $targetDir -Directory | Where-Object { $_.Name -like "*screenshot*" })) {
  Remove-Item -LiteralPath $shotDir.FullName -Recurse -Force -ErrorAction SilentlyContinue
  $removedCount++
}

$afterBytes = Get-DirBytes $targetDir
$beforeGB = [math]::Round($beforeBytes / 1GB, 2)
$afterGB = [math]::Round($afterBytes / 1GB, 2)
$freedGB = [math]::Round(($beforeBytes - $afterBytes) / 1GB, 2)

Write-Output ("Pruned {0} dirs: rust\target {1:F2} GB -> {2:F2} GB (freed {3:F2} GB)" -f $removedCount, $beforeGB, $afterGB, $freedGB)
if ($afterGB -gt $MaxTargetGB) {
  $msg = "rust\target ({0:F2} GB) exceeds budget ({1:F2} GB); run 'cargo clean --manifest-path rust/Cargo.toml --profile dev' if needed." -f $afterGB, $MaxTargetGB
  if ($FailIfOverLimit) { throw $msg } else { Write-Warning $msg }
}

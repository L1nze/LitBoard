$ErrorActionPreference = 'Stop'

# 安装 LitBoard 的外置构建工具到 %LOCALAPPDATA%\LitBoardBuildTools。
# 使用项目清单和锁文件安装，锁文件变动时重建外置依赖。
$projectDir = Split-Path -Parent $PSScriptRoot
$packageFile = Join-Path $projectDir 'package.json'
$lockFile = Join-Path $projectDir 'package-lock.json'
$lockHasher = [System.Security.Cryptography.SHA256]::Create()
try {
  $lockSha256 = [BitConverter]::ToString($lockHasher.ComputeHash([IO.File]::ReadAllBytes($lockFile))).Replace('-', '')
} finally {
  $lockHasher.Dispose()
}
$pkg = Get-Content -LiteralPath $packageFile -Raw | ConvertFrom-Json
$electronVersion = $pkg.devDependencies.electron
$builderVersion = $pkg.devDependencies.'electron-builder'

$toolsDir = Join-Path $env:LOCALAPPDATA 'LitBoardBuildTools'
$electronExe = Join-Path $toolsDir 'node_modules\electron\dist\electron.exe'
$builderCli = Join-Path $toolsDir 'node_modules\electron-builder\out\cli\cli.js'
$versionsFile = Join-Path $toolsDir 'installed-versions.json'

# 核对工具入口及安装时的版本和锁文件指纹。
function Test-ToolsUpToDate {
  if (-not ((Test-Path -LiteralPath $electronExe) -and (Test-Path -LiteralPath $builderCli))) { return $false }
  if (-not (Test-Path -LiteralPath $versionsFile)) { return $false }
  try {
    $installed = Get-Content -LiteralPath $versionsFile -Raw | ConvertFrom-Json
    return ($installed.electron -eq $electronVersion) -and ($installed.electronBuilder -eq $builderVersion) -and
      ($installed.lockSha256 -eq $lockSha256)
  } catch {
    return $false
  }
}

if (Test-ToolsUpToDate) {
  exit 0
}

New-Item -ItemType Directory -Force -Path $toolsDir | Out-Null

# 镜像默认不设置：需要国内加速时由使用者自行导出环境变量，例如
#   $env:ELECTRON_MIRROR = 'https://npmmirror.com/mirrors/electron/'
if ($env:ELECTRON_MIRROR) {
  Write-Host "LitBoard: using ELECTRON_MIRROR = $env:ELECTRON_MIRROR"
}

if (Test-Path -LiteralPath $versionsFile) {
  Write-Host "LitBoard: refreshing locked build tools (electron@$electronVersion electron-builder@$builderVersion)"
  Remove-Item -LiteralPath $versionsFile
} else {
  Write-Host "LitBoard: installing build tools (electron@$electronVersion electron-builder@$builderVersion) into $toolsDir"
}
Copy-Item -LiteralPath $packageFile, $lockFile -Destination $toolsDir -Force
& npm.cmd ci --prefix $toolsDir --include=dev
if ($LASTEXITCODE -ne 0) { throw 'Failed to install external LitBoard build tools' }

# npm 11 的 install-script allowlist 可能跳过 Electron 的 postinstall，表现为包文件已装好但
# node_modules/electron/dist 不存在。只在缺失时显式执行 Electron 自带的受信安装脚本，
# 再由下方的 electron.exe 存在性检查确认下载确实完成。
if (-not (Test-Path -LiteralPath $electronExe)) {
  $electronInstall = Join-Path $toolsDir 'node_modules\electron\install.js'
  if (-not (Test-Path -LiteralPath $electronInstall)) { throw 'Electron install.js is missing after npm install' }
  Write-Host "LitBoard: Electron binary was not installed by npm; running the pinned Electron install script"
  & node $electronInstall
  if ($LASTEXITCODE -ne 0) { throw 'Failed to download the pinned Electron binary' }
}
if (-not ((Test-Path -LiteralPath $electronExe) -and (Test-Path -LiteralPath $builderCli))) {
  throw 'External LitBoard build tools are incomplete after installation'
}

# 安装成功后才落版本记录：半安装/中断不会留下与 package.json 恰好一致的假记录。
# 用 .NET API 写 UTF-8 **无 BOM**（PS 5.1 的 -Encoding utf8 会带 BOM，影响跨工具读取）。
$versionsPayload = @{
  electron = $electronVersion
  electronBuilder = $builderVersion
  lockSha256 = $lockSha256
  installedAt = (Get-Date).ToUniversalTime().ToString('o')
} | ConvertTo-Json
[System.IO.File]::WriteAllText($versionsFile, $versionsPayload, (New-Object System.Text.UTF8Encoding($false)))

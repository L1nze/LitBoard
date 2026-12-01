# """在一次性 Windows runner 验证正式安装包的干净安装、覆盖升级及卸载保留库。"""
$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true' -or $env:LITBOARD_TEST_RUNNER -ne 'github-hosted') {
  throw 'Installer acceptance requires a disposable GitHub-hosted Windows runner.'
}
$pkg = Get-Content -LiteralPath 'package.json' -Raw | ConvertFrom-Json
$version = $pkg.version
$work = Join-Path $env:RUNNER_TEMP ('litboard-install-' + [guid]::NewGuid().ToString('N'))
$installed = Join-Path $work 'app'
$exe = Join-Path $installed 'LitBoard.exe'
$dataDir = Join-Path $env:APPDATA 'LitBoard'
$setup = (Resolve-Path -LiteralPath "dist/LitBoard-Setup-$version-x64.exe").Path
New-Item -ItemType Directory -Path $work | Out-Null

# 执行静默装卸并检查退出状态。
function runInstaller($program, $arguments) {
  $process = Start-Process -FilePath $program -ArgumentList $arguments -WindowStyle Hidden -Wait -PassThru
  if ($process.ExitCode -ne 0) { throw "Installer exited with $($process.ExitCode)" }
}

# 核对安装目录中程序的实际版本。
function checkInstalled($expected) {
  $actual = (Get-Item -LiteralPath $exe).VersionInfo.ProductVersion
  if ($actual -ne $expected -and $actual -ne "$expected.0") { throw "Expected $expected, found $actual" }
}

$priorTag = gh release list --repo $env:GITHUB_REPOSITORY --exclude-drafts --exclude-pre-releases --limit 100 --json tagName --jq '.[].tagName' |
  Where-Object { $_ -match '^v?\d+\.\d+\.\d+$' -and [version]($_.TrimStart('v')) -lt [version]$version } |
  Sort-Object { [version]($_.TrimStart('v')) } -Descending | Select-Object -First 1
if (!$priorTag) { throw 'Previous stable release not found' }
$priorVersion = $priorTag.TrimStart('v')
$oldName = "LitBoard-Setup-$priorVersion-x64.exe"
$oldSetup = Join-Path $work $oldName
gh release download $priorTag --repo $env:GITHUB_REPOSITORY --pattern $oldName --dir $work
if ($LASTEXITCODE -ne 0) { throw 'Previous installer download failed' }
$meta = gh api "repos/$env:GITHUB_REPOSITORY/releases/tags/$priorTag" | ConvertFrom-Json
$oldAsset = $meta.assets | Where-Object name -EQ $oldName
if ($oldAsset.digest -ne ('sha256:' + (Get-FileHash -LiteralPath $oldSetup).Hash)) { throw 'Previous installer digest mismatch' }

runInstaller $oldSetup "/S /currentuser /D=$installed"
checkInstalled $priorVersion
$env:LITBOARD_SMOKE_TEST = '1'
$env:LITBOARD_SMOKE_LIFECYCLE = 'write'
$env:LITBOARD_SMOKE_RESULT = Join-Path $work 'old-library.json'
runInstaller $exe ('--user-data-dir="' + $dataDir + '"')
Remove-Item Env:LITBOARD_SMOKE_TEST,Env:LITBOARD_SMOKE_LIFECYCLE,Env:LITBOARD_SMOKE_RESULT
runInstaller $setup "/S /currentuser /D=$installed"
checkInstalled $version
$checkDb = "const assert=require('node:assert/strict'); const db=require('./electron/db.js').createLibraryDb(process.argv[1]); (async()=>{await db.open(); assert.equal(db.getPaper('lifecyclepaper')?.title,'Lifecycle Consistency Paper'); await db.close()})().catch(e=>{console.error(e);process.exitCode=1})"
node -e $checkDb $dataDir
if ($LASTEXITCODE -ne 0) { throw 'Old library could not be read after upgrade' }
$uninstall = (Get-ChildItem -LiteralPath $installed -File -Filter 'Uninstall*.exe').FullName
runInstaller $uninstall "/S /currentuser _?=$installed"
if (Test-Path -LiteralPath $exe) { throw 'Executable remains after uninstall' }
node -e $checkDb $dataDir
if ($LASTEXITCODE -ne 0) { throw 'Uninstall did not preserve the user library' }
runInstaller $setup "/S /currentuser /D=$installed"
checkInstalled $version
node scripts/smoke-lifecycle.js $exe
if ($LASTEXITCODE -ne 0) { throw 'Clean install lifecycle smoke failed' }
node scripts/smoke.js (Resolve-Path -LiteralPath "dist/LitBoard-Portable-$version-x64.exe").Path
if ($LASTEXITCODE -ne 0) { throw 'Portable smoke failed' }

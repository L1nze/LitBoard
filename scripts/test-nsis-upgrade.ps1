# Compile production NSIS and test an isolated copy with temporary fixtures.
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$packaging = Join-Path $root 'rust\packaging'
$source = Join-Path $packaging 'litboard.nsi'
$main = Get-Content -LiteralPath $source -Raw -Encoding UTF8
$legacy = Get-Content -LiteralPath (Join-Path $packaging 'legacy-upgrade.nsh') -Raw -Encoding UTF8

# Locate the NSIS compiler.
function Find-MakeNsis {
  $command = Get-Command makensis.exe -ErrorAction SilentlyContinue
  if ($command) { return $command.Source }
  foreach ($base in @(${env:ProgramFiles(x86)}, $env:ProgramFiles)) {
    if ($base -and (Test-Path "$base\NSIS\makensis.exe")) { return "$base\NSIS\makensis.exe" }
  }
  $compiler = Get-ChildItem "$env:LOCALAPPDATA\electron-builder\Cache" -Filter makensis.exe -Recurse |
    Where-Object { $_.Directory.Name -ne 'Bin' } | Select-Object -First 1
  if (!$compiler) { throw 'NSIS is required.' }
  return $compiler.FullName
}

# Compile with fatal warnings.
function Invoke-Compiler($script, $output) {
  $log = & $compiler /INPUTCHARSET UTF8 /WX /DAPP_VERSION=2.0.0 "/DOUT_FILE=$output" $script
  if ($LASTEXITCODE -ne 0 -or $log -match '^\s*warning') { throw ($log -join [Environment]::NewLine) }
  $size = (Get-Item -LiteralPath $output).Length
  if (!$size) { throw "Empty installer $output" }
  Write-Output "makensis exit 0, 0 warnings, $size bytes, $output"
}

# Check system action scope.
function Test-Contract {
  $code = $main + $legacy
  foreach ($token in @('56ae1ced-a2fd-5d45-a857-519259147227', 'Function .onInit',
      'ProbeLegacy HKCU 64', 'ProbeLegacy HKCU 32', 'ProbeLegacy HKLM 64', 'ProbeLegacy HKLM 32',
      '"$CMDLINE" "/D="', 'Call ParseLegacyCommand', 'Call CheckDestination', 'Call un.CheckDestination',
      'Call CheckLegacyTree', 'Call UpgradeElectron', 'Call CloseLitBoard', 'IfSilent', 'Get-Process -Name LitBoard',
      '$$_.Path -eq $$env:LB_SETUP_TARGET', '$$p.Kill()', '/S /currentuser _?=$LegacyInstallDir', 'DeleteRegKey HKCU "${LEGACY_KEY}"',
      '"DisplayVersion" "${APP_VERSION}"', '"Publisher" "LitBoard"', '$PROFILE', '$DOCUMENTS',
      '$APPDATA', '$LOCALAPPDATA\LitBoardRust', 'litboard.sqlite')) {
    if (!$code.Contains($token)) { throw "Missing upgrade contract $token" }
  }
  foreach ($line in ($code -split '\r?\n' -match '^\s*(Delete|RMDir)\s')) {
    if ($line -notmatch '^\s*(Delete|RMDir) "\$((INSTDIR|LegacyInstallDir)\\[^"*?]+|LegacyUninstaller|INSTDIR|(SMPROGRAMS|DESKTOP)\\LitBoard\.lnk)"$' -and
        $line -notmatch '^\s*RMDir /r "\$LegacyInstallDir\\(resources|locales|swiftshader)"$') { throw "Unexpected removal $line" }
  }
}

# Simulate a machine install.
function Get-TestAccessCheck {
  return @'
ReadEnvStr $0 LB_TEST_MACHINE
  StrCmp $0 "1" 0 +2
  StrCpy $LegacyRegRoot "HKLM"
  Call CheckLegacyAccess
'@
}

# Isolate all system actions.
function New-IsolatedSetup {
  $copy = $main.Replace('!include "legacy-upgrade.nsh"', $legacy)
  $copy = $copy.Replace('SetCompressor /SOLID lzma', 'SetCompress off')
  $copy = $copy.Replace('$LOCALAPPDATA\Programs\LitBoard', '$EXEDIR\fallback')
  $copy = $copy -replace '(?m)^\s*(WriteReg\w+|DeleteRegKey|CreateShortcut) .*$', ''
  $copy = $copy -replace '(?m)^\s*Delete "\$(SMPROGRAMS|DESKTOP)\\.*$', ''
  $copy = $copy -replace '(?m)^\s*ReadRegStr .*RUST_KEY.*$', '  ReadEnvStr $$0 LB_TEST_RUST'
  $copy = $copy -replace '(?m)^\s*ReadRegStr .*InstallLocation.*$', '  ReadEnvStr $$0 LB_TEST_LOCATION'
  $copy = $copy -replace '(?m)^\s*ReadRegStr \$0 HK(CU|LM) .*UninstallString.*$', '  StrCpy $$0 ""'
  $copy = $copy -replace '(?m)^\s*ReadRegStr .*UninstallString.*$', '  ReadEnvStr $$0 LB_TEST_COMMAND'
  $copy = $copy.Replace('Get-Process -Name LitBoard', "Get-Process -Name $image")
  $copy = $copy -replace '(?m)(SetEnvironmentVariableW.*)\\LitBoard.exe', ('$1\' + $image + '.exe')
  $copy = $copy.Replace('UserInfo::GetAccountType', 'Push "User"')
  $copy = $copy.Replace('Call CheckLegacyAccess', (Get-TestAccessCheck))
  $copy = $copy.Replace('Call CheckDestination', 'StrCmp $INSTDIR "$EXEDIR\expected" +2' + [Environment]::NewLine +
    '  Abort "Unexpected destination"' + [Environment]::NewLine + '  Call CheckDestination')
  $copy = $copy.Replace('Call RunLegacyUninstaller', 'StrCmp $LegacyInstallDir "$EXEDIR\expected" +3' +
    [Environment]::NewLine + '  StrCmp $LegacyInstallDir "$EXEDIR\legacy with spaces" +2' +
    [Environment]::NewLine + '  Abort "Unexpected legacy path"' + [Environment]::NewLine + '  Call RunLegacyUninstaller')
  if ($copy -match '(?im)^\s*(\w+Reg(Key|Str|DWORD)|CreateShortcut|.*Get-Process -Name LitBoard|Delete "\$(DESKTOP|SMPROGRAMS))') {
    throw 'Unisolated system action in smoke copy.'
  }
  $script = Join-Path $tmp 'smoke.nsi'
  Set-Content -LiteralPath $script -Encoding UTF8 -Value ('!cd "' + $packaging + '"' + [Environment]::NewLine + $copy)
  Invoke-Compiler $script "$tmp\smoke.exe"
}

# Build an NSIS uninstaller (optional full directory deletion like real electron-builder).
function New-LegacyFixture($dir, [switch]$DeleteDirOnUninstall) {
  New-Item -ItemType Directory -Force -Path "$dir\resources" | Out-Null
  Set-Content -LiteralPath "$dir\resources\app.asar" -Value 'fixture'
  $body = if ($DeleteDirOnUninstall) {
    '  RMDir /r "$INSTDIR\resources"' + "`r`n" + '  Delete "$INSTDIR\Uninstall LitBoard.exe"' + "`r`n" + '  RMDir "$INSTDIR"'
  } else {
    '  FileOpen $0 "$INSTDIR\wait.txt" w' + "`r`n" + '  FileWriteUTF16LE /BOM $0 "$CMDLINE|$INSTDIR"' + "`r`n" + '  FileClose $0'
  }
  $stub = @"
Unicode true
Name "Legacy fixture"
RequestExecutionLevel user
OutFile "`${OUT_FILE}"
SilentInstall silent
Section
  WriteUninstaller "$dir\Uninstall LitBoard.exe"
SectionEnd
Section "Uninstall"
  StrCmp `$EXEDIR `$INSTDIR 0 +2
  Abort
$body
SectionEnd
"@
  Set-Content -LiteralPath "$tmp\fixture.nsi" -Value $stub -Encoding UTF8
  Invoke-Compiler "$tmp\fixture.nsi" "$tmp\fixture.exe"
  Invoke-Silent "$tmp\fixture.exe" '/S'
  if (!(Test-Path "$dir\Uninstall LitBoard.exe")) { throw 'Missing legacy fixture.' }
}

# Bound silent process waits.
function Invoke-Silent($exe, $arguments, $expectFailure = $false) {
  Write-Output "Checking $exe $arguments (failure expected = $expectFailure)"
  $process = Start-Process -FilePath $exe -ArgumentList $arguments -WorkingDirectory $tmp -WindowStyle Hidden -PassThru
  if (!$process.WaitForExit(30000)) { $process.Kill(); throw "Timed out $exe" }
  if (($process.ExitCode -ne 0) -ne $expectFailure) { throw "$exe $arguments exited $($process.ExitCode)" }
}

# Check install and removal.
function Test-RustPayload {
  $files = @(Get-ChildItem "$root\extension" -File -Recurse)
  if ($files.Count -ne 11) { throw 'Review the extension payload list.' }
  $paths = @($files | ForEach-Object { $_.FullName.Substring($root.Length + 1) })
  $paths += @('LitBoard.exe', 'LICENSE', 'icon.ico', 'THIRD-PARTY.md')
  foreach ($file in $paths) {
    if (!(Test-Path -LiteralPath "$target\$file")) { throw "Missing $file" }
  }
  Set-Content -LiteralPath "$target\keep.txt" -Value 'preserve me'
  Invoke-Silent "$target\Uninstall.exe" '/S'
  for ($n = 0; $n -lt 200 -and ((Test-Path "$target\Uninstall.exe") -or (Test-Path "$target\extension")); $n++) { Start-Sleep -Milliseconds 100 }
  $paths += @('Uninstall.exe', 'extension')
  foreach ($file in $paths) {
    if (Test-Path -LiteralPath "$target\$file") { throw "Residual $file" }
  }
  if (!(Test-Path -LiteralPath "$target\keep.txt")) { throw 'Unexpected user file deletion.' }
}

# Verify exact process paths.
function Test-ProcessScope {
  $env:LB_TEST_RUST = $target
  $env:LB_TEST_LOCATION = $env:LB_TEST_COMMAND = ''
  $inside = "$target\$image.exe"
  $other = "$tmp\$image.exe"
  foreach ($file in @($inside, $other)) { Copy-Item "$env:WINDIR\System32\ping.exe" $file }
  $processes = @()
  try {
    foreach ($file in @($inside, $other)) {
      $processes += Start-Process $file -ArgumentList '-t 127.0.0.1' -WindowStyle Hidden -PassThru
    }
    Invoke-Silent "$tmp\smoke.exe" '/S'
    if (!$processes[0].HasExited -or $processes[1].HasExited) { throw 'Wrong process scope.' }
  } finally {
    foreach ($p in $processes) {
      if (!$p.HasExited) { $p.Kill(); $p.WaitForExit() }
    }
  }
}

# Test orphan identification.
function Test-NoRegistration {
  $env:LB_TEST_RUST = $env:LB_TEST_LOCATION = $env:LB_TEST_COMMAND = ''
  $env:LB_TEST_RUST = $target
  New-Item -ItemType Directory -Path "$target\resources" | Out-Null
  Set-Content "$target\ffmpeg.dll" "unrelated"
  Set-Content "$target\resources\keep.txt" 'unrelated'
  Invoke-Silent "$tmp\smoke.exe" '/S'
  if (!(Test-Path "$target\resources\keep.txt")) { throw 'Removed an unrelated directory.' }
  Set-Content "$target\resources\app.asar" 'orphan'
  Set-Content "$target\resources\litboard.sqlite" 'library'
  Invoke-Silent "$tmp\smoke.exe" '/S' $true
  if (!(Test-Path "$target\resources\litboard.sqlite")) { throw 'Nested library damaged.' }
  Remove-Item -LiteralPath "$target\resources\litboard.sqlite"
  Set-Content "$target\ffmpeg.dll" 'orphan'
  $residue = @('resources.pak', 'dxcompiler.dll', 'dxil.dll', 'libEGL.dll', 'chrome_100_percent.pak')
  foreach ($file in $residue) { Set-Content "$target\$file" 'orphan' }
  foreach ($dir in @('locales', 'swiftshader')) {
    New-Item -ItemType Directory -Path "$target\$dir" | Out-Null
    Set-Content "$target\$dir\orphan" 'test'
  }
  Invoke-Silent "$tmp\smoke.exe" '/S'
  foreach ($file in $residue + @('resources', 'locales', 'swiftshader', 'ffmpeg.dll')) {
    if (Test-Path "$target\$file") { throw "Orphan cleanup failed for $file" }
  }
}

# Block libraries and links.
function Test-DataGuards {
  $env:LB_TEST_RUST = $env:LB_TEST_COMMAND = ''
  $env:LB_TEST_LOCATION = $target
  New-LegacyFixture $target
  $env:LB_TEST_MACHINE = '1'
  Invoke-Silent "$tmp\smoke.exe" '/S' $true
  $env:LB_TEST_MACHINE = ''
  foreach ($marker in @('papers.json', 'data-paths.json', 'research.sqlite', 'library.v1.json')) {
    $path = "$target\resources\$marker"
    Set-Content -LiteralPath $path 'private'
    Invoke-Silent "$tmp\smoke.exe" '/S' $true
    if ((Get-Content -LiteralPath $path) -ne 'private') { throw "Damaged $marker" }
    Remove-Item -LiteralPath $path
  }
  $outside = New-Item -ItemType Directory -Path "$tmp\outside"
  Set-Content "$outside\keep.txt" 'private'
  $link = "$target\resources\junction"
  New-Item -ItemType Junction -Path $link -Target $outside.FullName | Out-Null
  try {
    Invoke-Silent "$tmp\smoke.exe" '/S' $true
    if (!(Test-Path "$outside\keep.txt") -or (Test-Path "$target\wait.txt")) { throw 'Junction followed.' }
  } finally { [IO.Directory]::Delete($link) }
  Invoke-Silent "$tmp\smoke.exe" '/S'
  if (!(Test-Path "$target\wait.txt")) { throw 'InstallLocation ignored.' }
  Remove-Item -LiteralPath "$target\wait.txt"
  New-LegacyFixture $target
  Invoke-Silent "$tmp\smoke.exe" "/S /D=$target"
  if (!(Test-Path "$target\wait.txt")) { throw 'Explicit destination skipped registered upgrade.' }
  Remove-Item -LiteralPath "$target\wait.txt"
}

# Verify path precedence.
function Test-Upgrade {
  $env:LB_TEST_RUST = $env:LB_TEST_LOCATION = ''
  $env:LB_TEST_COMMAND = """$target\Uninstall LitBoard.exe"" /currentuser"
  New-LegacyFixture $target
  Invoke-Silent "$tmp\smoke.exe" '/S'
  if ((Test-Path "$target\resources") -or !(Test-Path "$target\wait.txt")) { throw 'Legacy cleanup failed.' }
  Test-RustPayload
  $old = "$tmp\legacy with spaces"
  $env:LB_TEST_COMMAND = "$old\Uninstall LitBoard.exe /currentuser"
  New-LegacyFixture $old
  Invoke-Silent "$tmp\smoke.exe" "/S /D=$target"
  $wait = Get-Content "$old\wait.txt" -Raw
  if (!$wait.Contains('/S /currentuser') -or !$wait.EndsWith("|$old")) { throw 'Missing legacy wait.' }
  if (Test-Path "$old\resources") { throw "Old Electron directory left behind." }
  if (Test-Path "$old\Uninstall LitBoard.exe") { throw 'Stale uninstaller.' }
  $env:LB_TEST_RUST = $target
  $env:LB_TEST_LOCATION = $old
  Invoke-Silent "$tmp\smoke.exe" '/S'
  Set-Content "$target\litboard.sqlite" 'private'
  Invoke-Silent "$tmp\smoke.exe" "/S /D=$target" $true
  Invoke-Silent "$target\Uninstall.exe" "/S _?=$target" $true
  if ((Get-Content "$target\litboard.sqlite") -ne 'private') { throw 'Library damaged.' }
}

# Verify clean non-existent install and full-directory-deleting legacy upgrade.
function Test-FreshAndDeletedUpgrade {
  $env:LB_TEST_RUST = $env:LB_TEST_LOCATION = $env:LB_TEST_COMMAND = ''
  if (Test-Path -LiteralPath $target) { Remove-Item -LiteralPath $target -Recurse -Force }
  Invoke-Silent "$tmp\smoke.exe" "/S /D=$target"
  Test-RustPayload
  if (Test-Path -LiteralPath $target) { Remove-Item -LiteralPath $target -Recurse -Force }
  $env:LB_TEST_COMMAND = """$target\Uninstall LitBoard.exe"" /currentuser"
  New-LegacyFixture $target -DeleteDirOnUninstall
  Invoke-Silent "$tmp\smoke.exe" '/S'
  if (!(Test-Path -LiteralPath "$target\LitBoard.exe")) { throw 'Upgrade failed after legacy uninstaller removed target dir.' }
  Test-RustPayload
  if (Test-Path -LiteralPath $target) { Remove-Item -LiteralPath $target -Recurse -Force }
}

$image = 'LbTest' + [guid]::NewGuid().ToString('N').Substring(0, 10)
$env:LB_TEST_MACHINE = ''
$compiler = Find-MakeNsis
$tmp = Join-Path ([IO.Path]::GetTempPath()) ("litboard nsis " + [guid]::NewGuid())
$target = Join-Path $tmp 'expected'
New-Item -ItemType Directory -Path $tmp | Out-Null
try {
  Test-Contract
  Invoke-Compiler $source "$tmp\LitBoard-Setup-2.0.0-x64.exe"
  New-IsolatedSetup
  Test-FreshAndDeletedUpgrade
  Test-NoRegistration
  Test-ProcessScope
  Test-DataGuards
  Test-Upgrade
  Write-Output 'NSIS upgrade checks passed.'
} finally {
  $resolved = (Resolve-Path -LiteralPath $tmp).Path
  if ($resolved -ne $tmp) { throw "Unexpected cleanup path $resolved" }
  Remove-Item -LiteralPath $resolved -Recurse -Force
}

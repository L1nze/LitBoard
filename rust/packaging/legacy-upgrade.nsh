; 定位旧版，关闭进程，等待 Electron 卸载器退出后再清理安装目录内的已知文件。
!define LEGACY_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\56ae1ced-a2fd-5d45-a857-519259147227"
!define LEGACY_EXE "Uninstall LitBoard.exe"
Var LegacyUninstaller
Var LegacyInstallDir
Var LegacyRegRoot
${StrStr}

; 只识别已知卸载器文件名，不把注册表中的参数当作命令执行。
Function ParseLegacyCommand
  StrCpy $1 "$0" 1
  StrCmp $1 '"' 0 +2
  StrCpy $0 "$0" "" 1
  ${StrStr} $1 "$0" "\${LEGACY_EXE}"
  StrCmp $1 "" invalid
  StrLen $2 "\${LEGACY_EXE}"
  StrCpy $3 $1 1 $2
  StrCmp $3 "" found
  StrCmp $3 '"' found
  StrCmp $3 " " found
  StrCmp $3 "$\t" found
  invalid:
    StrCpy $0 ""
    Return
  found:
    StrLen $2 $1
    IntOp $2 0 - $2
    StrCpy $0 "$0" $2
FunctionEnd

; 每次探测完成后恢复 NSIS 默认的 32 位视图。
!macro ProbeLegacy root view
  ${If} $LegacyInstallDir == ""
    SetRegView ${view}
    ReadRegStr $0 ${root} "${LEGACY_KEY}" "InstallLocation"
    ${If} $0 == ""
      ReadRegStr $0 ${root} "${LEGACY_KEY}" "UninstallString"
      Call ParseLegacyCommand
    ${EndIf}
    SetRegView 32
    StrCpy $6 "$0"
    Call ValidateDir
    ${If} $6 != ""
    ${AndIf} $0 == ""
      MessageBox MB_OK|MB_ICONSTOP "旧版目录不安全，已停止升级。" /SD IDOK
      Abort
    ${EndIf}
    ${If} $0 != ""
      StrCpy $LegacyInstallDir "$0"
      StrCpy $LegacyUninstaller "$0\${LEGACY_EXE}"
      StrCpy $LegacyRegRoot "${root}"
    ${EndIf}
  ${EndIf}
!macroend

; 先识别旧版，优先保留显式 /D=。
Function .onInit
  ReadRegStr $0 HKCU "${RUST_KEY}" "InstallLocation"
  Call ValidateDir
  StrCpy $R9 "$0"
  !insertmacro ProbeLegacy HKCU 64
  !insertmacro ProbeLegacy HKCU 32
  !insertmacro ProbeLegacy HKLM 64
  !insertmacro ProbeLegacy HKLM 32
  Call CheckLegacyAccess
  ${GetOptions} "$CMDLINE" "/D=" $0
  StrCmp $INSTDIR "" 0 done
  StrCmp $0 "" +3
    StrCpy $INSTDIR "$0"
    Return
  StrCpy $INSTDIR "$R9"
  StrCmp $INSTDIR "" 0 done
  StrCpy $INSTDIR "$LegacyInstallDir"
  StrCmp $INSTDIR "" 0 done
  StrCpy $INSTDIR "$LOCALAPPDATA\Programs\LitBoard"
  done:
  ClearErrors
FunctionEnd

; 通过环境变量传路径，避免解释目录中的脚本字符。
!macro ProcessControl prefix
; 以 64 位进程按完整路径筛选。
Function ${prefix}ProcessAction
  System::Call 'kernel32::SetEnvironmentVariableW(w "LB_SETUP_TARGET", w "$INSTDIR\LitBoard.exe")'
  System::Call 'kernel32::SetEnvironmentVariableW(w "LB_SETUP_OLD", w "$LegacyInstallDir\LitBoard.exe")'
  nsExec::Exec /TIMEOUT=10000 '"$WINDIR\Sysnative\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -NonInteractive -Command "$$ErrorActionPreference = 1; $$apps = @(Get-Process -Name LitBoard -ErrorAction SilentlyContinue | Where-Object { $$_.Path -eq $$env:LB_SETUP_TARGET -or $$_.Path -eq $$env:LB_SETUP_OLD }); if (!$$apps.Count) { exit 0 }; $0"'
  Pop $0
  StrCmp $0 0 done
  StrCmp $0 10 done
  Abort "无法检查或关闭 LitBoard，请退出程序后重试。"
  done:
FunctionEnd

; 仅关闭已确认路径的 LitBoard.exe。
Function ${prefix}CloseLitBoard
  StrCpy $0 "exit 10"
  Call ${prefix}ProcessAction
  StrCmp $0 0 done
  IfSilent close
  MessageBox MB_OKCANCEL|MB_ICONEXCLAMATION "LitBoard 正在运行。请先保存工作。单击“确定”将关闭 LitBoard 并继续。" IDOK close
  Abort
  close:
    StrCpy $0 "foreach ($$p in $$apps) { if (!$$p.HasExited) { [void]$$p.CloseMainWindow() } }; Start-Sleep -Milliseconds 1500; foreach ($$p in $$apps) { if (!$$p.HasExited) { $$p.Kill() } }; exit 0"
    Call ${prefix}ProcessAction
    Sleep 500
    StrCpy $0 "exit 10"
    Call ${prefix}ProcessAction
    StrCmp $0 0 done
    Abort "无法关闭 LitBoard，请退出程序后重试。"
  done:
FunctionEnd
!macroend
!insertmacro ProcessControl ""
!insertmacro ProcessControl "un."

; 机器级旧版必须先由管理员完成卸载。
Function CheckLegacyAccess
  StrCmp $LegacyRegRoot "HKLM" 0 done
  UserInfo::GetAccountType
  Pop $0
  StrCmp $0 "Admin" done
  MessageBox MB_OK|MB_ICONSTOP "请先由管理员卸载所有用户安装的旧版 LitBoard。" /SD IDOK
  Abort
  done:
FunctionEnd

; 旧卸载器按目录前缀或进程名关闭程序。
Function PrepareLegacyCopy
  ${StrStr} $0 "$LegacyInstallDir" "'"
  StrCmp $0 "" 0 failed
  InitPluginsDir
  System::Call 'kernel32::SetEnvironmentVariableW(w "LB_LEGACY_DIR", w "$LegacyInstallDir")'
  nsExec::Exec /TIMEOUT=10000 '"$WINDIR\Sysnative\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -NonInteractive -Command "if (Get-Process -Name LitBoard -ErrorAction SilentlyContinue) { exit 1 }; if (Get-Process | Where-Object { $$_.Path -and $$_.Path.StartsWith($$env:LB_LEGACY_DIR, [StringComparison]::CurrentCultureIgnoreCase) }) { exit 1 }; exit 0"'
  Pop $0
  StrCmp $0 0 0 failed
  System::Call 'kernel32::CopyFileW(w "$LegacyUninstaller", w "$PLUGINSDIR\old-uninstaller.exe", i 1)i.r0'
  StrCmp $0 0 failed
  StrCpy $LegacyUninstaller "$PLUGINSDIR\old-uninstaller.exe"
  Return
  failed:
    Abort "旧版目录或进程冲突，请关闭应用并检查路径后重试。"
FunctionEnd

; _?= 放在末尾，目录不加引号。
Function RunLegacyUninstaller
  StrCpy $0 "$LegacyInstallDir"
  Call ValidateDir
  StrCmp $0 "$LegacyInstallDir" 0 failed
  StrCpy $1 "$LegacyInstallDir"
  Call CheckLegacyTree
  Call PrepareLegacyCopy
  ClearErrors
  ${If} $LegacyRegRoot == "HKLM"
    ExecWait '"$LegacyUninstaller" /S /allusers _?=$LegacyInstallDir' $0
  ${Else}
    ExecWait '"$LegacyUninstaller" /S /currentuser _?=$LegacyInstallDir' $0
  ${EndIf}
  IfErrors failed
  StrCmp $0 0 0 failed
  Delete "$LegacyUninstaller"
  IfFileExists "$LegacyUninstaller" failed
  Return
  failed:
    Abort "旧版 LitBoard 卸载失败，请检查目录权限后重试。"
FunctionEnd

; 仅在确认存在 Electron 安装痕迹后调用。
Function CleanElectron
  StrCpy $1 "$LegacyInstallDir"
  Call CheckLegacyTree
  ClearErrors
  RMDir /r "$LegacyInstallDir\resources"
  RMDir /r "$LegacyInstallDir\locales"
  RMDir /r "$LegacyInstallDir\swiftshader"
  Delete "$LegacyInstallDir\LitBoard.exe"
  Delete "$LegacyInstallDir\chrome_100_percent.pak"
  Delete "$LegacyInstallDir\chrome_200_percent.pak"
  Delete "$LegacyInstallDir\resources.pak"
  Delete "$LegacyInstallDir\icudtl.dat"
  Delete "$LegacyInstallDir\v8_context_snapshot.bin"
  Delete "$LegacyInstallDir\snapshot_blob.bin"
  Delete "$LegacyInstallDir\ffmpeg.dll"
  Delete "$LegacyInstallDir\d3dcompiler_47.dll"
  Delete "$LegacyInstallDir\dxcompiler.dll"
  Delete "$LegacyInstallDir\dxil.dll"
  Delete "$LegacyInstallDir\libEGL.dll"
  Delete "$LegacyInstallDir\libGLESv2.dll"
  Delete "$LegacyInstallDir\vk_swiftshader.dll"
  Delete "$LegacyInstallDir\vk_swiftshader_icd.json"
  Delete "$LegacyInstallDir\vulkan-1.dll"
  Delete "$LegacyInstallDir\LICENSE.electron.txt"
  Delete "$LegacyInstallDir\LICENSES.chromium.html"
  Delete "$LegacyInstallDir\${LEGACY_EXE}"
  Delete "$LegacyInstallDir\debug.log"
  IfErrors 0 +2
  Abort "旧版文件清理失败。"
FunctionEnd

; 检查遗留注册项，避免重复显示。
!macro RemoveRegistration view
  SetRegView ${view}
  DeleteRegKey HKCU "${LEGACY_KEY}"
  ReadRegStr $0 HKCU "${LEGACY_KEY}" "UninstallString"
  StrCmp $0 "" 0 failed
  ReadRegStr $0 HKLM "${LEGACY_KEY}" "UninstallString"
  StrCmp $0 "" 0 failed
!macroend

; 只有完整的旧版标志才允许清理未注册的残留。
Function CleanOrphan
  IfFileExists "$INSTDIR\resources\app.asar" 0 done
  IfFileExists "$INSTDIR\LitBoard.exe" 0 done
  IfFileExists "$INSTDIR\${LEGACY_EXE}" clean
  IfFileExists "$INSTDIR\resources.pak" 0 done
  IfFileExists "$INSTDIR\ffmpeg.dll" 0 done
  clean:
    StrCpy $LegacyInstallDir "$INSTDIR"
    Call CleanElectron
  done:
FunctionEnd

; 仅执行注册的卸载器，换目录时也清理原目录。
Function UpgradeElectron
  StrCmp $LegacyUninstaller "" target
  IfFileExists "$LegacyUninstaller" run
  StrCmp $LegacyRegRoot "HKLM" failed
  Goto target
  run:
  Call RunLegacyUninstaller
  IfFileExists "$LegacyInstallDir\*.*" 0 target
  Call CleanElectron
  target:
    Call CleanOrphan
    StrCmp $LegacyRegRoot "" done
    !insertmacro RemoveRegistration 64
    !insertmacro RemoveRegistration 32
    ClearErrors
    Return
  failed:
    Abort "旧版注册项仍被占用，请手动卸载后重试。"
  done:
FunctionEnd

; LitBoard 纯 Rust 单文件 Windows NSIS 安装脚本（内置 --mcp 与 PDFium，卸载严格保留用户数据）
Unicode True
SetCompressor /SOLID lzma
!include "MUI2.nsh"
!include "FileFunc.nsh"
!include "StrFunc.nsh"

!ifndef APP_VERSION
  !define APP_VERSION "2.0.3"
!endif
!ifndef OUT_FILE
  !define OUT_FILE "..\..\dist\LitBoard-Setup-${APP_VERSION}-x64.exe"
!endif
!define RUST_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\LitBoard"

Name "LitBoard"
OutFile "${OUT_FILE}"
; 留空以区分 NSIS 已解析的 /D= 与未指定目录。
InstallDir ""
RequestExecutionLevel user

!define MUI_ICON "..\..\build\icon.ico"
!define MUI_UNICON "..\..\build\icon.ico"
!define MUI_ABORTWARNING
!define MUI_FINISHPAGE_RUN "$INSTDIR\LitBoard.exe"
!define MUI_FINISHPAGE_RUN_TEXT "立即启动 LitBoard"

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "SimpChinese"
!insertmacro MUI_LANGUAGE "English"

; 防止把数据目录或包含数据目录的上级目录交给旧卸载器。
!macro ExcludeTree path
  System::Call 'shlwapi::PathIsPrefixW(w "${path}", w r0)i.r1'
  StrCmp $1 0 0 invalid
  System::Call 'shlwapi::PathIsPrefixW(w r0, w "${path}")i.r1'
  StrCmp $1 0 0 invalid
!macroend

; $0 输入目录，输出规范路径或空串，安装与卸载共用。
!macro DirectoryGuards prefix
Function ${prefix}ValidateDir
  StrCpy $1 $0 2 1
  StrCmp $1 ":\" 0 invalid
  System::Call 'shlwapi::PathGetDriveNumberW(w r0)i.r1'
  StrCmp $1 -1 invalid
  System::Call 'kernel32::GetFullPathNameW(w r0, i ${NSIS_MAX_STRLEN}, w .r2, i 0)i.r1'
  IntCmp $1 0 invalid invalid
  IntCmp $1 ${NSIS_MAX_STRLEN} invalid +1 invalid
  StrCpy $0 "$2"
  StrCpy $1 $0 1 -1
  StrCmp $1 "\" 0 +2
  StrCpy $0 $0 -1
  StrLen $1 $0
  IntCmp $1 214 invalid +1 invalid
  StrCpy $1 $0 "" 3
  StrCmp $1 "" invalid
  Call ${prefix}CheckSystemPaths
  StrCmp $0 "" invalid
  StrCpy $1 $0
  loop:
    Call ${prefix}CheckComponent
    StrCmp $2 0 invalid
    ${GetParent} "$1" $1
    StrLen $2 $1
    IntCmp $2 3 done done loop
  invalid:
    StrCpy $0 ""
  done:
FunctionEnd

; 禁止系统目录和数据目录及其祖先。
Function ${prefix}CheckSystemPaths
  StrCmp $0 "$PROGRAMFILES" invalid
  StrCmp $0 "$PROGRAMFILES64" invalid
  StrCmp $0 "$COMMONFILES" invalid
  StrCmp $0 "$COMMONFILES64" invalid
  StrCmp $0 "$PROFILE\AppData" invalid
  StrCmp $0 "$LOCALAPPDATA" invalid
  StrCmp $0 "$LOCALAPPDATA\Programs" invalid
  StrCmp $0 "$DESKTOP" invalid
  System::Call 'shlwapi::PathIsPrefixW(w r0, w "$PROFILE")i.r1'
  StrCmp $1 0 0 invalid
  !insertmacro ExcludeTree "$WINDIR"
  !insertmacro ExcludeTree "$APPDATA"
  !insertmacro ExcludeTree "$LOCALAPPDATA\LitBoardRust"
  !insertmacro ExcludeTree "$DOCUMENTS"
  StrCmp $0 "$TEMP" invalid
  StrCmp $0 "$SMPROGRAMS" invalid
  Return
  invalid:
    StrCpy $0 ""
FunctionEnd

; 避免通过目录链接跨界写入或删除文献库。
Function ${prefix}CheckComponent
  ${GetFileName} "$1" $2
  StrCmp $2 "LitBoardSavePath" blocked
  System::Call 'kernel32::GetFileAttributesW(w r1)i.r2 ?e'
  Pop $5
  ${If} $2 == -1
    StrCmp $5 2 absent
    StrCmp $5 3 absent blocked
  ${EndIf}
  IntOp $2 $2 & 0x410
  StrCmp $2 16 0 blocked
  System::Call 'kernel32::GetLongPathNameW(w r1, w .r2, i ${NSIS_MAX_STRLEN})i.r5'
  StrCmp $1 $2 0 blocked
  IfFileExists "$1\litboard.sqlite*" blocked
  IfFileExists "$1\research.sqlite*" blocked
  IfFileExists "$1\papers.json*" blocked
  IfFileExists "$1\data-paths.json*" blocked
  IfFileExists "$1\library.v1.json*" blocked
  absent:
    StrCpy $2 1
    Return
  blocked:
    StrCpy $2 0
FunctionEnd

; 递归拒绝链接、不可读目录和嵌套文献库。
Function ${prefix}CheckLegacyTree
  Call ${prefix}CheckComponent
  StrCmp $2 0 blocked
  StrLen $2 $1
  IntCmp $2 248 blocked +1 blocked
  ClearErrors
  FindFirst $3 $4 "$1\*"
  IfErrors blocked
  loop:
    StrCmp $4 "" done
    StrCmp $4 "." next
    StrCmp $4 ".." next
    System::Call 'kernel32::GetFileAttributesW(w "$1\$4")i.r2'
    IntOp $2 $2 & 0x410
    StrCmp $2 0 next
    StrCmp $2 16 0 blocked
    Push $1
    Push $3
    StrCpy $1 "$1\$4"
    Call ${prefix}CheckLegacyTree
    Pop $3
    Pop $1
  next:
    FindNext $3 $4
    Goto loop
  blocked:
    Abort "目录中存在文献库、链接或不可读文件，已停止。"
  done:
    FindClose $3
FunctionEnd

; 校验安装或卸载目标及现有子树。
Function ${prefix}CheckDestination
  StrCpy $0 "$INSTDIR"
  Call ${prefix}ValidateDir
  StrCmp $0 "" blocked
  StrCpy $INSTDIR "$0"
  StrCpy $1 "$INSTDIR"
  System::Call 'kernel32::GetFileAttributesW(w r1)i.r2'
  StrCmp $2 -1 +2
  Call ${prefix}CheckLegacyTree
  ClearErrors
  Return
  blocked:
    MessageBox MB_OK|MB_ICONSTOP "无法安全使用此目录，请选择独立的 LitBoard 程序目录。" /SD IDOK
    Abort
FunctionEnd
!macroend
!insertmacro DirectoryGuards ""
!insertmacro DirectoryGuards "un."
!include "legacy-upgrade.nsh"

Section "LitBoard Core" SecCore
  Call CheckDestination
  Call CloseLitBoard
  Call UpgradeElectron
  Call CheckDestination
  SetOutPath "$INSTDIR"
  ; 覆盖安装时清理旧版遗留的拆分二进制，仅保留单文件 LitBoard.exe
  Delete "$INSTDIR\litboard-app.exe"
  Delete "$INSTDIR\litboard-mcp.exe"
  File /oname=LitBoard.exe "..\..\rust\target\release\litboard-app.exe"
  File "..\..\build\icon.ico"
  File "..\..\LICENSE"
  File "..\..\docs\THIRD-PARTY.md"
  SetOutPath "$INSTDIR\extension"
  File /r /x ".git*" /x "node_modules" /x "*.map" /x "*.test.js" "..\..\extension\*"
  SetOutPath "$INSTDIR"
  ClearErrors
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  IfErrors 0 +2
  Abort "无法写入卸载程序。"

  ; 注册 litboard:// 深链协议
  WriteRegStr HKCU "Software\Classes\litboard" "" "URL:LitBoard Protocol"
  WriteRegStr HKCU "Software\Classes\litboard" "URL Protocol" ""
  WriteRegStr HKCU "Software\Classes\litboard\DefaultIcon" "" "$INSTDIR\icon.ico,0"
  WriteRegStr HKCU "Software\Classes\litboard\shell\open\command" "" '"$INSTDIR\LitBoard.exe" "%1"'

  ; 写入控制面板卸载信息（不触碰 %APPDATA%\litboard 与用户文献库）
  WriteRegStr HKCU "${RUST_KEY}" "DisplayName" "LitBoard"
  WriteRegStr HKCU "${RUST_KEY}" "DisplayVersion" "${APP_VERSION}"
  WriteRegStr HKCU "${RUST_KEY}" "Publisher" "LitBoard"
  WriteRegStr HKCU "${RUST_KEY}" "DisplayIcon" "$INSTDIR\icon.ico"
  WriteRegStr HKCU "${RUST_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${RUST_KEY}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegDWORD HKCU "${RUST_KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${RUST_KEY}" "NoRepair" 1

  CreateShortcut "$SMPROGRAMS\LitBoard.lnk" "$INSTDIR\LitBoard.exe" "" "$INSTDIR\icon.ico" 0
  CreateShortcut "$DESKTOP\LitBoard.lnk" "$INSTDIR\LitBoard.exe" "" "$INSTDIR\icon.ico" 0
SectionEnd

Section "Uninstall"
  Call un.CheckDestination
  Call un.CloseLitBoard
  Delete "$INSTDIR\LitBoard.exe"
  IfFileExists "$INSTDIR\LitBoard.exe" 0 +2
  Abort "无法删除 LitBoard，请退出程序后重试。"
  ; 仅清理程序目录、快捷方式与协议注册，严禁删除 %APPDATA%\litboard 与 %LOCALAPPDATA%\LitBoardRust 中的用户数据
  Delete "$SMPROGRAMS\LitBoard.lnk"
  Delete "$DESKTOP\LitBoard.lnk"
  Delete "$INSTDIR\litboard-app.exe"
  Delete "$INSTDIR\litboard-mcp.exe"
  Delete "$INSTDIR\icon.ico"
  Delete "$INSTDIR\LICENSE"
  Delete "$INSTDIR\THIRD-PARTY.md"
  Delete "$INSTDIR\Uninstall.exe"
  Delete "$INSTDIR\extension\background.js"
  Delete "$INSTDIR\extension\content.js"
  Delete "$INSTDIR\extension\icons\icon-128.png"
  Delete "$INSTDIR\extension\icons\icon-16.png"
  Delete "$INSTDIR\extension\icons\icon-48.png"
  Delete "$INSTDIR\extension\js\translators.js"
  Delete "$INSTDIR\extension\manifest.json"
  Delete "$INSTDIR\extension\options.html"
  Delete "$INSTDIR\extension\options.js"
  Delete "$INSTDIR\extension\popup.html"
  Delete "$INSTDIR\extension\popup.js"
  RMDir "$INSTDIR\extension\icons"
  RMDir "$INSTDIR\extension\js"
  RMDir "$INSTDIR\extension"
  RMDir "$INSTDIR"
  DeleteRegKey HKCU "Software\Classes\litboard"
  DeleteRegKey HKCU "${RUST_KEY}"
SectionEnd

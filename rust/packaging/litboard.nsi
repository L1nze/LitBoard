; LitBoard 纯 Rust 单文件 Windows NSIS 安装脚本（内置 --mcp 与 PDFium，卸载严格保留用户数据）
Unicode True
SetCompressor /SOLID lzma
!include "MUI2.nsh"

Name "LitBoard"
OutFile "..\..\dist\LitBoard-Rust-Setup.exe"
InstallDir "$LOCALAPPDATA\Programs\LitBoard"
InstallDirRegKey HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\LitBoard" "InstallLocation"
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

Section "LitBoard Core" SecCore
  SetOutPath "$INSTDIR"
  ; 覆盖安装时清理旧版遗留的拆分二进制，仅保留单文件 LitBoard.exe
  Delete "$INSTDIR\litboard-app.exe"
  Delete "$INSTDIR\litboard-mcp.exe"
  File /oname=LitBoard.exe "..\..\rust\target\release\litboard-app.exe"
  File "..\..\build\icon.ico"
  File "..\..\LICENSE"
  File "..\..\docs\THIRD-PARTY.md"
  WriteUninstaller "$INSTDIR\Uninstall.exe"

  ; 注册 litboard:// 深链协议
  WriteRegStr HKCU "Software\Classes\litboard" "" "URL:LitBoard Protocol"
  WriteRegStr HKCU "Software\Classes\litboard" "URL Protocol" ""
  WriteRegStr HKCU "Software\Classes\litboard\DefaultIcon" "" "$INSTDIR\icon.ico,0"
  WriteRegStr HKCU "Software\Classes\litboard\shell\open\command" "" '"$INSTDIR\LitBoard.exe" "%1"'

  ; 写入控制面板卸载信息（不触碰 %APPDATA%\litboard 与用户文献库）
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\LitBoard" "DisplayName" "LitBoard"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\LitBoard" "DisplayIcon" "$INSTDIR\icon.ico"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\LitBoard" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\LitBoard" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegDWORD HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\LitBoard" "NoModify" 1
  WriteRegDWORD HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\LitBoard" "NoRepair" 1

  CreateShortcut "$SMPROGRAMS\LitBoard.lnk" "$INSTDIR\LitBoard.exe" "" "$INSTDIR\icon.ico" 0
  CreateShortcut "$DESKTOP\LitBoard.lnk" "$INSTDIR\LitBoard.exe" "" "$INSTDIR\icon.ico" 0
SectionEnd

Section "Uninstall"
  ; 仅清理程序目录、快捷方式与协议注册，严禁删除 %APPDATA%\litboard 与 %LOCALAPPDATA%\LitBoardRust 中的用户数据
  Delete "$SMPROGRAMS\LitBoard.lnk"
  Delete "$DESKTOP\LitBoard.lnk"
  Delete "$INSTDIR\LitBoard.exe"
  Delete "$INSTDIR\litboard-app.exe"
  Delete "$INSTDIR\litboard-mcp.exe"
  Delete "$INSTDIR\icon.ico"
  Delete "$INSTDIR\LICENSE"
  Delete "$INSTDIR\THIRD-PARTY.md"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"
  DeleteRegKey HKCU "Software\Classes\litboard"
  DeleteRegKey HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\LitBoard"
SectionEnd

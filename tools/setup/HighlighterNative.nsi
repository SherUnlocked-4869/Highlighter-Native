Unicode true
ManifestDPIAware true
RequestExecutionLevel user
SetCompressor /SOLID lzma
SetCompressorDictSize 16
CRCCheck force
AllowSkipFiles off
!include "MUI2.nsh"
!include "x64.nsh"
!include "LogicLib.nsh"

!define PRODUCT "Highlighter Native"
!define ROOT "$LOCALAPPDATA\Programs\Highlighter Native"
!define UNKEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\Highlighter.Native.StageA.x64"
!define ICONFILE "${PAYLOAD}\Highlighter-Native.ico"
Name "${PRODUCT}"
OutFile "${DESTINATION}"
InstallDir "${ROOT}"
BrandingText "Highlighter Native    /    Windows 11 x64"
VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "${PRODUCT}"
VIAddVersionKey "FileDescription" "Highlighter Native · Windows 11 x64 安装程序"
VIAddVersionKey "CompanyName" "Highlighter Native"
VIAddVersionKey "LegalCopyright" "Highlighter Native contributors"
VIAddVersionKey "FileVersion" "${VERSION}.0"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "OriginalFilename" "Highlighter-Native-Setup-${VERSION}-x64.exe"

!define MUI_ICON "${ICONFILE}"
!define MUI_UNICON "${ICONFILE}"
!define MUI_ABORTWARNING
!define MUI_WELCOMEPAGE_TITLE "安装 Highlighter Native"
!define MUI_WELCOMEPAGE_TEXT "截图贴图、划词与剪贴板 · 阶段 A 试用版$\r$\n$\r$\n安装到当前账户的独立目录$\r$\n${ROOT}$\r$\n$\r$\n不会替换原版 Highlighter 或导入旧数据。快捷键、剪贴板记录和开机启动默认关闭。$\r$\n$\r$\n使用工具需要扩展副屏。更新前请先保存内容，并从托盘退出已运行的 Native 版本。"
!insertmacro MUI_PAGE_WELCOME
!define MUI_COMPONENTSPAGE_SMALLDESC
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_TITLE "Highlighter Native 已安装"
!define MUI_FINISHPAGE_TEXT "启动后，工具菜单会显示在副屏。以后可右键点击托盘里的蓝底黄笔图标，或从开始菜单再次打开。$\r$\n$\r$\n如需快捷键，请在菜单中逐项启用。"
!define MUI_FINISHPAGE_RUN "$INSTDIR\highlighter-host.exe"
!define MUI_FINISHPAGE_RUN_PARAMETERS "--show-tools"
!define MUI_FINISHPAGE_RUN_TEXT "启动并显示工具菜单"
!define MUI_FINISHPAGE_SHOWREADME "$INSTDIR\使用说明.txt"
!define MUI_FINISHPAGE_SHOWREADME_NOTCHECKED
!define MUI_FINISHPAGE_SHOWREADME_TEXT "查看使用说明"
!insertmacro MUI_PAGE_FINISH
!define MUI_UNCONFIRMPAGE_TEXT_TOP "将移除 Highlighter Native 程序和快捷方式。已保存的 Screenshots 图片和其他个人文件将保留。请先从托盘退出 Highlighter Native。"
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_UNPAGE_FINISH
!insertmacro MUI_LANGUAGE "SimpChinese"

Var Stage
Var Previous
Var HostLock

!macro fail MESSAGE
  MessageBox MB_OK|MB_ICONSTOP "${MESSAGE}" /SD IDOK
  SetErrorLevel 2
  Abort
!macroend

; Use the same named object as the real tray host. Never terminate a user's
; process or replace a running session's binaries from under it.
!macro reserve_host
  System::Call 'kernel32::CreateMutexW(p 0, i 0, w "Local\Highlighter.Native.A.Host") p .r0 ?e'
  Pop $1
  StrCpy $HostLock $0
  ${If} $0 == 0
  ${OrIf} $1 == 183
    !insertmacro fail "请先保存需要的内容，并从托盘退出 Highlighter Native 或关闭其他安装程序。"
  ${EndIf}
!macroend

!macro check_path PATH
  System::Call 'kernel32::GetFileAttributesW(w "${PATH}") i .r0'
  ${If} $0 != -1
    IntOp $0 $0 & 0x400
    ${If} $0 != 0
      !insertmacro fail "检测到重解析目录，已停止以保护其他位置的文件。"
    ${EndIf}
  ${EndIf}
!macroend

!macro current_user
  SetShellVarContext current
  SetRegView 64
  ${If} $LOCALAPPDATA == ""
    !insertmacro fail "找不到当前用户的本地应用目录。"
  ${EndIf}
  !insertmacro check_path "$LOCALAPPDATA\Programs"
  !insertmacro check_path "${ROOT}"
  ReadRegStr $Previous HKCU "${UNKEY}" "InstallLocation"
!macroend

Function .onInit
  ${IfNot} ${IsNativeAMD64}
    !insertmacro fail "此版本需要 Windows 11 x64。"
  ${EndIf}
  SetRegView 64
  ReadRegStr $0 HKLM "SOFTWARE\Microsoft\Windows NT\CurrentVersion" "CurrentBuildNumber"
  ReadRegStr $1 HKLM "SOFTWARE\Microsoft\Windows NT\CurrentVersion" "InstallationType"
  ${If} $0 < 22000
  ${OrIf} $1 != "Client"
    !insertmacro fail "此版本需要 Windows 11 x64。"
  ${EndIf}
  ; This Unicode NSIS stub is 32-bit. Sysnative deliberately checks the
  ; native x64 runtime, never the redirected x86 copy.
  IfFileExists "$WINDIR\Sysnative\vcruntime140.dll" runtime_ok
    !insertmacro fail "缺少 Microsoft Visual C++ v14 x64 运行库，请安装该运行库后再继续。"
  runtime_ok:
  StrCpy $INSTDIR "${ROOT}"
  !insertmacro current_user
  ${If} $Previous != ""
  ${AndIf} $Previous != $INSTDIR
    !insertmacro fail "现有安装目录与此版本不一致，请先卸载旧版 Highlighter Native。"
  ${EndIf}
FunctionEnd

Function un.onInit
  !insertmacro current_user
  ${If} $INSTDIR != "${ROOT}"
  ${OrIf} $Previous != $INSTDIR
    !insertmacro fail "未确认当前用户的 Highlighter Native 安装目录，已取消卸载。"
  ${EndIf}
FunctionEnd

; Enumerate every owned file explicitly. Never delete the installation tree.
!macro files OP
  !insertmacro ${OP} "highlighter-host.exe"
  !insertmacro ${OP} "highlighter-native.exe"
  !insertmacro ${OP} "selection-toolbar.exe"
  !insertmacro ${OP} "Highlighter-Native.ico"
  !insertmacro ${OP} "使用说明.txt"
  !insertmacro ${OP} "THIRD-PARTY-NOTICES.txt"
  !insertmacro ${OP} "LICENSE-GPUI"
  !insertmacro ${OP} "Uninstall.exe"
!macroend

!macro guard FILE
  IfFileExists "$INSTDIR\${FILE}" 0 +2
    Goto conflict
!macroend
!macro extract FILE
  !if "${FILE}" != "Uninstall.exe"
    File "${PAYLOAD}\${FILE}"
  !endif
!macroend
!macro verify_stage FILE
  IfFileExists "$Stage\${FILE}" 0 incomplete
!macroend
!macro remove_stage FILE
  Delete "$Stage\${FILE}"
!macroend
!macro swap FILE
  IfFileExists "$INSTDIR\${FILE}" 0 +3
    Rename "$INSTDIR\${FILE}" "$Stage\${FILE}.old"
    IfErrors rollback
  Rename "$Stage\${FILE}" "$INSTDIR\${FILE}"
  IfErrors rollback
!macroend
!macro restore FILE
  IfFileExists "$Stage\${FILE}" +2 0
    Delete "$INSTDIR\${FILE}"
  IfFileExists "$Stage\${FILE}.old" 0 +2
    Rename "$Stage\${FILE}.old" "$INSTDIR\${FILE}"
  Delete "$Stage\${FILE}"
!macroend
!macro discard FILE
  Delete "$Stage\${FILE}.old"
!macroend
!macro uninstall FILE
  !if "${FILE}" != "Uninstall.exe"
    Delete "$INSTDIR\${FILE}"
  !endif
!macroend

Section "Highlighter Native · 截图、划词和剪贴板" Main
  SectionIn RO
  StrCpy $INSTDIR "${ROOT}"
  !insertmacro current_user
  !insertmacro reserve_host
  ${If} $Previous == ""
    !insertmacro files guard
    IfFileExists "$SMPROGRAMS\Highlighter Native\Highlighter Native.lnk" conflict
    IfFileExists "$SMPROGRAMS\Highlighter Native\使用说明.lnk" conflict
  ${ElseIf} $Previous != $INSTDIR
    Goto conflict
  ${EndIf}
  ClearErrors
  CreateDirectory "$INSTDIR"
  IfErrors cannot_stage
  GetTempFileName $Stage "$INSTDIR"
  IfErrors cannot_stage
  Delete "$Stage"
  CreateDirectory "$Stage"
  SetOutPath "$Stage"
  IfErrors cannot_stage
  !insertmacro files extract
  WriteUninstaller "$Stage\Uninstall.exe"
  IfErrors incomplete
  !insertmacro files verify_stage
  SetOutPath "$INSTDIR"
  ClearErrors
  !insertmacro files swap

  ClearErrors
  WriteRegStr HKCU "${UNKEY}" "DisplayName" "${PRODUCT}"
  WriteRegStr HKCU "${UNKEY}" "Publisher" "Highlighter Native"
  WriteRegStr HKCU "${UNKEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNKEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNKEY}" "DisplayIcon" "$INSTDIR\Highlighter-Native.ico"
  WriteRegStr HKCU "${UNKEY}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegStr HKCU "${UNKEY}" "QuietUninstallString" '"$INSTDIR\Uninstall.exe" /S'
  WriteRegDWORD HKCU "${UNKEY}" "EstimatedSize" ${SIZE_KB}
  WriteRegDWORD HKCU "${UNKEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNKEY}" "NoRepair" 1
  IfErrors registration_failed
  CreateDirectory "$SMPROGRAMS\Highlighter Native"
  CreateShortcut "$SMPROGRAMS\Highlighter Native\Highlighter Native.lnk" "$INSTDIR\highlighter-host.exe" "--show-tools" "$INSTDIR\Highlighter-Native.ico"
  CreateShortcut "$SMPROGRAMS\Highlighter Native\使用说明.lnk" "$INSTDIR\使用说明.txt"
  IfErrors shortcuts_failed
  !insertmacro files discard
  RMDir "$Stage"
  Goto done

  conflict:
    !insertmacro fail "目标目录已有无法确认来源的文件，未覆盖。"
  cannot_stage:
    !insertmacro fail "无法创建安装临时目录，请检查可用空间与写入权限。"
  incomplete:
    SetOutPath "$INSTDIR"
    !insertmacro files remove_stage
    RMDir "$Stage"
    !insertmacro fail "安装文件未完整写入，现有程序未替换。"
  shortcuts_failed:
    ${If} $Previous == ""
      Delete "$SMPROGRAMS\Highlighter Native\Highlighter Native.lnk"
      Delete "$SMPROGRAMS\Highlighter Native\使用说明.lnk"
      RMDir "$SMPROGRAMS\Highlighter Native"
    ${EndIf}
  registration_failed:
    ${If} $Previous == ""
      DeleteRegKey HKCU "${UNKEY}"
    ${EndIf}
  rollback:
    !insertmacro files restore
    RMDir "$Stage"
    !insertmacro fail "未能完成安装。请先退出 Native 版本，再检查安装目录与写入权限。"
  done:
SectionEnd

Section /o "在桌面创建快捷方式" Desktop
  IfFileExists "$DESKTOP\Highlighter Native.lnk" desktop_done
  ClearErrors
  SetOutPath "$INSTDIR"
  CreateShortcut "$DESKTOP\Highlighter Native.lnk" "$INSTDIR\highlighter-host.exe" "--show-tools" "$INSTDIR\Highlighter-Native.ico"
  IfErrors desktop_failed
  WriteRegDWORD HKCU "${UNKEY}" "DesktopShortcut" 1
  IfErrors 0 desktop_done
    Delete "$DESKTOP\Highlighter Native.lnk"
  desktop_failed:
    MessageBox MB_OK|MB_ICONEXCLAMATION "桌面快捷方式未创建，仍可从开始菜单启动。" /SD IDOK
  desktop_done:
SectionEnd

Section -Finish
  StrCpy $0 $HostLock
  System::Call 'kernel32::CloseHandle(p r0)'
  StrCpy $HostLock 0
SectionEnd

!insertmacro MUI_FUNCTION_DESCRIPTION_BEGIN
  !insertmacro MUI_DESCRIPTION_TEXT ${Main} "当前账户安装，含开始菜单入口、使用说明和卸载程序。"
  !insertmacro MUI_DESCRIPTION_TEXT ${Desktop} "从桌面直接打开工具菜单。"
!insertmacro MUI_FUNCTION_DESCRIPTION_END

Section "Uninstall"
  !insertmacro current_user
  ${If} $INSTDIR != "${ROOT}"
  ${OrIf} $Previous != $INSTDIR
    !insertmacro fail "安装目录已改变，未删除文件。"
  ${EndIf}
  !insertmacro reserve_host
  SetOutPath "$LOCALAPPDATA"
  ClearErrors
  !insertmacro files uninstall
  IfErrors uninstall_failed
  Delete "$INSTDIR\Uninstall.exe"
  IfErrors uninstall_failed
  Delete "$SMPROGRAMS\Highlighter Native\Highlighter Native.lnk"
  Delete "$SMPROGRAMS\Highlighter Native\使用说明.lnk"
  RMDir "$SMPROGRAMS\Highlighter Native"
  ReadRegDWORD $0 HKCU "${UNKEY}" "DesktopShortcut"
  ${If} $0 == 1
    Delete "$DESKTOP\Highlighter Native.lnk"
  ${EndIf}
  DeleteRegKey HKCU "${UNKEY}"
  RMDir "$INSTDIR"
  Goto uninstall_done
  uninstall_failed:
    !insertmacro fail "部分程序文件无法移除，请关闭程序后再试。"
  uninstall_done:
SectionEnd

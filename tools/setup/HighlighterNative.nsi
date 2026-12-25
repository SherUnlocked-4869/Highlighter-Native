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
InstallDirRegKey HKCU "${UNKEY}" "InstallLocation"
BrandingText "Highlighter Native    /    Windows 11 x64"
!ifdef HAVE_FFMPEG
  !include "${FFMPEG_INCLUDE}"
!endif
VIProductVersion "${VERSION}.${REVISION}"
VIAddVersionKey "ProductName" "${PRODUCT}"
VIAddVersionKey "FileDescription" "Highlighter Native · Windows 11 x64 安装程序"
VIAddVersionKey "CompanyName" "Highlighter Native"
VIAddVersionKey "LegalCopyright" "Highlighter Native contributors"
VIAddVersionKey "FileVersion" "${VERSION}.${REVISION}"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "Comments" "${BUILD_STAMP}"
VIAddVersionKey "OriginalFilename" "Highlighter-Native-Setup-${VERSION}-x64.exe"

!define MUI_ICON "${ICONFILE}"
!define MUI_UNICON "${ICONFILE}"
!define MUI_ABORTWARNING
!define MUI_WELCOMEPAGE_TITLE "安装 Highlighter Native"
!define MUI_WELCOMEPAGE_TEXT "截图贴图、划词与剪贴板 · v${VERSION}$\r$\n$\r$\n仅为当前账户安装。下一步可选择快捷方式，再指定安装位置。$\r$\n$\r$\n不会替换原版 Highlighter 或导入旧数据。快捷键、剪贴板记录和开机启动默认关闭。$\r$\n$\r$\n点击「安装」后会自动退出已安装的 Native，关闭贴图和编辑窗口。请先保存工作。"
!insertmacro MUI_PAGE_WELCOME
!define MUI_COMPONENTSPAGE_SMALLDESC
!insertmacro MUI_PAGE_COMPONENTS
!define MUI_DIRECTORYPAGE_TEXT_TOP "输入完整路径或点击「浏览」，选择可写入的独立文件夹。更换位置时，Screenshots 中的旧截图仍保留在原处。$\r$\n$\r$\n请先保存工作。点击「安装」会退出已安装的 Native，关闭贴图和编辑窗口。"
!define MUI_DIRECTORYPAGE_TEXT_DESTINATION "安装到"
!define MUI_PAGE_CUSTOMFUNCTION_LEAVE DirectoryLeave
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_TITLE "Highlighter Native 已安装"
!define MUI_FINISHPAGE_TEXT "启动后进入 Highlighter 首页。单击托盘图标截图，双击打开主界面，右键打开菜单。$\r$\n$\r$\n可在首页或托盘菜单中启用快捷键。"
!define MUI_FINISHPAGE_RUN "$INSTDIR\highlighter-host.exe"
!define MUI_FINISHPAGE_RUN_TEXT "启动 Highlighter Native"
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
Var ApprovedFrom
Var ApprovedTo
Var HasDesktop
Var HadOcr
Var HadBattery
Var HadFfmpeg
Var OldVersion
Var OldSize

!macro fail MESSAGE
  MessageBox MB_OK|MB_ICONSTOP "${MESSAGE}" /SD IDOK
  SetErrorLevel 2
  Abort
!macroend

!include "Directory.nsh"
!insertmacro directory_functions ""
!insertmacro directory_functions "un."
!define HL_HOST_MUTEX "Local\Highlighter.Native.A.Host"
!define HL_HOST_CLASS "Highlighter.Native.StageA.Host"
!define HL_RECORD_CLASS "Highlighter.Native.RecordingControls"
!define HL_HOST_FILE "highlighter-host.exe"
!define HL_UI_FILE "highlighter-native.exe"
!include "HostExit.nsh"

!macro current_user
  SetShellVarContext current
  SetRegView 64
  ${If} $LOCALAPPDATA == ""
    !insertmacro fail "找不到当前用户的本地应用目录。"
  ${EndIf}
  ReadRegStr $Previous HKCU "${UNKEY}" "InstallLocation"
  ReadRegDWORD $HasDesktop HKCU "${UNKEY}" "DesktopShortcut"
  ReadRegDWORD $HadOcr HKCU "${UNKEY}" "OcrPayload"
  ReadRegDWORD $HadBattery HKCU "${UNKEY}" "BatteryPayload"
  ReadRegDWORD $HadFfmpeg HKCU "${UNKEY}" "FfmpegPayload"
  ${If} $Previous != ""
    ReadRegStr $0 HKCU "${UNKEY}" "DisplayName"
    ReadRegStr $1 HKCU "${UNKEY}" "UninstallString"
    StrCpy $2 '"$Previous\Uninstall.exe"'
    ${If} $0 != "${PRODUCT}"
    ${OrIf} $1 != $2
      !insertmacro fail "未能确认旧安装的卸载记录，未修改程序文件。"
    ${EndIf}
  ${EndIf}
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
  !insertmacro current_user
FunctionEnd

Function un.VerifyDirectory
  !insertmacro current_user
  StrCpy $Candidate $INSTDIR
  Call un.ValidateDirectory
  ${If} $Problem != ""
  ${OrIf} $Previous == ""
  ${OrIf} $Previous != $INSTDIR
    !insertmacro fail "未确认当前用户的 Highlighter Native 安装目录，已取消卸载。"
  ${EndIf}
FunctionEnd

Function un.onInit
  Call un.VerifyDirectory
FunctionEnd

; Enumerate every owned file explicitly. Never delete the installation tree.
!macro ocr_files ACTION
  !insertmacro ${ACTION} "highlighter-ocr.exe"
  !insertmacro ${ACTION} "hl-ocr-det.onnx"
  !insertmacro ${ACTION} "hl-ocr-cls.onnx"
  !insertmacro ${ACTION} "hl-ocr-rec.onnx"
  !insertmacro ${ACTION} "hl-onnxruntime.dll"
  !insertmacro ${ACTION} "hl-ort-LICENSE.txt"
  !insertmacro ${ACTION} "hl-ort-ThirdPartyNotices.txt"
!macroend

!macro battery_files ACTION
  !insertmacro ${ACTION} "highlighter-battery.exe"
  !insertmacro ${ACTION} "battery-source.zip"
!macroend

!macro files OP
  !insertmacro ${OP} "highlighter-host.exe"
  !insertmacro ${OP} "highlighter-native.exe"
  !insertmacro ${OP} "selection-toolbar.exe"
  !insertmacro ${OP} "Highlighter-Native.ico"
  !insertmacro ${OP} "使用说明.txt"
  !insertmacro ${OP} "THIRD-PARTY-NOTICES.txt"
  !insertmacro ${OP} "LICENSE-GPUI"
  !insertmacro ${OP} "LICENSE"
  !if "${OP}" == "retire"
    ${If} $HadBattery == 1
      !insertmacro battery_files ${OP}
    ${EndIf}
    ; A pre-OCR installation never owned these names at the old location.
    ${If} $HadOcr == 1
      !insertmacro ocr_files ${OP}
    ${EndIf}
    !ifdef HAVE_FFMPEG
      ${If} $HadFfmpeg == 1
        !insertmacro ffmpeg_files ${OP}
      ${EndIf}
    !endif
  !else
    !insertmacro battery_files ${OP}
    !insertmacro ocr_files ${OP}
    !ifdef HAVE_FFMPEG
      !insertmacro ffmpeg_files ${OP}
    !endif
  !endif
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
!macro retire FILE
  Delete "$Previous\${FILE}"
!macroend

Function CheckDestination
  StrCpy $0 $INSTDIR 1 -1
  ${If} $0 == "\"
    StrCpy $INSTDIR $INSTDIR -1
  ${EndIf}
  StrCpy $Candidate $INSTDIR
  Call ValidateDirectory
  StrCmp $Problem "" 0 checked
  ${If} $Previous != ""
    StrCpy $Candidate $Previous
    Call ValidateDirectory
    StrCmp $Problem "" 0 checked
    ${If} $Previous == $INSTDIR
      ${If} $HadBattery != 1
        !insertmacro battery_files guard
      ${EndIf}
      ${If} $HadOcr != 1
        !insertmacro ocr_files guard
      ${EndIf}
      !ifdef HAVE_FFMPEG
        ${If} $HadFfmpeg != 1
          !insertmacro ffmpeg_files guard
        ${EndIf}
      !endif
      Return
    ${EndIf}
    ; Never retire an unrecognized tree based solely on a registry path.
    StrCpy $Problem "无法确认旧目录中的程序文件，请检查原安装位置。"
    IfFileExists "$Previous\Uninstall.exe" 0 checked
    IfFileExists "$Previous\highlighter-host.exe" 0 checked
    IfFileExists "$Previous\Highlighter-Native.ico" 0 checked
  ${Else}
    IfFileExists "$SMPROGRAMS\Highlighter Native\Highlighter Native.lnk" conflict
    IfFileExists "$SMPROGRAMS\Highlighter Native\使用说明.lnk" conflict
  ${EndIf}
  !insertmacro files guard
  StrCpy $Problem ""
  Return
  conflict:
    StrCpy $Problem "所选目录或开始菜单已有同名文件。请另选独立文件夹或检查已有快捷方式。"
  checked:
FunctionEnd

Function DirectoryLeave
  Call CheckDestination
  ${If} $Problem != ""
    MessageBox MB_ICONEXCLAMATION|MB_OK "$Problem"
    Abort
  ${EndIf}
  ${If} $Previous != ""
  ${AndIf} $Previous != $INSTDIR
    MessageBox MB_YESNO|MB_ICONQUESTION|MB_DEFBUTTON2 "将程序从$\r$\n$Previous$\r$\n迁移至$\r$\n$INSTDIR$\r$\n$\r$\n新位置安装成功后移除旧程序文件。原有截图和个人文件留在旧目录。继续吗？" IDYES approved
    Abort
  ${EndIf}
  approved:
    StrCpy $ApprovedFrom $Previous
    StrCpy $ApprovedTo $INSTDIR
FunctionEnd

; Publish the location and its shortcuts together. Also used to put them
; back if registering the new location fails during a move.
!macro publish_location DIR
  SetOutPath "${DIR}"
  WriteRegStr HKCU "${UNKEY}" "InstallLocation" "${DIR}"
  WriteRegStr HKCU "${UNKEY}" "DisplayIcon" "${DIR}\Highlighter-Native.ico"
  WriteRegStr HKCU "${UNKEY}" "UninstallString" '"${DIR}\Uninstall.exe"'
  WriteRegStr HKCU "${UNKEY}" "QuietUninstallString" '"${DIR}\Uninstall.exe" /S'
  CreateDirectory "$SMPROGRAMS\Highlighter Native"
  CreateShortcut "$SMPROGRAMS\Highlighter Native\Highlighter Native.lnk" "${DIR}\highlighter-host.exe" "" "${DIR}\Highlighter-Native.ico"
  CreateShortcut "$SMPROGRAMS\Highlighter Native\使用说明.lnk" "${DIR}\使用说明.txt"
  ${If} $HasDesktop == 1
  ${AndIf} ${FileExists} "$DESKTOP\Highlighter Native.lnk"
    CreateShortcut "$DESKTOP\Highlighter Native.lnk" "${DIR}\highlighter-host.exe" "" "${DIR}\Highlighter-Native.ico"
  ${EndIf}
!macroend

Function VerifyInstall
  !insertmacro current_user
  Call CheckDestination
  ${If} $Problem != ""
    !insertmacro fail "$Problem"
  ${EndIf}
  ${If} $Previous != ""
    ${If} $Previous != $INSTDIR
      ${If} $Previous != $ApprovedFrom
      ${OrIf} $INSTDIR != $ApprovedTo
        !insertmacro fail "请重新打开向导并确认安装位置变更。"
      ${EndIf}
    ${EndIf}
    ReadRegStr $OldVersion HKCU "${UNKEY}" "DisplayVersion"
    ReadRegDWORD $OldSize HKCU "${UNKEY}" "EstimatedSize"
  ${EndIf}
FunctionEnd

Section "Highlighter Native · 截图、划词和剪贴板" Main
  SectionIn RO
  ; Interactive approval only. Revalidate after any wait for another installer.
  retry_host:
    Call VerifyInstall
    ${If} ${Silent}
      !insertmacro try_host_lock
    ${Else}
      Call TryReserveForInstall
    ${EndIf}
    ${If} $HostLock == 0
      MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "$Problem$\r$\n$\r$\n点击「重试」继续安装，或取消并保留现有版本。" /SD IDCANCEL IDRETRY retry_host
      SetErrorLevel 2
      Abort
    ${EndIf}
  Call VerifyInstall
  ClearErrors
  CreateDirectory "$INSTDIR"
  IfErrors cannot_stage
  StrCpy $Candidate $INSTDIR
  Call ValidateDirectory
  StrCmp $Problem "" 0 cannot_stage
  ClearErrors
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
  WriteRegDWORD HKCU "${UNKEY}" "EstimatedSize" ${SIZE_KB}
  WriteRegDWORD HKCU "${UNKEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNKEY}" "NoRepair" 1
  !insertmacro publish_location "$INSTDIR"
  IfErrors registration_failed
  ; Record ownership only after all files and shortcuts have been published.
  WriteRegDWORD HKCU "${UNKEY}" "OcrPayload" 1
  WriteRegDWORD HKCU "${UNKEY}" "BatteryPayload" 1
  IfErrors registration_failed
  !ifdef HAVE_FFMPEG
    WriteRegDWORD HKCU "${UNKEY}" "FfmpegPayload" 1
    IfErrors registration_failed
  !endif
  ${If} $Previous != ""
    ReadRegStr $0 HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "Highlighter Native"
    ${If} $0 == '"$Previous\highlighter-host.exe" --start-to-tray'
      WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "Highlighter Native" '"$INSTDIR\highlighter-host.exe" --start-to-tray'
    ${EndIf}
  ${EndIf}
  ; Only a 0.9.3 upgrade had an implicit Alt+F. Preserve explicit zero and
  ; user chords. A clean install or resetting preferences leaves it unbound.
  ${If} $Previous != ""
  ${AndIf} $OldVersion == "0.9.3"
    ClearErrors
    ReadRegDWORD $0 HKCU "Software\Highlighter-Native\Preferences" "Shortcut.58"
    ${If} ${Errors}
      WriteRegDWORD HKCU "Software\Highlighter-Native\Preferences" "Shortcut.58" 0x00460001
    ${EndIf}
    ClearErrors
  ${EndIf}
  !insertmacro files discard
  RMDir "$Stage"
  ${If} $Previous != ""
  ${AndIf} $Previous != $INSTDIR
    StrCpy $Candidate $Previous
    Call ValidateDirectory
    StrCmp $Problem "" 0 leftover
    ClearErrors
    !insertmacro files retire
    IfErrors leftover
    RMDir "$Previous"
  ${EndIf}
  Goto done

  leftover:
    MessageBox MB_ICONEXCLAMATION|MB_OK "新位置已安装。部分旧程序文件无法移除，仍在 $Previous。" /SD IDOK
    Goto done
  cannot_stage:
    !insertmacro fail "无法创建安装临时目录，请检查可用空间与写入权限。"
  incomplete:
    SetOutPath "$INSTDIR"
    !insertmacro files remove_stage
    RMDir "$Stage"
    !insertmacro fail "安装文件未完整写入，现有程序未替换。"
  registration_failed:
    ${If} $Previous == ""
      Delete "$SMPROGRAMS\Highlighter Native\Highlighter Native.lnk"
      Delete "$SMPROGRAMS\Highlighter Native\使用说明.lnk"
      RMDir "$SMPROGRAMS\Highlighter Native"
      DeleteRegKey HKCU "${UNKEY}"
    ${Else}
      WriteRegStr HKCU "${UNKEY}" "DisplayVersion" "$OldVersion"
      WriteRegDWORD HKCU "${UNKEY}" "EstimatedSize" $OldSize
      !insertmacro publish_location "$Previous"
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
  CreateShortcut "$DESKTOP\Highlighter Native.lnk" "$INSTDIR\highlighter-host.exe" "" "$INSTDIR\Highlighter-Native.ico"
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
  !insertmacro MUI_DESCRIPTION_TEXT ${Desktop} "从桌面打开主界面。"
!insertmacro MUI_FUNCTION_DESCRIPTION_END

Section "Uninstall"
  !insertmacro try_host_lock
  ${If} $HostLock == 0
    !insertmacro fail "请先保存需要的内容，并从托盘退出 Highlighter Native 或关闭其他安装程序。"
  ${EndIf}
  Call un.VerifyDirectory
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
  ReadRegStr $0 HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "Highlighter Native"
  ${If} $0 == '"$INSTDIR\highlighter-host.exe" --start-to-tray'
    DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "Highlighter Native"
  ${EndIf}
  DeleteRegKey HKCU "${UNKEY}"
  RMDir "$INSTDIR"
  Goto uninstall_done
  uninstall_failed:
    !insertmacro fail "部分程序文件无法移除，请关闭程序后再试。"
  uninstall_done:
SectionEnd

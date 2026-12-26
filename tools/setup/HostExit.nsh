; Hold the same named object as the production host through file replacement.
; Close handles to an existing object immediately, or our own probe keeps it alive.
!ifndef HL_EXIT_WAIT_MS
  !define HL_EXIT_WAIT_MS 15000
!endif
Var WaitingHost

!macro try_host_lock
  StrCpy $HostLock 0
  System::Call 'kernel32::CreateMutexW(p 0, i 0, w "${HL_HOST_MUTEX}") p .r0 ?e'
  Pop $1
  ${If} $0 == 0
    StrCpy $Problem "无法检查 Highlighter Native 是否正在运行。请检查当前账户权限。"
  ${ElseIf} $1 == 183
    System::Call 'kernel32::CloseHandle(p r0)'
    StrCpy $Problem "Highlighter Native 正在运行、正在处理数据或有其他安装程序占用。"
  ${Else}
    StrCpy $HostLock $0
    StrCpy $Problem ""
  ${EndIf}
!macroend

; Called only after validating the previous installation. Never send a command
; to a portable copy, a different install, or a process found by filename alone.
Function TryReserveForInstall
  ; A retry must finish waiting for the same process even if it has already
  ; closed its mutex while winding down.
  StrCpy $2 $WaitingHost
  StrCmp $2 "" 0 wait_exit
  !insertmacro try_host_lock
  StrCmp $HostLock 0 0 finished
  StrCmp $0 0 finished
  ${If} $Previous == ""
    StrCpy $Problem "请从托盘退出正在运行的便携版 Native，或等待其他安装程序完成。"
    Return
  ${EndIf}
  System::Call 'user32::FindWindowW(w "${HL_HOST_CLASS}", w "${HL_HOST_CLASS}") p .r0'
  StrCmp $0 0 finished
  StrCpy $Problem "无法确认运行中的程序属于原安装目录。请保存工作并从托盘退出该版本。"
  System::Call 'user32::GetWindowThreadProcessId(p r0, *i .r1) i .r3'
  StrCmp $3 0 finished
  ; SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION
  System::Call 'kernel32::OpenProcess(i 0x101000, i 0, i r1) p .r2'
  StrCmp $2 0 finished
  System::Call 'kernel32::QueryFullProcessImageNameW(p r2, i 0, w .r4, *i ${NSIS_MAX_STRLEN}) i .r3'
  StrCmp $3 0 release
  StrCmp $4 "$Previous\${HL_HOST_FILE}" matched
  !ifdef HL_UI_FILE
    ; Manually opening the UI executable also enters the production host.
    StrCmp $4 "$Previous\${HL_UI_FILE}" matched
  !endif
  Goto release

  matched:
    StrCpy $Problem "Highlighter Native 暂时没有响应，请等待当前操作完成。"
    ; The first request can close a host immediately. 0.9.3.8+ checks busy
    ; tasks, but 0.9.4.0 and .1 still omit annotated captures and long images.
    ClearErrors
    GetDLLVersion "$4" $5 $6
    IfErrors release
    IntCmpU $5 0x00000009 0 query_host query_host
    IntCmpU $6 0x00030008 warn_old_edits query_host 0
    IntCmpU $6 0x00040000 warn_partial_edits warn_old_edits 0
    IntCmpU $6 0x00040001 warn_partial_edits warn_partial_edits query_host
  warn_partial_edits:
    StrCpy $Problem "当前版本无法完整检查截图、白板和长图。请保存工作并从托盘退出后重试。"
    MessageBox MB_OKCANCEL|MB_ICONEXCLAMATION|MB_DEFBUTTON2 "运行中的版本可能漏报未保存的截图标注、白板或长图。请先保存这些内容。点击「确定」后将请求正常退出并继续安装。" /SD IDCANCEL IDOK query_host
    Goto release
  warn_old_edits:
    StrCpy $Problem "旧版无法检查未保存的编辑。请保存工作并从托盘退出后重试。"
    MessageBox MB_OKCANCEL|MB_ICONEXCLAMATION|MB_DEFBUTTON2 "当前运行的旧版无法汇总未保存的编辑。请先处理截图、白板、贴图、长图、文档和译文草稿。点击「确定」请求正常退出旧版并继续安装。" /SD IDCANCEL IDOK query_host
    Goto release
  query_host:
    ; Check the same HWND and process handle again after the user prompt.
    System::Call 'kernel32::WaitForSingleObject(p r2, i 0) i .r3'
    StrCmp $3 0 exited
    StrCmp $3 258 0 release
    System::Call 'user32::GetWindowThreadProcessId(p r0, *i .r5) i .r3'
    StrCmp $3 0 release
    StrCmp $5 $1 0 release
    ; WM_APP + 142. Only a successful reply of zero can indicate a legacy host.
    System::Call 'user32::SendMessageTimeoutW(p r0, i 0x808e, p r1, p 1, i 3, i 2000, *p .r5) p .r3'
    StrCmp $3 0 release
    StrCmp $5 1 wait_exit
    StrCmp $5 2 recording
    StrCmp $5 3 data_busy
    IntOp $6 $5 & 255
    StrCmp $6 5 unsaved
    StrCpy $Problem "当前版本暂时无法自动退出，请保存工作并从托盘退出后重试。"
    StrCmp $5 0 legacy release

  legacy:
    ; 0.9.3.7 and earlier have no busy-state protocol. Never downgrade a
    ; refusal or timeout to WM_CLOSE. Require explicit permission on old builds.
    StrCpy $Problem "此版本无法确认退出状态。请保存工作并从托盘退出后重试。"
    ClearErrors
    GetDLLVersion "$4" $5 $6
    IfErrors release
    IntCmpU $5 0x00000009 0 legacy_check release
    IntCmpU $6 0x00030007 legacy_check legacy_check release
  legacy_check:
    System::Call 'user32::FindWindowW(w "${HL_RECORD_CLASS}", p 0) p .r5'
    StrCmp $5 0 0 recording
    MessageBox MB_OKCANCEL|MB_ICONEXCLAMATION|MB_DEFBUTTON2 "旧版无法报告所有任务的进度。请确认录屏恢复、备份、导入和迁移都已完成，并保存贴图和编辑内容。$\r$\n$\r$\n点击「确定」将正常退出旧版并继续安装。" /SD IDCANCEL IDOK legacy_approved
    System::Call 'kernel32::CloseHandle(p r2)'
    SetErrorLevel 2
    Abort
  legacy_approved:
    ; The user may have started a recording or restarted the app at the prompt.
    System::Call 'user32::FindWindowW(w "${HL_RECORD_CLASS}", p 0) p .r5'
    StrCmp $5 0 0 recording
    System::Call 'kernel32::WaitForSingleObject(p r2, i 0) i .r3'
    StrCmp $3 0 exited
    StrCmp $3 258 0 release
    System::Call 'user32::FindWindowW(w "${HL_HOST_CLASS}", w "${HL_HOST_CLASS}") p .r5'
    StrCmp $0 $5 0 release
    System::Call 'user32::GetWindowThreadProcessId(p r0, *i .r5) i .r3'
    StrCmp $3 0 release
    StrCmp $1 $5 0 release
    System::Call 'user32::PostMessageW(p r0, i 0x10, p 0, p 0) i .r3'
    StrCmp $3 0 release
  wait_exit:
    DetailPrint "正在等待 Highlighter Native 退出…"
    System::Call 'kernel32::WaitForSingleObject(p r2, i ${HL_EXIT_WAIT_MS}) i .r3'
    StrCmp $3 0 exited
    StrCpy $WaitingHost $2
    StrCpy $Problem "Highlighter Native 尚未退出，安装文件未替换。请等待退出完成。"
    Return
  exited:
    StrCpy $WaitingHost ""
    System::Call 'kernel32::CloseHandle(p r2)'
    !insertmacro try_host_lock
    Return
  unsaved:
    IntOp $6 $5 >> 8
    IntOp $6 $6 & 255
    IntOp $7 $5 >> 16
    IntOp $7 $7 & 255
    IntOp $8 $5 >> 24
    StrCpy $Problem "尚有未保存或正在处理的内容。截图、白板、贴图与长图 $6，文档、录屏与待办 $7，译文草稿 $8。请返回处理后重试安装。"
    Goto release
  recording:
    StrCpy $Problem "请先结束录屏，等待录制保存或恢复完成、控制条关闭后再重试。"
    Goto release
  data_busy:
    StrCpy $Problem "Highlighter Native 正在备份、迁移、恢复数据或准备其他更新。请等操作完成后再重试。"
  release:
    System::Call 'kernel32::CloseHandle(p r2)'
  finished:
FunctionEnd

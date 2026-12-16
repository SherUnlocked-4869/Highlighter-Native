; The install page, silent install and uninstall must agree on the target.
; Examine each existing path component before touching any files. Missing
; components are allowed so the user can type a new directory.
Var Candidate
Var Problem

!macro directory_functions PREFIX
Function ${PREFIX}ValidateDirectory
  StrCpy $Problem "请输入本机磁盘上的完整文件夹路径，例如 D:\应用\Highlighter Native。请勿选择盘符根目录。"
  StrLen $0 $Candidate
  IntCmp $0 4 +1 invalid_path +1
  StrCpy $1 $Candidate 2 1
  StrCmp $1 ":\" 0 invalid_path
  StrCpy $1 $Candidate 3
  System::Call 'kernel32::GetDriveTypeW(w r1) i .r2'
  ${If} $2 != 2
  ${AndIf} $2 != 3
  ${AndIf} $2 != 6
    Return
  ${EndIf}
  ; Reserve space for the longest screenshot name and staged setup files.
  StrLen $1 "$Candidate\Screenshots\Highlighter-20261216-235959-999.png"
  ${If} $1 >= 260
    StrCpy $Problem "路径过长，请选择较短的文件夹路径。"
    Return
  ${EndIf}
  StrCpy $1 3
  StrCpy $3 "\"
  next_character:
    StrCpy $2 $Candidate 1 $1
    ${If} $2 == "\"
    ${OrIf} $2 == ""
      ${If} $3 == "."
      ${OrIf} $3 == " "
      ${OrIf} $3 == "\"
        Return
      ${EndIf}
      StrCpy $4 $Candidate $1
      System::Call 'kernel32::GetFileAttributesW(w r4) i .r5 ?e'
      Pop $6
      ${If} $5 == -1
        ${If} $6 != 2
        ${AndIf} $6 != 3
          StrCpy $Problem "无法访问该位置，请选择有读写权限的文件夹。"
          Return
        ${EndIf}
      ${Else}
        IntOp $5 $5 & 0x410
        ${If} $5 != 16
          StrCpy $Problem "安装路径指向文件或含有目录链接。请选择普通文件夹。"
          Return
        ${EndIf}
      ${EndIf}
    ${ElseIf} $2 == ":"
    ${OrIf} $2 == "/"
    ${OrIf} $2 == "*"
    ${OrIf} $2 == "?"
    ${OrIf} $2 == "<"
    ${OrIf} $2 == ">"
    ${OrIf} $2 == "|"
    ${OrIf} $2 == '$\"'
      Return
    ${EndIf}
    StrCpy $3 $2
    IntOp $1 $1 + 1
    IntCmp $1 $0 next_character next_character +1
  StrCpy $Problem ""
  invalid_path:
FunctionEnd
!macroend

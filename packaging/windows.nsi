; The installer for Windows. It is for one user, so that nobody needs the rights of an administrator.
; Usage: makensis -DVERSION=1.2.3 -DFOLDER=<unpacked application> -DOUTPUT=<setup.exe> -DROOT=<repository> -DREMOVE=<list> windows.nsi

Unicode true
SetCompressor /SOLID lzma
!include "MUI2.nsh"
!include "FileFunc.nsh"

!define NAME "SemiProxy"
!define KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\${NAME}"

Name "${NAME}"
OutFile "${OUTPUT}"
InstallDir "$LOCALAPPDATA\Programs\${NAME}"
InstallDirRegKey HKCU "${KEY}" "InstallLocation"
RequestExecutionLevel user
; It is made while this runs, so nobody else can sign it later.
!uninstfinalize '"${PYTHON}" "${SIGN}" "%1"' = 0
ManifestDPIAware true

VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "${NAME}"
VIAddVersionKey "CompanyName" "semi-system"
VIAddVersionKey "FileDescription" "${NAME} setup"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "LegalCopyright" "Apache License 2.0"

!define MUI_ICON "${ROOT}\app\icon\semiproxy.ico"
!define MUI_UNICON "${ROOT}\app\icon\semiproxy.ico"
!define MUI_ABORTWARNING
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_RUN "$INSTDIR\semiproxy.exe"
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

; A program that runs cannot be replaced or removed.
!macro CLOSED un
Function ${un}WaitUntilClosed
  again:
  IfFileExists "$INSTDIR\semiproxy.exe" 0 fine
  ClearErrors
  FileOpen $0 "$INSTDIR\semiproxy.exe" a
  IfErrors 0 closed
  MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "SemiProxy is still running, or an AI program is using it. Close both first." /SD IDCANCEL IDRETRY again
  SetErrorLevel 5
  Quit
  closed:
  FileClose $0
  fine:
FunctionEnd
!macroend
!insertmacro CLOSED ""
!insertmacro CLOSED "un."

; Exactly the files of this version, and folders only if nothing else is in them. tools/package.py makes the list.
!include "${REMOVE}"

; Unless another program has it by now.
!macro FORGET ending
  ReadRegStr $0 HKCU "Software\Classes\${ending}" ""
  StrCmp $0 "SemiProxy.Project" 0 +2
  DeleteRegKey HKCU "Software\Classes\${ending}"
!macroend

!macro TELL_WINDOWS
  ; The kind of file is another one now, which concerns its icon.
  System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0, p 0, p 0)'
!macroend

Section
  ; Only into a folder of its own: somebody may have chosen one that has other things in it.
  ${GetFileName} "$INSTDIR" $0
  StrCmp $0 "${NAME}" +2
  StrCpy $INSTDIR "$INSTDIR\${NAME}"
  Call WaitUntilClosed
  ; The version before knows best what is its own.
  IfFileExists "$INSTDIR\uninstall.exe" 0 +2
  ExecWait '"$INSTDIR\uninstall.exe" /S _?=$INSTDIR'
  SetOutPath "$INSTDIR"
  File /r "${FOLDER}\*"
  WriteUninstaller "$INSTDIR\uninstall.exe"
  CreateShortcut "$SMPROGRAMS\${NAME}.lnk" "$INSTDIR\semiproxy.exe"

  WriteRegStr HKCU "Software\Classes\.spx" "" "SemiProxy.Project"
  ; Projects from before 0.3.
  WriteRegStr HKCU "Software\Classes\.semi" "" "SemiProxy.Project"
  WriteRegStr HKCU "Software\Classes\SemiProxy.Project" "" "SemiProxy project"
  WriteRegStr HKCU "Software\Classes\SemiProxy.Project\DefaultIcon" "" "$INSTDIR\semiproxy.exe,0"
  WriteRegStr HKCU "Software\Classes\SemiProxy.Project\shell\open\command" "" '"$INSTDIR\semiproxy.exe" "%1"'

  ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
  IntFmt $0 "0x%08X" $0
  WriteRegStr HKCU "${KEY}" "DisplayName" "${NAME}"
  WriteRegStr HKCU "${KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${KEY}" "Publisher" "semi-system"
  WriteRegStr HKCU "${KEY}" "DisplayIcon" "$INSTDIR\semiproxy.exe"
  WriteRegStr HKCU "${KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${KEY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegStr HKCU "${KEY}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
  WriteRegDWORD HKCU "${KEY}" "EstimatedSize" "$0"
  WriteRegDWORD HKCU "${KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${KEY}" "NoRepair" 1
  !insertmacro TELL_WINDOWS
SectionEnd

; Projects, settings and the certificate stay: they belong to the user.
Section "Uninstall"
  Call un.WaitUntilClosed
  !insertmacro REMOVE_FILES
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\${NAME}.lnk"
  DeleteRegKey HKCU "Software\Classes\SemiProxy.Project"
  !insertmacro FORGET ".spx"
  !insertmacro FORGET ".semi"
  DeleteRegKey HKCU "${KEY}"
  !insertmacro TELL_WINDOWS
SectionEnd

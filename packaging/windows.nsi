; The installer for Windows. It is for one user, so that nobody needs the rights of an administrator.
; Usage: makensis -DVERSION=1.2.3 -DFOLDER=<unpacked application> -DOUTPUT=<setup.exe> -DROOT=<repository> windows.nsi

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
  MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "SemiProxy is still running. Close it first." /SD IDCANCEL IDRETRY again
  SetErrorLevel 5
  Quit
  closed:
  FileClose $0
  fine:
FunctionEnd
!macroend
!insertmacro CLOSED ""
!insertmacro CLOSED "un."

; Only what an installation has put there: nothing says that the folder has nothing else in it.
!macro REMOVE
  RMDir /r "$INSTDIR\plugins"
  RMDir /r "$INSTDIR\generic"
  RMDir /r "$INSTDIR\iconengines"
  RMDir /r "$INSTDIR\imageformats"
  RMDir /r "$INSTDIR\networkinformation"
  RMDir /r "$INSTDIR\platforms"
  RMDir /r "$INSTDIR\styles"
  RMDir /r "$INSTDIR\tls"
  RMDir /r "$INSTDIR\licenses"
  Delete "$INSTDIR\*.dll"
  Delete "$INSTDIR\semiproxy.exe"
!macroend

Section
  Call WaitUntilClosed
  !insertmacro REMOVE
  SetOutPath "$INSTDIR"
  File /r "${FOLDER}\*"
  WriteUninstaller "$INSTDIR\uninstall.exe"
  CreateShortcut "$SMPROGRAMS\${NAME}.lnk" "$INSTDIR\semiproxy.exe"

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
SectionEnd

; Projects, settings and the certificate stay: they belong to the user.
Section "Uninstall"
  Call un.WaitUntilClosed
  !insertmacro REMOVE
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\${NAME}.lnk"
  DeleteRegKey HKCU "Software\Classes\SemiProxy.Project"
  ReadRegStr $0 HKCU "Software\Classes\.semi" ""
  StrCmp $0 "SemiProxy.Project" 0 +2
  DeleteRegKey HKCU "Software\Classes\.semi"
  DeleteRegKey HKCU "${KEY}"
SectionEnd

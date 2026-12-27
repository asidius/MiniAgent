; Per-user install: no admin prompt.
!ifndef VERSION
  !define VERSION "1.0.0"
!endif
!define UNKEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\MiniAgent"
Name "MiniAgent ${VERSION}"
OutFile "..\MiniAgent-Setup.exe"
InstallDir "$LOCALAPPDATA\Programs\MiniAgent"
RequestExecutionLevel user
Icon "..\assets\app.ico"
Page instfiles
UninstPage uninstConfirm
UninstPage instfiles

Section
  ; The running app holds the file open.
  nsExec::Exec 'taskkill /IM MiniAgent.exe /F'
  SetOutPath "$INSTDIR"
  File "..\MiniAgent.exe"
  WriteUninstaller "$INSTDIR\uninstall.exe"
  CreateShortcut "$SMPROGRAMS\MiniAgent.lnk" "$INSTDIR\MiniAgent.exe"
  WriteRegStr HKCU "${UNKEY}" "DisplayName" "MiniAgent"
  WriteRegStr HKCU "${UNKEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNKEY}" "DisplayIcon" "$INSTDIR\MiniAgent.exe"
  WriteRegStr HKCU "${UNKEY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  Exec '"$INSTDIR\MiniAgent.exe"'
SectionEnd

; Settings, accounts and ~\.agents are kept.
Section Uninstall
  nsExec::Exec 'taskkill /IM MiniAgent.exe /F'
  Delete "$INSTDIR\MiniAgent.exe"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\MiniAgent.lnk"
  RMDir /r "$LOCALAPPDATA\Microsoft\Windows Terminal\Fragments\MiniAgent"
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "MiniAgent"
  DeleteRegKey HKCU "${UNKEY}"
SectionEnd

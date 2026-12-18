; The Windows installer. scripts/package-windows.sh passes VERSION, PROGRAM, ICON and OUT.
; It installs for the current user, so it asks for no administrator.
Unicode true
!include "MUI2.nsh"
!include "FileFunc.nsh"

Name "Spider Orb"
OutFile "${OUT}"
InstallDir "$LOCALAPPDATA\Programs\Spider Orb"
InstallDirRegKey HKCU "Software\Spider Orb" "InstallDir"
RequestExecutionLevel user
SetCompressor /SOLID lzma
VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "Spider Orb"
VIAddVersionKey "FileDescription" "Spider Orb installer"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "LegalCopyright" "MIT License"

!define UNINSTALL "Software\Microsoft\Windows\CurrentVersion\Uninstall\Spider Orb"
!define MUI_ICON "${ICON}"
!define MUI_UNICON "${ICON}"
!define MUI_FINISHPAGE_RUN "$INSTDIR\spider-orb.exe"
!define MUI_FINISHPAGE_RUN_TEXT "Open Spider Orb"
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

; The app runs this with /S /UPDATE when it updates itself, and adds /RESTART when the
; person asked for the new version at once. The app may still be closing, and a copy
; that an AI agent started may go on running, so the program is made free first.
Function FreeProgram
  StrCpy $R1 0
  wait:
    ClearErrors
    Delete "$INSTDIR\spider-orb.exe"
    IfErrors 0 done
    IntOp $R1 $R1 + 1
    IntCmp $R1 40 moved
    Sleep 250
    Goto wait
  moved:
    ; Still in use after ten seconds. A program in use can be renamed, and the app
    ; deletes the old copy at a later start.
    StrCpy $R1 0
  name:
    IntOp $R1 $R1 + 1
    IfFileExists "$INSTDIR\.spider-orb.exe.old-$R1" name
    Rename "$INSTDIR\spider-orb.exe" "$INSTDIR\.spider-orb.exe.old-$R1"
  done:
FunctionEnd

Section
  ${GetParameters} $R0
  ClearErrors
  ${GetOptions} $R0 "/UPDATE" $R2
  IfErrors +2 0
  Call FreeProgram
  SetOutPath "$INSTDIR"
  File "/oname=spider-orb.exe" "${PROGRAM}"
  WriteUninstaller "$INSTDIR\uninstall.exe"
  CreateShortCut "$SMPROGRAMS\Spider Orb.lnk" "$INSTDIR\spider-orb.exe"
  WriteRegStr HKCU "Software\Spider Orb" "InstallDir" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTALL}" "DisplayName" "Spider Orb"
  WriteRegStr HKCU "${UNINSTALL}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINSTALL}" "Publisher" "Spider"
  WriteRegStr HKCU "${UNINSTALL}" "DisplayIcon" "$INSTDIR\spider-orb.exe"
  WriteRegStr HKCU "${UNINSTALL}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegStr HKCU "${UNINSTALL}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
  WriteRegDWORD HKCU "${UNINSTALL}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTALL}" "NoRepair" 1
  ClearErrors
  ${GetOptions} $R0 "/RESTART" $R2
  IfErrors +2 0
  Exec '"$INSTDIR\spider-orb.exe"'
SectionEnd

; Removes only what the installer wrote. The key in Credential Manager stays.
Section "Uninstall"
  Delete "$INSTDIR\spider-orb.exe"
  Delete "$INSTDIR\.spider-orb.exe.*"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\Spider Orb.lnk"
  DeleteRegKey HKCU "${UNINSTALL}"
  DeleteRegKey HKCU "Software\Spider Orb"
SectionEnd

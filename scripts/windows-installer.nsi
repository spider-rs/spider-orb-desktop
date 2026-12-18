; The Windows installer. scripts/package-windows.sh passes VERSION, PROGRAM, ICON and OUT.
; It installs for the current user, so it asks for no administrator.
Unicode true
!include "MUI2.nsh"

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

Section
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
SectionEnd

; Removes only what the installer wrote. The key in Credential Manager stays.
Section "Uninstall"
  Delete "$INSTDIR\spider-orb.exe"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\Spider Orb.lnk"
  DeleteRegKey HKCU "${UNINSTALL}"
  DeleteRegKey HKCU "Software\Spider Orb"
SectionEnd

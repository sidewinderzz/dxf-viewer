; DXF Viewer per-user installer. No admin rights needed.
; Registers .dxf (and .dwg) to open with DXF Viewer and supports silent updates (/S) from the app.
Unicode True
!include "MUI2.nsh"
!include "StrFunc.nsh"
${StrStr}
!ifndef VERSION
!error "VERSION is required"
!endif
!ifndef BUNDLE_PATH
!error "BUNDLE_PATH is required"
!endif
!ifndef OUTPUT_FILE
!error "OUTPUT_FILE is required"
!endif
!ifndef ICON
!error "ICON is required"
!endif
!define EXE "DXFView.exe"
!define APP "DXF Viewer"
!define REG "Software\DXFViewer"
!define UNINST_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\DXFViewer"
!define CLASSES "Software\Classes"
Name "${APP} ${VERSION}"
OutFile "${OUTPUT_FILE}"
InstallDir "$LOCALAPPDATA\Programs\DXFViewer"
InstallDirRegKey HKCU "${REG}" "InstallDir"
RequestExecutionLevel user
SetCompressor /SOLID lzma
VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "${APP}"
VIAddVersionKey "FileDescription" "${APP} setup"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "CompanyName" "DXF Viewer contributors"
VIAddVersionKey "LegalCopyright" "MIT License"
!define MUI_ICON "${ICON}"
!define MUI_UNICON "${ICON}"
!define MUI_ABORTWARNING
!define MUI_COMPONENTSPAGE_NODESC
!define MUI_FINISHPAGE_RUN "$INSTDIR\${EXE}"
!define MUI_FINISHPAGE_RUN_TEXT "Start ${APP}"
!define MUI_FINISHPAGE_SHOWREADME ""
!define MUI_FINISHPAGE_SHOWREADME_NOTCHECKED
!define MUI_FINISHPAGE_SHOWREADME_TEXT "Open Windows Default Apps to confirm DXF Viewer for .dxf"
!define MUI_FINISHPAGE_SHOWREADME_FUNCTION OpenDefaultApps
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

Function .onInit
  ; Silent update from the app: ask any other open viewer windows to close (normal WM_CLOSE, never a
  ; forced kill). Interactive installs just wait and offer Retry.
  IfSilent 0 +2
    nsExec::Exec '"$SYSDIR\taskkill.exe" /IM ${EXE}'
  StrCpy $3 0
  wait_loop:
    nsExec::ExecToStack '"$SYSDIR\tasklist.exe" /FI "IMAGENAME eq ${EXE}" /NH'
    Pop $0
    Pop $1
    StrCmp $0 "0" 0 finished_wait
    ${StrStr} $2 $1 "${EXE}"
    StrCmp $2 "" finished_wait
    IntOp $3 $3 + 1
    IntCmp $3 30 still_running 0 still_running
    Sleep 300
    Goto wait_loop
  still_running:
    MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "Close every ${APP} window, then click Retry." /SD IDCANCEL IDRETRY retry
    Abort
  retry:
    StrCpy $3 0
    Goto wait_loop
  finished_wait:
FunctionEnd

Function OpenDefaultApps
  ExecShell "open" "ms-settings:defaultapps?registeredAppUser=DXF%20Viewer"
FunctionEnd

!macro Assoc EXT PROGID DESC ICONINDEX
  WriteRegStr HKCU "${CLASSES}\${PROGID}" "" "${DESC}"
  WriteRegStr HKCU "${CLASSES}\${PROGID}\DefaultIcon" "" '"$INSTDIR\${EXE}",${ICONINDEX}'
  WriteRegStr HKCU "${CLASSES}\${PROGID}\shell" "" "open"
  WriteRegStr HKCU "${CLASSES}\${PROGID}\shell\open" "FriendlyAppName" "${APP}"
  WriteRegStr HKCU "${CLASSES}\${PROGID}\shell\open\command" "" '"$INSTDIR\${EXE}" "%1"'
  WriteRegStr HKCU "${CLASSES}\${EXT}" "" "${PROGID}"
  WriteRegStr HKCU "${CLASSES}\${EXT}\OpenWithProgids" "${PROGID}" ""
  WriteRegStr HKCU "${REG}\Capabilities\FileAssociations" "${EXT}" "${PROGID}"
!macroend

Section "${APP} (required)" SecApp
  SectionIn RO
  SetOutPath "$INSTDIR"
  File /r "${BUNDLE_PATH}\*.*"
  WriteUninstaller "$INSTDIR\Uninstall ${APP}.exe"
  WriteRegStr HKCU "${REG}" "InstallDir" "$INSTDIR"
  CreateShortcut "$SMPROGRAMS\${APP}.lnk" "$INSTDIR\${EXE}"
  ; "Open with" list + Default Apps registration.
  WriteRegStr HKCU "${CLASSES}\Applications\${EXE}" "FriendlyAppName" "${APP}"
  WriteRegStr HKCU "${CLASSES}\Applications\${EXE}\shell\open\command" "" '"$INSTDIR\${EXE}" "%1"'
  WriteRegStr HKCU "${CLASSES}\Applications\${EXE}\SupportedTypes" ".dxf" ""
  WriteRegStr HKCU "${CLASSES}\Applications\${EXE}\SupportedTypes" ".dwg" ""
  WriteRegStr HKCU "${REG}\Capabilities" "ApplicationName" "${APP}"
  WriteRegStr HKCU "${REG}\Capabilities" "ApplicationDescription" "Fast DXF/DWG viewer with measuring"
  WriteRegStr HKCU "${REG}\Capabilities" "ApplicationIcon" '"$INSTDIR\${EXE}",0'
  WriteRegStr HKCU "Software\RegisteredApplications" "${APP}" "${REG}\Capabilities"
  WriteRegStr HKCU "${UNINST_KEY}" "DisplayName" "${APP}"
  WriteRegStr HKCU "${UNINST_KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINST_KEY}" "DisplayIcon" '"$INSTDIR\${EXE}",0'
  WriteRegStr HKCU "${UNINST_KEY}" "Publisher" "DXF Viewer contributors"
  WriteRegStr HKCU "${UNINST_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINST_KEY}" "UninstallString" '"$INSTDIR\Uninstall ${APP}.exe"'
  WriteRegStr HKCU "${UNINST_KEY}" "QuietUninstallString" '"$INSTDIR\Uninstall ${APP}.exe" /S'
  WriteRegDWORD HKCU "${UNINST_KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINST_KEY}" "NoRepair" 1
SectionEnd

Section "Open .dxf files with ${APP}" SecDxf
  !insertmacro Assoc ".dxf" "DXFViewer.dxf" "DXF Drawing" 0
SectionEnd

Section "Open .dwg files with ${APP}" SecDwg
  !insertmacro Assoc ".dwg" "DXFViewer.dwg" "DWG Drawing" 1
SectionEnd

Section "Desktop shortcut" SecDesktop
  CreateShortcut "$DESKTOP\${APP}.lnk" "$INSTDIR\${EXE}"
SectionEnd

Section "-finish"
  ; SHCNE_ASSOCCHANGED: refresh Explorer icons/associations.
  System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0, p 0, p 0)'
  IfSilent 0 normal_finish
    Exec '"$INSTDIR\${EXE}" --restore'
  normal_finish:
SectionEnd

!macro UnAssoc EXT PROGID
  DeleteRegKey HKCU "${CLASSES}\${PROGID}"
  DeleteRegValue HKCU "${CLASSES}\${EXT}\OpenWithProgids" "${PROGID}"
  ReadRegStr $0 HKCU "${CLASSES}\${EXT}" ""
  StrCmp $0 "${PROGID}" 0 +2
    DeleteRegValue HKCU "${CLASSES}\${EXT}" ""
!macroend

Section "Uninstall"
  ClearErrors
  Delete "$INSTDIR\${EXE}"
  IfErrors 0 app_closed
    MessageBox MB_OK "Close ${APP} before uninstalling." /SD IDOK
    Abort
  app_closed:
  Delete "$INSTDIR\README.md"
  Delete "$INSTDIR\CHANGELOG.md"
  Delete "$INSTDIR\LICENSE"
  Delete "$INSTDIR\SHA256SUMS.txt"
  Delete "$INSTDIR\Uninstall ${APP}.exe"
  RMDir "$INSTDIR"
  Delete "$DESKTOP\${APP}.lnk"
  Delete "$SMPROGRAMS\${APP}.lnk"
  !insertmacro UnAssoc ".dxf" "DXFViewer.dxf"
  !insertmacro UnAssoc ".dwg" "DXFViewer.dwg"
  DeleteRegKey HKCU "${CLASSES}\Applications\${EXE}"
  DeleteRegValue HKCU "Software\RegisteredApplications" "${APP}"
  DeleteRegKey HKCU "${REG}"
  DeleteRegKey HKCU "${UNINST_KEY}"
  System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0, p 0, p 0)'
  ; Settings, update cache and DWG conversion cache in %LOCALAPPDATA%\DXFViewer are kept.
SectionEnd

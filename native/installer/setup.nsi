; Installer of the native version. It takes the place of the Electron version: same registration,
; folder and program name, and it understands the options that version's updater passes
; (--updated, --force-run, /S). Built by package.mjs.
Unicode true
!include MUI2.nsh
!include LogicLib.nsh
!include FileFunc.nsh
!include x64.nsh

!define /ifndef NAME "Unawakened PoE Trade"
; What electron-builder derives from the appId of the Electron version.
!define /ifndef GUID "b659976f-9712-5f64-ba2d-428f17ae4e9f"
!define EXE "${NAME}.exe"
!define UNINSTALLER "Uninstall ${NAME}.exe"
!define KEY "Software\${GUID}"
!define UNINSTALL_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\${GUID}"
!define PAGE "https://github.com/SlowQuasar/unawakened-poe-trade"

Name "${NAME}"
OutFile "${OUT}"
SetCompressor /SOLID lzma
ManifestDPIAware true
BrandingText "${NAME} ${VERSION}"
!ifdef TEST
  ; For trying the installer without administrator rights, see test.mjs.
  RequestExecutionLevel user
  !define ROOT HKCU
  !define OLD_MODE "/currentuser"
!else
  RequestExecutionLevel admin
  !define ROOT HKLM
  !define OLD_MODE "/allusers"
!endif

Var Updated
Var ForceRun
Var DesktopIcon

!define MUI_ICON "${ICON}"
!define MUI_UNICON "${ICON}"
!define MUI_ABORTWARNING
!define MUI_PAGE_CUSTOMFUNCTION_PRE SkipWhenUpdating
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!define MUI_PAGE_CUSTOMFUNCTION_PRE SkipWhenUpdating
!define MUI_FINISHPAGE_RUN "$INSTDIR\${EXE}"
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "Korean"
!insertmacro MUI_LANGUAGE "English"

LangString RUNNING ${LANG_KOREAN} "${NAME}이(가) 실행 중입니다. 종료하고 계속할까요?"
LangString RUNNING ${LANG_ENGLISH} "${NAME} is running. Close it and continue?"
LangString BUSY ${LANG_KOREAN} "${NAME}을(를) 종료하지 못했습니다. 직접 종료한 뒤 다시 시도하세요."
LangString BUSY ${LANG_ENGLISH} "${NAME} could not be closed. Close it yourself and try again."
LangString OLD_FAILED ${LANG_KOREAN} "이전 버전을 제거하지 못했습니다. 실행 중이면 종료한 뒤 다시 시도하세요."
LangString OLD_FAILED ${LANG_ENGLISH} "The previous version could not be removed. If it is running, close it and try again."
LangString NEEDS_64 ${LANG_KOREAN} "64비트 Windows가 필요합니다."
LangString NEEDS_64 ${LANG_ENGLISH} "This program needs 64-bit Windows."

!macro Prepare
  SetRegView 64
  !ifdef TEST
    SetShellVarContext current
  !else
    SetShellVarContext all
  !endif
!macroend

; Leaves "1" on the stack while the program file is in use.
!macro Locked un
Function ${un}Locked
  Push $0
  StrCpy $0 ""
  ${If} ${FileExists} "$INSTDIR\${EXE}"
    ClearErrors
    FileOpen $0 "$INSTDIR\${EXE}" a
    ${If} ${Errors}
      StrCpy $0 "1"
    ${Else}
      FileClose $0
      StrCpy $0 ""
    ${EndIf}
  ${EndIf}
  Exch $0
FunctionEnd

Function ${un}WaitUntilClosed
  Push $0
  Push $1
  ; $1 counts half seconds.
  StrCpy $1 0
  ${Do}
    Call ${un}Locked
    Pop $0
    ${If} $0 == ""
      ${Break}
    ${EndIf}
    IntOp $1 $1 + 1
    Sleep 500
  ${LoopUntil} $1 >= 10
  Pop $1
  Exch $0
FunctionEnd

Function ${un}CloseProgram
  Call ${un}Locked
  Pop $0
  ${If} $0 == ""
    Return
  ${EndIf}
  ${If} $Updated == "1"
    ; The program started this update and is closing.
    Call ${un}WaitUntilClosed
    Pop $0
    ${If} $0 == ""
      Return
    ${EndIf}
  ${Else}
    MessageBox MB_OKCANCEL|MB_ICONQUESTION "$(RUNNING)" /SD IDOK IDOK close
    Quit
    close:
  ${EndIf}
  nsExec::Exec '"$SYSDIR\taskkill.exe" /F /IM "${EXE}"'
  Pop $0
  Call ${un}WaitUntilClosed
  Pop $0
  ${If} $0 != ""
    MessageBox MB_OK|MB_ICONSTOP "$(BUSY)" /SD IDOK
    SetErrorLevel 2
    Quit
  ${EndIf}
FunctionEnd
!macroend
!insertmacro Locked ""
!insertmacro Locked "un."

Function .onInit
  !insertmacro Prepare
  ${IfNot} ${RunningX64}
    MessageBox MB_OK|MB_ICONSTOP "$(NEEDS_64)" /SD IDOK
    Quit
  ${EndIf}
  ${GetParameters} $0
  ClearErrors
  ${GetOptions} $0 "--updated" $1
  ${IfNot} ${Errors}
    StrCpy $Updated "1"
    SetAutoClose true
  ${EndIf}
  ClearErrors
  ${GetOptions} $0 "--force-run" $1
  ${IfNot} ${Errors}
    StrCpy $ForceRun "1"
  ${EndIf}
  ; Set already when the user gave /D.
  ${If} $INSTDIR == ""
    ReadRegStr $INSTDIR ${ROOT} "${KEY}" InstallLocation
  ${EndIf}
  ${If} $INSTDIR == ""
    StrCpy $INSTDIR "$PROGRAMFILES64\${NAME}"
  ${EndIf}
FunctionEnd

Function SkipWhenUpdating
  ${If} $Updated == "1"
    Abort
  ${EndIf}
FunctionEnd

; Removes an Electron version. Its settings stay: the uninstaller only deletes them when asked.
!macro RemoveElectron HIVE MODE
  ReadRegStr $1 ${HIVE} "${KEY}" InstallLocation
  ${If} $1 != ""
  ${AndIf} ${FileExists} "$1\resources\app.asar"
  ${AndIf} ${FileExists} "$1\${UNINSTALLER}"
    DetailPrint "$1"
    ; Its icons go with it, as they may belong to one user only. Ours take their place.
    SetShellVarContext current
    ${If} ${FileExists} "$DESKTOP\${NAME}.lnk"
      StrCpy $DesktopIcon "1"
    ${EndIf}
    !insertmacro Prepare
    ${If} ${FileExists} "$DESKTOP\${NAME}.lnk"
      StrCpy $DesktopIcon "1"
    ${EndIf}
    CopyFiles /SILENT "$1\${UNINSTALLER}" "$PLUGINSDIR\old.exe"
    ClearErrors
    ExecWait '"$PLUGINSDIR\old.exe" /S /KEEP_APP_DATA ${MODE} --updated _?=$1' $2
    ${If} ${Errors}
    ${OrIf} $2 != 0
    ${OrIf} ${FileExists} "$1\resources\app.asar"
      MessageBox MB_OK|MB_ICONSTOP "$(OLD_FAILED)" /SD IDOK
      SetErrorLevel 2
      Quit
    ${EndIf}
  ${EndIf}
!macroend

Section
  Call CloseProgram
  InitPluginsDir
  SetOutPath $PLUGINSDIR
  !insertmacro RemoveElectron ${ROOT} "${OLD_MODE}"
  !ifndef TEST
    ; It could also be installed for one user only. This version always goes to Program Files, because
    ; it runs as administrator and nobody else may be able to change it.
    !insertmacro RemoveElectron HKCU "/currentuser"
  !endif

  SetOutPath $INSTDIR
  ClearErrors
  File "/oname=${EXE}" "${PROGRAM}"
  ${If} ${Errors}
    MessageBox MB_OK|MB_ICONSTOP "$(BUSY)" /SD IDOK
    SetErrorLevel 2
    Quit
  ${EndIf}
  File "/oname=LICENSE.txt" "${LICENSE}"
  File "/oname=THIRD_PARTY_NOTICES.txt" "${NOTICES}"
  Delete "$INSTDIR\${NAME}.old"
  WriteUninstaller "$INSTDIR\${UNINSTALLER}"

  WriteRegStr ${ROOT} "${KEY}" InstallLocation "$INSTDIR"
  WriteRegStr ${ROOT} "${KEY}" KeepShortcuts "true"
  WriteRegStr ${ROOT} "${KEY}" ShortcutName "${NAME}"
  ; No version: the program updates itself and it would soon be wrong.
  DeleteRegKey ${ROOT} "${UNINSTALL_KEY}"
  WriteRegStr ${ROOT} "${UNINSTALL_KEY}" DisplayName "${NAME}"
  WriteRegStr ${ROOT} "${UNINSTALL_KEY}" DisplayIcon "$INSTDIR\${EXE},0"
  WriteRegStr ${ROOT} "${UNINSTALL_KEY}" UninstallString '"$INSTDIR\${UNINSTALLER}"'
  WriteRegStr ${ROOT} "${UNINSTALL_KEY}" QuietUninstallString '"$INSTDIR\${UNINSTALLER}" /S'
  WriteRegStr ${ROOT} "${UNINSTALL_KEY}" URLInfoAbout "${PAGE}"
  WriteRegDWORD ${ROOT} "${UNINSTALL_KEY}" NoModify 1
  WriteRegDWORD ${ROOT} "${UNINSTALL_KEY}" NoRepair 1
  ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
  WriteRegDWORD ${ROOT} "${UNINSTALL_KEY}" EstimatedSize $0

  CreateShortcut "$SMPROGRAMS\${NAME}.lnk" "$INSTDIR\${EXE}"
  ; An update does not bring back a desktop icon that the user deleted.
  ${If} $Updated != "1"
  ${OrIf} $DesktopIcon == "1"
    CreateShortcut "$DESKTOP\${NAME}.lnk" "$INSTDIR\${EXE}"
  ${EndIf}
  System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0, p 0, p 0)'

  ${If} $ForceRun == "1"
    Exec '"$INSTDIR\${EXE}"'
  ${EndIf}
SectionEnd

Function un.onInit
  !insertmacro Prepare
FunctionEnd

Section Uninstall
  Call un.CloseProgram
  ; Only our own files, as the user may have chosen a folder with others in it.
  Delete "$INSTDIR\${EXE}"
  Delete "$INSTDIR\${NAME}.old"
  Delete "$INSTDIR\${NAME}.new"
  Delete "$INSTDIR\LICENSE.txt"
  Delete "$INSTDIR\THIRD_PARTY_NOTICES.txt"
  Delete "$INSTDIR\${UNINSTALLER}"
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\${NAME}.lnk"
  Delete "$DESKTOP\${NAME}.lnk"
  DeleteRegKey ${ROOT} "${UNINSTALL_KEY}"
  DeleteRegKey ${ROOT} "${KEY}"
  !ifndef TEST
    ; The name on its notifications, see notice.rs.
    DeleteRegKey HKCU "Software\Classes\AppUserModelId\SlowQuasar.UnawakenedPoETrade"
  !endif
SectionEnd

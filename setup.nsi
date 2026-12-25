Unicode true
!include MUI2.nsh
!include LogicLib.nsh
!include FileFunc.nsh
!include x64.nsh
!include WinVer.nsh

!define APP "PC Tune-Up"
!define UKEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\PCTuneUp"

Name "${APP}"
OutFile "out/PC-Tune-Up-Setup.exe"
Var Use64
Var Updating   ; 1 when the app started this to update itself
RequestExecutionLevel admin
SetCompressor lzma
BrandingText "${APP} ${VERSION}"
VIProductVersion ${VERSION}.0
VIAddVersionKey ProductName "${APP}"
VIAddVersionKey FileDescription "${APP} Setup"
VIAddVersionKey FileVersion "${VERSION}"
VIAddVersionKey LegalCopyright ""

!define MUI_ICON "out/app.ico"
!define MUI_UNICON "out/app.ico"
!define MUI_WELCOMEFINISHPAGE_BITMAP "out/side.bmp"
!define MUI_ABORTWARNING
!define MUI_WELCOMEPAGE_TEXT "This installs PC Tune-Up, which lowers background RAM use and turns off Windows extras you don't need.$\r$\n$\r$\nInstalling it changes none of your settings. You choose what to change in the app.$\r$\n$\r$\nClick Next to continue."
!define MUI_COMPONENTSPAGE_NODESC
!define MUI_FINISHPAGE_RUN "$INSTDIR\PCTuneUp.exe"
!define MUI_FINISHPAGE_RUN_TEXT "Open PC Tune-Up"

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

!macro CloseApp
  again:
  FindWindow $0 "" "${APP}"
  ${If} $0 <> 0
    MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "Close PC Tune-Up first, then click Retry." /SD IDCANCEL IDRETRY again
    Abort
  ${EndIf}
!macroend

Function .onInit
  ${IfNot} ${AtLeastWin10}
    MessageBox MB_ICONSTOP "PC Tune-Up needs Windows 10 or Windows 11." /SD IDOK
    Abort
  ${EndIf}
  ; Ordinary 64-bit PCs, and ARM PCs on Windows 11, run the 64-bit version. Everything else runs the 32-bit one.
  StrCpy $Use64 0
  StrCpy $Updating 0
  ${GetParameters} $0
  ClearErrors
  ${GetOptions} $0 "/UPDATE" $1
  ${IfNot} ${Errors}
    StrCpy $Updating 1
  ${EndIf}
  ${If} ${IsNativeAMD64}
    StrCpy $Use64 1
  ${ElseIf} ${IsNativeARM64}
  ${AndIf} ${AtLeastBuild} 22000
    StrCpy $Use64 1
  ${EndIf}
  ${If} ${RunningX64}
    SetRegView 64
  ${EndIf}
  ${If} $INSTDIR == ""
    ${If} ${RunningX64}
      StrCpy $INSTDIR "$PROGRAMFILES64\PC Tune-Up"
    ${Else}
      StrCpy $INSTDIR "$PROGRAMFILES32\PC Tune-Up"
    ${EndIf}
  ${EndIf}
FunctionEnd

Section "PC Tune-Up" SecApp
  SectionIn RO
  SetShellVarContext all
  ${If} $Updating == 1
    ; The app closes itself. Wait up to 20 seconds until its file can be replaced.
    StrCpy $1 0
    ${Do}
      Sleep 250
      IntOp $1 $1 + 1
      ClearErrors
      FileOpen $2 "$INSTDIR\PCTuneUp.exe" a
      ${IfNot} ${Errors}
        FileClose $2
        ${ExitDo}
      ${EndIf}
    ${LoopUntil} $1 >= 80
  ${Else}
    !insertmacro CloseApp
  ${EndIf}
  SetOutPath "$INSTDIR"
  ${If} $Use64 == 1
    File "/oname=PCTuneUp.exe" "out/PCTuneUp.exe"
  ${Else}
    File "/oname=PCTuneUp.exe" "out/PCTuneUp32.exe"
  ${EndIf}
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  CreateShortcut "$SMPROGRAMS\${APP}.lnk" "$INSTDIR\PCTuneUp.exe"
  WriteRegStr HKLM "${UKEY}" "DisplayName" "${APP}"
  WriteRegStr HKLM "${UKEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKLM "${UKEY}" "DisplayIcon" "$INSTDIR\PCTuneUp.exe"
  WriteRegStr HKLM "${UKEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKLM "${UKEY}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegStr HKLM "${UKEY}" "QuietUninstallString" '"$INSTDIR\Uninstall.exe" /S'
  WriteRegDWORD HKLM "${UKEY}" "EstimatedSize" 5000
  WriteRegDWORD HKLM "${UKEY}" "NoModify" 1
  WriteRegDWORD HKLM "${UKEY}" "NoRepair" 1
SectionEnd

Section "Desktop shortcut" SecDesk
  SetShellVarContext all
  ; An update does not bring back a shortcut you deleted
  ${If} $Updating != 1
    CreateShortcut "$DESKTOP\${APP}.lnk" "$INSTDIR\PCTuneUp.exe"
  ${EndIf}
SectionEnd

Function .onInstSuccess
  ${If} $Updating == 1
    Exec '"$INSTDIR\PCTuneUp.exe"'
  ${EndIf}
FunctionEnd

Function un.onInit
  ${If} ${RunningX64}
    SetRegView 64
  ${EndIf}
FunctionEnd

Section "Uninstall"
  !insertmacro CloseApp
  SetShellVarContext current
  ${If} ${FileExists} "$LOCALAPPDATA\PC-Tune-Up\backup.json"
    MessageBox MB_YESNO|MB_ICONQUESTION "Also put your Windows settings back to how they were before PC Tune-Up?" /SD IDNO IDNO keep
    ExecWait '"$INSTDIR\PCTuneUp.exe" /undo' $0
    ${If} $0 <> 0
      MessageBox MB_ICONEXCLAMATION "Some settings could not be put back. PC Tune-Up was not removed, so you can try Undo settings in the app." /SD IDOK
      Abort
    ${EndIf}
    keep:
  ${EndIf}
  SetShellVarContext all
  Delete "$SMPROGRAMS\${APP}.lnk"
  Delete "$DESKTOP\${APP}.lnk"
  Delete "$INSTDIR\PCTuneUp.exe"
  Delete "$INSTDIR\PC-Tune-Up-Update.exe"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"
  DeleteRegKey HKLM "${UKEY}"
SectionEnd

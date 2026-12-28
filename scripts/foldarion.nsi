; Installs for the current user, without administrator rights. Settings are
; never touched.
; Paths have backslashes: the compiler on Windows finds no files with others.
Unicode true
!include "MUI2.nsh"
!include "LogicLib.nsh"
!define UNINSTALL "Software\Microsoft\Windows\CurrentVersion\Uninstall\Foldarion"
Name "Foldarion"
OutFile "${ROOT}\target\dist\Foldarion-${VERSION}-x64-setup.exe"
InstallDir "$LOCALAPPDATA\Programs\Foldarion"
InstallDirRegKey HKCU "${UNINSTALL}" "InstallLocation"
RequestExecutionLevel user
SetCompressor /SOLID lzma
VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "Foldarion"
VIAddVersionKey "FileDescription" "Foldarion Setup"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "LegalCopyright" "Copyright (C) 2026 Nick Blokhin"
!define MUI_ICON "${ROOT}\assets\icon\icon.ico"
!define MUI_UNICON "${ROOT}\assets\icon\icon.ico"
!define MUI_FINISHPAGE_RUN "$INSTDIR\Foldarion.exe"
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

; Windows does not let a running program be written to. It is not ended from
; here: it may be moving files to the Recycle Bin.
!macro WaitForExit
    ${Do}
        ${IfNot} ${FileExists} "$INSTDIR\Foldarion.exe"
            ${Break}
        ${EndIf}
        ClearErrors
        FileOpen $0 "$INSTDIR\Foldarion.exe" a
        ${IfNot} ${Errors}
            FileClose $0
            ${Break}
        ${EndIf}
        ${If} ${Cmd} `MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "Foldarion is open. Quit it, then choose Retry." /SD IDCANCEL IDCANCEL`
            SetErrorLevel 2
            Quit
        ${EndIf}
    ${Loop}
!macroend

Section "Foldarion"
    !insertmacro WaitForExit
    SetOutPath "$INSTDIR"
    File "/oname=Foldarion.exe" "${ROOT}\target\release\foldarion.exe"
    File "${ROOT}\LICENSE"
    File "${ROOT}\THIRD-PARTY-LICENSES.txt"
    WriteUninstaller "$INSTDIR\uninstall.exe"
    CreateShortcut "$SMPROGRAMS\Foldarion.lnk" "$INSTDIR\Foldarion.exe"
    WriteRegStr HKCU "${UNINSTALL}" "DisplayName" "Foldarion"
    WriteRegStr HKCU "${UNINSTALL}" "DisplayVersion" "${VERSION}"
    WriteRegStr HKCU "${UNINSTALL}" "DisplayIcon" "$INSTDIR\Foldarion.exe"
    WriteRegStr HKCU "${UNINSTALL}" "Publisher" "Nick Blokhin"
    WriteRegStr HKCU "${UNINSTALL}" "URLInfoAbout" "https://github.com/w512/Foldarion"
    WriteRegStr HKCU "${UNINSTALL}" "InstallLocation" '"$INSTDIR"'
    WriteRegStr HKCU "${UNINSTALL}" "UninstallString" '"$INSTDIR\uninstall.exe"'
    WriteRegStr HKCU "${UNINSTALL}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
    WriteRegDWORD HKCU "${UNINSTALL}" "NoModify" 1
    WriteRegDWORD HKCU "${UNINSTALL}" "NoRepair" 1
    SectionGetSize 0 $0
    WriteRegDWORD HKCU "${UNINSTALL}" "EstimatedSize" $0
SectionEnd

Section "Uninstall"
    !insertmacro WaitForExit
    Delete "$SMPROGRAMS\Foldarion.lnk"
    Delete "$INSTDIR\Foldarion.exe"
    Delete "$INSTDIR\LICENSE"
    Delete "$INSTDIR\THIRD-PARTY-LICENSES.txt"
    Delete "$INSTDIR\uninstall.exe"
    RMDir "$INSTDIR"
    DeleteRegKey HKCU "${UNINSTALL}"
SectionEnd

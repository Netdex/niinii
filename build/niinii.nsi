; Installer for a release archive. build/package.ps1 passes VERSION, ARCHIVE
; (the .7z), SEVENZIP (7-Zip's folder) and OUTFILE.
;
; The archive is stored as is and unpacked with 7-Zip on install: makensis
; compresses on one thread, which takes too long for 4 GB, and can't hold
; solid data over 2 GB.
;
; Installs per user: niinii writes niinii.toml next to itself, and Postgres
; writes its cluster and logs under data/, so the folder must be writable
; without elevation.

Unicode true
ManifestDPIAware true
RequestExecutionLevel user

!include MUI2.nsh
!include FileFunc.nsh
!include LogicLib.nsh

!define UNINSTALL_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\niinii"

Name "niinii ${VERSION}"
OutFile "${OUTFILE}"
InstallDir "$LOCALAPPDATA\Programs\niinii"
InstallDirRegKey HKCU "Software\niinii" ""

!define MUI_ICON "..\niinii\res\niinii.ico"
!define MUI_UNICON "..\niinii\res\niinii.ico"
!define MUI_FINISHPAGE_RUN "$INSTDIR\niinii.exe"
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

Section
    ; niinii runs with the install folder as its working directory, which the
    ; shortcut and the finish page take from here.
    SetOutPath "$INSTDIR"
    ; Nothing of an older ichiran build may remain.
    RMDir /r "$INSTDIR\data"
    InitPluginsDir
    File "/oname=$PLUGINSDIR\7z.exe" "${SEVENZIP}\7z.exe"
    File "/oname=$PLUGINSDIR\7z.dll" "${SEVENZIP}\7z.dll"
    SetCompress off
    File "/oname=$PLUGINSDIR\package.7z" "${ARCHIVE}"
    SetCompress auto
    DetailPrint "Extracting..."
    nsExec::ExecToLog '"$PLUGINSDIR\7z.exe" x -y -bd -bso0 "-o$INSTDIR" "$PLUGINSDIR\package.7z"'
    Pop $0
    Delete "$PLUGINSDIR\package.7z"
    ${If} $0 != 0
        Abort "Extracting failed ($0)"
    ${EndIf}
    WriteUninstaller "$INSTDIR\uninstall.exe"
    CreateShortcut "$SMPROGRAMS\niinii.lnk" "$INSTDIR\niinii.exe"

    WriteRegStr HKCU "Software\niinii" "" "$INSTDIR"
    WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayName" "niinii"
    WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayVersion" "${VERSION}"
    WriteRegStr HKCU "${UNINSTALL_KEY}" "Publisher" "Netdex"
    WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayIcon" "$INSTDIR\niinii.exe"
    WriteRegStr HKCU "${UNINSTALL_KEY}" "InstallLocation" "$INSTDIR"
    WriteRegStr HKCU "${UNINSTALL_KEY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
    WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoModify" 1
    WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoRepair" 1
    ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
    WriteRegDWORD HKCU "${UNINSTALL_KEY}" "EstimatedSize" $0
SectionEnd

; Settings (niinii.toml) and the window layout (imgui.ini) are kept.
Section Uninstall
    RMDir /r "$INSTDIR\data"
    Delete "$INSTDIR\niinii.exe"
    Delete "$INSTDIR\LICENSE"
    Delete "$INSTDIR\NOTICE"
    Delete "$INSTDIR\README.md"
    Delete "$INSTDIR\uninstall.exe"
    RMDir "$INSTDIR"
    Delete "$SMPROGRAMS\niinii.lnk"
    DeleteRegKey HKCU "${UNINSTALL_KEY}"
    DeleteRegKey HKCU "Software\niinii"
SectionEnd

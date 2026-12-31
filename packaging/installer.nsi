Unicode true
ManifestDPIAware true
; A drive root such as D:\ is an explicit choice on the directory page. The
; payload-name validation and marker-gated uninstaller below make it safe.
AllowRootDirInstall true

; Per-user installer, so no elevation is needed. The directory page lets the
; user pick any folder that does not collide with the payload (or an existing
; installation) as the location.
RequestExecutionLevel user
SetCompressor /SOLID lzma
SetOverwrite on
ShowInstDetails show
ShowUninstDetails show

!define APP_NAME "padmate lite"
!define APP_EXE "padmate-lite.exe"
!define APP_VERSION "0.2.13"
!define APP_PUBLISHER "padmate lite contributors"
!define UNINSTALL_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\padmate-lite"
!define RUN_KEY "Software\Microsoft\Windows\CurrentVersion\Run"
!define RUN_VALUE "padmate-lite"
!define INSTALL_MARKER ".padmate-lite-install"

BrandingText "padmate lite ${APP_VERSION}"
Name "${APP_NAME} ${APP_VERSION}"
Caption "${APP_NAME} 安装程序"
OutFile "..\dist\padmate-lite-${APP_VERSION}-setup.exe"
; The trailing backslash matters: without it NSIS appends the leaf name
; ("padmate lite") after a folder picked with Browse, so D:\padmate-lite would
; become D:\padmate-lite\padmate lite instead of installing into the chosen
; folder. A quoted trailing backslash disables that leaf-name reuse.
InstallDir "$LOCALAPPDATA\Programs\padmate lite\"
; Default to the existing location on interactive reinstall. Unlike a manual
; $INSTDIR assignment in .onInit, InstallDirRegKey respects a /D= override.
InstallDirRegKey HKCU "${UNINSTALL_KEY}" "InstallLocation"

!include "MUI2.nsh"
!include "LogicLib.nsh"
!include "x64.nsh"

VIProductVersion "0.2.13.0"
VIAddVersionKey "ProductName" "${APP_NAME}"
VIAddVersionKey "ProductVersion" "${APP_VERSION}"
VIAddVersionKey "FileDescription" "${APP_NAME} 安装程序"
VIAddVersionKey "FileVersion" "${APP_VERSION}"
VIAddVersionKey "LegalCopyright" "MIT License"
VIAddVersionKey "CompanyName" "${APP_PUBLISHER}"

!define MUI_ABORTWARNING
!define MUI_ICON "..\padmate-rs\assets\padmate.ico"
!define MUI_UNICON "..\padmate-rs\assets\padmate.ico"
!define MUI_FINISHPAGE_RUN "$INSTDIR\${APP_EXE}"
!define MUI_FINISHPAGE_RUN_TEXT "运行 ${APP_NAME}"

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_LICENSE "..\dist\LICENSE"
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES

!insertmacro MUI_LANGUAGE "SimpChinese"

!macro RemovePayload DIR
    Delete "${DIR}\${APP_EXE}"
    Delete "${DIR}\padmate-lite.ico"
    Delete "${DIR}\WebView2Loader.dll"
    Delete "${DIR}\README.md"
    Delete "${DIR}\LICENSE"
    RMDir /r "${DIR}\ui"
    RMDir /r "${DIR}\docs"
    Delete "${DIR}\uninstall.exe"
    Delete "${DIR}\${INSTALL_MARKER}"
!macroend

Function .onInit
    SetShellVarContext current
    SetRegView 64
    ${IfNot} ${RunningX64}
        MessageBox MB_OK|MB_ICONSTOP "${APP_NAME} 只支持 64 位 Windows。"
        Abort
    ${EndIf}
FunctionEnd

Function .onVerifyInstDir
    ; A folder previously created by this installer is always valid.
    IfFileExists "$INSTDIR\${INSTALL_MARKER}" valid

    ; Also allow an existing folder that contains unrelated files (for
    ; example D:\). Refuse only when one of our payload names already exists:
    ; installing would overwrite it, and uninstall could otherwise remove a
    ; user's item. Do not use FindFirst here: it reports "." and ".." as
    ; entries, which incorrectly made every existing empty folder invalid.
    IfFileExists "$INSTDIR\${APP_EXE}" conflict
    IfFileExists "$INSTDIR\padmate-lite.ico" conflict
    IfFileExists "$INSTDIR\WebView2Loader.dll" conflict
    IfFileExists "$INSTDIR\uninstall.exe" conflict
    IfFileExists "$INSTDIR\README.md" conflict
    IfFileExists "$INSTDIR\LICENSE" conflict
    IfFileExists "$INSTDIR\ui" conflict
    IfFileExists "$INSTDIR\docs" conflict
    Goto valid

conflict:
    MessageBox MB_OK|MB_ICONEXCLAMATION "所选文件夹里已有 ${APP_NAME} 要用的同名文件或文件夹。请换一个文件夹，或先移走这些项目。" IDOK
    Abort
valid:
FunctionEnd

Section "${APP_NAME}" SecMain
    SectionIn RO

    SetShellVarContext current
    SetRegView 64

    ; Stop a running copy so its exe and WebView2 loader are not locked.
    nsExec::ExecToStack `"$SYSDIR\taskkill.exe" /F /IM "${APP_EXE}"`
    Pop $0
    Pop $1
    Sleep 700

    ; Previous location, if this is an upgrade.
    ReadRegStr $R0 HKCU "${UNINSTALL_KEY}" "InstallLocation"

    SetOutPath "$INSTDIR"
    ; Marker first: lets a retry reuse this directory after an interrupted setup.
    FileOpen $0 "$INSTDIR\${INSTALL_MARKER}" w
    FileWrite $0 "${APP_VERSION}$\r$\n"
    FileClose $0

    File "..\dist\${APP_EXE}"
    File "..\dist\padmate-lite.ico"
    File "..\dist\WebView2Loader.dll"
    File "..\dist\README.md"
    File "..\dist\LICENSE"

    ; UI and docs are owned by the installer. Replace the whole trees on an
    ; in-place update so old hashed assets do not pile up across versions.
    RMDir /r "$INSTDIR\ui"
    RMDir /r "$INSTDIR\docs"
    SetOutPath "$INSTDIR\ui"
    File /r "..\dist\ui\*.*"
    SetOutPath "$INSTDIR\docs"
    File /r "..\dist\docs\*.*"
    SetOutPath "$INSTDIR"

    WriteUninstaller "$INSTDIR\uninstall.exe"

    ; Start-menu folder and desktop shortcut (per-user, portable location).
    CreateDirectory "$SMPROGRAMS\${APP_NAME}"
    CreateShortCut "$SMPROGRAMS\${APP_NAME}\${APP_NAME}.lnk" "$INSTDIR\${APP_EXE}" "" "$INSTDIR\padmate-lite.ico" 0 SW_SHOWNORMAL "" "padmate lite - 手柄快捷键映射器"
    CreateShortCut "$SMPROGRAMS\${APP_NAME}\卸载 ${APP_NAME}.lnk" "$INSTDIR\uninstall.exe" "" "$INSTDIR\uninstall.exe" 0 SW_SHOWNORMAL "" "卸载 padmate lite"
    CreateShortCut "$DESKTOP\${APP_NAME}.lnk" "$INSTDIR\${APP_EXE}" "" "$INSTDIR\padmate-lite.ico" 0 SW_SHOWNORMAL "" "padmate lite - 手柄快捷键映射器"

    ; Add/Remove Programs entry for this user.
    WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayName" "${APP_NAME}"
    WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayVersion" "${APP_VERSION}"
    WriteRegStr HKCU "${UNINSTALL_KEY}" "Publisher" "${APP_PUBLISHER}"
    WriteRegStr HKCU "${UNINSTALL_KEY}" "InstallLocation" "$INSTDIR"
    WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayIcon" "$INSTDIR\padmate-lite.ico"
    WriteRegStr HKCU "${UNINSTALL_KEY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
    WriteRegStr HKCU "${UNINSTALL_KEY}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
    WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoModify" 1
    WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoRepair" 1
    WriteRegDWORD HKCU "${UNINSTALL_KEY}" "EstimatedSize" 4096

    ; If "launch at sign-in" was turned on, keep it on and point it at the
    ; (possibly new) executable location with the tray-only flag. Leave a
    ; disabled setting untouched.
    ReadRegStr $R1 HKCU "${RUN_KEY}" "${RUN_VALUE}"
    ${If} $R1 != ""
        WriteRegStr HKCU "${RUN_KEY}" "${RUN_VALUE}" '"$INSTDIR\${APP_EXE}" --tray'
    ${EndIf}

    ; A reinstall may have chosen a different folder. Remove only a previous
    ; payload that carries our marker, never arbitrary files.
    ${If} $R0 != ""
    ${AndIf} $R0 != $INSTDIR
        IfFileExists "$R0\${INSTALL_MARKER}" old_clean old_done
old_clean:
        !insertmacro RemovePayload "$R0"
        RMDir "$R0"
old_done:
    ${EndIf}
SectionEnd

Function un.onInit
    SetShellVarContext current
    SetRegView 64
    ReadRegStr $0 HKCU "${UNINSTALL_KEY}" "InstallLocation"
    ${If} $0 != ""
        StrCpy $INSTDIR $0
    ${EndIf}
FunctionEnd

Section "Uninstall"
    SetShellVarContext current
    SetRegView 64

    nsExec::ExecToStack `"$SYSDIR\taskkill.exe" /F /IM "${APP_EXE}"`
    Pop $0
    Pop $1
    Sleep 700

    Delete "$DESKTOP\${APP_NAME}.lnk"
    RMDir /r "$SMPROGRAMS\${APP_NAME}"
    DeleteRegValue HKCU "${RUN_KEY}" "${RUN_VALUE}"
    DeleteRegKey HKCU "${UNINSTALL_KEY}"

    ; Only remove application files if our marker is present. Padmate lite
    ; keeps user data (profiles, config.json, state.json, radial.json, ...)
    ; next to the exe, so the uninstaller leaves those files in place.
    IfFileExists "$INSTDIR\${INSTALL_MARKER}" 0 uninstall_done
    !insertmacro RemovePayload "$INSTDIR"
    RMDir "$INSTDIR"
uninstall_done:
SectionEnd

; VoiceDeck minimal per-user installer (cross-built with makensis on Linux;
; replaces the tauri bundler cross-host path that is unsupported).
Unicode true
!define APPNAME "VoiceDeck"
!ifndef VERSION
!define VERSION "0.0.0-dev"
!endif
!ifndef PRODUCT_VERSION
!define PRODUCT_VERSION "0.0.0.0"
!endif
!ifndef BINARY
!define BINARY "..\target\x86_64-pc-windows-msvc\release\voicedeck.exe"
!endif
Name "${APPNAME}"
OutFile "VoiceDeck_${VERSION}_x64-setup.exe"
; Windows version resource: required by SignPath metadata restrictions and
; shown by Explorer and SmartScreen. PRODUCT_VERSION is numeric x.x.x.x.
VIProductVersion "${PRODUCT_VERSION}"
VIAddVersionKey "ProductName" "${APPNAME}"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "FileDescription" "VoiceDeck installer"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "CompanyName" "GooDAnDReaDY"
VIAddVersionKey "LegalCopyright" "GPL-3.0-or-later"
InstallDir "$LOCALAPPDATA\${APPNAME}"
RequestExecutionLevel user
SetCompressor /SOLID lzma
Icon "..\icons\icon.ico"
UninstallIcon "..\icons\icon.ico"

!define UNINST_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\${APPNAME}"
!define PROGID "VoiceDeck.AudioFile"

Page components
Page directory
Page instfiles
UninstPage uninstConfirm
UninstPage instfiles

; Remove our default-handler mapping only when it is still ours (#400).
!macro UNREGISTER_ASSOC EXT
  ReadRegStr $0 HKCU "Software\Classes\.${EXT}" ""
  StrCmp $0 "${PROGID}" 0 +2
    DeleteRegValue HKCU "Software\Classes\.${EXT}" ""
  DeleteRegValue HKCU "Software\Classes\.${EXT}\OpenWithProgids" "${PROGID}"
!macroend

; Register one extension in OpenWithProgids and (because the user ticked the
; optional section) as the current handler for that extension.
!macro REGISTER_ASSOC EXT
  WriteRegStr HKCU "Software\Classes\.${EXT}\OpenWithProgids" "${PROGID}" ""
  WriteRegStr HKCU "Software\Classes\.${EXT}" "" "${PROGID}"
!macroend

!macro RECORD_INSTALLED FILE
  WriteINIStr "$INSTDIR\voicedeck-install.ini" "files" "file$R0" "${FILE}"
  IntOp $R0 $R0 + 1
!macroend

; Install a CPU module only when the build produced it, and record it for the
; uninstaller in the same step. Enumerating ${DLL_DIR} at install time cannot
; work: on a user machine that path is the build host directory and does not
; exist, so no CPU module ever reached the manifest. A compile-time check also
; keeps the payload independent of how the host makensis expands wildcards.
; The separator must be a backslash: Windows makensis does not resolve the
; mixed slash form against a drive-letter DLL_DIR, which silently dropped every
; ggml-cpu-*.dll from the 0.2.8-0.2.10 installers (issue #318).
!macro INSTALL_CPU_MODULE NAME
  !if /FileExists "${DLL_DIR}\${NAME}"
    File "${DLL_DIR}\${NAME}"
    !insertmacro RECORD_INSTALLED "${NAME}"
  !endif
!macroend

; VoiceDeck must be closed before its program file is replaced or removed
; (#436). Windows refuses to open a running program for writing, so a locked
; voicedeck.exe means the app is still up. The file is only opened for
; appending: nothing is written or truncated. The updater starts this
; installer a moment before the app exits, so a lock is waited out instead
; of refused: two seconds when someone is at the screen (then a question),
; twenty when nobody is (updater, scripts), and then a clean stop with
; nothing changed.
!macro WAIT_FOR_APP_TO_CLOSE
  !define WAIT_UID ${__LINE__}
  StrCpy $7 2
  IfSilent app_wait_silent_${WAIT_UID} app_wait_limit_${WAIT_UID}
app_wait_silent_${WAIT_UID}:
  StrCpy $7 20
app_wait_limit_${WAIT_UID}:
  StrCpy $8 0
app_wait_check_${WAIT_UID}:
  IfFileExists "$INSTDIR\voicedeck.exe" 0 app_wait_closed_${WAIT_UID}
  ClearErrors
  FileOpen $9 "$INSTDIR\voicedeck.exe" a
  IfErrors app_wait_locked_${WAIT_UID} 0
  FileClose $9
  Goto app_wait_closed_${WAIT_UID}
app_wait_locked_${WAIT_UID}:
  IntCmp $8 $7 app_wait_ask_${WAIT_UID} 0 app_wait_ask_${WAIT_UID}
  IntOp $8 $8 + 1
  Sleep 1000
  Goto app_wait_check_${WAIT_UID}
app_wait_ask_${WAIT_UID}:
  IfSilent app_wait_abort_${WAIT_UID} 0
  MessageBox MB_OKCANCEL|MB_ICONEXCLAMATION "VoiceDeck is running.$\r$\n$\r$\nQuit it from its tray icon, then press OK to continue. Cancel stops here; nothing has been changed." IDOK app_wait_again_${WAIT_UID} IDCANCEL app_wait_abort_${WAIT_UID}
  Goto app_wait_abort_${WAIT_UID}
app_wait_again_${WAIT_UID}:
  StrCpy $8 0
  Goto app_wait_check_${WAIT_UID}
app_wait_abort_${WAIT_UID}:
  SetErrorLevel 2
  Abort
app_wait_closed_${WAIT_UID}:
  !undef WAIT_UID
!macroend

Section "Install" SEC_INSTALL
  SectionIn RO
  SetOutPath "$INSTDIR"
  !insertmacro WAIT_FOR_APP_TO_CLOSE
  StrCpy $R0 1
  ; Rebuild the manifest on every install so stale keys from an older
  ; build never survive an upgrade.
  Delete "$INSTDIR\voicedeck-install.ini"
  File "${BINARY}"
  !insertmacro RECORD_INSTALLED "voicedeck.exe"
  ; Project license and third-party attribution travel with every installer
  ; and are recorded in the uninstall manifest (#596).
  File "..\..\LICENSE"
  !insertmacro RECORD_INSTALLED "LICENSE"
  File "..\..\THIRD_PARTY.md"
  !insertmacro RECORD_INSTALLED "THIRD_PARTY.md"
!ifdef DLL_DIR
  ; Dynamic-backend base: transcribe/ggml + CPU modules only. CUDA and
  ; Vulkan backend modules are installed on demand from Runtime components.
  File "${DLL_DIR}\transcribe.dll"
  !insertmacro RECORD_INSTALLED "transcribe.dll"
  File "${DLL_DIR}\ggml.dll"
  !insertmacro RECORD_INSTALLED "ggml.dll"
  File "${DLL_DIR}\ggml-base.dll"
  !insertmacro RECORD_INSTALLED "ggml-base.dll"
  ; Only our own CPU modules are installed and recorded; a new ggml variant
  ; name has to be added to this list. Unknown user files in the install
  ; folder are never touched.
  !insertmacro INSTALL_CPU_MODULE "ggml-cpu.dll"
  !insertmacro INSTALL_CPU_MODULE "ggml-cpu-alderlake.dll"
  !insertmacro INSTALL_CPU_MODULE "ggml-cpu-cannonlake.dll"
  !insertmacro INSTALL_CPU_MODULE "ggml-cpu-cascadelake.dll"
  !insertmacro INSTALL_CPU_MODULE "ggml-cpu-haswell.dll"
  !insertmacro INSTALL_CPU_MODULE "ggml-cpu-icelake.dll"
  !insertmacro INSTALL_CPU_MODULE "ggml-cpu-sandybridge.dll"
  !insertmacro INSTALL_CPU_MODULE "ggml-cpu-skylakex.dll"
  !insertmacro INSTALL_CPU_MODULE "ggml-cpu-sse42.dll"
  !insertmacro INSTALL_CPU_MODULE "ggml-cpu-x64.dll"
  File "${DLL_DIR}\msvcp140.dll"
  !insertmacro RECORD_INSTALLED "msvcp140.dll"
  File "${DLL_DIR}\vcruntime140.dll"
  !insertmacro RECORD_INSTALLED "vcruntime140.dll"
  File "${DLL_DIR}\vcruntime140_1.dll"
  !insertmacro RECORD_INSTALLED "vcruntime140_1.dll"
!endif
!ifdef CUDA_DLL_DIR
  ; CUDA runtime required by the cuda-enabled build (NVIDIA only).
  File "${CUDA_DLL_DIR}\cudart64_13.dll"
  !insertmacro RECORD_INSTALLED "cudart64_13.dll"
  File "${CUDA_DLL_DIR}\cublas64_13.dll"
  !insertmacro RECORD_INSTALLED "cublas64_13.dll"
  File "${CUDA_DLL_DIR}\cublasLt64_13.dll"
  !insertmacro RECORD_INSTALLED "cublasLt64_13.dll"
!endif
  WriteUninstaller "$INSTDIR\uninstall.exe"
  CreateShortcut "$DESKTOP\${APPNAME}.lnk" "$INSTDIR\voicedeck.exe"
  CreateDirectory "$SMPROGRAMS\${APPNAME}"
  CreateShortcut "$SMPROGRAMS\${APPNAME}\${APPNAME}.lnk" "$INSTDIR\voicedeck.exe"
  CreateShortcut "$SMPROGRAMS\${APPNAME}\Uninstall ${APPNAME}.lnk" "$INSTDIR\uninstall.exe"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\${APPNAME}" "DisplayName" "${APPNAME}"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\${APPNAME}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\${APPNAME}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\${APPNAME}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\${APPNAME}" "DisplayIcon" "$INSTDIR\voicedeck.exe"
  ; The updater exits the app right after launching this installer, so the
  ; installer brings the new version up (silent update and manual install).
  ; Single-instance handles an already running app.
  ; Detached start: the updater waits for the installer, not for the
  ; tray app that lives for hours (audit M3).
  ExecShell open "$INSTDIR\voicedeck.exe"
SectionEnd

; Optional and unchecked by default: the user chooses this explicitly on the
; components page, so we never take over a handler silently (#400).
Section /o "Associate audio and video files with VoiceDeck" SEC_ASSOC
  WriteRegStr HKCU "Software\Classes\${PROGID}" "" "VoiceDeck audio file"
  WriteRegStr HKCU "Software\Classes\${PROGID}\DefaultIcon" "" "$INSTDIR\voicedeck.exe,0"
  WriteRegStr HKCU "Software\Classes\${PROGID}\shell\open\command" "" '"$INSTDIR\voicedeck.exe" "%1"'
  WriteRegStr HKCU "Software\Classes\${PROGID}\shell\play\command" "" '"$INSTDIR\voicedeck.exe" "%1"'
  !insertmacro REGISTER_ASSOC "wav"
  !insertmacro REGISTER_ASSOC "mp3"
  !insertmacro REGISTER_ASSOC "m4a"
  !insertmacro REGISTER_ASSOC "flac"
  !insertmacro REGISTER_ASSOC "ogg"
  !insertmacro REGISTER_ASSOC "opus"
  !insertmacro REGISTER_ASSOC "mp4"
  !insertmacro REGISTER_ASSOC "mkv"
  !insertmacro REGISTER_ASSOC "mov"
  !insertmacro REGISTER_ASSOC "webm"
SectionEnd

Section "Uninstall"
  ; The same rule as for installing: a running app keeps its files.
  !insertmacro WAIT_FOR_APP_TO_CLOSE
  ; Delete only files recorded by this installer (including future CPU
  ; modules). Legacy installs made before the manifest existed use the old
  ; fixed list; never use a wildcard in an existing folder.
  IfFileExists "$INSTDIR\voicedeck-install.ini" manifest_present legacy_cleanup

manifest_present:
  StrCpy $R1 1
  manifest_delete_loop:
    ReadINIStr $0 "$INSTDIR\voicedeck-install.ini" "files" "file$R1"
    StrCmp $0 "" manifest_delete_done
    Delete "$INSTDIR\$0"
    IntOp $R1 $R1 + 1
    Goto manifest_delete_loop
  manifest_delete_done:
  Delete "$INSTDIR\voicedeck-install.ini"
  Goto files_done

legacy_cleanup:
  Delete "$INSTDIR\voicedeck.exe"
  Delete "$INSTDIR\transcribe.dll"
  Delete "$INSTDIR\ggml.dll"
  Delete "$INSTDIR\ggml-base.dll"
  Delete "$INSTDIR\ggml-cpu.dll"
  Delete "$INSTDIR\ggml-cpu-alderlake.dll"
  Delete "$INSTDIR\ggml-cpu-cannonlake.dll"
  Delete "$INSTDIR\ggml-cpu-cascadelake.dll"
  Delete "$INSTDIR\ggml-cpu-haswell.dll"
  Delete "$INSTDIR\ggml-cpu-icelake.dll"
  Delete "$INSTDIR\ggml-cpu-sandybridge.dll"
  Delete "$INSTDIR\ggml-cpu-skylakex.dll"
  Delete "$INSTDIR\ggml-cpu-sse42.dll"
  Delete "$INSTDIR\ggml-cpu-x64.dll"
  Delete "$INSTDIR\msvcp140.dll"
  Delete "$INSTDIR\vcruntime140.dll"
  Delete "$INSTDIR\vcruntime140_1.dll"
  Delete "$INSTDIR\ggml-cuda.dll"
  Delete "$INSTDIR\ggml-vulkan.dll"
  Delete "$INSTDIR\cudart64_13.dll"
  Delete "$INSTDIR\cublas64_13.dll"
  Delete "$INSTDIR\cublasLt64_13.dll"

files_done:
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"
  Delete "$DESKTOP\${APPNAME}.lnk"
  Delete "$SMPROGRAMS\${APPNAME}\${APPNAME}.lnk"
  Delete "$SMPROGRAMS\${APPNAME}\Uninstall ${APPNAME}.lnk"
  RMDir "$SMPROGRAMS\${APPNAME}"
  ; The app writes an autostart Run value plus a StartupApproved marker;
  ; uninstalling must remove both or Windows keeps a stale startup entry.
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "${APPNAME}"
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run" "${APPNAME}"
  ; File associations (#400): remove our ProgID and only our own mappings.
  !insertmacro UNREGISTER_ASSOC "wav"
  !insertmacro UNREGISTER_ASSOC "mp3"
  !insertmacro UNREGISTER_ASSOC "m4a"
  !insertmacro UNREGISTER_ASSOC "flac"
  !insertmacro UNREGISTER_ASSOC "ogg"
  !insertmacro UNREGISTER_ASSOC "opus"
  !insertmacro UNREGISTER_ASSOC "mp4"
  !insertmacro UNREGISTER_ASSOC "mkv"
  !insertmacro UNREGISTER_ASSOC "mov"
  !insertmacro UNREGISTER_ASSOC "webm"
  DeleteRegKey HKCU "Software\Classes\${PROGID}"
  DeleteRegKey HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\${APPNAME}"
SectionEnd

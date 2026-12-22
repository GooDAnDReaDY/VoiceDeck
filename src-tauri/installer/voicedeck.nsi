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
; Runtime path used to enumerate CPU modules for the install manifest.
; Production builds use DLL_DIR; the Wine smoke test passes a Z: path.
!ifdef DLL_DIR
!ifndef DLL_MANIFEST_DIR
!define DLL_MANIFEST_DIR "${DLL_DIR}"
!endif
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

Page directory
Page instfiles
UninstPage uninstConfirm
UninstPage instfiles

!macro RECORD_INSTALLED FILE
  WriteINIStr "$INSTDIR\voicedeck-install.ini" "files" "file$R0" "${FILE}"
  IntOp $R0 $R0 + 1
!macroend

Section "Install"
  SetOutPath "$INSTDIR"
  StrCpy $R0 1
  ; Rebuild the manifest on every install so stale keys from an older
  ; build never survive an upgrade.
  Delete "$INSTDIR\voicedeck-install.ini"
  File "${BINARY}"
  !insertmacro RECORD_INSTALLED "voicedeck.exe"
!ifdef DLL_DIR
  ; Dynamic-backend base: transcribe/ggml + CPU modules only. CUDA and
  ; Vulkan backend modules are installed on demand from Runtime components.
  File "${DLL_DIR}\transcribe.dll"
  !insertmacro RECORD_INSTALLED "transcribe.dll"
  File "${DLL_DIR}\ggml.dll"
  !insertmacro RECORD_INSTALLED "ggml.dll"
  File "${DLL_DIR}\ggml-base.dll"
  !insertmacro RECORD_INSTALLED "ggml-base.dll"
  ; Record only files from our source directory, never unrelated files that
  ; may already exist in a user-selected install folder.
  FindFirst $1 $2 "${DLL_MANIFEST_DIR}\ggml-cpu*.dll"
  cpu_manifest_loop:
    StrCmp $2 "" cpu_manifest_done
    !insertmacro RECORD_INSTALLED "$2"
    FindNext $1 $2
    Goto cpu_manifest_loop
  cpu_manifest_done:
  FindClose $1
  ; A wildcard here does not expand under a POSIX makensis (the backslash is
  ; not a path separator for globbing), which silently dropped ggml-cpu.dll
  ; from the 0.2.8 test installers. List every CPU module explicitly and let
  ; /nonfatal skip the variants this build does not produce.
  File /nonfatal "${DLL_DIR}\ggml-cpu.dll"
  File /nonfatal "${DLL_DIR}\ggml-cpu-alderlake.dll"
  File /nonfatal "${DLL_DIR}\ggml-cpu-cannonlake.dll"
  File /nonfatal "${DLL_DIR}\ggml-cpu-cascadelake.dll"
  File /nonfatal "${DLL_DIR}\ggml-cpu-haswell.dll"
  File /nonfatal "${DLL_DIR}\ggml-cpu-icelake.dll"
  File /nonfatal "${DLL_DIR}\ggml-cpu-sandybridge.dll"
  File /nonfatal "${DLL_DIR}\ggml-cpu-skylakex.dll"
  File /nonfatal "${DLL_DIR}\ggml-cpu-sse42.dll"
  File /nonfatal "${DLL_DIR}\ggml-cpu-x64.dll"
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

Section "Uninstall"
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
  DeleteRegKey HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\${APPNAME}"
SectionEnd

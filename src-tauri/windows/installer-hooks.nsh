; Hooks into Tauri's NSIS installer (bundle.windows.nsis.installerHooks).
;
; voxctrl.exe, webgpu_dawn.dll, dxcompiler.dll and the sidecars are linked
; against Microsoft's Visual C++ runtime, which a fresh Windows does not have:
; without it the app stops with "MSVCP140_1.dll was not found". The runtime is
; closed source, so like dxil.dll it is not bundled (see
; packaging/third-party-licenses/windows-webgpu/README.txt). When it is missing
; or too old, Microsoft's own installer is downloaded from Microsoft and run.
; It is machine-wide, so Windows asks for permission.
;
; This is a 32-bit installer: `Sysnative` is how it reaches the real System32.
;
; The "Windows installer" job in ci.yml runs this on a Windows without the
; runtime (tests/windows-installer).

!define VCRUNTIME_URL "https://aka.ms/vc14/vc_redist.x64.exe"
; Code built with Visual Studio 2022 17.10 or later crashes in std::mutex on a
; runtime older than this one.
!define VCRUNTIME_MIN_MINOR 40

; Sets $0 to 1 when every runtime file VoxCtrl needs is there and new enough.
!macro CheckVcRuntime
  StrCpy $0 0
  ${If} ${FileExists} "$WINDIR\Sysnative\msvcp140.dll"
  ${AndIf} ${FileExists} "$WINDIR\Sysnative\msvcp140_1.dll"
  ${AndIf} ${FileExists} "$WINDIR\Sysnative\msvcp140_atomic_wait.dll"
  ${AndIf} ${FileExists} "$WINDIR\Sysnative\vcruntime140.dll"
  ${AndIf} ${FileExists} "$WINDIR\Sysnative\vcruntime140_1.dll"
    ClearErrors
    GetDLLVersion "$WINDIR\Sysnative\msvcp140.dll" $1 $2
    ${IfNot} ${Errors}
      IntOp $1 $1 & 0xFFFF
      ${If} $1 >= ${VCRUNTIME_MIN_MINOR}
        StrCpy $0 1
      ${EndIf}
    ${EndIf}
  ${EndIf}
!macroend

!macro NSIS_HOOK_POSTINSTALL
  !insertmacro CheckVcRuntime
  ${If} $0 = 0
    InitPluginsDir
    DetailPrint "Downloading the Microsoft Visual C++ runtime..."
    nsExec::ExecToLog '"$WINDIR\Sysnative\curl.exe" --fail --location --silent --show-error --retry 2 --connect-timeout 20 --output "$PLUGINSDIR\vc_redist.x64.exe" "${VCRUNTIME_URL}"'
    Pop $1
    ${If} $1 == "0"
      DetailPrint "Installing the Microsoft Visual C++ runtime..."
      ${If} ${Silent}
        ExecWait '"$PLUGINSDIR\vc_redist.x64.exe" /install /quiet /norestart' $1
      ${Else}
        ExecWait '"$PLUGINSDIR\vc_redist.x64.exe" /install /passive /norestart' $1
      ${EndIf}
    ${EndIf}
    DetailPrint "Finished with code $1"
    ; What counts is whether the files are there now, not the exit code: it is
    ; also non-zero for "restart needed" and "a newer version is installed".
    !insertmacro CheckVcRuntime
    ${If} $0 = 0
      MessageBox MB_ICONEXCLAMATION|MB_YESNO "VoxCtrl is installed, but it can't start yet: it needs the Microsoft Visual C++ runtime, which could not be installed.$\r$\n$\r$\nYou can get it from Microsoft and then start VoxCtrl:$\r$\n${VCRUNTIME_URL}$\r$\n$\r$\nDownload it now?" /SD IDNO IDNO vcruntime_done
      ExecShell "open" "${VCRUNTIME_URL}"
    ${EndIf}
    vcruntime_done:
  ${EndIf}
!macroend

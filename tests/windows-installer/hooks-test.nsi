; The smallest installer that runs VoxCtrl's hooks the way Tauri's does: 32-bit,
; not elevated, from the install section. Used by ci.yml; see run.ps1.
Unicode true
!include LogicLib.nsh
!include "..\..\src-tauri\windows\installer-hooks.nsh"

Name "VoxCtrl installer hooks test"
OutFile "hooks-test.exe"
RequestExecutionLevel user

Page instfiles

Section Install
  !insertmacro NSIS_HOOK_POSTINSTALL
SectionEnd

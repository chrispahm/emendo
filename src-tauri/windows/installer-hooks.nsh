; Hooks of the NSIS installer (bundle.windows.nsis.installerHooks).

; Emendo registers itself to start at login (HKCU\...\Run, see
; platform/windows/theme.rs); the entry must not outlive the app.
!macro NSIS_HOOK_POSTUNINSTALL
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "Emendo"
!macroend

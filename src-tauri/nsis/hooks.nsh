; Veilr NSIS installer hooks (Tauri `bundle.windows.nsis.installerHooks`).

; A5-06 (F-PR-06): the uninstaller removes the launch-at-startup entry that
; src-tauri/src/autostart.rs writes, so Windows doesn't try to start a removed app at sign-in.
; The value name is the app name set in src-tauri/src/autostart.rs.
!macro NSIS_HOOK_PREUNINSTALL
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "Veilr"
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run" "Veilr"
!macroend

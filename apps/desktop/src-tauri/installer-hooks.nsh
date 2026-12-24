!macro NSIS_HOOK_POSTINSTALL
  ExecWait '"$INSTDIR\xisdesk-desktop.exe" --install-service'
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  ExecWait '"$INSTDIR\xisdesk-desktop.exe" --uninstall-service'
!macroend

!macro NSIS_HOOK_PREINSTALL
  ; Detener el servicio y cerrar cualquier instancia abierta (UI o --system-agent)
  ; antes de sobrescribir xisdesk-desktop.exe para evitar avisos de archivo en uso.
  ExecWait 'sc stop XisDeskService'
  ExecWait 'taskkill /F /IM xisdesk-desktop.exe'
  Sleep 800
!macroend

!macro NSIS_HOOK_POSTINSTALL
  ; Limpiar posible instalación anterior en modo currentUser (%LOCALAPPDATA%\XisDesk)
  ; para evitar que el acceso directo viejo abra la versión anterior en bucle.
  ; Nota: NO se toca HKCU\...\Run\XisDesk para conservar intacto el inicio automático.
  SetShellVarContext current
  IfFileExists "$LOCALAPPDATA\XisDesk\xisdesk-desktop.exe" 0 +7
    IfFileExists "$LOCALAPPDATA\XisDesk\uninstall.exe" 0 +2
      ExecWait '"$LOCALAPPDATA\XisDesk\uninstall.exe" /S _?=$LOCALAPPDATA\XisDesk'
    RMDir /r "$LOCALAPPDATA\XisDesk"
    Delete "$DESKTOP\XisDesk.lnk"
    RMDir /r "$SMPROGRAMS\XisDesk"
    DeleteRegKey HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\XisDesk"
  SetShellVarContext all

  ; Asegurar que los accesos directos públicos apunten al nuevo ejecutable instalado.
  CreateShortCut "$DESKTOP\XisDesk.lnk" "$INSTDIR\xisdesk-desktop.exe"
  CreateDirectory "$SMPROGRAMS\XisDesk"
  CreateShortCut "$SMPROGRAMS\XisDesk\XisDesk.lnk" "$INSTDIR\xisdesk-desktop.exe"

  ; Instalar o actualizar e iniciar de inmediato el servicio elevado (XisDeskService).
  ExecWait '"$INSTDIR\xisdesk-desktop.exe" --install-service'
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  ExecWait '"$INSTDIR\xisdesk-desktop.exe" --uninstall-service'
!macroend

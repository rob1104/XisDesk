!macro NSIS_HOOK_POSTINSTALL
  ; Limpiar posible instalación anterior en modo currentUser (%LOCALAPPDATA%\XisDesk)
  ; para evitar que el acceso directo viejo abra la versión anterior en bucle.
  SetShellVarContext current
  IfFileExists "$LOCALAPPDATA\XisDesk\xisdesk-desktop.exe" 0 +8
    ExecWait 'taskkill /F /IM xisdesk-desktop.exe'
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

  ; Instalar o actualizar el servicio elevado de Windows (XisDeskService).
  ExecWait '"$INSTDIR\xisdesk-desktop.exe" --install-service'
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  ExecWait '"$INSTDIR\xisdesk-desktop.exe" --uninstall-service'
!macroend

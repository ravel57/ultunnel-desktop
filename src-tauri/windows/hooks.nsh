; Хуки и кастомизация NSIS-установщика ULtunnel для Windows.
; Подключается Tauri до MultiUser.nsh, поэтому переопределения текстов
; страницы выбора режима установки применяются напрямую.

!define MULTIUSER_INSTALLMODEPAGE_TEXT_TOP "$(ultunnelInstallModeTop)"
!define MULTIUSER_INSTALLMODEPAGE_TEXT_ALLUSERS "$(ultunnelInstallModeAllUsers)"
!define MULTIUSER_INSTALLMODEPAGE_TEXT_CURRENTUSER "$(ultunnelInstallModeCurrentUser)"

!macro NSIS_HOOK_POSTINSTALL
  ; Сохраняем режим подключения по умолчанию рядом с ultunnel-desktop.exe.
  ; При первом запуске (или обновлении со старого config.json без connection_mode)
  ; приложение автоматически выберет TUN для установки в Program Files (AllUsers)
  ; или Прокси для установки в AppData (CurrentUser).
  Push $R9
  ClearErrors
  FileOpen $R9 "$INSTDIR\install-defaults.json" w
  ${IfNot} ${Errors}
    ${If} $MultiUser.InstallMode == "AllUsers"
      FileWrite $R9 '{"connection_mode":"tun"}'
    ${Else}
      FileWrite $R9 '{"connection_mode":"proxy","system_proxy":true}'
    ${EndIf}
    FileClose $R9
  ${EndIf}
  Pop $R9
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  ; Удаляем файл настроек по умолчанию до RMDir "$INSTDIR", чтобы папка удалилась чисто.
  Delete "$INSTDIR\install-defaults.json"
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  ; Если пользователь выбрал удаление данных приложения, чистим и старую папку ru.ravel.ultunnel-macos.
  ${If} $DeleteAppDataCheckboxState = 1
  ${AndIf} $UpdateMode <> 1
    SetShellVarContext current
    RmDir /r "$APPDATA\ru.ravel.ultunnel-macos"
    RmDir /r "$LOCALAPPDATA\ru.ravel.ultunnel-macos"
  ${EndIf}
!macroend

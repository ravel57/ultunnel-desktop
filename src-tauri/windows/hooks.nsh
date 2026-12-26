; Хуки и кастомизация NSIS-установщика ULtunnel для Windows.
; Подключается Tauri до MultiUser.nsh, поэтому переопределения текстов
; страницы выбора режима установки применяются напрямую.

!define MULTIUSER_INSTALLMODEPAGE_TEXT_TOP "$(ultunnelInstallModeTop)"
!define MULTIUSER_INSTALLMODEPAGE_TEXT_ALLUSERS "$(ultunnelInstallModeAllUsers)"
!define MULTIUSER_INSTALLMODEPAGE_TEXT_CURRENTUSER "$(ultunnelInstallModeCurrentUser)"

; При запуске без прав администратора пробуем один раз запросить UAC:
; - если пользователь подтвердил UAC — запускается повышенная копия установщика с выбором режима;
; - если пользователь отклонил UAC (или прав админа нет) — установщик НЕ прерывается,
;   а продолжает работу в режиме CurrentUser (AppData + только прокси по умолчанию).
!define MUI_CUSTOMFUNCTION_GUIINIT UltunnelOnGuiInit
!define MUI_CUSTOMFUNCTION_UNGUIINIT un.UltunnelOnGuiInit

; Раскрывается из languages/Russian.nsh после подключения MultiUser.nsh и объявления
; переменных шаблона Tauri ($PassiveMode, $UpdateMode, ${UNINSTKEY}).
!macro ULTUNNEL_ELEVATION_SETUP
  ; Переопределяем `RequestExecutionLevel highest` из MultiUser.nsh на `user`, чтобы при отказе
  ; от UAC Windows не прерывала запуск установщика — он запускается без прав админа и ставит
  ; приложение в AppData с режимом прокси по умолчанию.
  RequestExecutionLevel user

  Function UltunnelOnGuiInit
    ${If} $MultiUser.Privileges == "Admin"
    ${OrIf} $MultiUser.Privileges == "Power"
      Return
    ${EndIf}
    ${If} ${Silent}
      Return
    ${EndIf}

    Push $0
    Push $1
    Push $2

    ; В пассивном/обновляющем режиме (/P, /UPDATE) запрашиваем UAC только если
    ; приложение уже установлено в Program Files (HKLM).
    ${If} $PassiveMode = 1
    ${OrIf} $UpdateMode = 1
      ReadRegStr $0 HKLM "${UNINSTKEY}" "UninstallString"
      ${If} $0 == ""
        Pop $2
        Pop $1
        Pop $0
        Return
      ${EndIf}
    ${EndIf}

    ClearErrors
    ${GetOptions} $CMDLINE "/NoElevate" $0
    ${IfNot} ${Errors}
      Pop $2
      Pop $1
      Pop $0
      Return
    ${EndIf}

    ClearErrors
    ${GetOptions} $CMDLINE "/CurrentUser" $0
    ${IfNot} ${Errors}
      Pop $2
      Pop $1
      Pop $0
      Return
    ${EndIf}

    ${GetParameters} $1
    ${If} $1 != ""
      StrCpy $2 "/NoElevate $1"
    ${Else}
      StrCpy $2 "/NoElevate"
    ${EndIf}

    System::Call 'shell32::ShellExecuteW(p 0, w "runas", w "$EXEPATH", w r2, p 0, i 1) p.r0'
    ${If} $0 > 32
      Pop $2
      Pop $1
      Pop $0
      Quit
    ${EndIf}

    ; UAC отклонён — продолжаем установку для текущего пользователя (AppData + режим прокси).
    Call MultiUser.InstallMode.CurrentUser

    Pop $2
    Pop $1
    Pop $0
  FunctionEnd

  Function un.UltunnelOnGuiInit
    ${If} $MultiUser.Privileges == "Admin"
    ${OrIf} $MultiUser.Privileges == "Power"
      Return
    ${EndIf}
    ${If} ${Silent}
      Return
    ${EndIf}

    Push $0
    Push $1
    Push $2

    ClearErrors
    ${GetOptions} $CMDLINE "/NoElevate" $0
    ${IfNot} ${Errors}
      Pop $2
      Pop $1
      Pop $0
      Return
    ${EndIf}

    ; Если приложение было установлено для всех пользователей (HKLM / Program Files),
    ; запрашиваем UAC для удаления службы и файлов из Program Files.
    ReadRegStr $0 HKLM "${UNINSTKEY}" "UninstallString"
    ${If} $0 != ""
      ${GetParameters} $1
      ${If} $1 != ""
        StrCpy $2 "/NoElevate $1"
      ${Else}
        StrCpy $2 "/NoElevate"
      ${EndIf}
      System::Call 'shell32::ShellExecuteW(p 0, w "runas", w "$EXEPATH", w r2, p 0, i 1) p.r0'
      ${If} $0 > 32
        Pop $2
        Pop $1
        Pop $0
        Quit
      ${EndIf}
    ${EndIf}

    Pop $2
    Pop $1
    Pop $0
  FunctionEnd
!macroend

!macro NSIS_HOOK_PREINSTALL
  ; При переходе со старой portable-сборки (NSIS ранее не устанавливался) клиент передаёт /UPDATE,
  ; из-за чего NSIS пропустил бы создание ярлыков в Пуске и на Рабочем столе. Сбрасываем UpdateMode,
  ; если в реестре нет следов предыдущей NSIS-установки.
  ${If} $UpdateMode = 1
    Push $0
    ReadRegStr $0 SHCTX "${UNINSTKEY}" "UninstallString"
    ${If} $0 == ""
      StrCpy $UpdateMode 0
    ${EndIf}
    Pop $0
  ${EndIf}

  ; При обновлении AllUsers-установки сначала штатно останавливаем службу.
  ${If} $MultiUser.InstallMode == "AllUsers"
    Push $0
    nsExec::Exec '"$SYSDIR\sc.exe" stop UltunnelService'
    Pop $0
    ${If} $0 == 0
      Sleep 800
    ${EndIf}
    Pop $0
  ${EndIf}

  ; Гарантированно завершаем ultunnel-desktop.exe и sing-box.exe (включая дочерние процессы),
  ; иначе Windows блокирует перезапись "$INSTDIR\sing-box.exe" и "$INSTDIR\libcronet.dll"
  ; (например, если sing-box.exe был запущен старой версией, в режиме прокси или служба ещё не успела его погасить).
  Push $0
  nsExec::Exec '"$SYSDIR\taskkill.exe" /F /T /IM ${MAINBINARYNAME}.exe'
  Pop $0
  nsExec::Exec '"$SYSDIR\taskkill.exe" /F /T /IM sing-box.exe'
  Pop $0
  Sleep 500
  Pop $0
!macroend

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

  ; Для установки с правами администратора (AllUsers) регистрируем службу UltunnelService
  ; прямо в папке установки ($INSTDIR) и удаляем устаревшую папку C:\ProgramData\Ultunnel.
  ${If} $MultiUser.InstallMode == "AllUsers"
    Push $0
    nsExec::Exec '"$SYSDIR\sc.exe" create UltunnelService binPath= "\"$INSTDIR\ultunnel-desktop.exe\" --service" start= auto DisplayName= "ULtunnel Service"'
    Pop $0
    nsExec::Exec '"$SYSDIR\sc.exe" config UltunnelService binPath= "\"$INSTDIR\ultunnel-desktop.exe\" --service" start= auto DisplayName= "ULtunnel Service"'
    Pop $0
    nsExec::Exec '"$SYSDIR\sc.exe" description UltunnelService "Runs ULtunnel sing-box VPN core without repeated UAC prompts."'
    Pop $0
    nsExec::Exec '"$SYSDIR\sc.exe" failure UltunnelService reset= 86400 actions= restart/5000/restart/5000/restart/5000'
    Pop $0
    nsExec::Exec '"$SYSDIR\sc.exe" start UltunnelService'
    Pop $0
    Pop $0

    ; Убираем устаревшую папку службы из ProgramData (если оставалась от старых сборок).
    IfFileExists "$COMMONAPPDATA\Ultunnel\*.*" 0 +2
      RmDir /r "$COMMONAPPDATA\Ultunnel"
  ${EndIf}
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  ; Останавливаем и удаляем службу до проверки запущенного exe и удаления файлов.
  ${If} $MultiUser.InstallMode == "AllUsers"
    Push $0
    nsExec::Exec '"$SYSDIR\sc.exe" stop UltunnelService'
    Pop $0
    ${If} $0 == 0
      Sleep 800
    ${EndIf}
    nsExec::Exec '"$SYSDIR\sc.exe" delete UltunnelService'
    Pop $0
    Pop $0
  ${EndIf}

  ; Гарантированно завершаем ultunnel-desktop.exe и sing-box.exe до удаления файлов из $INSTDIR.
  Push $0
  nsExec::Exec '"$SYSDIR\taskkill.exe" /F /T /IM ${MAINBINARYNAME}.exe'
  Pop $0
  nsExec::Exec '"$SYSDIR\taskkill.exe" /F /T /IM sing-box.exe'
  Pop $0
  Sleep 500
  Pop $0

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

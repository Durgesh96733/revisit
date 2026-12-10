; Revisit NSIS hooks.
;
; Uninstall: Tauri's uninstaller asks "Delete the application data?" (off by
; default). If the owner ticks it, the encrypted database and its
; DPAPI-protected key are removed with the app's data folder, which makes
; any copy of the old file unreadable. Here we also remove the WhatsApp
; Cloud API token from Windows Credential Manager. If the box is not
; ticked, everything is kept for a reinstall.

!macro NSIS_HOOK_POSTUNINSTALL
  ${If} $DeleteAppDataCheckboxState = 1
    nsExec::Exec 'cmdkey /delete:"Revisit/${BUNDLEID}/whatsapp-cloud-token"'
    Pop $0
  ${EndIf}
!macroend

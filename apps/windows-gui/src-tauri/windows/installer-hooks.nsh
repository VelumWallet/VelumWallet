; Velum Wallet NSIS installer hooks.
;
; 1. Rename stability: the product name shown by the installer is
;    "Velum Wallet", so the default NSIS per-user install directory would
;    be "$LOCALAPPDATA\${PRODUCTNAME}". Existing installs keep their
;    wallets in "%LOCALAPPDATA%\Privacy Wallet\data\wallets", so the
;    default per-user install directory is pinned to the existing folder
;    "%LOCALAPPDATA%\Privacy Wallet". A different directory chosen by the
;    user on the directory page, or passed with /D=, is left alone. The
;    app itself also falls back to the old folder when it finds wallets
;    there (wallet_core::runtime_paths::resolve_wallet_dir).
;
; 2. Running backends: install (upgrade) and uninstall first stop the
;    GUI and backend processes whose executables live under $INSTDIR
;    (path-scoped, so a user's own Tor Browser tor.exe elsewhere is
;    never touched). If they cannot be stopped, the user is asked
;    before continuing; silent runs abort instead of half-upgrading.
;
; 3. Uninstall data handling: wallet and runtime data are NEVER silently
;    deleted. Interactive uninstall asks, defaulting to "keep", with an
;    explicit irreversibility warning. Silent uninstall keeps the data
;    unless the operator passes the explicit /DELETEWALLETDATA switch.
;    When data is kept, the leftover path is shown/printed.
;
; 4. Post-install: data directories are created and their ACLs are
;    tightened to the current user, read at run time, (plus SYSTEM/Administrators). This
;    is defense in depth; %LOCALAPPDATA% is already user-scoped, and
;    the os.fchmod shim in the Python runtime does not set ACLs.
;
; WebView2: this hook cannot embed the runtime. tauri.conf.json must set
; bundle.windows.webviewInstallMode to offlineInstaller (or
; embedBootstrapper); the default downloadBootstrapper makes a clearnet
; call at install time. The stage script's -Build gate enforces this.
;
; This hook file must NOT define "Function .onGUIInit": Modern UI 2
; defines .onGUIInit itself (MUI_FUNCTION_GUIINIT, inserted by the first
; MUI_LANGUAGE), so a second definition makes makensis abort. Instead,
; MUI's MUI_CUSTOMFUNCTION_GUIINIT names a function MUI's .onGUIInit
; calls, after .onInit picked the default/previous install directory
; and before the first installer page.

Var VelumDeleteData
Var VelumStopFailed

!macro VELUM_KEEP_LEGACY_INSTALL_DIR
  Push $R8
  Push $R9
  ; Always default fresh per-user installs to "$LOCALAPPDATA\Velum Wallet",
  ; even when a prior "$LOCALAPPDATA\Privacy Wallet" directory or legacy
  ; registry InstallDir entry was left behind after uninstall. Existing
  ; wallet files in the legacy folder are still discovered automatically by
  ; wallet_core::runtime_paths::resolve_wallet_dir.
  ${GetFileName} "$INSTDIR" $R8
  ${If} $R8 == "Privacy Wallet"
    ${GetParent} "$INSTDIR" $R9
    ${If} $R9 == "$LOCALAPPDATA"
      ${IfNot} ${FileExists} "$LOCALAPPDATA\Privacy Wallet\privacy-wallet-gui.exe"
        StrCpy $INSTDIR "$LOCALAPPDATA\Velum Wallet"
      ${EndIf}
    ${EndIf}
  ${EndIf}
  Pop $R9
  Pop $R8
!macroend

; Stop GUI/backend processes running from under $INSTDIR. The install
; directory is passed through an environment variable, never interpolated
; into the PowerShell command line, so a crafted directory name cannot
; inject commands. Sets $VelumStopFailed to "1" if anything is still
; running afterwards (or PowerShell is unavailable).
!macro VELUM_STOP_BACKENDS_BODY
  StrCpy $VelumStopFailed "0"
  System::Call 'kernel32::SetEnvironmentVariable(t "VELUM_INSTDIR", t "$INSTDIR")'
  ExecWait `"$WINDIR\System32\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -NonInteractive -Command "$$root=([IO.Path]::GetFullPath($$env:VELUM_INSTDIR)).TrimEnd('\')+'\'; $$names=@('privacy-wallet-gui','tor','neutrinod','neutrino-api','python','jmwalletd','jm-orderbook-watcher'); $$pick={ $$names -contains $$_.ProcessName -and $$_.Path -and $$_.Path.StartsWith($$root,[StringComparison]::OrdinalIgnoreCase) }; $$targets=@(Get-Process -ErrorAction SilentlyContinue | Where-Object $$pick); if($$targets.Count){ $$targets | Stop-Process -Force -ErrorAction SilentlyContinue; Start-Sleep -Seconds 2 }; $$left=@(Get-Process -ErrorAction SilentlyContinue | Where-Object $$pick); if($$left.Count){ exit 1 } else { exit 0 }"` $R0
  ${If} $R0 != 0
    StrCpy $VelumStopFailed "1"
  ${EndIf}
!macroend

Function VelumStopBackends
  !insertmacro VELUM_STOP_BACKENDS_BODY
FunctionEnd

Function un.VelumStopBackends
  !insertmacro VELUM_STOP_BACKENDS_BODY
FunctionEnd

; Call the stop function; on failure ask (interactive) or abort (silent).
; LABEL must be unique per insertion site.
!macro VELUM_STOP_OR_ABORT FUNCNAME LABEL
  Call ${FUNCNAME}
  ${If} $VelumStopFailed == "1"
    DetailPrint "Could not stop Velum Wallet processes running from $INSTDIR."
    ${If} ${Silent}
      Abort "Velum Wallet is still running from $INSTDIR. Close it and retry."
    ${Else}
      MessageBox MB_OKCANCEL|MB_ICONEXCLAMATION "Velum Wallet or its backends are still running from:$\r$\n$INSTDIR$\r$\n$\r$\nContinuing may leave locked files or orphaned Tor/JoinMarket daemons. Close Velum Wallet first if you can.$\r$\n$\r$\nOK = continue anyway, Cancel = abort." IDOK ${LABEL}_continue IDCANCEL 0
      Abort
      ${LABEL}_continue:
    ${EndIf}
  ${EndIf}
!macroend

; GUI installs: called from MUI's .onGUIInit, before the first installer page.
!define MUI_CUSTOMFUNCTION_GUIINIT VelumKeepLegacyInstallDirOnGuiInit
Function VelumKeepLegacyInstallDirOnGuiInit
  !insertmacro VELUM_KEEP_LEGACY_INSTALL_DIR
FunctionEnd

!macro NSIS_HOOK_PREINSTALL
  !insertmacro VELUM_KEEP_LEGACY_INSTALL_DIR
  SetOutPath "$INSTDIR"
  ; Upgrade over a running install: stop its GUI/backends first.
  !insertmacro VELUM_STOP_OR_ABORT VelumStopBackends velum_preinstall
  DetailPrint "WebView2 must come from the bundled offline installer; this installer must not download anything."
!macroend

!macro NSIS_HOOK_POSTINSTALL
  ; Create data directories now so their ACLs can be tightened before
  ; first run writes wallets or Tor/JM state into them.
  CreateDirectory "$INSTDIR\data\wallets"
  CreateDirectory "$INSTDIR\resources\runtime\data"
  ;
  ; Tighten the data trees to the installing user (+ SYSTEM and
  ; Administrators). The account is read at RUN time with ReadEnvStr:
  ; NSIS $%VAR% is expanded at COMPILE time and would bake in the build
  ; machine's account, so on any other PC the grant would fail after
  ; /inheritance:r had already stripped the user's access.
  ReadEnvStr $1 "USERNAME"
  ReadEnvStr $2 "USERDOMAIN"
  StrCpy $3 ""
  ${If} $1 != ""
    ${If} $2 != ""
      StrCpy $3 "$2\$1"
    ${Else}
      StrCpy $3 "$1"
    ${EndIf}
  ${EndIf}
  ${If} $3 == ""
    DetailPrint "Skipping data ACL tightening: the current user name is unavailable. The per-user profile ACL still applies."
  ${Else}
    !insertmacro VELUM_TIGHTEN_TREE "$INSTDIR\data"
    !insertmacro VELUM_TIGHTEN_TREE "$INSTDIR\resources\runtime\data"
  ${EndIf}
  DetailPrint "Payload hashes: $INSTDIR\resources\runtime\PAYLOAD-MANIFEST.sha256"
!macroend

; Tighten DIR and everything below it for the runtime principal in $3.
; Directories get inheritable "(OI)(CI)F", files get plain "F" (the
; (OI)(CI) flags are invalid on files, where icacls would reject the
; grant). Every object is granted FIRST and inheritance is removed only
; if that grant succeeded, so a failure can never leave an empty
; protected DACL (D:PAI). Walking the tree also repairs objects that an
; earlier broken install left locked. Paths and the principal are passed
; through environment variables, never interpolated into the command.
; powershell.exe is invoked by absolute $WINDIR path at both
; sites, never via PATH/CWD search (a planted powershell.exe beside the
; installer must not run with installer privileges).
; Reparse points (junctions/symlinks) are skipped and not descended into.
!macro VELUM_TIGHTEN_TREE DIR
  System::Call 'kernel32::SetEnvironmentVariable(t "VELUM_ACL_DIR", t "${DIR}")'
  System::Call 'kernel32::SetEnvironmentVariable(t "VELUM_ACL_USER", t "$3")'
  ExecWait `"$WINDIR\System32\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -NonInteractive -ExecutionPolicy Bypass -Command "$$ErrorActionPreference='Stop'; $$root=$$env:VELUM_ACL_DIR; $$user=$$env:VELUM_ACL_USER; if(-not $$root -or -not $$user){exit 2}; $$ic=Join-Path $$env:SystemRoot 'System32\icacls.exe'; $$fail=0; $$stack=New-Object System.Collections.Stack; try { $$stack.Push((Get-Item -LiteralPath $$root -Force)) } catch { exit 3 }; while($$stack.Count -gt 0){ $$it=$$stack.Pop(); if($$it.Attributes -band [IO.FileAttributes]::ReparsePoint){ continue }; $$perm=if(($$it -is [IO.DirectoryInfo])){'(OI)(CI)F'}else{'F'}; & $$ic $$it.FullName /grant:r ($$user + ':' + $$perm) ('*S-1-5-18:' + $$perm) ('*S-1-5-32-544:' + $$perm) /Q | Out-Null; if($$LASTEXITCODE -ne 0){ $$fail=1; continue }; & $$ic $$it.FullName /inheritance:r /Q | Out-Null; if($$LASTEXITCODE -ne 0){ $$fail=1 }; if(($$it -is [IO.DirectoryInfo])){ try { foreach($$c in $$it.GetFileSystemInfos()){ $$stack.Push($$c) } } catch { $$fail=1 } } }; exit $$fail"` $R0
  ${If} $R0 != 0
    DetailPrint "Warning: could not fully tighten ACLs on ${DIR} (exit $R0). Objects whose grant failed were left unchanged; the per-user profile ACL still applies to them."
  ${EndIf}
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  StrCpy $VelumDeleteData "0"
  ; Explicit operator opt-in for silent/automated removal. Without this
  ; switch a silent uninstall always keeps wallet and runtime data.
  ${GetParameters} $R0
  ClearErrors
  ${GetOptions} $R0 "/DELETEWALLETDATA" $R1
  ${IfNot} ${Errors}
    StrCpy $VelumDeleteData "1"
    DetailPrint "/DELETEWALLETDATA given: wallet and runtime data will be deleted."
  ${EndIf}
  !insertmacro VELUM_STOP_OR_ABORT un.VelumStopBackends velum_preuninstall
  ${If} $VelumDeleteData == "0"
    ${IfNot} ${Silent}
      IfFileExists "$INSTDIR\data\wallets\*.*" 0 velum_no_wallet_prompt
        MessageBox MB_YESNO|MB_DEFBUTTON2|MB_ICONEXCLAMATION "Also delete your Velum Wallet data?$\r$\n$\r$\nThis permanently deletes the encrypted wallets in:$\r$\n$INSTDIR\data\wallets$\r$\nand the Tor / Neutrino / JoinMarket runtime data.$\r$\n$\r$\nThis cannot be undone. Only choose Yes if you have your recovery phrase backed up elsewhere and you want the keys gone from this machine.$\r$\n$\r$\nNo (recommended) keeps the data so a reinstall finds your wallets." IDYES velum_delete_yes IDNO velum_no_wallet_prompt
        velum_delete_yes:
          StrCpy $VelumDeleteData "1"
        velum_no_wallet_prompt:
    ${EndIf}
  ${EndIf}
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  ${If} $VelumDeleteData == "1"
    ; Paranoia before any recursive delete: $INSTDIR must be a real
    ; subdirectory, never a drive root or a profile/system root.
    ${GetParent} "$INSTDIR" $R8
    ${If} $R8 == ""
    ${OrIf} $R8 == "$INSTDIR"
    ${OrIf} $INSTDIR == "$LOCALAPPDATA"
    ${OrIf} $INSTDIR == "$PROGRAMFILES"
    ${OrIf} $INSTDIR == "$WINDIR"
      DetailPrint "Refusing to delete data: unexpected install directory $INSTDIR. Data was kept."
    ${Else}
      DetailPrint "Deleting wallet and runtime data under $INSTDIR (explicitly requested)."
      RMDir /r "$INSTDIR\data"
      RMDir /r "$INSTDIR\resources\runtime\data"
      RMDir /r "$INSTDIR\runtime\data"
      RMDir "$INSTDIR\resources\runtime"
      RMDir "$INSTDIR\resources"
      RMDir "$INSTDIR"
    ${EndIf}
  ${Else}
    IfFileExists "$INSTDIR\data\wallets\*.*" 0 velum_no_leftover_note
      DetailPrint "Wallet and runtime data were KEPT at: $INSTDIR\data (wallets) and $INSTDIR\resources\runtime\data"
      ${IfNot} ${Silent}
        MessageBox MB_OK|MB_ICONINFORMATION "Velum Wallet was uninstalled, but your wallet data was kept:$\r$\n$\r$\n$INSTDIR\data\wallets$\r$\n$\r$\nReinstalling will find these wallets again. If you meant to remove your keys from this machine, back up your recovery phrase first, then delete that folder manually."
      ${EndIf}
    velum_no_leftover_note:
  ${EndIf}
!macroend

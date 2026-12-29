//! Tauri command surface for Privacy Wallet (Windows GUI).
//!
//! Every command is a one-line forward to [`wallet_core::GuiSession`], where the
//! behavior lives and is unit tested (this crate needs the platform WebView
//! toolchain to build). Beginner Mix (taker) and opt-in Maker commands forward to GuiSession.
//!
//! Error conventions:
//! - Older commands (`create_wallet`, `recover_wallet`, `unlock_wallet`,
//! `current_balance`, `receive_address`, `start_backends`, `sync_wallet`,
//! `shutdown_backends`) still reject with a plain string.
//! - Newer commands reject with a structured `GuiError` object
//! (`kind`, `code`, `message`, `hygiene`, `retryable`, `fail_closed`).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

mod notifications;
mod secret_protection;
mod power;
mod titlebar;

use tauri::{Manager, State};
use wallet_core::{
    ActivityView, AddressType, BackendStatus, BirthdayChoice, CoinListView, CreateResult, GuiError,
    GuiSession, HygieneReport, MakerOfferOverrides, MakerStatusView, MixPreview, MixStartResult,
    MixStatusView, OrderbookBrowseView, ReceiveAddressInfo, RecoveryPhraseReveal,
    RescanOlderResult, SendBroadcastResult, SendFeeChoice, SendPreview, SessionStatus, SpendCheck,
    SyncProgress, SyncReport, TorPolicy, TumblerParameters, TumblerPlanView, WalletBalanceView,
    WalletListEntry, WalletSummary, resolve_wallet_dir,
};

type S<'a> = State<'a, std::sync::Arc<GuiSession>>;

fn s(e: GuiError) -> String {
    e.message
}

#[tauri::command]
fn get_tor_policy(state: S<'_>) -> TorPolicy {
    state.tor_policy()
}

#[tauri::command]
async fn create_wallet(
    state: S<'_>,
    password: String,
    words: u32,
    network: String,
    name: Option<String>,
) -> Result<CreateResult, String> {
    let password = secret_protection::SecretString::new(password);
    let name = name.unwrap_or_default();
    state
        .create_wallet_with_joinmarket(&password, words, &network, &name)
        .await
        .map_err(s)
}

#[tauri::command]
fn recover_wallet(
    state: S<'_>,
    password: String,
    mnemonic: String,
    network: String,
    overwrite: bool,
    name: Option<String>,
    birthday: Option<BirthdayChoice>,
) -> Result<WalletSummary, String> {
    let password = secret_protection::SecretString::new(password);
    let mnemonic = secret_protection::SecretString::new(mnemonic);
    let name = name.unwrap_or_default();
    state
        .recover_wallet_named_with_birthday(
            &password,
            &mnemonic,
            "",
            &network,
            overwrite,
            &name,
            birthday,
        )
        .map_err(s)
}

#[tauri::command]
fn unlock_wallet(
    state: S<'_>,
    password: String,
    name: Option<String>,
) -> Result<WalletSummary, String> {
    let password = secret_protection::SecretString::new(password);
    match name {
        Some(n) if !n.trim().is_empty() => state.unlock_wallet_named(&password, &n).map_err(s),
        _ => state.unlock_wallet(&password).map_err(s),
    }
}

#[tauri::command]
fn list_wallets(state: S<'_>) -> Result<Vec<WalletListEntry>, String> {
    state.list_wallets().map_err(s)
}

#[tauri::command]
fn select_wallet(state: S<'_>, name: String) -> Result<SessionStatus, String> {
    state.select_wallet(&name).map_err(s)
}

#[tauri::command]
fn clear_wallet_selection(state: S<'_>) -> Result<SessionStatus, String> {
    state.clear_wallet_selection().map_err(s)
}

#[tauri::command]
fn session_status(state: S<'_>) -> Result<SessionStatus, String> {
    state.session_status().map_err(s)
}

/// Genuine user-activity heartbeat: resets the backend idle auto-lock
/// clock (and the bounded Unknown-outcome deferral). The UI calls this
/// on real interaction only — never from passive status polls.
#[tauri::command]
fn note_user_activity(state: S<'_>) {
    state.note_user_activity();
}

#[tauri::command]
async fn lock_wallet(state: S<'_>) -> Result<SessionStatus, String> {
    // Also releases the JoinMarket daemon wallet session, so creating or
    // opening another wallet afterwards is not refused with 401.
    state.lock_wallet_and_release().await.map_err(s)
}

#[tauri::command]
fn current_balance(state: S<'_>) -> Result<WalletBalanceView, String> {
    state.current_balance().map_err(s)
}

/// Settings > Recovery phrase: return the open wallet's recovery phrase only
/// after the wallet password is entered again. Fails while locked or on a
/// wrong password. The phrase is never logged or stored.
#[tauri::command]
fn reveal_recovery_phrase(
    state: S<'_>,
    password: String,
) -> Result<RecoveryPhraseReveal, GuiError> {
    let password = secret_protection::SecretString::new(password);
    state.reveal_recovery_phrase(&password)
}

/// Peek the next receive address without consuming it (legacy; prefer
/// `new_receive_address` when the user asks for an address to give out).
#[tauri::command]
fn receive_address(state: S<'_>, mixdepth: u32) -> Result<String, String> {
    state.peek_receive_address(mixdepth).map_err(s)
}

#[tauri::command]
async fn start_backends(state: S<'_>, start_jm: bool) -> Result<String, String> {
    state.start_backends(start_jm).await.map_err(s)
}

#[tauri::command]
async fn sync_wallet(state: S<'_>, password: String) -> Result<SyncReport, String> {
    let password = secret_protection::SecretString::new(password);
    state.sync_wallet(&password).await.map_err(s)
}

/// Live sync progress for the banner. Cheap to poll while a sync
/// runs (and while the window is hidden in the tray): it never
/// touches the idle auto-lock timer and never starts a scan.
#[tauri::command]
async fn sync_progress(state: S<'_>) -> Result<SyncProgress, GuiError> {
    Ok(state.sync_progress().await)
}

/// Scan further back: widen the open wallet's history window and
/// re-sync. Widen-only — a later start height than already scanned
/// is refused. Password for this call only.
#[tauri::command]
async fn rescan_older_history(
    state: S<'_>,
    password: String,
    birthday: BirthdayChoice,
) -> Result<RescanOlderResult, GuiError> {
    let password = secret_protection::SecretString::new(password);
    state.rescan_older_history(&password, birthday).await
}

/// Enable/disable tray notifications (default on). Returns the new
/// state. Persisted by the UI in its preferences; mirrored here so
/// the background poll honours it.
#[tauri::command]
fn set_notifications_enabled(state: S<'_>, enabled: bool) -> bool {
    state.set_notifications_enabled(enabled);
    state.notifications_enabled()
}

/// Mirror the UI hide-amounts preference so notification text omits
/// amounts exactly when the UI does. Returns the new state.
#[tauri::command]
fn set_hide_amounts(state: S<'_>, hide_amounts: bool) -> bool {
    state.set_hide_amounts(hide_amounts);
    state.hide_amounts()
}
/// Quit lifecycle, kept separate from "shutdown started" so an exit that
/// arrives while shutdown is still running waits for it instead of
/// abandoning the daemons (started-vs-done).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum QuitPhase {
    Running,
    ShuttingDown,
    Done,
}

/// What a close/exit request should do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CloseDecision {
    /// Window X while running: keep the app alive in the tray.
    HideToTray,
    /// Explicit quit still stopping backends: hold the exit.
    WaitForShutdown,
    /// Shutdown finished (or nothing to stop): let the app exit.
    AllowExit,
}

/// Pure decision for the window close button.
pub(crate) fn close_requested_decision(quitting: bool, phase: QuitPhase) -> CloseDecision {
    if !quitting {
        return CloseDecision::HideToTray;
    }
    match phase {
        QuitPhase::Done => CloseDecision::AllowExit,
        _ => CloseDecision::WaitForShutdown,
    }
}

/// Pure decision for an app exit request (tray Quit, Settings Quit, OS
/// logoff/shutdown, programmatic exit).
pub(crate) fn exit_requested_decision(phase: QuitPhase) -> CloseDecision {
    match phase {
        QuitPhase::Done => CloseDecision::AllowExit,
        _ => CloseDecision::WaitForShutdown,
    }
}

static QUIT_PHASE: std::sync::Mutex<QuitPhase> = std::sync::Mutex::new(QuitPhase::Running);
/// Set by tray "Quit Velum" / Settings "Quit Velum" (explicit quit). The
/// window X never sets it, so X keeps hiding to the tray.
static IS_QUITTING: AtomicBool = AtomicBool::new(false);
static TRAY_READY: AtomicBool = AtomicBool::new(false);

/// Upper bound for the Auto-Mix cooperative stop during quit.
const QUIT_TUMBLER_BUDGET: Duration = Duration::from_secs(8);
/// Upper bound for stopping Tor / Neutrino / jmwalletd / orderbook.
const QUIT_BACKEND_BUDGET: Duration = Duration::from_secs(20);
/// How long an exit request waits for an in-flight shutdown before the
/// force-kill fallback runs.
const QUIT_WAIT_BUDGET: Duration = Duration::from_secs(32);

fn quit_phase() -> QuitPhase {
    QUIT_PHASE.lock().map(|g| *g).unwrap_or(QuitPhase::Done)
}

/// Claim the shutdown. Returns true for the single caller that must run it.
fn begin_shutdown() -> bool {
    let Ok(mut phase) = QUIT_PHASE.lock() else {
        return false;
    };
    if *phase == QuitPhase::Running {
        *phase = QuitPhase::ShuttingDown;
        true
    } else {
        false
    }
}

fn finish_shutdown() {
    if let Ok(mut phase) = QUIT_PHASE.lock() {
        *phase = QuitPhase::Done;
    }
}

/// Bounded graceful backend shutdown followed by the force-kill fallback
/// for any backend child still registered. Runs the stop at most once.
async fn shutdown_backends_for_exit(app: &tauri::AppHandle) {
    secret_protection::clear_pending_on_close();
    if begin_shutdown() {
        if let Some(state) = app.try_state::<std::sync::Arc<GuiSession>>() {
            // Bounded clean stop of a running Auto-Mix plan first, so it
            // is marked cancelled rather than left stale by daemon exit.
            let _ = tokio::time::timeout(QUIT_TUMBLER_BUDGET, state.stop_tumbler_for_quit()).await;
            let _ = tokio::time::timeout(QUIT_BACKEND_BUDGET, state.shutdown_backends_for_quit())
                .await;
        }
        // Anything left (for example because a long start/sync held the
        // orchestrator lock past the budget) is force-killed with its tree.
        let _ = wallet_core::force_kill_managed_children();
        finish_shutdown();
    } else {
        wait_for_shutdown_done().await;
    }
    // Sleep prevention never outlives the process.
    power::restore();
}

async fn wait_for_shutdown_done() {
    let started = std::time::Instant::now();
    while quit_phase() != QuitPhase::Done {
        if started.elapsed() > QUIT_WAIT_BUDGET {
            let _ = wallet_core::force_kill_managed_children();
            finish_shutdown();
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

fn shutdown_backends_once_blocking(app: &tauri::AppHandle) {
    if quit_phase() == QuitPhase::Done {
        power::restore();
        return;
    }
    if begin_shutdown() {
        let handle = app.clone();
        let _ = tauri::async_runtime::block_on(async move {
            tokio::time::timeout(
                QUIT_TUMBLER_BUDGET + QUIT_BACKEND_BUDGET,
                shutdown_claimed(&handle),
            )
            .await
        });
        let _ = wallet_core::force_kill_managed_children();
        finish_shutdown();
    } else {
        // Another path is stopping the backends: wait (bounded) for it.
        let started = std::time::Instant::now();
        while quit_phase() != QuitPhase::Done {
            if started.elapsed() > QUIT_WAIT_BUDGET {
                let _ = wallet_core::force_kill_managed_children();
                finish_shutdown();
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    power::restore();
}

/// Stop steps for a shutdown already claimed by the caller.
async fn shutdown_claimed(app: &tauri::AppHandle) {
    if let Some(state) = app.try_state::<std::sync::Arc<GuiSession>>() {
        let _ = tokio::time::timeout(QUIT_TUMBLER_BUDGET, state.stop_tumbler_for_quit()).await;
        let _ =
            tokio::time::timeout(QUIT_BACKEND_BUDGET, state.shutdown_backends_for_quit()).await;
    }
}

/// Pure guard: never re-show the main window once an explicit quit has begun.
pub(crate) fn should_restore_window(quitting: bool, phase: QuitPhase) -> bool {
    !quitting && phase == QuitPhase::Running
}

/// Pure dispatch for system-tray menu clicks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TrayAction {
    Open,
    Quit,
    Ignore,
}

pub(crate) fn tray_menu_action(id: &str, quitting: bool) -> TrayAction {
    match id {
        "tray_quit" => TrayAction::Quit,
        "tray_open" if !quitting => TrayAction::Open,
        _ => TrayAction::Ignore,
    }
}

/// Unified explicit quit path shared by tray "Quit Velum", Settings/Unlock
/// "Quit Velum", and OS/programmatic exit requests.
///
/// Immediately marks quitting, removes the tray icon and hides the window so
/// no stray tray click can re-show the unlock screen during shutdown, stops
/// Auto-Mix and all managed daemons (bounded + force-kill fallback + sleep
/// restore), destroys WebView windows, and exits on the main thread with a
/// short watchdog so a hidden Windows event loop can never hang alive.
async fn perform_quit_and_exit(app: tauri::AppHandle) {
    secret_protection::clear_pending_on_close();
    IS_QUITTING.store(true, Ordering::SeqCst);
    TRAY_READY.store(false, Ordering::SeqCst);
    let _ = app.remove_tray_by_id("velum-tray");
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.hide();
    }
    shutdown_backends_for_exit(&app).await;
    for (_, window) in app.webview_windows() {
        let _ = window.destroy();
    }
    let exit_handle = app.clone();
    if app
        .run_on_main_thread(move || {
            exit_handle.exit(0);
        })
        .is_err()
    {
        app.exit(0);
    }
    // Safety net: all backends are already stopped and sleep prevention is
    // restored. If the Windows hidden-window event loop still hasn't exited
    // after 1.5s, terminate cleanly so no ghost GUI/WebView process remains.
    tokio::time::sleep(Duration::from_millis(1500)).await;
    std::process::exit(0);
}

/// Explicit quit (tray menu): mark quitting so close/exit requests are no
/// longer turned into "hide to tray", stop everything bounded, then exit.
fn trigger_quit_async(app: tauri::AppHandle) {
    secret_protection::clear_pending_on_close();
    IS_QUITTING.store(true, Ordering::SeqCst);
    TRAY_READY.store(false, Ordering::SeqCst);
    let _ = app.remove_tray_by_id("velum-tray");
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.hide();
    }
    tauri::async_runtime::spawn(async move {
        perform_quit_and_exit(app).await;
    });
}

fn restore_main_window(app: &tauri::AppHandle) {
    if !should_restore_window(IS_QUITTING.load(Ordering::SeqCst), quit_phase()) {
        return;
    }
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
        // Nudge WebView2 compositor so restoring from tray never stalls on a
        // blank white frame until the user clicks inside the window.
        let _ = window.eval(
            "window.requestAnimationFrame && window.requestAnimationFrame(function(){ if (document.body) void document.body.offsetHeight; });",
        );
    }
}

fn setup_system_tray(app: &tauri::App) {
    use tauri::menu::{Menu, MenuItem};
    use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};

    let Ok(open_item) =
        MenuItem::with_id(app, "tray_open", "Open Velum Wallet", true, None::<&str>)
    else {
        return;
    };
    let Ok(quit_item) = MenuItem::with_id(app, "tray_quit", "Quit Velum", true, None::<&str>)
    else {
        return;
    };
    let Ok(menu) = Menu::with_items(app, &[&open_item, &quit_item]) else {
        return;
    };
    let mut builder = TrayIconBuilder::with_id("velum-tray")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .tooltip("Velum Wallet")
        .on_menu_event(|app, event| {
            match tray_menu_action(event.id.as_ref(), IS_QUITTING.load(Ordering::SeqCst)) {
                TrayAction::Open => restore_main_window(app),
                TrayAction::Quit => trigger_quit_async(app.clone()),
                TrayAction::Ignore => {}
            }
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                restore_main_window(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon().cloned() {
        builder = builder.icon(icon);
    }
    if builder.build(app).is_ok() {
        TRAY_READY.store(true, Ordering::SeqCst);
    }
}

/// Explicit "Quit Velum": stop Tor, Neutrino, and JoinMarket gracefully
/// (bounded), then exit. The window X button hides to the system tray.
#[tauri::command]
async fn quit_app(
    app: tauri::AppHandle,
    state: tauri::State<'_, std::sync::Arc<GuiSession>>,
) -> Result<(), String> {
    let _ = &state;
    perform_quit_and_exit(app).await;
    Ok(())
}

/// Passwordless tip catch-up while unlocked (after Mix/Send or sync pill).
#[tauri::command]
async fn refresh_wallet_tip(state: S<'_>) -> Result<SyncReport, String> {
    state.refresh_wallet_tip().await.map_err(s)
}


#[tauri::command]
async fn shutdown_backends(state: S<'_>) -> Result<(), String> {
    state.shutdown_backends().await.map_err(s)
}

// ----- structured commands ---------------------------------------------------

/// Coins from the last sync, one list per mixdepth (never merged).
#[tauri::command]
fn list_coins_by_mixdepth(state: S<'_>) -> Result<CoinListView, GuiError> {
    state.list_coins()
}

/// Encrypted per-wallet coin labels for the currently unlocked wallet.
#[tauri::command]
fn get_coin_labels(
    state: S<'_>,
) -> Result<std::collections::BTreeMap<String, String>, GuiError> {
    state.get_coin_labels()
}

/// Set or clear one encrypted coin label for the currently unlocked wallet.
#[tauri::command]
fn set_coin_label(
    state: S<'_>,
    utxo: String,
    label: String,
) -> Result<std::collections::BTreeMap<String, String>, GuiError> {
    state.set_coin_label(&utxo, &label)
}

/// One-time migration of legacy coin labels into this wallet's encrypted sidecar.
#[tauri::command]
fn import_coin_labels(
    state: S<'_>,
    labels: std::collections::BTreeMap<String, String>,
) -> Result<std::collections::BTreeMap<String, String>, GuiError> {
    state.import_coin_labels(labels)
}

/// Recent activity from local Neutrino history (conflicted mempool txs omitted).
#[tauri::command]
async fn recent_activity(state: S<'_>) -> Result<ActivityView, GuiError> {
    state.recent_activity().await
}

/// Current unused receive address (does not advance the index).
#[tauri::command]
fn current_receive_address(state: S<'_>, mixdepth: u32) -> Result<ReceiveAddressInfo, GuiError> {
    state.current_receive_address(mixdepth)
}

/// A new, never-before-shown receive address for one mixdepth.
#[tauri::command]
fn new_receive_address(state: S<'_>, mixdepth: u32) -> Result<ReceiveAddressInfo, GuiError> {
    state.new_receive_address(mixdepth)
}

/// Unfreeze a coin so it can be spent or mixed again.
#[tauri::command]
async fn unfreeze_coin(state: S<'_>, utxo: String) -> Result<String, GuiError> {
    state.unfreeze_coin(&utxo).await
}

/// Freeze a coin so it cannot be spent or mixed until unfrozen.
#[tauri::command]
async fn freeze_coin(state: S<'_>, utxo: String) -> Result<String, GuiError> {
    state.freeze_coin(&utxo).await
}

/// Check a selection of `txid:vout` ids (e.g. cross-mixdepth merge block).
/// Spends nothing.
#[tauri::command]
fn check_spend(state: S<'_>, utxo_ids: Vec<String>) -> Result<SpendCheck, GuiError> {
    state.check_spend(&utxo_ids)
}

/// Confirm-panel Send preview (hygiene + destination; no broadcast).
#[tauri::command]
async fn preview_send(
    state: S<'_>,
    destination: String,
    amount_sats: u64,
    mixdepth: u32,
    utxo_ids: Option<Vec<String>>,
    mode: Option<String>,
    fee: Option<SendFeeChoice>,
) -> Result<SendPreview, GuiError> {
    state
        .preview_send_with_fee(
            &destination,
            amount_sats,
            mixdepth,
            utxo_ids,
            mode.as_deref(),
            fee,
        )
        .await
}

/// Broadcast a direct payment via JoinMarket `taker/direct-send`.
/// Password for this call only. Does not apply the Mix Mainnet guard.
#[tauri::command]
async fn start_send(
    state: S<'_>,
    password: String,
    destination: String,
    amount_sats: u64,
    mixdepth: u32,
    utxo_ids: Option<Vec<String>>,
    mode: Option<String>,
    privacy_ack: Option<bool>,
    fee: Option<SendFeeChoice>,
) -> Result<SendBroadcastResult, GuiError> {
    let password = secret_protection::SecretString::new(password);
    state
        .start_send_with_fee(
            &password,
            &destination,
            amount_sats,
            mixdepth,
            utxo_ids,
            mode.as_deref(),
            privacy_ack.unwrap_or(false),
            fee,
        )
        .await
}

/// Check PoDLE mix eligibility (confirmations, 20% size, remaining attempts) for a pocket.
#[tauri::command]
fn podle_preflight(
    state: S<'_>,
    mixdepth: u32,
    amount_sats: u64,
) -> Result<wallet_core::podle::PodlePocketPreflight, GuiError> {
    state.podle_preflight(mixdepth, amount_sats)
}

/// Preview a one-click "Refresh coins" same-pocket sweep for a pocket.
#[tauri::command]
async fn preview_refresh_coins(
    state: S<'_>,
    mixdepth: u32,
    fee: Option<SendFeeChoice>,
) -> Result<SendPreview, GuiError> {
    state.preview_refresh_coins(mixdepth, fee).await
}

/// Confirm and broadcast a previously previewed "Refresh coins" sweep.
#[tauri::command]
async fn start_refresh_coins(
    state: S<'_>,
    password: String,
    mixdepth: u32,
    fee: Option<SendFeeChoice>,
) -> Result<SendBroadcastResult, GuiError> {
    let password = secret_protection::SecretString::new(password);
    state.start_refresh_coins(&password, mixdepth, fee).await
}

/// Open the JoinMarket diagnostic log folder in the OS file manager (Expert Mode).
#[tauri::command]
fn open_log_folder(state: S<'_>) -> Result<String, GuiError> {
    let dir = state.log_folder_path();
    let display = dir.display().to_string();
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("explorer.exe")
            .arg(&dir)
            .spawn()
            .map_err(|e| GuiError::invalid(format!("Could not open log folder: {e}")))?;
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(&dir)
            .spawn()
            .map_err(|e| GuiError::invalid(format!("Could not open log folder: {e}")))?;
    }
    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    {
        let _ = std::process::Command::new("xdg-open").arg(&dir).spawn();
    }
    Ok(display)
}

/// Export redacted daemon logs and schedules to a ZIP archive for bug reports (Expert Mode).
#[tauri::command]
fn export_diagnostic_logs(
    state: S<'_>,
) -> Result<wallet_core::diagnostics::ExportLogsResult, GuiError> {
    state.export_diagnostic_logs()
}

/// Resume Auto-Mix after a user-confirmed Refresh coins reaches 5 confirmations.
#[tauri::command]
async fn tumbler_resume_after_refresh(
    state: S<'_>,
    target_mixdepth: Option<u32>,
    parameters: Option<wallet_core::TumblerParameters>,
) -> Result<TumblerPlanView, GuiError> {
    state
        .tumbler_resume_after_refresh(target_mixdepth, parameters)
        .await
}

/// Address-reuse warnings and mixdepth consistency blocks for the wallet.
#[tauri::command]
fn hygiene_report(state: S<'_>) -> Result<HygieneReport, GuiError> {
    state.hygiene_report()
}

/// Tor / Neutrino / jmwalletd state, including fail-closed explanation.
#[tauri::command]
async fn backend_status(state: S<'_>) -> Result<BackendStatus, GuiError> {
    Ok(state.backend_status().await)
}

/// Confirm-panel Mix preview (maker-fee disclosure; no CoinJoin start).
#[tauri::command]
async fn preview_mix(
    state: S<'_>,
    mixdepth: u32,
    amount_sats: u64,
    counterparties: Option<u32>,
    utxo_ids: Option<Vec<String>>,
) -> Result<MixPreview, GuiError> {
    state
        .preview_mix(mixdepth, amount_sats, counterparties, utxo_ids)
        .await
}

/// Start a taker CoinJoin. Password is used for this call only (not stored).
#[tauri::command]
async fn start_mix(
    state: S<'_>,
    password: String,
    mixdepth: u32,
    amount_sats: u64,
    counterparties: Option<u32>,
    utxo_ids: Option<Vec<String>>,
) -> Result<MixStartResult, GuiError> {
    let password = secret_protection::SecretString::new(password);
    state
        .start_mix(
            &password,
            mixdepth,
            amount_sats,
            counterparties,
            utxo_ids,
        )
        .await
}

/// Simple Mix result / error poll (no progress view).
#[tauri::command]
async fn mix_status(state: S<'_>) -> Result<MixStatusView, GuiError> {
    state.mix_status().await
}

/// Request stop of an in-progress taker CoinJoin.
#[tauri::command]
async fn stop_mix(state: S<'_>) -> Result<MixStatusView, GuiError> {
    state.stop_mix().await
}


/// Live Orderbook tab (same localhost watcher / JM proxy as Mix Preview).
#[tauri::command]
async fn browse_orderbook(state: S<'_>) -> Result<OrderbookBrowseView, GuiError> {
    state.browse_orderbook().await
}

/// Plain-language Maker opt-in explainer (no daemon call).
#[tauri::command]
fn maker_explainer(state: S<'_>) -> String {
    state.maker_explainer().to_string()
}

/// Preview the Maker offer (balance + explainer) and bind Start to it.
/// The UI calls this when the Offer panel opens and again before Start.
#[tauri::command]
fn preview_maker(
    state: S<'_>,
    overrides: Option<MakerOfferOverrides>,
) -> Result<MakerStatusView, GuiError> {
    state.preview_maker(overrides)
}

/// Poll Maker / Offer liquidity status (per-session; never invents offering).
#[tauri::command]
async fn maker_status(state: S<'_>) -> Result<MakerStatusView, GuiError> {
    state.maker_status().await
}

/// Start Maker after explicit opt-in. Password for this call only — never auto-starts.
/// `acknowledge_filtered_offer` (UI: `acknowledgeFilteredOffer`) is the
/// explicit acknowledgement required to start a paid offer that takers
/// may filter because no advertisable fidelity bond exists; absent or
/// false keeps the refusal (code `filtered_offer_ack_required`).
#[tauri::command]
async fn start_maker(
    state: S<'_>,
    password: String,
    overrides: Option<MakerOfferOverrides>,
    acknowledge_filtered_offer: Option<bool>,
) -> Result<MakerStatusView, GuiError> {
    let password = secret_protection::SecretString::new(password);
    state
        .start_maker_with_ack(
            &password,
            overrides,
            acknowledge_filtered_offer.unwrap_or(false),
        )
        .await
}

/// Stop Maker / Offer liquidity.
#[tauri::command]
async fn stop_maker(state: S<'_>) -> Result<MakerStatusView, GuiError> {
    state.stop_maker().await
}

/// Summarize fidelity bond UTXOs and locally registered bond records.
#[tauri::command]
async fn fidelity_bond_summary(
    state: S<'_>,
) -> Result<wallet_core::FidelityBondSummaryView, GuiError> {
    state.fidelity_bond_summary().await
}

/// Generate and register a timelocked fidelity bond address for a future YYYY-MM lock month.
#[tauri::command]
async fn create_fidelity_bond_address(
    state: S<'_>,
    password: String,
    lockdate: String,
) -> Result<wallet_core::CreateBondAddressResult, GuiError> {
    let password = secret_protection::SecretString::new(password);
    state.create_fidelity_bond_address(&password, &lockdate).await
}

/// Fund a newly created fidelity bond address from an existing wallet pocket (single-deposit enforced).
#[tauri::command]
async fn fund_fidelity_bond(
    state: S<'_>,
    password: String,
    source_mixdepth: u32,
    amount_sats: u64,
    bond_address: String,
    lockdate: String,
    fee_rate_sats_per_vb: Option<u64>,
) -> Result<wallet_core::gui_session::FundBondOutcome, GuiError> {
    let password = secret_protection::SecretString::new(password);
    state
        .fund_fidelity_bond(
            &password,
            source_mixdepth,
            amount_sats,
            &bond_address,
            &lockdate,
            fee_rate_sats_per_vb,
        )
        .await
}

/// Sweep an expired fidelity bond UTXO. `external_address` (UI:
/// `externalAddress`, sent only when typed) sweeps to that validated
/// external address; absent/blank sweeps to a fresh unused address in
/// `destination_mixdepth` (Pocket 0 included). The result returns the
/// exact destination swept to.
#[tauri::command]
async fn sweep_expired_fidelity_bond(
    state: S<'_>,
    password: String,
    utxo_id: String,
    destination_mixdepth: u32,
    fee_rate_sats_per_vb: Option<u64>,
    external_address: Option<String>,
) -> Result<wallet_core::SweepBondResult, GuiError> {
    let password = secret_protection::SecretString::new(password);
    state
        .sweep_expired_fidelity_bond_with_destination(
            &password,
            &utxo_id,
            destination_mixdepth,
            fee_rate_sats_per_vb,
            external_address.as_deref(),
        )
        .await
}

/// Re-register a bond lock month (YYYY-MM) after seed recovery to rediscover bonds immediately.
#[tauri::command]
async fn recover_fidelity_bond_month(
    state: S<'_>,
    password: String,
    lockdate: String,
) -> Result<wallet_core::FidelityBondSummaryView, GuiError> {
    let password = secret_protection::SecretString::new(password);
    state.recover_fidelity_bond_month(&password, &lockdate).await
}

/// Fetch Maker yield-generator earnings report.
#[tauri::command]
async fn yieldgen_report(state: S<'_>) -> Result<wallet_core::YieldgenReportView, GuiError> {
    state.yieldgen_report().await
}

/// Create an Auto-Mix plan preview. The destination is a fresh address
/// of this wallet's final pocket, allocated in wallet-core; the UI
/// never supplies one. Nothing runs until `tumbler_start`.
#[tauri::command]
async fn tumbler_create_plan(
    state: S<'_>,
    parameters: Option<TumblerParameters>,
    force: bool,
    target_mixdepth: Option<u32>,
) -> Result<TumblerPlanView, GuiError> {
    state
        .tumbler_create_plan_with_target(parameters, force, target_mixdepth)
        .await
}

/// Create an Auto-Mix plan with eligibility, target-pocket warnings,
/// preset hints and fee estimate/cap surfaced alongside the plan.
/// Same payload as `tumbler_create_plan`.
#[tauri::command]
async fn tumbler_create_plan_detailed(
    state: S<'_>,
    parameters: Option<TumblerParameters>,
    force: bool,
    target_mixdepth: Option<u32>,
) -> Result<wallet_core::gui_session::TumblerCreateResult, GuiError> {
    state
        .tumbler_create_plan_detailed(parameters, force, target_mixdepth)
        .await
}

/// Invalidate the pending Auto-Mix plan binding after a settings edit,
/// so Start refuses until the plan is recreated. The unused
/// destination is retained for that recreate.
#[tauri::command]
fn tumbler_invalidate_plan_binding(state: S<'_>) {
    state.tumbler_invalidate_plan_binding();
}

/// Warnings from the last Auto-Mix plan creation (target pocket etc.).
#[tauri::command]
fn tumbler_last_warnings(state: S<'_>) -> Vec<String> {
    state.tumbler_last_warnings()
}

/// Start the pending Auto-Mix plan. Password for this call only.
/// `parameters`, when sent, must match the created plan's parameters
/// exactly or Start refuses (settings edited since create).
#[tauri::command]
async fn tumbler_start(
    state: S<'_>,
    password: String,
    parameters: Option<TumblerParameters>,
) -> Result<TumblerPlanView, GuiError> {
    let password = secret_protection::SecretString::new(password);
    state.tumbler_start_with_parameters(&password, parameters).await
}

/// Current Auto-Mix plan, or null when no plan exists for this wallet.
#[tauri::command]
async fn tumbler_status(state: S<'_>) -> Result<Option<TumblerPlanView>, GuiError> {
    state.tumbler_status().await
}

/// Stop Auto-Mix and return the plan as the daemon then reports it.
#[tauri::command]
async fn tumbler_stop(state: S<'_>) -> Result<TumblerPlanView, GuiError> {
    state.tumbler_stop().await
}

/// Delete a non-running Auto-Mix plan.
#[tauri::command]
async fn tumbler_delete_plan(state: S<'_>) -> Result<(), GuiError> {
    state.tumbler_delete_plan().await
}

/// Open one transaction in the block explorer for the unlocked
/// session's network. The URL is built in wallet-core from a validated
/// 64-hex txid; this command accepts no URL and opens nothing else.
#[tauri::command]
fn open_tx_in_explorer(state: S<'_>, txid: String) -> Result<(), GuiError> {
    let url = state.explorer_tx_url(&txid)?;
    open_explorer_url(&url).map_err(|message| {
        GuiError::new(wallet_core::GuiErrorKind::BackendUnavailable, message)
    })
}

/// Defence in depth: only the two exact explorer shapes wallet-core
/// builds may reach the OS opener.
fn is_allowed_explorer_url(url: &str) -> bool {
    for prefix in ["https://mempool.space/tx/", "https://mempool.space/signet/tx/"] {
        if let Some(txid) = url.strip_prefix(prefix) {
            return wallet_core::is_valid_txid(txid);
        }
    }
    false
}

fn open_explorer_url(url: &str) -> Result<(), String> {
    if !is_allowed_explorer_url(url) {
        return Err("Refusing to open an unexpected explorer URL.".into());
    }
    #[cfg(windows)]
    let spawned = {
        let rundll32 = std::env::var_os("SystemRoot")
            .map(|r| PathBuf::from(r).join("System32").join("rundll32.exe"))
            .filter(|p| p.is_file())
            .ok_or_else(|| {
                std::io::Error::new(std::io::ErrorKind::NotFound, "rundll32.exe not found")
            });
        rundll32.and_then(|bin| {
            let mut cmd = std::process::Command::new(bin);
            cmd.args(["url.dll,FileProtocolHandler", url]).env_clear();
            for key in ["SystemRoot", "WINDIR", "USERPROFILE", "APPDATA", "LOCALAPPDATA"] {
                if let Some(val) = std::env::var_os(key) {
                    cmd.env(key, val);
                }
            }
            cmd.spawn()
        })
    };
    #[cfg(target_os = "macos")]
    let spawned = std::process::Command::new("open").arg(url).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let spawned = std::process::Command::new("xdg-open").arg(url).spawn();
    #[cfg(not(any(windows, unix)))]
    let spawned: std::io::Result<std::process::Child> =
        Err(std::io::Error::new(std::io::ErrorKind::Unsupported, "no opener"));
    spawned.map(|_| ()).map_err(|_| {
        "Could not open the block explorer in your browser. Copy the transaction id and open it manually.".to_string()
    })
}

#[tauri::command]
fn address_type_info() -> Vec<(String, String, bool)> {
    vec![
        (
            "native_segwit".into(),
            AddressType::NativeSegwit.label().into(),
            true,
        ),
        (
            "post_quantum_placeholder".into(),
            AddressType::PostQuantumPlaceholder.label().into(),
            false,
        ),
    ]
}

/// Tint the native Windows title bar to the active theme (dark/light) and
/// design style (copper/teal). Called by ui-prefs.js on load and whenever the
/// user changes Theme or Design style in Settings. Best-effort.
#[tauri::command]
fn set_title_bar_theme(window: tauri::WebviewWindow, theme: String, style: String) {
    titlebar::apply_to_window(&window, &theme, &style);
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    sanitize_neutrino_env();

    let wallet_dir = dirs_wallet();
    // One GUI instance per wallet directory: a second launch must not start
    // a second session against the same wallets and loopback backends.
    let _instance_lock = match acquire_single_instance_lock(&wallet_dir) {
        InstanceLock::Acquired(lock) => Some(lock),
        InstanceLock::AlreadyRunning => {
            eprintln!("Velum Wallet is already running; not starting a second instance.");
            return;
        }
        InstanceLock::Unavailable => None,
    };

    let session = std::sync::Arc::new(
        GuiSession::new(wallet_dir, TorPolicy::default())
            .expect("failed to initialise the wallet session"),
    );

    tauri::Builder::default()
        .plugin(tauri_plugin_shell::init())
        .setup(|app| {
            apply_bundled_runtime_env(app.handle());
            // Runtime integrity: when a packaged payload manifest is
            // present, every listed runtime file must match before any
            // backend can start. A mismatch fails closed with a clear
            // message instead of running modified binaries.
            if let Err(message) = wallet_core::verify_payload_manifest() {
                integrity_failure_dialog(&message);
                std::process::exit(1);
            }
            // Backend supervision: detect Tor/Neutrino that exited
            // unexpectedly (or daemons left on an earlier Tor SOCKS port)
            // and restart them without waiting for the next user action.
            if let Some(session) = app.try_state::<std::sync::Arc<GuiSession>>() {
                let session = session.inner().clone();
                tauri::async_runtime::spawn(async move {
                    loop {
                        tokio::time::sleep(Duration::from_secs(15)).await;
                        if IS_QUITTING.load(Ordering::SeqCst) {
                            break;
                        }
                        let _ = session.supervise_backends().await;
                    }
                });
            }
            // Backend idle auto-lock timer: the core enforces the
            // deadline and releases the JoinMarket session; the UI idle
            // timer additionally clears secrets from the DOM.
            if let Some(session) = app.try_state::<std::sync::Arc<GuiSession>>() {
                let session = session.inner().clone();
                tauri::async_runtime::spawn(async move {
                    loop {
                        tokio::time::sleep(Duration::from_secs(60)).await;
                        let _ = session.auto_lock_if_idle().await;
                    }
                });
            }
            // Windows sleep prevention while Mix / Auto-Mix / Offer is
            // active: poll the session activity state (daemon polls only
            // happen while something is believed active) and mirror it
            // into SetThreadExecutionState. Restored on every quit path.
            if let Some(session) = app.try_state::<std::sync::Arc<GuiSession>>() {
                let session = session.inner().clone();
                tauri::async_runtime::spawn(async move {
                    loop {
                        let active = session.refresh_keep_awake_state().await;
                        power::set_keep_awake(active);
                        tokio::time::sleep(Duration::from_secs(10)).await;
                    }
                });
            }
            // Tray notifications: poll the session for wallet events
            // (incoming payments, Mix/Auto-Mix transitions) and show
            // balloons on the existing tray icon. Runs while the
            // window is hidden in the tray and never touches the
            // idle auto-lock timer.
            if let Some(session) = app.try_state::<std::sync::Arc<GuiSession>>() {
                let session = session.inner().clone();
                tauri::async_runtime::spawn(async move {
                    loop {
                        tokio::time::sleep(Duration::from_secs(12)).await;
                        if !TRAY_READY.load(Ordering::SeqCst) {
                            continue;
                        }
                        for note in session.poll_notifications().await {
                            notifications::show(&note.title, &note.body);
                        }
                    }
                });
            }
            // Default look (Copper light) until the UI reports the saved choice.
            if let Some(window) = app.get_webview_window("main") {
                titlebar::apply_to_window(&window, "light", "copper");
                let _ = window.show();
                let _ = window.set_focus();
            }
            // Wasabi-style system tray icon so clicking X hides to the tray
            // and users can restore or Quit Velum at any time (even while syncing).
            setup_system_tray(app);
            Ok(())
        })
        .manage(session)
        .invoke_handler(tauri::generate_handler![
            get_tor_policy,
            create_wallet,
            recover_wallet,
            unlock_wallet,
            list_wallets,
            select_wallet,
            clear_wallet_selection,
            session_status,
            note_user_activity,
            lock_wallet,
            reveal_recovery_phrase,
            current_balance,
            receive_address,
            start_backends,
            sync_wallet,
            sync_progress,
            rescan_older_history,
            set_notifications_enabled,
            set_hide_amounts,
            refresh_wallet_tip,
            shutdown_backends,
            list_coins_by_mixdepth,
            get_coin_labels,
            set_coin_label,
            import_coin_labels,
            recent_activity,
            current_receive_address,
            new_receive_address,
            unfreeze_coin,
            freeze_coin,
            check_spend,
            preview_send,
            start_send,
            podle_preflight,
            preview_refresh_coins,
            start_refresh_coins,
            open_log_folder,
            export_diagnostic_logs,
            hygiene_report,
            backend_status,
            preview_mix,
            start_mix,
            mix_status,
            stop_mix,
            browse_orderbook,
            maker_explainer,
            preview_maker,
            maker_status,
            start_maker,
            stop_maker,
            fidelity_bond_summary,
            create_fidelity_bond_address,
            fund_fidelity_bond,
            sweep_expired_fidelity_bond,
            recover_fidelity_bond_month,
            yieldgen_report,
            tumbler_create_plan,
            tumbler_create_plan_detailed,
            tumbler_invalidate_plan_binding,
            tumbler_last_warnings,
            tumbler_start,
            tumbler_status,
            tumbler_stop,
            tumbler_delete_plan,
            tumbler_resume_after_refresh,
            open_tx_in_explorer,
            address_type_info,
            set_title_bar_theme,
            secret_protection::set_screen_capture_protection,
            secret_protection::copy_sensitive_clipboard,
            secret_protection::track_sensitive_clipboard,
            secret_protection::clear_sensitive_clipboard,
            quit_app,
        ])
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                // The X button hides to the system tray (falling back to
                // minimize if tray creation failed), so an active sync,
                // CoinJoin Mix, or Maker Offer is never stopped by accident.
                // Use the tray "Quit Velum" item or Settings "Quit Velum" to exit.
                // During an explicit quit the close is allowed through.
                match close_requested_decision(
                    IS_QUITTING.load(Ordering::SeqCst),
                    quit_phase(),
                ) {
                    CloseDecision::HideToTray => {
                        api.prevent_close();
                        secret_protection::clear_pending_on_close();
                        if let Some(w) = window.app_handle().get_webview_window("main") {
                            let _ = w.eval("window.velumWindowClosed && window.velumWindowClosed();");
                        }
                        if TRAY_READY.load(Ordering::SeqCst) {
                            let _ = window.hide();
                        } else {
                            let _ = window.minimize();
                        }
                    }
                    CloseDecision::WaitForShutdown => {
                        api.prevent_close();
                        let handle = window.app_handle().clone();
                        tauri::async_runtime::spawn(async move {
                            shutdown_backends_for_exit(&handle).await;
                            handle.exit(0);
                        });
                    }
                    CloseDecision::AllowExit => {}
                }
            }
        })
        .build(tauri::generate_context!())
        .expect("error while running Privacy Wallet")
        .run(|app, event| {
            match event {
                // OS logoff/shutdown or programmatic exit: stop backends
                // (bounded) before the process ends, so no daemon is left
                // running with an unlocked wallet. If a shutdown is already
                // running, hold this exit until it finishes.
                tauri::RunEvent::ExitRequested { api, code, .. } => {
                    match exit_requested_decision(quit_phase()) {
                        CloseDecision::AllowExit => {}
                        _ => {
                            if code.is_none() {
                                // User/OS requested exit (not our own
                                // app.exit after shutdown): keep the loop
                                // alive until backends are stopped.
                                api.prevent_exit();
                                IS_QUITTING.store(true, Ordering::SeqCst);
                                let handle = app.clone();
                                tauri::async_runtime::spawn(async move {
                                    shutdown_backends_for_exit(&handle).await;
                                    handle.exit(0);
                                });
                            } else {
                                shutdown_backends_once_blocking(app);
                            }
                        }
                    }
                }
                tauri::RunEvent::Exit => {
                    secret_protection::clear_pending_on_close();
                    shutdown_backends_once_blocking(app);
                }
                _ => {}
            }
        });
}


/// Show a blocking native error when the packaged runtime fails its
/// integrity check. The message never includes paths or secrets.
fn integrity_failure_dialog(message: &str) {
    eprintln!("Velum Wallet cannot start: {message}");
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        #[link(name = "user32")]
        extern "system" {
            fn MessageBoxW(hwnd: isize, text: *const u16, caption: *const u16, kind: u32) -> i32;
        }
        let text: Vec<u16> = std::ffi::OsStr::new(&format!("Velum Wallet cannot start.\n\n{message}"))
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let caption: Vec<u16> = std::ffi::OsStr::new("Velum Wallet")
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        // MB_OK | MB_ICONERROR
        unsafe {
            MessageBoxW(0, text.as_ptr(), caption.as_ptr(), 0x10);
        }
    }
    #[cfg(not(windows))]
    let _ = message;
}

/// Point `PRIVACY_WALLET_RUNTIME` at the Tauri-bundled `runtime/` tree when the
/// process has not already been given an override. Does nothing when the
/// staged resources are absent (dev `cargo run`).
fn apply_bundled_runtime_env(app: &tauri::AppHandle) {
    if std::env::var_os("PRIVACY_WALLET_RUNTIME").is_some() {
        return;
    }
    let Ok(resource_dir) = app.path().resource_dir() else {
        return;
    };
    for name in ["runtime", "bundled-runtime"] {
        let candidate = resource_dir.join(name);
        if runtime_tree_present(&candidate) {
            std::env::set_var("PRIVACY_WALLET_RUNTIME", &candidate);
            return;
        }
    }
    if runtime_tree_present(&resource_dir) {
        std::env::set_var("PRIVACY_WALLET_RUNTIME", &resource_dir);
    }
}

/// Fail closed on Neutrino auth; never invent a network.
///
/// The GUI sets no `NEUTRINO_NETWORK` and no `NEUTRINO_NO_AUTH` defaults:
/// the network is derived by wallet-core from the selected/unlocked wallet,
/// and neutrinod runs with its TLS + token auth. An inherited
/// `NEUTRINO_NO_AUTH` (which would make core start neutrinod with
/// `--no-auth`, plain HTTP on loopback) is removed, except in debug builds
/// where a developer explicitly opts in with
/// `VELUM_DEV_ALLOW_NEUTRINO_NO_AUTH=1` for local practice-network work.
/// If auth material is missing, core must refuse to start Neutrino rather
/// than fall back to unauthenticated HTTP.
fn sanitize_neutrino_env() {
    let dev_opt_in = cfg!(debug_assertions)
        && std::env::var("VELUM_DEV_ALLOW_NEUTRINO_NO_AUTH")
            .map(|v| v == "1")
            .unwrap_or(false);
    if !dev_opt_in && std::env::var_os("NEUTRINO_NO_AUTH").is_some() {
        std::env::remove_var("NEUTRINO_NO_AUTH");
    }
}

#[allow(dead_code)]
enum InstanceLock {
    // Lock held for the process lifetime (keep the handle alive).
    Acquired(std::fs::File),
    /// Another GUI instance already holds the lock.
    AlreadyRunning,
    /// Lock could not be created (e.g. wallet dir not writable yet);
    /// continue without it rather than bricking first run.
    Unavailable,
}

/// Single-instance guard via an exclusively-held lock file in the wallet
/// directory. On Windows the file is opened with share mode 0, so a second
/// process cannot open it while the first is alive; the OS releases it on
/// exit/crash, so there is no stale-lock state. Other platforms (dev only)
/// skip the guard.
fn acquire_single_instance_lock(wallet_dir: &Path) -> InstanceLock {
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        if std::fs::create_dir_all(wallet_dir).is_err() {
            return InstanceLock::Unavailable;
        }
        let lock_path = wallet_dir.join(".gui-instance.lock");
        match std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .share_mode(0)
            .open(&lock_path)
        {
            Ok(file) => InstanceLock::Acquired(file),
            // A second instance holding the lock surfaces as access denied
            // (ERROR_ACCESS_DENIED) or, depending on the Windows version and
            // file system, as ERROR_SHARING_VIOLATION (32) or
            // ERROR_LOCK_VIOLATION (33). All mean "already running".
            Err(e)
                if e.kind() == std::io::ErrorKind::PermissionDenied
                    || matches!(e.raw_os_error(), Some(32) | Some(33)) =>
            {
                InstanceLock::AlreadyRunning
            }
            Err(_) => InstanceLock::Unavailable,
        }
    }
    #[cfg(not(windows))]
    {
        let _ = wallet_dir;
        InstanceLock::Unavailable
    }
}

fn runtime_tree_present(path: &Path) -> bool {
    path.is_dir()
        && (path.join("bin").is_dir() || path.join("jmwalletd-runtime").is_dir())
}

fn dirs_wallet() -> PathBuf {
    resolve_wallet_dir(
        std::env::current_dir().ok().as_deref(),
        std::env::current_exe().ok().as_deref(),
        std::env::var_os("PRIVACY_WALLET_WALLET_DIR")
            .map(PathBuf::from)
            .as_deref(),
    )
}

#[cfg(test)]
mod tests {
    use super::is_allowed_explorer_url;

    #[test]
    fn explorer_opener_accepts_only_exact_tx_urls() {
        let txid = "a10513ff4e49b8331360ee221bf5b63f72459e435e2a9a77bdd0cddc1bd351ac";
        assert!(is_allowed_explorer_url(&format!(
            "https://mempool.space/tx/{txid}"
        )));
        assert!(is_allowed_explorer_url(&format!(
            "https://mempool.space/signet/tx/{txid}"
        )));
        for bad in [
            "https://mempool.space/".to_string(),
            "https://mempool.space/tx/abc".to_string(),
            format!("https://mempool.space/tx/{txid}/extra"),
            format!("https://mempool.space/tx/{txid}?x=1"),
            format!("http://mempool.space/tx/{txid}"),
            format!("https://mempool.space.evil.example/tx/{txid}"),
            format!("https://evil.example/tx/{txid}"),
            "file:///etc/passwd".to_string(),
            format!("https://mempool.space/signet/tx/{txid} "),
        ] {
            assert!(!is_allowed_explorer_url(&bad), "{bad}");
        }
    }
}

#[cfg(test)]
mod quit_tests {
    use super::{
        close_requested_decision, exit_requested_decision, should_restore_window,
        tray_menu_action, CloseDecision, QuitPhase, TrayAction,
    };

    #[test]
    fn window_x_hides_to_tray_unless_quit_was_requested() {
        for phase in [QuitPhase::Running, QuitPhase::ShuttingDown, QuitPhase::Done] {
            assert_eq!(close_requested_decision(false, phase), CloseDecision::HideToTray);
        }
        assert_eq!(
            close_requested_decision(true, QuitPhase::ShuttingDown),
            CloseDecision::WaitForShutdown
        );
        assert_eq!(
            close_requested_decision(true, QuitPhase::Running),
            CloseDecision::WaitForShutdown
        );
        assert_eq!(
            close_requested_decision(true, QuitPhase::Done),
            CloseDecision::AllowExit
        );
    }

    #[test]
    fn exit_waits_for_in_flight_shutdown_and_allows_after_done() {
        assert_eq!(
            exit_requested_decision(QuitPhase::Running),
            CloseDecision::WaitForShutdown
        );
        assert_eq!(
            exit_requested_decision(QuitPhase::ShuttingDown),
            CloseDecision::WaitForShutdown
        );
        assert_eq!(exit_requested_decision(QuitPhase::Done), CloseDecision::AllowExit);
    }

    #[test]
    fn tray_quit_blocks_window_restore_and_dispatches_quit() {
        assert!(should_restore_window(false, QuitPhase::Running));
        assert!(!should_restore_window(true, QuitPhase::Running));
        assert!(!should_restore_window(false, QuitPhase::ShuttingDown));
        assert!(!should_restore_window(true, QuitPhase::Done));

        assert_eq!(tray_menu_action("tray_quit", false), TrayAction::Quit);
        assert_eq!(tray_menu_action("tray_quit", true), TrayAction::Quit);
        assert_eq!(tray_menu_action("tray_open", false), TrayAction::Open);
        assert_eq!(tray_menu_action("tray_open", true), TrayAction::Ignore);
        assert_eq!(tray_menu_action("unknown", false), TrayAction::Ignore);
    }
}

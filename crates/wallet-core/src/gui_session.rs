//! App-session state and command logic for the GUI, free of any UI toolkit.
//!
//! The Tauri crate only forwards its commands to the methods here, so all
//! behavior can be unit tested on any platform. Beginner Mix (taker) commands
//! live here and reuse `mix::{attach_orderbook_summary, preview_mix_selection, prepare_mix, MixFlow}`.
//! Direct Send uses `send::{preview_send_selection, broadcast_direct_send_outcome}` and follows the
//! unlocked wallet's network (no extra Mainnet block on Send). Opt-in Maker is per-session
//! only and never auto-starts.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use zeroize::{Zeroize, Zeroizing};

use bitcoin::Network;
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex as AsyncMutex;

use crate::activity::ActivityView;
use crate::mempool_conflict::{
    apply_jm_frozen_flags_authoritative, drop_coins_spent_by_history,
    filter_conflicted_mempool_coins, hidden_spent_coins, input_outpoints_from_hex,
};
use crate::addresses::{find_reuse, ClassifiedCoin};
use crate::gui_api::{
    build_coin_list, check_spend_ids, explorer_tx_url, hygiene_report, new_receive_address,
    validate_destination, validate_password_input, validate_utxo_ids, wallet_metadata_for,
    CoinListView, GuiError, GuiErrorKind, HygieneReport, ReceiveAddressInfo, TumblerParameters,
    TumblerPlanView, WalletMetadata,
};
use crate::hygiene::{allocate_destination_if_own, peek_receive_address, SpendCheck, SpendUiMode};
use crate::notifications::{
    mix_notification, sent_notification, IncomingTracker,
    MixPhaseTracker, TumblerTracker, WalletNotification,
};
use crate::scan_window::{
    check_widen_only, clear_pending_scan, load_pending_scan, save_pending_scan, BirthdayChoice,
    PendingScan, PendingScanKind,
};
use crate::send::{
    broadcast_direct_send_outcome, exclude_pending_unknown, load_pending_unknown,
    reconcile_pending_unknown, require_no_pending_unknown, save_pending_unknown,
    PendingReconcile, PendingReconcileEvidence, PendingUnknownSend,
    preview_send_selection_explicit_with_fee, revalidate_preview, verify_broadcast_tx,
    SendBroadcastOutcome, SendBroadcastResult, SendFeeChoice, SendPreview,
};
use crate::sync_progress::{combine_sync_progress, scan_state_from_logs, SyncProgress};
use crate::orderbook::{
    fetch_orderbook_browse, load_ignored_maker_nicks,
    partial_amount_when_sweep_cannot_fill_with_policy, require_orderbook_for_mix,
    summarize_for_mix_with_policy, OrderbookBrowseView, OrderbookClient,
    OrderbookClientConfig, OrderbookSource,
};
use crate::maker::{
    bond_economics_warning, check_advertisable_bond, maker_plain_language_error, offer_view,
    resolve_maker_offer_with_balance, validate_bond_fee, MakerOfferOverrides, MakerRunPhase,
    MakerStartGate, MakerStatusView, MAKER_OPT_IN_EXPLAINER,
};
use crate::mix::{
    attach_orderbook_summary, attach_podele_preflight, choose_mix_group, coins_from_jm_utxos,
    destination_pocket_warning, eligible_mix_coins, maker_overlap_warning, mix_available_sats,
    mix_preview_fingerprint, mix_preview_materially_changed, mix_ranges, prepare_mix_bound,
    preview_mix_selection_with_estimate, require_mix_amount_fits, verify_daemon_utxos_for_mix,
    verify_mix_preview_binding, MixDestination, MixFlow, MixGatePhase, MixPreview,
    MixPreviewBinding, MixPreviewFingerprint, MixRanges, MixSelection, MixStartGate,
    PinnedTakerPolicy, DEFAULT_COUNTERPARTIES,
};
use crate::mixdepth::{CoinRef, Mixdepth, WalletBalanceView};
use crate::neutrino_client::{balance_view_from_coins, NeutrinoClient};
use crate::seed::MnemonicLength;
use crate::supervisor::BackendStatus;
use crate::commitment_history::ensure_commitment_history_for_mix;
use crate::jm_client::wait_for_jm_daemon;
use crate::jm_wallet_setup::create_local_wallet_via_jm_create;
use crate::runtime_paths::jm_data_dir;
use crate::sync::{
    backend_network_name, catch_up_wallet_tip, jm_recover_and_display,
    wait_for_idle_rescan_slot, wait_for_neutrino_sync_for_network, SyncOrchestrator, SyncReport,
    NEW_WALLET_BIRTHDAY_MARGIN_BLOCKS,
};
use crate::tor::TorPolicy;
use crate::wallet_file::{validate_new_password, UnlockedWallet, WalletFileHeader};
use crate::wallet_names::{
    ensure_no_case_collision, jm_walletname_for, list_wallet_entries, validate_wallet_name,
    wallet_path_in, WalletListEntry, DEFAULT_WALLET_NAME,
};
use crate::{local_receive_view, DEFAULT_MIXDEPTH_COUNT};

/// Default idle auto-lock. The Tauri layer should also call
/// [`GuiSession::auto_lock_if_idle`] on a timer and on OS suspend/lock, and
/// clear any displayed seed phrase when it reports a lock (backend cannot
/// clear the DOM).
pub const DEFAULT_AUTO_LOCK: Duration = Duration::from_secs(15 * 60);
/// FROZEN legacy identifier: JoinMarket daemon wallet name used as
/// the fallback for the default wallet. Renaming it would orphan the
/// daemon-side wallet file of existing installs, so it stays verbatim
/// until a migration renames the daemon wallet itself. Do not "fix" the
/// branding here; new wallets get Velum-derived names via
/// `jm_walletname_for`.
const LEGACY_JM_WALLETNAME_FALLBACK: &str = "privacy-wallet";
/// `[taker] bare_pubkey_policy = "strict"` (JoinMarket NG 0.45.0) is
/// pinned in the managed daemon config by
/// `mix::PinnedTakerPolicy::config_lines` and verified before and after
/// the write by `mix::PinnedTakerPolicy::verify_config_text`
/// (`jm_process::write_managed_config_with_scan`). See
/// `mix::PINNED_BARE_PUBKEY_POLICY` and `docs/REPIN_0.45.0.md`.
/// How long a preview snapshot stays confirmable.
const PREVIEW_TTL: Duration = Duration::from_secs(10 * 60);
/// How long an Unknown Mix/Maker outcome may defer idle auto-lock.
/// Running/Offering defer indefinitely (locking would kill live work),
/// but Unknown must not keep the wallet unlocked forever: after this
/// cap the GUI locks and the daemon session is retained (not released)
/// with a warning, so a possibly-live CoinJoin/offer is not killed and
/// the user can unlock to check or stop it.
const UNKNOWN_AUTO_LOCK_DEFERRAL_CAP: Duration = Duration::from_secs(10 * 60);
/// Auto-Mix plan binding lifetime. Longer than other preview bindings:
/// recreating a plan burns a fresh destination address each time, and
/// the plan/parameters are re-verified against the daemon at Start, so
/// an hour is safe. Recreating with the same target pocket also reuses
/// the previous (never-shown, unused) destination instead of burning
/// another address.
const TUMBLER_BINDING_TTL_SECONDS: i64 = 60 * 60;
/// Minimum interval between locked-state backend warmup starts.
const LOCKED_BACKEND_START_MIN_INTERVAL: Duration = Duration::from_secs(5);

/// Restore-compatibility notice the UI must show before Recover .
pub const RESTORE_COMPATIBILITY_NOTICE: &str = "Restore supports English 12/24-word phrases, native SegWit (BIP-84), and mixdepths 0-4. A phrase protected by a BIP-39 passphrase opens a different, empty wallet unless you enter that passphrase. Nested SegWit (BIP-49), other wordlists, 15/18/21-word phrases, and funds beyond mixdepth 4 are not scanned.";

/// Seed-display notice for the UI layer: clear the phrase from the
/// DOM on lock, on navigation, after recover (success or failure), and after
/// a short timeout; never keep it in a form field.
pub const SEED_DISPLAY_NOTICE: &str =
    "Show the recovery phrase once, require backup confirmation, auto-hide it, and clear it from the page on lock or navigation.";

/// Summary shown after create/recover/unlock.
#[derive(Debug, Serialize)]
pub struct WalletSummary {
    pub name: String,
    pub path: String,
    pub network: String,
    pub address_type: String,
    pub mixdepth_count: u32,
    pub word_count: usize,
    pub balance: WalletBalanceView,
    pub tor_required: bool,
    /// BIP-32 master fingerprint: compare after recover/unlock to confirm
    /// this is the expected wallet (a substituted file shows a different one).
    pub fingerprint: Option<String>,
    /// Wallet-file format version (2 = authenticated header).
    pub file_version: u32,
    /// True when a BIP-39 passphrase is part of derivation.
    pub bip39_passphrase: bool,
    /// Stored wallet birthday / scan start height, when known.
    #[serde(default)]
    pub birthday_height: Option<u64>,
    /// Height history is (or will be) scanned from: the pending
    /// recovery height once resolved, else the birthday. Lets the UI
    /// show "scanned from block N" after recovery.
    #[serde(default)]
    pub scan_start_height: Option<u64>,
    /// True while this wallet's initial recovery scan is still pending.
    #[serde(default)]
    pub recovery_scan_pending: bool,
    /// pocket/maker ranges + preset hints (additive).
    #[serde(default)]
    pub mix_ranges: Option<MixRanges>,
    #[serde(default)]
    pub wallet_metadata: Option<WalletMetadata>,
}

/// Result of a widen-only "scan further back" rescan.
#[derive(Debug, Clone, Serialize)]
pub struct RescanOlderResult {
    /// Height history was rescanned from.
    pub scan_start_height: u64,
    /// Birthday stored before the widening, when known.
    pub previous_birthday_height: Option<u64>,
    pub report: SyncReport,
}

/// Result of a local password change. `jm_password_rotated` is false until
/// the daemon client exposes a change-password endpoint; the UI must show
/// `warning` and must not present this as a full rotation.
#[derive(Debug, Clone, Serialize)]
pub struct ChangePasswordResult {
    pub fingerprint: Option<String>,
    pub jm_password_rotated: bool,
    pub warning: String,
}

/// Returned once at creation; the only time the phrase is handed to the UI.
/// `Debug` is hand-written so the phrase can never reach a log.
#[derive(Serialize)]
pub struct CreateResult {
    pub name: String,
    pub path: String,
    /// One-time display copy. The UI must clear it from the DOM on lock,
    /// navigation, dismissal, and timeout (see `SEED_DISPLAY_NOTICE`).
    pub mnemonic: String,
    pub network: String,
    pub balance: WalletBalanceView,
    pub fingerprint: Option<String>,
}

impl std::fmt::Debug for CreateResult {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CreateResult")
            .field("path", &"<wallet file>")
            .field("mnemonic", &"<redacted>")
            .field("network", &self.network)
            .finish()
    }
}

/// Recovery phrase returned only after the wallet password was checked again.
/// Debug output is redacted; the phrase is never logged or written to disk.
#[derive(Serialize)]
pub struct RecoveryPhraseReveal {
    pub mnemonic: String,
}

impl std::fmt::Debug for RecoveryPhraseReveal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RecoveryPhraseReveal")
            .field("mnemonic", &"<redacted>")
            .finish()
    }
}

/// Whether a wallet file is present and whether this process has unlocked it.
/// `network` is taken from the unlocked session, or from the file header when locked.
#[derive(Debug, Clone, Serialize)]
pub struct SessionStatus {
    /// True when at least one `*.wallet` file exists (or a wallet is unlocked).
    pub wallet_exists: bool,
    pub unlocked: bool,
    /// Wallet chosen for unlock / replace, when set.
    pub selected_wallet: Option<String>,
    /// All local wallet files (secret-free), sorted by name.
    pub wallets: Vec<WalletListEntry>,
    pub network: Option<String>,
    pub address_type: Option<String>,
    pub mixdepth_count: Option<u32>,
    /// Master fingerprint of the open wallet (None while locked: the header
    /// copy is unauthenticated until unlock).
    pub fingerprint: Option<String>,
    /// Seconds until idle auto-lock, when unlocked and enabled.
    pub auto_lock_in_seconds: Option<u64>,
    /// Non-secret warning from the last lock (e.g. daemon release failed).
    pub lock_warning: Option<String>,
    /// Stored wallet birthday / scan start height (unlocked only).
    #[serde(default)]
    pub birthday_height: Option<u64>,
    /// True while a recovery/rescan scan override is pending for the
    /// open or selected wallet.
    #[serde(default)]
    pub recovery_scan_pending: bool,
    /// Desktop notifications toggle mirrored from Settings (default on).
    #[serde(default)]
    pub notifications_enabled: bool,
    /// Hide-amounts eye toggle mirrored from the UI.
    #[serde(default)]
    pub hide_amounts: bool,
    /// pocket/maker ranges for the open/selected wallet (additive).
    #[serde(default)]
    pub mix_ranges: Option<MixRanges>,
    /// Full wallet metadata incl. Auto-Mix preset hints (additive).
    #[serde(default)]
    pub wallet_metadata: Option<WalletMetadata>,
    /// a broadcast outcome is unknown for the open wallet and
    /// its coins stay locked until reconciliation (additive).
    #[serde(default)]
    pub send_outcome_unknown: bool,
}


/// Coarse Mix lifecycle for the simple start / result / error UI.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MixRunPhase {
    Idle,
    Starting,
    Running,
    Stopping,
    /// Start/stop outcome could not be confirmed; never retry blindly.
    Unknown,
    Complete,
    Failed,
    Cancelled,
}

/// Secret-free Mix status for the dashboard panel.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MixStatusView {
    pub phase: MixRunPhase,
    pub run_id: Option<String>,
    pub txid: Option<String>,
    pub error: Option<String>,
    pub message: String,
}

impl MixStatusView {
    pub fn idle() -> Self {
        Self {
            phase: MixRunPhase::Idle,
            run_id: None,
            txid: None,
            error: None,
            message: "Idle — ready to Mix as a taker when backends are up.".into(),
        }
    }
}

/// Returned when a taker CoinJoin is accepted by jmwalletd (HTTP 202).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MixStartResult {
    pub run_id: String,
    pub status: MixStatusView,
    pub preview: MixPreview,
}

/// Detailed Auto-Mix create result (additive): the unchanged plan view
/// plus eligibility, target-pocket warnings, preset hints and the
/// daemon-reported fee estimate/cap . The existing
/// `tumbler_create_plan*` signatures keep returning the plan view.
#[derive(Debug, Clone, Serialize)]
pub struct TumblerCreateResult {
    pub plan: TumblerPlanView,
    pub warnings: Vec<String>,
    pub eligibility: crate::tumbler::TumblerEligibility,
    pub preset_hints: Vec<crate::tumbler::TumblerSchedulePreset>,
    pub fee_estimate_sats: Option<u64>,
    pub fee_cap_sats: Option<u64>,
}

/// Fidelity-bond funding result plus the bond-economics warning, when
/// one applies. Flattened so the wire shape keeps every
/// `FundBondResult` field and adds `warning` (null when none).
#[derive(Debug, Clone, Serialize)]
pub struct FundBondOutcome {
    #[serde(flatten)]
    pub result: crate::fidelity_bond::FundBondResult,
    pub warning: Option<String>,
}

struct Unlocked {
    name: String,
    path: PathBuf,
    wallet: UnlockedWallet,
    jm_token: Option<String>,
    jm_refresh_token: Option<String>,
    jm_token_expires_at: Option<Instant>,
    jm_walletname: Option<String>,
    /// Coins from the last successful sync (empty until then).
    coins: Vec<ClassifiedCoin>,
    synced: bool,
    /// Last Mix (taker) status for the simple UI panel.
    mix_status: MixStatusView,
    /// Last Maker (offer liquidity) status — always Idle after unlock; never auto-starts.
    maker_status: MakerStatusView,
    /// Last Auto-Mix plan this session saw (None until status/create).
    tumbler_status: Option<TumblerPlanView>,
    activity_addresses: crate::addresses::ActivityAddressCache,
}

/// Everything the GUI process keeps for one app run.
pub struct GuiSession {
    wallet_dir: PathBuf,
    tor_policy: TorPolicy,
    /// Wallet name selected for unlock / replace (chooser → locked).
    selected_wallet: Mutex<Option<String>>,
    unlocked: Mutex<Option<Unlocked>>,
    sync: AsyncMutex<SyncOrchestrator>,
    /// JoinMarket recover guard. A timed-out recover may still hold the daemon
    /// admission lock, so the same wallet must not POST `/wallet/recover` again
    /// and no other recover may start while one may still be in flight.
    /// A successful unlock of a different wallet must not consume this: an
    /// imported wallet that JoinMarket has never stored still needs recover.
    jm_recover_gate: Mutex<JmRecoverGate>,
    /// JoinMarket daemon session (access + refresh token, expiry, JM wallet name)
    /// of the wallet opened in this app, kept after the GUI locks so the daemon
    /// session can still be refreshed or released. Never returned to the UI.
    jm_session: Mutex<Option<JmSessionTokens>>,
    /// Locally broadcast transactions (Send, self-transfer, Mix, Bond) recorded
    /// immediately so History shows them as Pending (0 confirmations) before
    /// Neutrino sees them mined into a block. Keyed by local wallet name.
    pending_local_activity: Mutex<Vec<(String, crate::activity::LocalPendingActivity)>>,
    /// Incremented on every GUI lock. Background syncs started before a lock
    /// must not leave the daemon wallet unlocked afterwards.
    lock_generation: AtomicU64,
    /// Single-flight reservation for Send/Mix/Maker/Sync . Held for
    /// the whole operation, across daemon awaits.
    operation: Mutex<Option<OperationKind>>,
    /// Server-side preview snapshots confirm must match.
    previews: Mutex<PreviewSnapshots>,
    /// Inputs of broadcasts this session made; filtered out of every later
    /// coin-cache replacement so a spent coin cannot re-enter as spendable.
    pending_spent: Mutex<HashSet<String>>,
    /// Bumped whenever the cached coin set is replaced; previews bind to it.
    coin_version: AtomicU64,
    last_activity: Mutex<Instant>,
    auto_lock: Mutex<Option<Duration>>,
    last_lock_warning: Mutex<Option<String>>,
    /// Lock was requested mid-operation: release the daemon session when the
    /// operation finishes instead of racing it.
    pending_jm_release: AtomicBool,
    last_locked_backend_start: Mutex<Option<Instant>>,
    /// duplicate-start gates (in addition to the operation guard).
    mix_gate: std::sync::Arc<MixStartGate>,
    maker_gate: std::sync::Arc<MakerStartGate>,
    /// Counterparty nicks from the last completed Mix round .
    previous_maker_nicks: Mutex<Vec<String>>,
    /// Coins hidden by pending spends at last sync, for surfacing .
    hidden_coin_notes: Mutex<Vec<String>>,
    /// Local wallet name whose Auto-Mix plan is running in the daemon.
    /// Kept at session level (not in `Unlocked`) so it survives the GUI
    /// locking: the daemon session is retained for the plan, sleep stays
    /// prevented, and the JoinMarket session is only released once the
    /// plan is no longer running.
    tumbler_running_wallet: Mutex<Option<String>>,
    /// Desktop notifications master toggle (Settings mirror, default on).
    notifications_enabled: AtomicBool,
    /// Hide-amounts eye toggle mirror; amounts are omitted from
    /// notification text while active.
    hide_amounts: AtomicBool,
    /// Notifications waiting for the GUI tray balloon.
    notification_queue: Mutex<Vec<(WalletNotification, Option<u64>)>>,
    incoming_tracker: Mutex<IncomingTracker>,
    mix_tracker: Mutex<MixPhaseTracker>,
    tumbler_tracker: Mutex<TumblerTracker>,
    /// Last authenticated Neutrino client + data dir, so progress
    /// polling never queues behind a long sync holding the
    /// orchestrator lock.
    progress_source_cache: Mutex<Option<(NeutrinoClient, PathBuf)>>,
    /// pending-unknown broadcasts, keyed by local wallet name.
    /// Session-level (survives GUI lock) so locking/unlocking can never
    /// free coins a possibly-broadcast payment already spent.
    pending_unknown_sends: Mutex<Vec<(String, PendingUnknownSend)>>,
    /// pending Auto-Mix plan binding + the exact parameters it was
    /// created with, keyed by local wallet name.
    tumbler_binding: Mutex<Option<(String, crate::tumbler::TumblerPlanBinding, TumblerParameters)>>,
    /// Last Auto-Mix create warnings (target-pocket/eligibility), for the
    /// detailed create result; the plan view shape itself is unchanged.
    tumbler_last_warnings: Mutex<Vec<String>>,
    /// single-flight gate for the passwordless tip refresh.
    refresh_in_progress: AtomicBool,
    /// When an Unknown Mix/Maker outcome first deferred idle auto-lock
    /// past its deadline; the deferral is capped (see
    /// `UNKNOWN_AUTO_LOCK_DEFERRAL_CAP`).
    unknown_auto_lock_since: Mutex<Option<Instant>>,
    /// Auto-lock locked the GUI while a Mix/Maker outcome was Unknown:
    /// the daemon session must be retained, never released, until the
    /// user unlocks and checks/stops it.
    retain_jm_session_after_lock: AtomicBool,
    /// Last Auto-Mix destination allocated for a wallet + target pocket
    /// whose plan never started. Reused on recreate (same wallet/target,
    /// still unused) so expiry/settings edits do not burn a fresh
    /// address every time. Cleared when a plan starts or is deleted.
    tumbler_reusable_destination: Mutex<Option<(String, String, u32)>>,
    /// serialises backend start/shutdown transitions so the
    /// operation check and the process change cannot interleave.
    backend_transition: AsyncMutex<()>,
    /// Set once backends were started successfully in this process, so the
    /// supervisor only restarts backends the user/session actually started.
    backends_started: AtomicBool,
    /// Set when an app quit / backend shutdown begins; the supervisor never
    /// restarts backends after this.
    backends_stopping: AtomicBool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AutoLockDeferral {
    None,
    /// Starting/Running/Offering/Stopping work (or a running Auto-Mix
    /// plan): defer idle auto-lock indefinitely.
    Definite,
    /// Only an Unknown Mix/Maker outcome: defer up to a bounded cap.
    UnknownOnly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OperationKind {
    Send,
    Mix,
    Maker,
    Sync,
    Maintenance,
    /// A short Auto-Mix control call (create/start/stop/delete). The plan
    /// itself runs in the daemon for hours; mutual exclusion with the
    /// long-running plan is checked separately from the cached plan.
    Tumbler,
    /// Fidelity bond create/fund/sweep/recover: a direct-send
    /// class operation, mutually exclusive with Mix/Maker/Auto-Mix/Send.
    Bond,
}

impl OperationKind {
    fn label(self) -> &'static str {
        match self {
            Self::Send => "Send",
            Self::Mix => "Mix",
            Self::Maker => "Offer liquidity",
            Self::Sync => "Sync",
            Self::Maintenance => "wallet maintenance",
            Self::Tumbler => "Auto-Mix",
            Self::Bond => "fidelity bond",
        }
    }
}

/// RAII reservation: dropping it (including on error paths) frees the slot.
struct OperationGuard<'a> {
    session: &'a GuiSession,
    kind: OperationKind,
}

impl Drop for OperationGuard<'_> {
    fn drop(&mut self) {
        if let Ok(mut g) = self.session.operation.lock() {
            if *g == Some(self.kind) {
                *g = None;
            }
        }
    }
}

#[derive(Default)]
struct PreviewSnapshots {
    send: Option<SendSnapshot>,
    mix: Option<MixSnapshot>,
    maker: Option<MakerSnapshot>,
}

#[derive(Clone)]
struct SendSnapshot {
    wallet_name: String,
    destination: String,
    amount_sats: u64,
    mixdepth: u32,
    /// Explicit ids as previewed (None = auto selection).
    requested_utxo_ids: Option<Vec<String>>,
    /// Coin ids the preview resolved to (auto selection frozen at preview).
    resolved_utxo_ids: Vec<String>,
    mode: String,
    selected_total_sats: u64,
    selected_utxo_count: usize,
    requires_privacy_ack: bool,
    sweep: bool,
    preview_binding: String,
    /// Fee choice bound into the preview; confirm must present the same.
    fee_choice: Option<SendFeeChoice>,
    coin_version: u64,
    created: Instant,
    allow_same_pocket_refresh: bool,
}

#[derive(Clone)]
struct MixSnapshot {
    wallet_name: String,
    mixdepth: u32,
    requested_amount_sats: u64,
    /// Amount after sweep-to-makers fitting at preview time. Confirm uses
    /// exactly this; it never re-fits against a changed order book.
    amount_after_fit_sats: u64,
    counterparties: u32,
    requested_utxo_ids: Option<Vec<String>>,
    /// Pinned coin ids in the previewed selection (empty = daemon sweep).
    coin_ids: Vec<String>,
    sweep_estimate_sats: Option<u64>,
    binding: Option<MixPreviewBinding>,
    coin_version: u64,
    created: Instant,
    /// materiality fingerprint of the preview the user saw.
    fingerprint: Option<MixPreviewFingerprint>,
    /// coin-group disclosure shown at preview, if any.
    group_disclosure: Option<String>,
}

#[derive(Clone)]
struct MakerSnapshot {
    wallet_name: String,
    offer_summary: String,
    created: Instant,
    /// filtered-offer warning shown at preview, if any.
    #[allow(dead_code)]
    filtered_offer_warning: Option<String>,
    /// True when Start needs an explicit filtered-offer acknowledgement.
    filtered_ack_required: bool,
}

/// JoinMarket session token plus the JM wallet name it belongs to.
type JmSessionRef = (String, String);

/// Proactive refresh margin: renew the 30-minute JWT access token when fewer
/// than 120 seconds remain before expiry.
const JM_TOKEN_REFRESH_MARGIN: Duration = Duration::from_secs(120);

/// JoinMarket session tokens (access + refresh + expiry + wallet name).
/// Zeroizes both tokens on drop.
#[derive(Clone)]
struct JmSessionTokens {
    token: String,
    refresh_token: Option<String>,
    expires_at: Option<Instant>,
    walletname: String,
}

impl Drop for JmSessionTokens {
    fn drop(&mut self) {
        self.token.zeroize();
        if let Some(rt) = self.refresh_token.as_mut() {
            rt.zeroize();
        }
    }
}

fn token_expiry_from_secs(expires_in: u64) -> Option<Instant> {
    if expires_in == 0 {
        None
    } else {
        Some(Instant::now() + Duration::from_secs(expires_in))
    }
}

fn now_unix_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn network_from_str(s: &str) -> Result<Network, GuiError> {
    match s {
        "bitcoin" | "mainnet" => Ok(Network::Bitcoin),
        "testnet" => Ok(Network::Testnet),
        "signet" => Ok(Network::Signet),
        "regtest" => Ok(Network::Regtest),
        _ => Err(GuiError::invalid("unknown network")),
    }
}

fn network_name(n: Network) -> &'static str {
    match n {
        Network::Bitcoin => "bitcoin",
        Network::Testnet => "testnet",
        Network::Signet => "signet",
        Network::Regtest => "regtest",
        _ => "bitcoin",
    }
}

/// Policy for setting a new password (create/recover/change).
fn check_new_password(password: &str) -> Result<(), GuiError> {
    validate_password_input(password)?;
    validate_new_password(password).map_err(GuiError::from)
}

/// Input bound for entering an existing password. Wallets created under an
/// older, weaker policy must still be able to unlock/send/mix.
fn check_password(password: &str) -> Result<(), GuiError> {
    validate_password_input(password)?;
    if password.is_empty() {
        return Err(GuiError::invalid("enter the wallet password"));
    }
    Ok(())
}

fn preview_required(what: &str) -> GuiError {
    let mut e = GuiError::invalid(format!(
        "Preview the {what} again before confirming — the preview is missing, expired, or no longer matches."
    ));
    e.code = "preview_required".into();
    e
}

/// User-facing reason why GUI Create could not use JoinMarket.
///
/// Keeps the technical detail (HTTP client / session note) at the end so the
/// headline states plainly whether the bundled JoinMarket runtime is missing
/// or present but failed to start. Does not claim readiness.
fn jm_create_unavailable_message(
    jm_installed: bool,
    _last_start_error: Option<&str>,
    _wait_detail: &str,
) -> String {
    // Coarse message only: daemon URLs/paths/error bodies stay out of the UI.
    if jm_installed {
        "JoinMarket failed to start, so a new wallet cannot be created. The bundled JoinMarket runtime was found but its daemon did not become ready. Check backend status, then try again.".to_string()
    } else {
        "The JoinMarket runtime is missing from this installation, so a new wallet cannot be created. Reinstall a build that includes the portable JoinMarket runtime.".to_string()
    }
}

fn jm_create_session_timeout() -> std::time::Duration {
    if cfg!(test) {
        std::time::Duration::from_secs(5)
    } else {
        std::time::Duration::from_secs(60)
    }
}


fn jm_recover_timed_out(message: &str) -> bool {
    let s = message.to_ascii_lowercase();
    s.contains("timed out") || s.contains("timeout") || s.contains("error sending request")
}

/// Tracks which JoinMarket wallets this process already tried to recover,
/// and whether a recover may still be running after a timeout.
#[derive(Default)]
struct JmRecoverGate {
    attempted_names: std::collections::HashSet<String>,
    in_flight: bool,
}

/// Status snapshot used while the sync orchestrator lock is held by a
/// backend start. Reads only the local Tor notice log (no secrets).
fn busy_backend_status() -> BackendStatus {
    use crate::supervisor::{ComponentState, ComponentStatus};
    let pct = tor_bootstrap_percent_from_log();
    let tor_detail = match pct {
        Some(p) => format!("starting / bootstrapping ({p}%)"),
        None => "starting / bootstrapping".to_string(),
    };
    let mut status = BackendStatus::assemble(
        ComponentStatus::new("tor", ComponentState::Starting, tor_detail),
        ComponentStatus::new("neutrino", ComponentState::Starting, "starting or syncing"),
        ComponentStatus::new("jmwalletd", ComponentState::Starting, "starting"),
        true,
    );
    status.tor_bootstrap_percent = pct;
    status
}

/// Last `Bootstrapped NN%` value in the managed Tor notice log.
fn tor_bootstrap_percent_from_log() -> Option<u8> {
    use std::io::{Read, Seek, SeekFrom};
    let path = crate::runtime_paths::runtime_data_dir()
        .join("tor")
        .join("tor-notice.log");
    let mut f = std::fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    let tail = 64 * 1024;
    if len > tail {
        f.seek(SeekFrom::Start(len - tail)).ok()?;
    }
    let mut buf = Vec::new();
    f.take(tail).read_to_end(&mut buf).ok()?;
    let text = String::from_utf8_lossy(&buf);
    let idx = text.rfind("Bootstrapped ")?;
    let rest = &text[idx + "Bootstrapped ".len()..];
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    if !rest[digits.len()..].starts_with('%') {
        return None;
    }
    digits.parse::<u8>().ok().filter(|p| *p <= 100)
}

/// Authenticated context for one fidelity bond operation .
struct BondAuth {
    client: crate::jm_client::JmClient,
    token: String,
    walletname: String,
    wallet_path: PathBuf,
    local_name: String,
    network: Network,
    mixdepth_count: u32,
    generation: u64,
}

impl GuiSession {

    /// Allow one recover for this JoinMarket wallet name, unless this name
    /// already attempted recover or another recover may still be in flight.
    fn begin_jm_recover(&self, walletname: &str) -> bool {
        let Ok(mut gate) = self.jm_recover_gate.lock() else {
            return false;
        };
        if gate.in_flight || gate.attempted_names.contains(walletname) {
            return false;
        }
        gate.in_flight = true;
        gate.attempted_names.insert(walletname.to_string());
        true
    }

    /// Release the in-flight recover slot unless the request timed out and the
    /// daemon may still be recovering. A later successful unlock means the
    /// daemon is usable again, so a stuck slot can be cleared.
    fn finish_jm_recover(&self, allowed: bool, timed_out: bool, succeeded: bool) {
        let Ok(mut gate) = self.jm_recover_gate.lock() else {
            return;
        };
        if succeeded {
            gate.in_flight = false;
            return;
        }
        if allowed && !timed_out {
            gate.in_flight = false;
        }
    }

    pub fn new(wallet_dir: PathBuf, tor_policy: TorPolicy) -> Result<Self, GuiError> {
        let sync = SyncOrchestrator::new(tor_policy.clone())?;
        Ok(Self::with_orchestrator(wallet_dir, tor_policy, sync))
    }

    pub fn with_orchestrator(
        wallet_dir: PathBuf,
        tor_policy: TorPolicy,
        sync: SyncOrchestrator,
    ) -> Self {
        Self {
            wallet_dir,
            tor_policy,
            selected_wallet: Mutex::new(None),
            unlocked: Mutex::new(None),
            sync: AsyncMutex::new(sync),
            jm_session: Mutex::new(None),
            pending_local_activity: Mutex::new(Vec::new()),
            lock_generation: AtomicU64::new(0),
            jm_recover_gate: Mutex::new(JmRecoverGate::default()),
            operation: Mutex::new(None),
            previews: Mutex::new(PreviewSnapshots::default()),
            pending_spent: Mutex::new(HashSet::new()),
            coin_version: AtomicU64::new(0),
            last_activity: Mutex::new(Instant::now()),
            auto_lock: Mutex::new(Some(DEFAULT_AUTO_LOCK)),
            last_lock_warning: Mutex::new(None),
            pending_jm_release: AtomicBool::new(false),
            last_locked_backend_start: Mutex::new(None),
            mix_gate: std::sync::Arc::new(MixStartGate::new()),
            maker_gate: std::sync::Arc::new(MakerStartGate::new()),
            previous_maker_nicks: Mutex::new(Vec::new()),
            hidden_coin_notes: Mutex::new(Vec::new()),
            tumbler_running_wallet: Mutex::new(None),
            notifications_enabled: AtomicBool::new(true),
            hide_amounts: AtomicBool::new(false),
            notification_queue: Mutex::new(Vec::new()),
            incoming_tracker: Mutex::new(IncomingTracker::new()),
            mix_tracker: Mutex::new(MixPhaseTracker::new()),
            tumbler_tracker: Mutex::new(TumblerTracker::new()),
            progress_source_cache: Mutex::new(None),
            pending_unknown_sends: Mutex::new(Vec::new()),
            tumbler_binding: Mutex::new(None),
            tumbler_last_warnings: Mutex::new(Vec::new()),
            refresh_in_progress: AtomicBool::new(false),
            unknown_auto_lock_since: Mutex::new(None),
            retain_jm_session_after_lock: AtomicBool::new(false),
            tumbler_reusable_destination: Mutex::new(None),
            backend_transition: AsyncMutex::new(()),
            backends_started: AtomicBool::new(false),
            backends_stopping: AtomicBool::new(false),
        }
    }

    pub fn tor_policy(&self) -> TorPolicy {
        self.tor_policy.clone()
    }

    // ----- scan window / pending recovery -----------------------------------

    // Pending scan override for exactly this wallet + network, if any.
    // An entry for a different wallet is never applied here.
    /// the pending-scan slot is a single file scoped by
    /// wallet+network (`applies_to`). Saving for one wallet must never
    /// silently overwrite another wallet's pending recovery scan.
    fn save_pending_scan_scoped(&self, pending: &PendingScan) -> Result<(), GuiError> {
        if let Some(existing) = load_pending_scan(&self.wallet_dir) {
            if existing.wallet_name != pending.wallet_name
                || existing.network != pending.network
            {
                return Err(GuiError::invalid(
                    "Another wallet has a recovery scan pending. Finish that wallet's Sync first, then try again — scan windows are never shared between wallets.",
                ));
            }
        }
        save_pending_scan(&self.wallet_dir, pending).map_err(GuiError::from)
    }

    fn pending_scan_for(&self, wallet_name: &str, network: Network) -> Option<PendingScan> {
        load_pending_scan(&self.wallet_dir)
            .filter(|p| p.applies_to(wallet_name, backend_network_name(network)))
    }

    /// Point the orchestrator's desired scan override at this wallet's
    /// pending entry (resolved against `tip` when known), or clear it
    /// when no entry applies. Returns the resolved height, if any.
    /// The pending file is updated with the resolved height so a
    /// restart resumes the same scan window.
    async fn arm_scan_override(
        &self,
        wallet_name: &str,
        network: Network,
        tip: Option<u64>,
    ) -> Result<Option<u64>, GuiError> {
        let mut pending = self.pending_scan_for(wallet_name, network);
        let resolved = match (&mut pending, tip) {
            (Some(p), Some(tip)) if tip > 0 => {
                let height = p.resolve_height(network, tip).map_err(GuiError::from)?;
                save_pending_scan(&self.wallet_dir, p).map_err(GuiError::from)?;
                Some(height)
            }
            (Some(p), _) => p.resolved_height,
            (None, _) => None,
        };
        let desired = if pending.is_some() { resolved } else { None };
        let mut sync = self.sync.lock().await;
        sync.set_desired_scan_start_height(desired);
        Ok(resolved)
    }

    /// Before JoinMarket unlock/recover for the open wallet, make sure
    /// a scan override belonging to a different wallet cannot reach
    /// the daemon: clear it (restarting jmwalletd if it loaded one).
    async fn enforce_scan_override_scope(&self) -> Result<(), GuiError> {
        let (name, network) = self.with_unlocked(|u| Ok((u.name.clone(), u.wallet.network)))?;
        if self.pending_scan_for(&name, network).is_some() {
            return Ok(());
        }
        let mut sync = self.sync.lock().await;
        if sync.desired_scan_start_height().is_some()
            || sync.jm.scan_override_needs_restart(None)
        {
            sync.apply_scan_start_height(None).await?;
            // Daemon restarted: its wallet session is gone.
            drop(sync);
            self.forget_jm_session();
            let _ = self.with_unlocked(|u| {
                if let Some(t) = u.jm_token.as_mut() {
                    t.zeroize();
                }
                if let Some(rt) = u.jm_refresh_token.as_mut() {
                    rt.zeroize();
                }
                u.jm_token = None;
                u.jm_refresh_token = None;
                u.jm_token_expires_at = None;
                Ok(())
            });
        }
        Ok(())
    }

    // ----- notifications ------------------------------------------------------

    pub fn notifications_enabled(&self) -> bool {
        self.notifications_enabled.load(Ordering::SeqCst)
    }

    /// Mirror the Settings toggle (default on). Turning it off also
    /// drops anything queued but not yet shown.
    pub fn set_notifications_enabled(&self, enabled: bool) {
        self.notifications_enabled.store(enabled, Ordering::SeqCst);
        if !enabled {
            if let Ok(mut q) = self.notification_queue.lock() {
                q.clear();
            }
        }
    }

    pub fn hide_amounts(&self) -> bool {
        self.hide_amounts.load(Ordering::SeqCst)
    }

    /// Mirror the hide-amounts eye toggle so notification text can
    /// omit amounts while it is active.
    pub fn set_hide_amounts(&self, hide: bool) {
        self.hide_amounts.store(hide, Ordering::SeqCst);
    }

    fn queue_notification(&self, notification: WalletNotification) {
        self.queue_notification_with_amount(notification, None);
    }

    fn queue_notification_with_amount(
        &self,
        notification: WalletNotification,
        amount_sats: Option<u64>,
    ) {
        if !self.notifications_enabled() {
            return;
        }
        if let Ok(mut q) = self.notification_queue.lock() {
            // Bounded: a burst collapses instead of ballooning forever.
            if q.len() < 16 {
                q.push((notification, amount_sats));
            }
        }
    }

    // Take queued notifications for display (GUI tray balloon).
    /// the body is rebuilt at drain time via
    /// `activity::notification_body_at_drain` with the *current*
    /// hide-amounts setting — an amount queued while visible is omitted
    /// if the user hid amounts before the balloon showed, and vice versa
    /// the amount only appears when amounts are currently visible.
    pub fn drain_notifications(&self) -> Vec<WalletNotification> {
        if !self.notifications_enabled() {
            return Vec::new();
        }
        let hide_now = self.hide_amounts();
        let queued = self
            .notification_queue
            .lock()
            .map(|mut q| std::mem::take(&mut *q))
            .unwrap_or_default();
        queued
            .into_iter()
            .map(|(mut note, amount_sats)| {
                let direction = match note.kind.as_str() {
                    "incoming_received" | "incoming_confirmed" => "receive",
                    "transaction_sent" => "send",
                    "mix_started" | "mix_finished" => "mix",
                    _ => "activity",
                };
                // Amount unknown/zero: omit rather than invent "0 sats".
                let amount = amount_sats.filter(|a| *a > 0);
                note.body = crate::activity::notification_body_at_drain(
                    direction,
                    amount.unwrap_or(0),
                    hide_now || amount.is_none(),
                );
                note
            })
            .collect()
    }

    fn reset_notification_trackers(&self) {
        if let Ok(mut t) = self.incoming_tracker.lock() {
            t.reset();
        }
        if let Ok(mut t) = self.mix_tracker.lock() {
            t.reset();
        }
        if let Ok(mut t) = self.tumbler_tracker.lock() {
            t.reset();
        }
    }

    /// Background poll for the GUI tray: diff activity / Mix /
    /// Auto-Mix state against the last snapshot and queue anything
    /// genuinely new, then return everything queued for display.
    /// Runs while the window is hidden in the tray; the first poll
    /// after unlock only seeds baselines. Never errors.
    pub async fn poll_notifications(&self) -> Vec<WalletNotification> {
        if self.notifications_enabled() && self.gui_is_unlocked() {
            // Incoming payments (external only; Mix rows excluded in
            // the tracker). Activity needs Tor + Neutrino; when they
            // are not up it returns an empty view, which must not seed
            // or disturb the baseline.
            if let Ok(view) = self.recent_activity().await {
                // An unavailable-history view (Tor/Neutrino not up)
                // must not seed the baseline; a genuinely empty
                // history must, or the first payment would be
                // swallowed as baseline.
                let history_read = !view
                    .notes
                    .iter()
                    .any(|n| n.to_ascii_lowercase().contains("unavailable"));
                if history_read {
                    let notes = self
                        .incoming_tracker
                        .lock()
                        .map(|mut t| t.observe(&view.items, self.hide_amounts()))
                        .unwrap_or_default();
                    for note in notes {
                        self.queue_notification(note);
                    }
                }
            }
            // Single Mix transitions from the cached phase (the
            // keep-awake poll refreshes it from the daemon).
            let mix_phase = self
                .unlocked
                .lock()
                .ok()
                .and_then(|g| g.as_ref().map(|u| u.mix_status.phase.clone()));
            if let Some(phase) = mix_phase {
                let active = matches!(
                    phase,
                    MixRunPhase::Starting | MixRunPhase::Running | MixRunPhase::Stopping
                );
                let completed = phase == MixRunPhase::Complete;
                if let Ok(mut t) = self.mix_tracker.lock() {
                    if let Some(finished) = t.observe(active, completed) {
                        drop(t);
                        self.queue_notification(mix_notification(false, finished));
                    }
                }
            }
            // Auto-Mix rounds / plan completion from the cached plan.
            if let Some(plan) = self.cached_tumbler_plan() {
                let completed = plan.status.eq_ignore_ascii_case("completed");
                if let Ok(mut t) = self.tumbler_tracker.lock() {
                    if let Some(finished) =
                        t.observe(plan.is_running(), completed, plan.current_phase)
                    {
                        drop(t);
                        self.queue_notification(mix_notification(true, finished));
                    }
                }
            }
        }
        self.drain_notifications()
    }

    fn wallet_path_for(&self, name: &str) -> Result<PathBuf, GuiError> {
        wallet_path_in(&self.wallet_dir, name)
    }

    /// Test/helper path: selected wallet, else legacy `default`.
    #[cfg(test)]
    fn wallet_path(&self) -> PathBuf {
        let selected = self
            .selected_wallet
            .lock()
            .ok()
            .and_then(|g| g.clone())
            .unwrap_or_else(|| DEFAULT_WALLET_NAME.to_string());
        self.wallet_path_for(&selected)
            .unwrap_or_else(|_| self.wallet_dir.join(format!("{DEFAULT_WALLET_NAME}.wallet")))
    }

    fn set_selected_wallet(&self, name: Option<String>) -> Result<(), GuiError> {
        let mut g = self.selected_wallet.lock().map_err(|_| internal())?;
        *g = name;
        Ok(())
    }

    fn selected_wallet_name(&self) -> Result<Option<String>, GuiError> {
        let g = self.selected_wallet.lock().map_err(|_| internal())?;
        Ok(g.clone())
    }

    /// create/recover/unlock must never silently replace an open wallet
    /// (the daemon session would still belong to the previous one).
    fn ensure_no_unlocked(&self) -> Result<(), GuiError> {
        if self.gui_is_unlocked() {
            return Err(GuiError::invalid(
                "Lock the open wallet before creating, recovering, or unlocking another.",
            ));
        }
        Ok(())
    }

    fn touch_activity(&self) {
        if let Ok(mut g) = self.last_activity.lock() {
            *g = Instant::now();
        }
    }

    /// Configure idle auto-lock (None disables; not recommended).
    pub fn set_auto_lock(&self, timeout: Option<Duration>) {
        if let Ok(mut g) = self.auto_lock.lock() {
            *g = timeout;
        }
        self.touch_activity();
    }

    /// UI activity heartbeat: the Tauri layer calls this on
    /// genuine user interaction so backend idle auto-lock measures the
    /// same inactivity the UI timer does. Status polls of an *active*
    /// Mix/Maker/Auto-Mix also touch activity (see those methods);
    /// passive polls (session/backend status) never do.
    pub fn note_user_activity(&self) {
        self.touch_activity();
        // Genuine interaction restarts the bounded Unknown deferral too.
        if let Ok(mut g) = self.unknown_auto_lock_since.lock() {
            *g = None;
        }
    }

    /// Wallet metadata (ranges + preset hints) for the open wallet.
    pub fn wallet_metadata(&self) -> Result<WalletMetadata, GuiError> {
        self.with_unlocked(|u| Ok(wallet_metadata_for(u.wallet.network, u.wallet.mixdepth_count)))
    }

    fn auto_lock_deadline_passed(&self, now: Instant) -> bool {
        let timeout = self.auto_lock.lock().ok().and_then(|g| *g);
        let Some(timeout) = timeout else { return false };
        let last = self.last_activity.lock().map(|g| *g).unwrap_or(now);
        now.duration_since(last) >= timeout
    }

    /// Local wallet name whose Auto-Mix plan is running, if any.
    fn tumbler_running_wallet_name(&self) -> Option<String> {
        self.tumbler_running_wallet
            .lock()
            .ok()
            .and_then(|g| g.clone())
    }

    fn set_tumbler_running(&self, local_name: Option<&str>) {
        if let Ok(mut g) = self.tumbler_running_wallet.lock() {
            *g = local_name.map(str::to_string);
        }
    }

    /// Why idle auto-lock is deferred, if it is.
    fn auto_lock_deferral(&self) -> AutoLockDeferral {
        if self.tumbler_running_wallet_name().is_some() {
            return AutoLockDeferral::Definite;
        }
        let mix_gate = self.mix_gate.phase();
        let maker_gate = self.maker_gate.phase();
        let (cached_definite, cached_unknown) = self
            .unlocked
            .lock()
            .map(|g| match g.as_ref() {
                Some(u) => (
                    matches!(
                        u.mix_status.phase,
                        MixRunPhase::Starting | MixRunPhase::Running | MixRunPhase::Stopping
                    ) || matches!(
                        u.maker_status.phase,
                        MakerRunPhase::Starting
                            | MakerRunPhase::Offering
                            | MakerRunPhase::Stopping
                    ) || u
                        .tumbler_status
                        .as_ref()
                        .is_some_and(|plan| plan.is_running()),
                    matches!(u.mix_status.phase, MixRunPhase::Unknown)
                        || matches!(u.maker_status.phase, MakerRunPhase::Unknown),
                ),
                None => (false, false),
            })
            .unwrap_or((false, false));
        if cached_definite
            || matches!(
                mix_gate,
                MixGatePhase::Starting | MixGatePhase::Running | MixGatePhase::Stopping
            )
            || matches!(
                maker_gate,
                MakerRunPhase::Starting | MakerRunPhase::Offering | MakerRunPhase::Stopping
            )
        {
            return AutoLockDeferral::Definite;
        }
        if cached_unknown
            || matches!(mix_gate, MixGatePhase::Unknown)
            || matches!(maker_gate, MakerRunPhase::Unknown)
        {
            return AutoLockDeferral::UnknownOnly;
        }
        AutoLockDeferral::None
    }

    /// True while a Mix, Auto-Mix or Maker Offer is Starting / Running /
    /// Offering / Stopping / Unknown (cached phase or duplicate-start
    /// gate). Idle auto-lock never interrupts definite work, because
    /// locking drops the phase, stops keep-awake, and releasing the
    /// daemon session would kill a CoinJoin/offer mid-round. An Unknown
    /// outcome defers only up to a bounded cap (see `enforce_auto_lock`).
    /// Manual lock still works and retains the daemon session for
    /// Auto-Mix as before.
    fn auto_lock_deferred_by_activity(&self) -> bool {
        self.auto_lock_deferral() != AutoLockDeferral::None
    }

    /// Synchronous idle check used before handing out unlocked state. An
    /// operation in flight, or definite Mix/Auto-Mix/Maker work, defers
    /// auto-lock until it finishes; the idle clock restarts from the
    /// deferral so the user still gets the full timeout afterwards. An
    /// Unknown Mix/Maker outcome defers only for
    /// `UNKNOWN_AUTO_LOCK_DEFERRAL_CAP`: after that the GUI locks, the
    /// daemon session is retained (never released out from under a
    /// possibly-live CoinJoin/offer), and a warning tells the user to
    /// unlock and check/stop it. Manual lock still works at any time.
    fn enforce_auto_lock(&self) {
        if !self.gui_is_unlocked() || !self.auto_lock_deadline_passed(Instant::now()) {
            return;
        }
        if self.operation.lock().map(|g| g.is_some()).unwrap_or(false) {
            self.touch_activity();
            return;
        }
        match self.auto_lock_deferral() {
            AutoLockDeferral::Definite => {
                if let Ok(mut g) = self.unknown_auto_lock_since.lock() {
                    *g = None;
                }
                self.touch_activity();
            }
            AutoLockDeferral::UnknownOnly => {
                let since = {
                    let mut g = match self.unknown_auto_lock_since.lock() {
                        Ok(g) => g,
                        Err(_) => return,
                    };
                    *g.get_or_insert_with(Instant::now)
                };
                if since.elapsed() < UNKNOWN_AUTO_LOCK_DEFERRAL_CAP {
                    // Do not touch activity: the deadline stays passed
                    // so the cap is measured from the first deferral.
                    return;
                }
                if let Ok(mut g) = self.unknown_auto_lock_since.lock() {
                    *g = None;
                }
                self.retain_jm_session_after_lock
                    .store(true, Ordering::SeqCst);
                self.pending_jm_release.store(false, Ordering::SeqCst);
                let _ = self.lock_wallet_inner_retaining_unknown(Some(
                    "Wallet auto-locked after inactivity while a Mix/Offer outcome was unknown. The JoinMarket daemon session was kept open so a possibly-live CoinJoin or offer is not killed — unlock to check its status or stop it.".into(),
                ));
            }
            AutoLockDeferral::None => {
                if let Ok(mut g) = self.unknown_auto_lock_since.lock() {
                    *g = None;
                }
                let _ = self.lock_wallet_inner(Some(
                    "Wallet auto-locked after inactivity. The JoinMarket session release is pending.".into(),
                ));
                self.pending_jm_release.store(true, Ordering::SeqCst);
            }
        }
    }

    /// Timer/suspend hook for the Tauri layer: auto-lock if idle and release
    /// the JoinMarket daemon session. Returns true when it locked. The UI
    /// must clear any displayed seed phrase when this returns true.
    pub async fn auto_lock_if_idle(&self) -> bool {
        let was_unlocked = self.gui_is_unlocked();
        self.enforce_auto_lock();
        if was_unlocked && !self.gui_is_unlocked() {
            if self.retain_jm_session_after_lock.swap(false, Ordering::SeqCst) {
                // Unknown Mix/Maker outcome hit the deferral cap: GUI is
                // locked, daemon session retained, warning already set.
                return true;
            }
            if self.tumbler_running_wallet_name().is_some() {
                // Manual lock during Auto-Mix: GUI locked, daemon session
                // retained for the plan. (Idle auto-lock itself defers
                // while the plan runs — .)
                return true;
            }
            if self.pending_jm_release.swap(false, Ordering::SeqCst) {
                if !self.release_jm_wallet_session().await {
                    self.set_lock_warning(
                        "Wallet auto-locked, but the JoinMarket daemon session could not be released. Close the app or lock again to retry.".into(),
                    );
                    self.forget_jm_session();
                }
            }
            return true;
        }
        // Locked with Auto-Mix retained: once the plan finishes, release
        // the daemon session that was kept open for it.
        if !self.gui_is_unlocked() && self.tumbler_running_wallet_name().is_some() {
            self.refresh_tumbler_after_lock().await;
            return false;
        }
        // Also drain a pending release left by a manual lock mid-operation.
        if !self.gui_is_unlocked()
            && self.operation.lock().map(|g| g.is_none()).unwrap_or(false)
            && self.pending_jm_release.swap(false, Ordering::SeqCst)
        {
            let _ = self.release_jm_wallet_session().await;
        }
        false
    }

    fn set_lock_warning(&self, warning: String) {
        if let Ok(mut g) = self.last_lock_warning.lock() {
            *g = Some(warning);
        }
    }

    // ----- pending-unknown sends -------------------------------------------

    fn pending_unknown_for(&self, wallet_name: &str) -> Vec<PendingUnknownSend> {
        self.pending_unknown_sends
            .lock()
            .map(|g| {
                g.iter()
                    .filter(|(name, _)| name == wallet_name)
                    .map(|(_, p)| p.clone())
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Persist this wallet's pending-unknown entries beside its wallet
    /// file (atomic, owner-only). Failure keeps the in-memory lock and
    /// warns loudly: restarting before reconciliation could otherwise
    /// free coins a possibly-broadcast payment already spent.
    fn persist_pending_unknown(&self, wallet_name: &str) {
        let entries = self.pending_unknown_for(wallet_name);
        let Ok(wallet_path) = self.wallet_path_for(wallet_name) else {
            return;
        };
        if save_pending_unknown(&wallet_path, wallet_name, &entries).is_err() {
            crate::logutil::notice(
                "gui",
                "pending-unknown state could not be saved; coins stay locked this session",
            );
            self.set_lock_warning(
                "A payment outcome is unknown and its locked-coin record could not be saved. Do not restart the app or resend — Sync to reconcile first.".into(),
            );
        }
    }

    /// Load persisted pending-unknown entries for a wallet being opened
    /// (unlock/create/recover), merging with any in-memory entries so a
    /// restart or lock cycle can never free locked coins. A corrupt
    /// file loads as the fail-closed quarantined sentinel.
    fn load_pending_unknown_for(&self, wallet_name: &str, wallet_path: &std::path::Path) {
        let loaded = load_pending_unknown(wallet_path, wallet_name);
        if loaded.is_empty() {
            return;
        }
        if let Ok(mut g) = self.pending_unknown_sends.lock() {
            for entry in loaded {
                if !g.iter().any(|(name, p)| {
                    name == wallet_name && p.preview_binding == entry.preview_binding
                }) {
                    g.push((wallet_name.to_string(), entry));
                }
            }
        }
        if self
            .pending_unknown_for(wallet_name)
            .iter()
            .any(|p| p.quarantined_corrupt)
        {
            self.set_lock_warning(
                "The locked-coin record for an unknown payment outcome was corrupt and has been quarantined. Spending from this wallet is blocked until it is resolved — do not resend any recent payment.".into(),
            );
        }
    }

    fn store_pending_unknown(&self, wallet_name: &str, mut pending: PendingUnknownSend) {
        if pending.created_unix_seconds == 0 {
            pending.created_unix_seconds = crate::scan_window::now_unix_seconds();
        }
        if let Ok(mut g) = self.pending_unknown_sends.lock() {
            // Replace an identical binding; never duplicate-lock.
            g.retain(|(name, p)| {
                !(name == wallet_name && p.preview_binding == pending.preview_binding)
            });
            g.push((wallet_name.to_string(), pending));
        }
        // Durable before anything else can restart/lock the app.
        self.persist_pending_unknown(wallet_name);
        // Disarm any armed Send/Mix preview: its coin set may be spent.
        if let Ok(mut g) = self.previews.lock() {
            g.send = None;
            g.mix = None;
        }
        self.coin_version.fetch_add(1, Ordering::SeqCst);
    }

    /// True while the open wallet has an unreconciled unknown broadcast.
    pub fn send_outcome_unknown_pending(&self) -> bool {
        let name = self
            .unlocked
            .lock()
            .ok()
            .and_then(|g| g.as_ref().map(|u| u.name.clone()));
        match name {
            Some(name) => !self.pending_unknown_for(&name).is_empty(),
            None => false,
        }
    }

    fn require_no_pending_unknown_ids(
        &self,
        wallet_name: &str,
        ids: &[String],
    ) -> Result<(), GuiError> {
        let pending = self.pending_unknown_for(wallet_name);
        require_no_pending_unknown(ids, &pending)
            .map_err(|_| GuiError::send_outcome_unknown("selected coins are locked pending reconciliation"))
    }

    /// Coins of the open wallet with pending-unknown inputs removed.
    fn coins_excluding_pending_unknown(
        &self,
        wallet_name: &str,
        coins: &[ClassifiedCoin],
    ) -> Vec<ClassifiedCoin> {
        let pending = self.pending_unknown_for(wallet_name);
        exclude_pending_unknown(coins, &pending)
            .into_iter()
            .cloned()
            .collect()
    }

    /// Reconcile pending-unknown sends against daemon + history evidence.
    /// Broadcast verdicts move the inputs to `pending_spent`; a proven
    /// not-broadcast releases them; anything else keeps them locked.
    /// `daemon_utxo_ids` must be the JoinMarket daemon UTXO list for
    /// this wallet (`None` when unreadable) — Neutrino report coins are
    /// never release evidence. `history` is `None` when the history
    /// read failed. Returns user-facing notes (no txids/amounts/UTXO
    /// ids).
    fn reconcile_pending_unknown_after_sync(
        &self,
        wallet_name: &str,
        daemon_utxo_ids: Option<&[String]>,
        history: Option<&[crate::neutrino_client::NeutrinoTxRecord]>,
        sync_complete: bool,
        current_tip_height: Option<u64>,
    ) -> Vec<String> {
        let pending = self.pending_unknown_for(wallet_name);
        if pending.is_empty() {
            return Vec::new();
        }
        let history_spends: Vec<(String, Vec<String>)> = history
            .map(|records| {
                records
                    .iter()
                    .filter_map(|r| {
                        input_outpoints_from_hex(&r.hex)
                            .map(|inputs| (r.txid.clone(), inputs))
                    })
                    .collect()
            })
            .unwrap_or_default();
        let evidence = PendingReconcileEvidence {
            daemon_utxo_ids,
            history_spends: &history_spends,
            history_complete: history.is_some(),
            sync_complete,
            now_unix_seconds: crate::scan_window::now_unix_seconds(),
            current_tip_height,
        };
        let mut notes = Vec::new();
        let mut changed = false;
        for p in &pending {
            match reconcile_pending_unknown(p, &evidence) {
                PendingReconcile::Broadcast { .. } => {
                    if let Ok(mut g) = self.pending_spent.lock() {
                        g.extend(p.input_utxo_ids.iter().cloned());
                    }
                    if let Ok(mut g) = self.pending_unknown_sends.lock() {
                        g.retain(|(name, x)| {
                            !(name == wallet_name && x.preview_binding == p.preview_binding)
                        });
                    }
                    changed = true;
                    notes.push(
                        "A payment whose outcome was unknown has been reconciled: it did broadcast. Do not send it again."
                            .to_string(),
                    );
                }
                PendingReconcile::NotBroadcastSafeToRelease => {
                    if let Ok(mut g) = self.pending_unknown_sends.lock() {
                        g.retain(|(name, x)| {
                            !(name == wallet_name && x.preview_binding == p.preview_binding)
                        });
                    }
                    changed = true;
                    notes.push(
                        "A payment whose outcome was unknown has been reconciled: it did not broadcast and its coins are spendable again. Preview again before sending."
                            .to_string(),
                    );
                }
                PendingReconcile::StillUnknown => {
                    notes.push(
                        "A payment outcome is still unknown — its coins stay locked. Do not resend; Sync again later to reconcile."
                            .to_string(),
                    );
                }
            }
        }
        if changed {
            self.persist_pending_unknown(wallet_name);
        }
        self.coin_version.fetch_add(1, Ordering::SeqCst);
        notes
    }

    /// Take the single-flight operation reservation . Refuses when
    /// another Send/Mix/Maker/Sync is in flight, when a Mix is
    /// Starting/Running (for Send/Maker/Sync), or when Maker is Offering
    /// (for Send/Mix). Sync may run while Maker offers (read-only scan).
    fn begin_operation(&self, kind: OperationKind) -> Result<OperationGuard<'_>, GuiError> {
        self.enforce_auto_lock();
        // Refresh/operation race, this direction: a tip refresh in
        // flight owns the coin cache until it applies or fails, so no
        // operation may start (and later be overwritten by stale
        // refresh coins). The refresh path checks the mirror image.
        if self.refresh_in_progress.load(Ordering::SeqCst) {
            return Err(GuiError::invalid(
                "A balance refresh is in progress — wait a moment and try again.",
            ));
        }
        {
            let mut g = self.operation.lock().map_err(|_| internal())?;
            if let Some(active) = *g {
                return Err(GuiError::invalid(format!(
                    "A {} is already in progress — wait for it to finish before starting {}.",
                    active.label(),
                    kind.label()
                )));
            }
            *g = Some(kind);
        }
        let guard = OperationGuard { session: self, kind };
        // Phase checks against the unlocked wallet (also proves unlocked).
        let check = self.with_unlocked(|u| {
            let mix_active = matches!(
                u.mix_status.phase,
                MixRunPhase::Starting
                    | MixRunPhase::Running
                    | MixRunPhase::Stopping
                    | MixRunPhase::Unknown
            );
            let maker_active = matches!(
                u.maker_status.phase,
                MakerRunPhase::Starting
                    | MakerRunPhase::Offering
                    | MakerRunPhase::Stopping
                    | MakerRunPhase::Unknown
            );
            let tumbler_active = u
                .tumbler_status
                .as_ref()
                .is_some_and(|plan| plan.is_running())
                || self.tumbler_running_wallet_name().as_deref() == Some(u.name.as_str());
            // A quarantined corrupt pending-unknown record locks unknown
            // inputs: every spend-class operation refuses until resolved
            // (Sync/maintenance stay available for reconciliation).
            if !matches!(kind, OperationKind::Sync | OperationKind::Maintenance)
                && self
                    .pending_unknown_for(&u.name)
                    .iter()
                    .any(|p| p.quarantined_corrupt)
            {
                return Err(GuiError::send_outcome_unknown(
                    "the locked-coin record for an unknown payment outcome was corrupt and quarantined; spending is blocked until it is resolved",
                ));
            }
            match kind {
                OperationKind::Tumbler if mix_active => Err(GuiError::invalid(
                    "A Mix is already running — Stop Mix before Auto-Mix",
                )),
                OperationKind::Tumbler if maker_active => Err(GuiError::invalid(
                    "Offer liquidity (Maker) is running — Stop it before Auto-Mix",
                )),
                OperationKind::Mix
                | OperationKind::Send
                | OperationKind::Maker
                | OperationKind::Sync
                | OperationKind::Maintenance
                | OperationKind::Bond
                    if tumbler_active =>
                {
                    Err(GuiError::invalid(format!(
                        "Auto-Mix is running — stop Auto-Mix before starting {}.",
                        kind.label()
                    )))
                }
                OperationKind::Mix if maker_active => Err(GuiError::invalid(
                    "Offer liquidity (Maker) is running — Stop it before starting Mix",
                )),
                OperationKind::Send if mix_active => Err(GuiError::invalid(
                    "A Mix is already running — Stop Mix before sending",
                )),
                OperationKind::Send if maker_active => Err(GuiError::invalid(
                    "Offer liquidity (Maker) is running — Stop it before sending",
                )),
                OperationKind::Maker if mix_active => Err(GuiError::invalid(
                    "A Mix is already running — Stop Mix before offering liquidity",
                )),
                OperationKind::Maker if maker_active => Err(GuiError::invalid(
                    "Offer liquidity (Maker) is already running — Stop it first",
                )),
                OperationKind::Sync if mix_active => Err(GuiError::invalid(
                    "A Mix is already running — wait for it or Stop Mix before Sync",
                )),
                OperationKind::Maintenance if mix_active || maker_active => {
                    Err(GuiError::invalid(
                        "Stop Mix/Offer before changing the wallet password",
                    ))
                }
                OperationKind::Bond if mix_active => Err(GuiError::invalid(
                    "A Mix is already running — Stop Mix before a fidelity bond operation",
                )),
                OperationKind::Bond if maker_active => Err(GuiError::invalid(
                    "Offer liquidity (Maker) is running — Stop it before a fidelity bond operation",
                )),
                _ => Ok(()),
            }
        });
        check?;
        self.touch_activity();
        Ok(guard)
    }

    fn operation_active(&self) -> bool {
        self.operation.lock().map(|g| g.is_some()).unwrap_or(false)
    }

    /// Strict daemon-network verification: fail closed unless every
    /// backend component is configured for exactly the wallet network, with
    /// the network-specific data directories. Unknown/missing configuration
    /// is a mismatch. Called before Send/Mix/Offer/Sync daemon work.
    async fn verify_daemon_network(
        &self,
        wallet_network: Network,
        context: &str,
    ) -> Result<(), GuiError> {
        let want = backend_network_name(wallet_network);
        let (jm_network, jm_dir, neutrino_network, neutrino_dir, ob_network, ob_dir) = {
            let sync = self.sync.lock().await;
            let neutrino_arg = |prefix: &str| {
                sync.neutrino
                    .config()
                    .args
                    .iter()
                    .find_map(|a| a.strip_prefix(prefix).map(str::to_string))
            };
            (
                sync.configured_backend_network().to_string(),
                sync.jm.config().data_dir.clone(),
                neutrino_arg("--network="),
                neutrino_arg("--datadir="),
                sync.orderbook.config().network.clone(),
                sync.orderbook.config().data_dir.clone(),
            )
        };
        // Signet keeps the legacy directory names; every other network is
        // suffixed so chain/JM state can never be shared across networks.
        let want_jm_dir = if want == "signet" { "jm".to_string() } else { format!("jm-{want}") };
        let want_neutrino_dir = if want == "signet" {
            "neutrino".to_string()
        } else {
            format!("neutrino-{want}")
        };
        let dir_name = |p: &Option<PathBuf>| {
            p.as_ref()
                .and_then(|p| p.file_name())
                .map(|n| n.to_string_lossy().into_owned())
        };
        let neutrino_dir_name = neutrino_dir
            .as_deref()
            .map(|d| {
                std::path::Path::new(d)
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default()
            });
        let ok = jm_network == want
            && ob_network == want
            && neutrino_network.as_deref() == Some(want)
            && dir_name(&jm_dir).as_deref() == Some(want_jm_dir.as_str())
            && dir_name(&ob_dir).as_deref() == Some(want_jm_dir.as_str())
            && neutrino_dir_name.as_deref() == Some(want_neutrino_dir.as_str());
        if !ok {
            return Err(GuiError::new(
                GuiErrorKind::BackendUnavailable,
                format!(
                    "Refusing {context}: backends are not verifiably configured for the wallet network ({want}). Sync the wallet to align Tor/Neutrino/JoinMarket onto {want}, then try again."
                ),
            ));
        }
        // Runtime check: a daemon that is actually running must have been
        // started on the wallet network and on the current verified Tor
        // SOCKS endpoint, not merely have matching config files.
        {
            let mut sync = self.sync.lock().await;
            if let Some(component) = sync.running_daemon_network_mismatch(want).await {
                return Err(GuiError::new(
                    GuiErrorKind::BackendUnavailable,
                    format!(
                        "Refusing {context}: {component} is running on a different network than the wallet ({want}). Restart the backends, then try again."
                    ),
                ));
            }
            if let Some(component) = sync.running_daemon_socks_mismatch().await {
                return Err(GuiError::new(
                    GuiErrorKind::BackendUnavailable,
                    format!(
                        "Refusing {context}: {component} is still pointed at an earlier Tor SOCKS port. Sync again so it restarts onto the current Tor port."
                    ),
                ));
            }
        }
        Ok(())
    }

    /// recheck immediately before an operation that talks to a daemon:
    /// Tor must still be bootstrapped, not merely have been up at start.
    async fn require_tor_bootstrapped(&self, context: &str) -> Result<(), GuiError> {
        let sync = self.sync.lock().await;
        sync.tor.require_bootstrapped().map_err(|_| {
            GuiError::new(
                GuiErrorKind::TorRequired,
                format!("Tor is not bootstrapped; refusing {context} until Tor is ready"),
            )
        })
    }

    /// Authenticated, cert-pinned Neutrino client from the orchestrator.
    async fn neutrino_client(&self) -> Result<NeutrinoClient, GuiError> {
        let sync = self.sync.lock().await;
        let client = sync.neutrino_client().map_err(GuiError::from)?;
        if let Ok(mut cache) = self.progress_source_cache.lock() {
            *cache = Some((client.clone(), sync.neutrino_datadir()));
        }
        Ok(client)
    }

    /// Live scan progress for the sync banner. Read-only and never
    /// queues behind a long sync: while the orchestrator is busy it
    /// uses the last authenticated Neutrino client. Returns an
    /// indeterminate "starting" state until Neutrino answers — never
    /// an invented percentage, never raw log text.
    pub async fn sync_progress(&self) -> SyncProgress {
        let source = match self.sync.try_lock() {
            Ok(sync) => {
                let source = sync.progress_source();
                if let Some(source) = &source {
                    if let Ok(mut cache) = self.progress_source_cache.lock() {
                        *cache = Some(source.clone());
                    }
                }
                source
            }
            Err(_) => self
                .progress_source_cache
                .lock()
                .ok()
                .and_then(|g| g.clone()),
        };
        let Some((client, datadir)) = source else {
            return SyncProgress::starting();
        };
        let status = tokio::time::timeout(Duration::from_secs(3), client.status())
            .await
            .ok()
            .and_then(|r| r.ok());
        let rescan = tokio::time::timeout(Duration::from_secs(3), client.rescan_status())
            .await
            .ok()
            .and_then(|r| r.ok());
        let log = scan_state_from_logs(&datadir);
        let progress = combine_sync_progress(
            status.as_ref(),
            rescan.as_ref(),
            &log,
            crate::scan_window::now_unix_seconds(),
        );
        sanitize_sync_progress(progress, status.as_ref().map(|s| s.synced))
    }

    /// Confirmed, unfrozen, non-fidelity-bond balance eligible to back a Maker offer .
    fn eligible_maker_balance(&self) -> Result<u64, GuiError> {
        self.with_unlocked(|u| {
            Ok(u.coins
                .iter()
                .filter(|c| !c.coin.frozen && !c.coin.is_fidelity_bond() && c.coin.confirmations > 0)
                .map(|c| c.coin.value_sats)
                .fold(0u64, u64::saturating_add))
        })
    }

    fn install(&self, name: String, path: PathBuf, wallet: UnlockedWallet) -> Result<(), GuiError> {
        self.ensure_no_unlocked()?;
        // Restore durable pending-unknown locks for exactly this wallet
        // before it becomes usable (corrupt file = fail-closed sentinel).
        self.load_pending_unknown_for(&name, &path);
        self.set_selected_wallet(Some(name.clone()))?;
        if let Ok(mut g) = self.previews.lock() {
            *g = PreviewSnapshots::default();
        }
        if let Ok(mut g) = self.pending_spent.lock() {
            g.clear();
        }
        // New wallet session: notification baselines re-seed, so
        // opening a wallet never replays its history.
        self.reset_notification_trackers();
        if let Ok(mut q) = self.notification_queue.lock() {
            q.clear();
        }
        self.touch_activity();
        let mut g = self.unlocked.lock().map_err(|_| internal())?;
        *g = Some(Unlocked {
            name,
            path,
            wallet,
            jm_token: None,
            jm_refresh_token: None,
            jm_token_expires_at: None,
            jm_walletname: None,
            coins: Vec::new(),
            synced: false,
            mix_status: MixStatusView::idle(),
            maker_status: MakerStatusView::idle(),
            tumbler_status: None,
            activity_addresses: Default::default(),
        });
        Ok(())
    }

    fn with_unlocked<T>(
        &self,
        f: impl FnOnce(&mut Unlocked) -> Result<T, GuiError>,
    ) -> Result<T, GuiError> {
        self.enforce_auto_lock();
        let mut g = self.unlocked.lock().map_err(|_| internal())?;
        let u = g.as_mut().ok_or_else(GuiError::wallet_locked)?;
        f(u)
    }

    fn summary(
        &self,
        name: &str,
        path: &PathBuf,
        wallet: &UnlockedWallet,
    ) -> Result<WalletSummary, GuiError> {
        let balance = local_receive_view(wallet, "local wallet unlocked — starting Tor, Neutrino, and JoinMarket")?;
        Ok(WalletSummary {
            name: name.to_string(),
            path: path.display().to_string(),
            network: network_name(wallet.network).into(),
            address_type: wallet.address_type.label().into(),
            mixdepth_count: wallet.mixdepth_count,
            word_count: wallet.mnemonic.word_count(),
            balance,
            tor_required: self.tor_policy.tor_required,
            fingerprint: wallet.fingerprint().ok(),
            file_version: wallet.file_version,
            bip39_passphrase: wallet.bip39_passphrase,
            birthday_height: wallet.birthday_height,
            scan_start_height: self
                .pending_scan_for(name, wallet.network)
                .and_then(|p| p.resolved_height)
                .or(wallet.birthday_height),
            recovery_scan_pending: self.pending_scan_for(name, wallet.network).is_some(),
            mix_ranges: Some(mix_ranges(wallet.mixdepth_count, wallet.network)),
            wallet_metadata: Some(wallet_metadata_for(wallet.network, wallet.mixdepth_count)),
        })
    }

    // ----- wallet lifecycle -------------------------------------------------

    /// Local-only wallet file create, used by unit tests. The GUI must call
    /// [`Self::create_wallet_with_joinmarket`] so JoinMarket generates the
    /// mnemonic with `POST /wallet/create` and auto-inits commitment history.
    ///
    /// When `name` is empty, uses legacy [`DEFAULT_WALLET_NAME`].
    pub fn create_wallet(
        &self,
        password: &str,
        words: u32,
        network: &str,
    ) -> Result<CreateResult, GuiError> {
        self.create_wallet_named(password, words, network, DEFAULT_WALLET_NAME)
    }

    pub fn create_wallet_named(
        &self,
        password: &str,
        words: u32,
        network: &str,
        name: &str,
    ) -> Result<CreateResult, GuiError> {
        check_new_password(password)?;
        self.ensure_no_unlocked()?;
        let name = validate_wallet_name(if name.trim().is_empty() {
            DEFAULT_WALLET_NAME
        } else {
            name
        })?;
        ensure_no_case_collision(&self.wallet_dir, &name)?;
        let length = match words {
            12 => MnemonicLength::Words12,
            24 => MnemonicLength::Words24,
            _ => return Err(GuiError::invalid("words must be 12 or 24")),
        };
        let network = network_from_str(network)?;
        std::fs::create_dir_all(&self.wallet_dir).map_err(crate::Error::from)?;
        let path = self.wallet_path_for(&name)?;
        if path.exists() {
            return Err(GuiError::invalid(
                "a wallet with that name already exists — choose another name, or unlock it",
            ));
        }
        let wallet =
            UnlockedWallet::create(&path, password, length, network, DEFAULT_MIXDEPTH_COUNT)?;
        let mnemonic = wallet.mnemonic.phrase_zeroizing();
        let balance = local_receive_view(
            &wallet,
            "local wallet created — starting Tor, Neutrino, and JoinMarket",
        )?;
        let result = CreateResult {
            name: name.clone(),
            path: path.display().to_string(),
            mnemonic: mnemonic.to_string(),
            network: network_name(network).into(),
            balance,
            fingerprint: wallet.fingerprint().ok(),
        };
        self.install(name, path, wallet)?;
        Ok(result)
    }

    /// GUI Create: start JoinMarket if needed, `POST /wallet/create`, then
    /// encrypt the returned seed into the local wallet file. Never falls back
    /// to generating a local seed and later recovering it into the daemon.
    ///
    /// When `name` is empty, uses legacy [`DEFAULT_WALLET_NAME`].
    pub async fn create_wallet_with_joinmarket(
        &self,
        password: &str,
        words: u32,
        network: &str,
        name: &str,
    ) -> Result<CreateResult, GuiError> {
        check_new_password(password)?;
        self.ensure_no_unlocked()?;
        if words != 12 {
            return Err(GuiError::invalid(
                "New wallets are created by JoinMarket as 12-word seeds so commitment history can be initialized automatically. Use Recover for an existing 24-word seed.",
            ));
        }
        let name = validate_wallet_name(if name.trim().is_empty() {
            DEFAULT_WALLET_NAME
        } else {
            name
        })?;
        ensure_no_case_collision(&self.wallet_dir, &name)?;
        let jm_name = jm_walletname_for(&name)?;
        let network = network_from_str(network)?;
        std::fs::create_dir_all(&self.wallet_dir).map_err(crate::Error::from)?;
        let path = self.wallet_path_for(&name)?;
        if path.exists() {
            return Err(GuiError::invalid(
                "a wallet with that name already exists — choose another name, or unlock it",
            ));
        }

        {
            let mut sync = self.sync.lock().await;
            sync.ensure_wallet_network(network).await?;
            // A new wallet must never inherit a pending recovery
            // scan override from another wallet.
            sync.set_desired_scan_start_height(None);
        }
        // Strict verification before the daemon creates a wallet .
        self.verify_daemon_network(network, "wallet creation").await?;
        {
            let mut sync = self.sync.lock().await;
            sync.start_backends(true).await?;
        }
        self.verify_daemon_network(network, "wallet creation").await?;
        // Fresh install: Neutrino has no cached headers yet and reports
        // height 0 until its first header sync finishes. If jmwalletd
        // creates the wallet now it records "creation height: 0" and
        // rescans ~1000 addresses from genesis over Tor. Wait until
        // Neutrino is synced at a sane tip for this network first, so the
        // new wallet's birthday is the real current height.
        match self.neutrino_client().await {
            Ok(nc) => {
                let mut create_notes = Vec::new();
                let synced = wait_for_neutrino_sync_for_network(&nc, &mut create_notes, network)
                    .await
                    .map_err(|e| {
                        GuiError::new(
                            GuiErrorKind::BackendUnavailable,
                            format!(
                                "The blockchain light client (Neutrino) did not finish syncing, so the new wallet was not created. Check your connection and try again. ({e})"
                            ),
                        )
                    })?;
                if synced.block_height == 0 || synced.filter_height == 0 {
                    return Err(GuiError::new(
                        GuiErrorKind::BackendUnavailable,
                        "The blockchain light client (Neutrino) has not reached a block height yet, so the new wallet was not created. Please try again in a few minutes.",
                    ));
                }
            }
            // Unit tests / mock setups without a live Neutrino daemon.
            Err(e) if cfg!(test) => {
                let _ = e;
            }
            Err(e) => return Err(e),
        }
        let client = {
            let sync = self.sync.lock().await;
            sync.jm.client().map_err(GuiError::from)?
        };
        // Only needs the daemon to answer HTTP (fresh daemon: session=false).
        if let Err(e) = wait_for_jm_daemon(&client, jm_create_session_timeout()).await {
            let (installed, last_error) = {
                let sync = self.sync.lock().await;
                (
                    sync.jm.binary_present(),
                    sync.jm.last_error().map(str::to_string),
                )
            };
            return Err(GuiError::new(
                GuiErrorKind::BackendUnavailable,
                jm_create_unavailable_message(installed, last_error.as_deref(), &e.to_string()),
            ));
        }

        // After Lock wallet the daemon may still hold the previous wallet
        // (older builds never released it). Release it before creating, or
        // jmwalletd answers 401 "Wallet already unlocked.".
        let session_before = client.session().await.ok();
        if session_before.as_ref().map(|s| s.session).unwrap_or(false)
            && !self.gui_is_unlocked()
            && !self.release_jm_wallet_session().await
        {
            return Err(GuiError::new(
                GuiErrorKind::BackendUnavailable,
                "JoinMarket still has another wallet unlocked and its session could not be released. Lock that wallet, or close and reopen the app, then try again.",
            ));
        }

        let mut created = create_local_wallet_via_jm_create(
            &client,
            &path,
            password,
            network,
            &jm_name,
            "",
        )
        .await
        .map_err(GuiError::from)?;

        // Record a creation birthday height when Neutrino already knows a tip so
        // brand-new wallets never scan from genesis / SegWit activation.
        if let Ok(nc) = self.neutrino_client().await {
            if let Ok(st) = nc.status().await {
                let tip = if st.filter_height > 0 {
                    st.filter_height
                } else {
                    st.block_height
                };
                if tip > 0 {
                    created.wallet.birthday_height =
                        Some(tip.saturating_sub(NEW_WALLET_BIRTHDAY_MARGIN_BLOCKS).max(1));
                    let _ = created.wallet.save_encrypted(&path, password);
                }
            }
        }

        let balance = local_receive_view(
            &created.wallet,
            "local wallet created — starting Tor, Neutrino, and JoinMarket",
        )?;
        let result = CreateResult {
            name: name.clone(),
            path: path.display().to_string(),
            mnemonic: created.mnemonic.to_string(),
            network: network_name(network).into(),
            balance,
            fingerprint: created.wallet.fingerprint().ok(),
        };
        self.install(name, path, created.wallet)?;
        self.with_unlocked(|u| {
            self.remember_jm_session_tokens(&created.auth);
            u.jm_token = Some(created.auth.token);
            u.jm_refresh_token = if created.auth.refresh_token.is_empty() {
                None
            } else {
                Some(created.auth.refresh_token)
            };
            u.jm_token_expires_at = token_expiry_from_secs(created.auth.expires_in);
            u.jm_walletname = Some(created.auth.walletname);
            Ok(())
        })?;
        Ok(result)
    }

    /// GUI Recover of an existing seed. Writes the local wallet file only.
    /// Must not initialize commitment history and must not invent
    /// `commitments.json`. JoinMarket later uses `POST /wallet/recover`, which
    /// also does not auto-init history. Mix may run the official
    /// `init-commitment-history` step only if that file is missing and the
    /// daemon data directory is unused.
    ///
    /// When `name` is empty, recovers into the selected wallet or legacy
    /// [`DEFAULT_WALLET_NAME`]. Overwrite is required only when that named
    /// file already exists.
    pub fn recover_wallet(
        &self,
        password: &str,
        mnemonic: &str,
        network: &str,
        overwrite: bool,
    ) -> Result<WalletSummary, GuiError> {
        let name = self
            .selected_wallet_name()?
            .unwrap_or_else(|| DEFAULT_WALLET_NAME.to_string());
        self.recover_wallet_named(password, mnemonic, network, overwrite, &name)
    }

    pub fn recover_wallet_named(
        &self,
        password: &str,
        mnemonic: &str,
        network: &str,
        overwrite: bool,
        name: &str,
    ) -> Result<WalletSummary, GuiError> {
        self.recover_wallet_named_with_passphrase(password, mnemonic, "", network, overwrite, name)
    }

    /// Recover with a BIP-39 passphrase. The summary fingerprint lets the
    /// user confirm this is the expected wallet before funding it. See
    /// [`RESTORE_COMPATIBILITY_NOTICE`] for what restore does not cover.
    pub fn recover_wallet_named_with_passphrase(
        &self,
        password: &str,
        mnemonic: &str,
        bip39_passphrase: &str,
        network: &str,
        overwrite: bool,
        name: &str,
    ) -> Result<WalletSummary, GuiError> {
        self.recover_wallet_named_with_birthday(
            password,
            mnemonic,
            bip39_passphrase,
            network,
            overwrite,
            name,
            None,
        )
    }

    /// Recover with a wallet birthday / scan window choice. The
    /// choice is persisted as a pending scan for this wallet only,
    /// resolved against the Neutrino tip during the first sync
    /// (before JoinMarket recovery starts), stored as the wallet's
    /// `birthday_height`, and cleared once that scan completes.
    /// `None` keeps the previous behaviour (no override).
    #[allow(clippy::too_many_arguments)]
    pub fn recover_wallet_named_with_birthday(
        &self,
        password: &str,
        mnemonic: &str,
        bip39_passphrase: &str,
        network: &str,
        overwrite: bool,
        name: &str,
        birthday: Option<BirthdayChoice>,
    ) -> Result<WalletSummary, GuiError> {
        check_new_password(password)?;
        self.ensure_no_unlocked()?;
        if mnemonic.len() > 512 || bip39_passphrase.len() > 1024 {
            return Err(GuiError::invalid("recovery phrase is too long"));
        }
        let name = validate_wallet_name(if name.trim().is_empty() {
            DEFAULT_WALLET_NAME
        } else {
            name
        })?;
        ensure_no_case_collision(&self.wallet_dir, &name)?;
        let network = network_from_str(network)?;
        std::fs::create_dir_all(&self.wallet_dir).map_err(crate::Error::from)?;
        let path = self.wallet_path_for(&name)?;
        if path.exists() && !overwrite {
            return Err(GuiError::invalid(
                "a wallet with that name already exists — unlock it, choose another name, or confirm replace",
            ));
        }
        if let Some(choice) = &birthday {
            choice.validate(network).map_err(GuiError::from)?;
        }
        let mut wallet = UnlockedWallet::recover_with_passphrase(
            &path,
            password,
            mnemonic,
            bip39_passphrase,
            network,
            DEFAULT_MIXDEPTH_COUNT,
        )?;
        // Heights known without a tip are stored right away (the
        // birthday is AAD-bound, so it is set while the password is
        // here); preset/date choices resolve during the first sync.
        let known_height = match &birthday {
            Some(BirthdayChoice::CustomHeight { height }) => Some(*height),
            Some(BirthdayChoice::FullHistory) => {
                Some(crate::scan_window::network_scan_floor(network))
            }
            _ => None,
        };
        if let Some(height) = known_height {
            wallet.birthday_height = Some(height);
            wallet.save_encrypted(&path, password)?;
        }
        match &birthday {
            Some(choice) => {
                let mut pending = PendingScan::new(
                    &name,
                    backend_network_name(network),
                    PendingScanKind::Recovery,
                    choice.clone(),
                );
                pending.resolved_height = known_height;
                self.save_pending_scan_scoped(&pending)?;
            }
            None => {
                // Recovering again without a choice must not keep a
                // stale pending override for this wallet.
                if self.pending_scan_for(&name, network).is_some() {
                    clear_pending_scan(&self.wallet_dir);
                }
            }
        }
        let summary = self.summary(&name, &path, &wallet)?;
        self.install(name, path, wallet)?;
        Ok(summary)
    }

    pub fn unlock_wallet(&self, password: &str) -> Result<WalletSummary, GuiError> {
        let name = self.resolve_unlock_name()?;
        self.unlock_wallet_named(password, &name)
    }

    pub fn unlock_wallet_named(
        &self,
        password: &str,
        name: &str,
    ) -> Result<WalletSummary, GuiError> {
        self.unlock_wallet_named_with_passphrase(password, "", name)
    }

    pub fn unlock_wallet_with_passphrase(
        &self,
        password: &str,
        bip39_passphrase: &str,
    ) -> Result<WalletSummary, GuiError> {
        let name = self.resolve_unlock_name()?;
        self.unlock_wallet_named_with_passphrase(password, bip39_passphrase, &name)
    }

    pub fn unlock_wallet_named_with_passphrase(
        &self,
        password: &str,
        bip39_passphrase: &str,
        name: &str,
    ) -> Result<WalletSummary, GuiError> {
        check_password(password)?;
        if bip39_passphrase.len() > 1024 {
            return Err(GuiError::invalid("BIP-39 passphrase is too long"));
        }
        self.ensure_no_unlocked()?;
        let name = validate_wallet_name(name)?;
        let path = self.wallet_path_for(&name)?;
        let wallet =
            UnlockedWallet::unlock_with_passphrase(&path, password, bip39_passphrase)?;
        let summary = self.summary(&name, &path, &wallet)?;
        // Prefer JM name from mapping; sync may refresh from daemon auth.
        let jm = jm_walletname_for(&name)?;
        self.install(name, path, wallet)?;
        self.with_unlocked(|u| {
            if u.jm_walletname.is_none() {
                u.jm_walletname = Some(jm);
            }
            Ok(())
        })?;
        Ok(summary)
    }

    fn resolve_unlock_name(&self) -> Result<String, GuiError> {
        if let Some(n) = self.selected_wallet_name()? {
            return Ok(n);
        }
        let wallets = list_wallet_entries(&self.wallet_dir)?;
        if wallets.len() == 1 {
            return Ok(wallets[0].name.clone());
        }
        if self.wallet_path_for(DEFAULT_WALLET_NAME)?.exists() {
            return Ok(DEFAULT_WALLET_NAME.to_string());
        }
        Err(GuiError::invalid(
            "Choose which wallet to unlock before entering the password.",
        ))
    }

    /// List local wallets and optionally select one for unlock.
    pub fn list_wallets(&self) -> Result<Vec<WalletListEntry>, GuiError> {
        list_wallet_entries(&self.wallet_dir)
    }

    pub fn select_wallet(&self, name: &str) -> Result<SessionStatus, GuiError> {
        let name = validate_wallet_name(name)?;
        let path = self.wallet_path_for(&name)?;
        if !path.exists() {
            return Err(GuiError::invalid("That wallet was not found on this device."));
        }
        // Selecting another wallet while unlocked is not supported; lock first.
        if self.unlocked.lock().map_err(|_| internal())?.is_some() {
            return Err(GuiError::invalid(
                "Lock the open wallet before switching to another.",
            ));
        }
        self.set_selected_wallet(Some(name))?;
        self.session_status()
    }

    pub fn clear_wallet_selection(&self) -> Result<SessionStatus, GuiError> {
        if self.unlocked.lock().map_err(|_| internal())?.is_some() {
            return Err(GuiError::invalid(
                "Lock the open wallet before returning to the wallet list.",
            ));
        }
        self.set_selected_wallet(None)?;
        self.session_status()
    }

    /// Public, secret-free status for first-run / chooser / locked / unlocked UI.
    pub fn session_status(&self) -> Result<SessionStatus, GuiError> {
        self.enforce_auto_lock();
        let wallets = list_wallet_entries(&self.wallet_dir)?;
        let lock_warning = self
            .last_lock_warning
            .lock()
            .ok()
            .and_then(|g| g.clone());
        let selected = self.selected_wallet_name()?;
        let unlocked = self
            .unlocked
            .lock()
            .map_err(|_| internal())?
            .is_some();
        if unlocked {
            // Computed before taking the unlocked-state lock: the
            // remaining-time check reads that lock itself, and the
            // mutex is not reentrant.
            let auto_lock_in_seconds = self.auto_lock_remaining_seconds();
            return self.with_unlocked(|u| {
                Ok(SessionStatus {
                    wallet_exists: true,
                    unlocked: true,
                    selected_wallet: Some(u.name.clone()),
                    wallets: wallets.clone(),
                    network: Some(network_name(u.wallet.network).into()),
                    address_type: Some(u.wallet.address_type.label().into()),
                    mixdepth_count: Some(u.wallet.mixdepth_count),
                    fingerprint: u.wallet.fingerprint().ok(),
                    auto_lock_in_seconds: auto_lock_in_seconds,
                    lock_warning: lock_warning.clone(),
                    birthday_height: u.wallet.birthday_height,
                    recovery_scan_pending: self
                        .pending_scan_for(&u.name, u.wallet.network)
                        .is_some(),
                    notifications_enabled: self.notifications_enabled(),
                    hide_amounts: self.hide_amounts(),
                    mix_ranges: Some(mix_ranges(u.wallet.mixdepth_count, u.wallet.network)),
                    wallet_metadata: Some(wallet_metadata_for(
                        u.wallet.network,
                        u.wallet.mixdepth_count,
                    )),
                    send_outcome_unknown: !self.pending_unknown_for(&u.name).is_empty(),
                })
            });
        }
        let wallet_exists = !wallets.is_empty();
        if let Some(ref name) = selected {
            let path = self.wallet_path_for(name)?;
            if path.exists() {
                return match WalletFileHeader::peek_public(&path) {
                    Ok(info) => Ok(SessionStatus {
                        wallet_exists: true,
                        unlocked: false,
                        selected_wallet: selected.clone(),
                        wallets,
                        network: Some(info.network.clone()),
                        address_type: Some(info.address_type.label().into()),
                        mixdepth_count: Some(info.mixdepth_count),
                        fingerprint: None,
                        auto_lock_in_seconds: None,
                        lock_warning: lock_warning.clone(),
                        birthday_height: None,
                        recovery_scan_pending: load_pending_scan(&self.wallet_dir)
                            .map(|p| Some(p.wallet_name) == selected)
                            .unwrap_or(false),
                        notifications_enabled: self.notifications_enabled(),
                        hide_amounts: self.hide_amounts(),
                        mix_ranges: network_from_str(&info.network)
                            .ok()
                            .map(|n| mix_ranges(info.mixdepth_count, n)),
                        wallet_metadata: network_from_str(&info.network)
                            .ok()
                            .map(|n| wallet_metadata_for(n, info.mixdepth_count)),
                        send_outcome_unknown: false,
                    }),
                    Err(_) => Ok(SessionStatus {
                        wallet_exists: true,
                        unlocked: false,
                        selected_wallet: selected.clone(),
                        wallets,
                        network: None,
                        address_type: None,
                        mixdepth_count: None,
                        fingerprint: None,
                        auto_lock_in_seconds: None,
                        lock_warning: lock_warning.clone(),
                        birthday_height: None,
                        recovery_scan_pending: load_pending_scan(&self.wallet_dir)
                            .map(|p| Some(p.wallet_name) == selected)
                            .unwrap_or(false),
                        notifications_enabled: self.notifications_enabled(),
                        hide_amounts: self.hide_amounts(),
                        mix_ranges: None,
                        wallet_metadata: None,
                        send_outcome_unknown: false,
                    }),
                };
            }
        }
        Ok(SessionStatus {
            wallet_exists,
            unlocked: false,
            selected_wallet: None,
            wallets,
            network: None,
            address_type: None,
            mixdepth_count: None,
            fingerprint: None,
            auto_lock_in_seconds: None,
            lock_warning,
            birthday_height: None,
            recovery_scan_pending: false,
            notifications_enabled: self.notifications_enabled(),
            hide_amounts: self.hide_amounts(),
            mix_ranges: None,
            wallet_metadata: None,
            send_outcome_unknown: false,
        })
    }

    fn auto_lock_remaining_seconds(&self) -> Option<u64> {
        if self.auto_lock_deferred_by_activity() {
            // Deferred while Mix/Auto-Mix/Maker is active: no countdown.
            return None;
        }
        let timeout = self.auto_lock.lock().ok().and_then(|g| *g)?;
        let last = self.last_activity.lock().map(|g| *g).ok()?;
        Some(
            timeout
                .saturating_sub(Instant::now().duration_since(last))
                .as_secs(),
        )
    }

    fn remember_jm_session(&self, token: &str, jm_walletname: &str) {
        if let Ok(mut g) = self.jm_session.lock() {
            let (prev_refresh, prev_exp) = match g.as_ref() {
                Some(old) if old.walletname == jm_walletname && old.token == token => {
                    (old.refresh_token.clone(), old.expires_at)
                }
                _ => (None, None),
            };
            *g = Some(JmSessionTokens {
                token: token.to_string(),
                refresh_token: prev_refresh,
                expires_at: prev_exp,
                walletname: jm_walletname.to_string(),
            });
        }
    }

    fn remember_jm_session_tokens(&self, auth: &crate::jm_client::JmAuthTokens) {
        let refresh = if auth.refresh_token.trim().is_empty() {
            None
        } else {
            Some(auth.refresh_token.clone())
        };
        let expires_at = token_expiry_from_secs(auth.expires_in);
        if let Ok(mut g) = self.jm_session.lock() {
            *g = Some(JmSessionTokens {
                token: auth.token.clone(),
                refresh_token: refresh,
                expires_at,
                walletname: auth.walletname.clone(),
            });
        }
    }

    fn store_refreshed_jm_tokens(&self, auth: &crate::jm_client::JmAuthTokens, walletname: &str) {
        let effective_name = if auth.walletname.trim().is_empty() {
            walletname.to_string()
        } else {
            auth.walletname.clone()
        };
        let refresh = if auth.refresh_token.trim().is_empty() {
            None
        } else {
            Some(auth.refresh_token.clone())
        };
        let expires_at = token_expiry_from_secs(auth.expires_in);
        if let Ok(mut g) = self.jm_session.lock() {
            *g = Some(JmSessionTokens {
                token: auth.token.clone(),
                refresh_token: refresh.clone(),
                expires_at,
                walletname: effective_name.clone(),
            });
        }
        if let Ok(mut g) = self.unlocked.lock() {
            if let Some(u) = g.as_mut() {
                if u.jm_walletname.as_deref() == Some(effective_name.as_str())
                    || u.jm_walletname.as_deref() == Some(walletname)
                    || u.jm_walletname.is_none()
                {
                    if let Some(old) = u.jm_token.as_mut() {
                        old.zeroize();
                    }
                    if let Some(old_rt) = u.jm_refresh_token.as_mut() {
                        old_rt.zeroize();
                    }
                    u.jm_token = Some(auth.token.clone());
                    u.jm_refresh_token = refresh;
                    u.jm_token_expires_at = expires_at;
                    u.jm_walletname = Some(effective_name);
                }
            }
        }
    }

    fn current_jm_session_tokens(&self, walletname: &str) -> Option<JmSessionTokens> {
        if let Ok(g) = self.unlocked.lock() {
            if let Some(u) = g.as_ref() {
                if u.jm_walletname.as_deref() == Some(walletname) {
                    if let Some(tok) = &u.jm_token {
                        return Some(JmSessionTokens {
                            token: tok.clone(),
                            refresh_token: u.jm_refresh_token.clone(),
                            expires_at: u.jm_token_expires_at,
                            walletname: walletname.to_string(),
                        });
                    }
                }
            }
        }
        if let Ok(g) = self.jm_session.lock() {
            if let Some(s) = g.as_ref() {
                if s.walletname == walletname {
                    return Some(s.clone());
                }
            }
        }
        None
    }

    /// Proactively refresh the JWT access token when it is within
    /// `JM_TOKEN_REFRESH_MARGIN` (~120s) of expiry.
    async fn fresh_jm_token(
        &self,
        client: &crate::jm_client::JmClient,
        walletname: &str,
        fallback_token: &str,
    ) -> String {
        let Some(sess) = self.current_jm_session_tokens(walletname) else {
            return fallback_token.to_string();
        };
        let active_token = if sess.token.is_empty() {
            fallback_token.to_string()
        } else {
            sess.token.clone()
        };
        let needs_refresh = sess
            .expires_at
            .is_some_and(|exp| exp <= Instant::now() + JM_TOKEN_REFRESH_MARGIN);
        if needs_refresh {
            if let Some(ref rt) = sess.refresh_token {
                if let Ok(new_auth) = client.refresh_token(&active_token, rt).await {
                    self.store_refreshed_jm_tokens(&new_auth, walletname);
                    return new_auth.token;
                }
            }
        }
        active_token
    }

    /// Refresh the JWT access token after a 401 / "Signature has expired" failure.
    /// Returns the fresh access token if rotation succeeded (or if another
    /// concurrent caller already rotated the token).
    async fn force_refresh_jm_token(
        &self,
        client: &crate::jm_client::JmClient,
        walletname: &str,
        failed_token: &str,
    ) -> Option<String> {
        let sess = self.current_jm_session_tokens(walletname)?;
        if !sess.token.is_empty() && sess.token != failed_token {
            return Some(sess.token.clone());
        }
        let rt = sess.refresh_token.as_deref()?;
        let new_auth = client.refresh_token(failed_token, rt).await.ok()?;
        let fresh = new_auth.token.clone();
        self.store_refreshed_jm_tokens(&new_auth, walletname);
        Some(fresh)
    }

    /// Execute an authenticated `jmwalletd` call with proactive token refresh
    /// and a single automatic refresh-and-retry if the daemon returns 401 /
    /// "Signature has expired".
    async fn call_jm_with_refresh<'a, T, F, Fut>(
        &self,
        client: &'a crate::jm_client::JmClient,
        walletname: &'a str,
        token: &str,
        f: F,
    ) -> crate::error::Result<T>
    where
        F: Fn(&'a crate::jm_client::JmClient, &'a str, String) -> Fut,
        Fut: std::future::Future<Output = crate::error::Result<T>>,
    {
        let active = self.fresh_jm_token(client, walletname, token).await;
        match f(client, walletname, active.clone()).await {
            Ok(v) => Ok(v),
            Err(e) if crate::jm_client::is_token_expired_error(&e) => {
                if let Some(refreshed) = self
                    .force_refresh_jm_token(client, walletname, &active)
                    .await
                {
                    f(client, walletname, refreshed).await
                } else {
                    Err(e)
                }
            }
            Err(e) => Err(e),
        }
    }

    async fn jm_unlock_or_recover_session(
        &self,
        client: &crate::jm_client::JmClient,
        walletname: &str,
        password: &str,
        seedphrase: &str,
        bip39_passphrase: &str,
        allow_recover: bool,
    ) -> Result<String, GuiError> {
        let auth = jm_unlock_or_recover_for_mix_tokens(
            client,
            walletname,
            password,
            seedphrase,
            bip39_passphrase,
            allow_recover,
        )
        .await?;
        let token = auth.token.clone();
        self.store_refreshed_jm_tokens(&auth, walletname);
        Ok(token)
    }

    fn record_pending_activity(
        &self,
        wallet_name: &str,
        entry: crate::activity::LocalPendingActivity,
    ) {
        if !crate::addresses::is_valid_txid(&entry.txid) {
            return;
        }
        if let Ok(mut g) = self.pending_local_activity.lock() {
            if let Some((_, existing)) = g
                .iter_mut()
                .find(|(w, e)| w == wallet_name && e.txid.eq_ignore_ascii_case(&entry.txid))
            {
                *existing = entry;
            } else {
                g.push((wallet_name.to_string(), entry));
            }
        }
    }

    #[cfg(test)]
    fn build_session_activity(
        u: &mut Unlocked,
        history: &[crate::neutrino_client::NeutrinoTxRecord],
        tip_height: u64,
    ) -> (ActivityView, Vec<crate::addresses::WindowEntry>) {
        let window = u.activity_addresses.window(&u.wallet, &u.coins, history);
        let mut view = crate::activity::activity_from_neutrino_history_with_coins(
            history,
            u.wallet.network,
            50,
            &window,
            &u.coins,
            tip_height,
        );
        crate::activity::label_activity_mixdepths(&mut view, &window);
        (view, window)
    }

    fn merge_wallet_pending_activity(
        &self,
        wallet_name: &str,
        view: &mut ActivityView,
    ) {
        self.merge_wallet_pending_activity_with_window(wallet_name, view, &[]);
    }

    fn merge_wallet_pending_activity_with_window(
        &self,
        wallet_name: &str,
        view: &mut ActivityView,
        window: &[crate::addresses::WindowEntry],
    ) {
        if let Ok(mut g) = self.pending_local_activity.lock() {
            let mut mine: Vec<crate::activity::LocalPendingActivity> = Vec::new();
            let mut others: Vec<(String, crate::activity::LocalPendingActivity)> = Vec::new();
            for (w, e) in g.drain(..) {
                if w == wallet_name {
                    mine.push(e);
                } else {
                    others.push((w, e));
                }
            }
            crate::activity::classify_pending_self_transfers(&mut mine, window);
            crate::activity::merge_pending_local_activity(view, &mut mine);
            for e in mine {
                others.push((wallet_name.to_string(), e));
            }
            *g = others;
        }
    }

    fn remembered_jm_session(&self) -> Option<JmSessionRef> {
        self.jm_session
            .lock()
            .ok()
            .and_then(|g| g.as_ref().map(|s| (s.token.clone(), s.walletname.clone())))
    }

    fn forget_jm_session(&self) {
        if let Ok(mut g) = self.jm_session.lock() {
            *g = None;
        }
    }

    fn gui_unlocked_is(&self, local_name: &str) -> bool {
        self.unlocked
            .lock()
            .map(|g| g.as_ref().map(|u| u.name == local_name).unwrap_or(false))
            .unwrap_or(false)
    }

    /// True when a GUI lock happened after this sync started and the wallet
    /// that started it is not the one open now.
    fn sync_superseded_by_lock(&self, generation: u64, local_name: &str) -> bool {
        self.lock_generation.load(Ordering::SeqCst) != generation
            && !self.gui_unlocked_is(local_name)
    }

    fn gui_is_unlocked(&self) -> bool {
        self.unlocked.lock().map(|g| g.is_some()).unwrap_or(false)
    }

    /// Ask the daemon to lock `walletname` using `token`. Returns true when the
    /// daemon reports no wallet unlocked afterwards.
    async fn jm_lock_with_token(&self, client: &crate::jm_client::JmClient, walletname: &str, token: &str) -> bool {
        let _ = self
            .call_jm_with_refresh(client, walletname, token, |c, w, t| async move {
                c.wallet_lock(w, &t).await
            })
            .await;
        matches!(client.session().await, Ok(s) if !s.session)
    }

    /// Make sure jmwalletd holds no unlocked wallet session while the GUI is
    /// locked (after Lock wallet, before creating or opening another wallet).
    ///
    /// 1. If the daemon reports no session, nothing to do.
    /// 2. Lock through the API with the session token this app received for
    /// that wallet.
    /// 3. Otherwise restart the jmwalletd **this app started** (a fresh daemon
    /// has no wallet loaded). A daemon this app did not start is left alone.
    ///
    /// Never deletes wallet files.
    pub async fn release_jm_wallet_session(&self) -> bool {
        // Never release the daemon session out from under a running
        // Auto-Mix plan; callers that must stop it (quit) stop the plan
        // first, which clears this flag.
        if self.tumbler_running_wallet_name().is_some() {
            return false;
        }
        let (client, ours) = {
            let mut sync = self.sync.lock().await;
            let ours = sync.jm.is_running().await;
            (sync.jm.client().ok(), ours)
        };
        let Some(client) = client else {
            return true;
        };
        let state = match client.session().await {
            Ok(s) => s,
            // Daemon not reachable: it holds no live session we could use.
            Err(_) => return true,
        };
        if !state.session {
            self.forget_jm_session();
            return true;
        }
        if let Some((token, name)) = self.remembered_jm_session() {
            let target = if state.wallet_name.trim().is_empty() {
                name.clone()
            } else {
                state.wallet_name.clone()
            };
            if target == name && self.jm_lock_with_token(&client, &target, &token).await {
                self.forget_jm_session();
                crate::logutil::event("gui", "lock: JoinMarket wallet session released");
                return true;
            }
        }
        if !ours {
            return false;
        }
        {
            let mut sync = self.sync.lock().await;
            let _ = sync.jm.stop().await;
        }
        // Give the port a moment to clear before the restart.
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        {
            let mut sync = self.sync.lock().await;
            if sync.jm.start_and_wait_ready(std::time::Duration::from_secs(60)).await.is_err() {
                return false;
            }
        }
        let released = matches!(client.session().await, Ok(s) if !s.session);
        if released {
            self.forget_jm_session();
        }
        released
    }

    /// Drop in-memory wallet state and clear selection so the chooser shows again.
    /// The encrypted file is left in place.
    ///
    /// Only local state is dropped here; [`Self::lock_wallet_and_release`] also
    /// releases the JoinMarket daemon wallet session.
    pub fn lock_wallet(&self) -> Result<SessionStatus, GuiError> {
        self.lock_wallet_inner(None)
    }

    fn lock_wallet_inner(&self, warning: Option<String>) -> Result<SessionStatus, GuiError> {
        self.lock_wallet_inner_impl(warning, false)
    }

    /// Lock variant for the Unknown-outcome auto-lock cap: an Unknown
    /// Maker gate is preserved (not reset) so the next unlock still
    /// treats the offer as possibly live until daemon status reconciles
    /// it. The daemon session itself is remembered as usual.
    fn lock_wallet_inner_retaining_unknown(
        &self,
        warning: Option<String>,
    ) -> Result<SessionStatus, GuiError> {
        self.lock_wallet_inner_impl(warning, true)
    }

    fn lock_wallet_inner_impl(
        &self,
        warning: Option<String>,
        retain_unknown_maker_gate: bool,
    ) -> Result<SessionStatus, GuiError> {
        self.lock_generation.fetch_add(1, Ordering::SeqCst);
        // A stale Offering gate must not wedge the next unlock. (A
        // running/unknown Mix gate is left alone: the daemon CoinJoin
        // may still be live and its status reconciles the gate.)
        if !(retain_unknown_maker_gate
            && self.maker_gate.phase() == MakerRunPhase::Unknown)
        {
            self.maker_gate.reset_on_lock();
        }
        {
            let mut g = self.unlocked.lock().map_err(|_| internal())?;
            if let Some(u) = g.as_mut() {
                if let (Some(t), Some(n)) = (u.jm_token.as_ref(), u.jm_walletname.as_ref()) {
                    if let Ok(mut jg) = self.jm_session.lock() {
                        *jg = Some(JmSessionTokens {
                            token: t.clone(),
                            refresh_token: u.jm_refresh_token.clone(),
                            expires_at: u.jm_token_expires_at,
                            walletname: n.clone(),
                        });
                    }
                }
                if let Some(t) = u.jm_token.as_mut() {
                    t.zeroize();
                }
                if let Some(rt) = u.jm_refresh_token.as_mut() {
                    rt.zeroize();
                }
            }
            // Dropping Unlocked zeroizes the mnemonic (ZeroizeOnDrop).
            *g = None;
        }
        if let Ok(mut g) = self.previews.lock() {
            *g = PreviewSnapshots::default();
        }
        if let Ok(mut g) = self.tumbler_binding.lock() {
            *g = None;
        }
        if let Ok(mut g) = self.pending_spent.lock() {
            g.clear();
        }
        self.reset_notification_trackers();
        if let Some(w) = warning {
            self.set_lock_warning(w);
        }
        self.set_selected_wallet(None)?;
        self.session_status()
    }

    /// Lock wallet: drop local state, then release the JoinMarket daemon
    /// wallet session so another wallet can be created or opened. Backends
    /// (Tor, Neutrino, jmwalletd) keep running for the next unlock.
    pub async fn lock_wallet_and_release(&self) -> Result<SessionStatus, GuiError> {
        let status = self.lock_wallet()?;
        if self.tumbler_running_wallet_name().is_some() {
            // Manual lock locks the GUI immediately; the daemon session
            // stays open only for the running Auto-Mix plan and is
            // released when the plan finishes (see auto_lock_if_idle).
            self.set_lock_warning(
                "Wallet locked. Auto-Mix keeps running in JoinMarket; unlock to check or stop it. The JoinMarket session stays open for Auto-Mix until the plan finishes or you stop it.".into(),
            );
            return self.session_status();
        }
        if self.operation_active() {
            // Do not race a Send/Mix/Maker start: the operation records its
            // true outcome and token, then releases (see finish paths).
            self.pending_jm_release.store(true, Ordering::SeqCst);
            self.set_lock_warning(
                "Wallet locked while an operation was in progress. Its result will be reported truthfully and the JoinMarket session released when it finishes.".into(),
            );
            return self.session_status();
        }
        if !self.release_jm_wallet_session().await {
            // Bounded retry, then drop the token and warn visibly instead of
            // silently leaving the daemon unlocked behind the lock screen.
            tokio::time::sleep(Duration::from_millis(300)).await;
            if !self.release_jm_wallet_session().await {
                self.forget_jm_session();
                self.set_lock_warning(
                    "Wallet locked locally, but the JoinMarket daemon session could not be released — it may still hold the wallet unlocked. Close the app to stop the daemon, or unlock and lock again to retry.".into(),
                );
                return self.session_status();
            }
        }
        let _ = status;
        self.session_status()
    }

    /// After a daemon operation completes: if the user locked mid-operation,
    /// release the daemon session now and report that in the warning slot.
    async fn drain_pending_jm_release(&self) {
        if self.tumbler_running_wallet_name().is_some() {
            // Retained for Auto-Mix; released when the plan ends.
            self.pending_jm_release.store(false, Ordering::SeqCst);
            return;
        }
        if self.pending_jm_release.swap(false, Ordering::SeqCst)
            && !self.gui_is_unlocked()
        {
            if !self.release_jm_wallet_session().await {
                self.forget_jm_session();
                self.set_lock_warning(
                    "The operation finished after lock, but the JoinMarket daemon session could not be released. Close the app to stop the daemon.".into(),
                );
            }
        }
    }

    /// Show the recovery phrase of the open wallet in Settings.
    ///
    /// Only works while a wallet is unlocked in this session, and only after
    /// the wallet password is entered again: the encrypted wallet file is
    /// decrypted with the given password, so a wrong password fails and no
    /// words are returned. Nothing is stored; the caller shows the words and
    /// clears them on Hide / Lock.
    pub fn reveal_recovery_phrase(
        &self,
        password: &str,
    ) -> Result<RecoveryPhraseReveal, GuiError> {
        let path = self.with_unlocked(|u| Ok(u.path.clone()))?;
        if password.is_empty() {
            return Err(GuiError::invalid(
                "Enter the wallet password to show the recovery phrase.",
            ));
        }
        let passphrase = self.session_passphrase()?;
        let wallet = UnlockedWallet::unlock_with_passphrase(&path, password, &passphrase)
            .map_err(|e| match e {
                crate::Error::Decryption => {
                    let mut g = GuiError::invalid(
                        "Incorrect password. Check your caps lock and try again. The recovery phrase stays hidden.",
                    );
                    g.code = "wrong_password".into();
                    g
                }
                other => GuiError::from(other),
            })?;
        self.touch_activity();
        Ok(RecoveryPhraseReveal {
            mnemonic: wallet.mnemonic.phrase_zeroizing().to_string(),
        })
    }

    fn session_passphrase(&self) -> Result<Zeroizing<String>, GuiError> {
        self.with_unlocked(|u| {
            Ok(Zeroizing::new(
                u.wallet.bip39_passphrase_value().to_string(),
            ))
        })
    }

    /// Backup confirmation hook: the UI asks the user to re-enter the
    /// phrase (or selected words) and passes the full typed phrase here;
    /// comparison happens backend-side and nothing secret is returned.
    pub fn confirm_mnemonic_backup(&self, typed_phrase: &str) -> Result<bool, GuiError> {
        if typed_phrase.len() > 512 {
            return Err(GuiError::invalid("recovery phrase is too long"));
        }
        let typed = Zeroizing::new(
            typed_phrase.split_whitespace().collect::<Vec<_>>().join(" "),
        );
        self.with_unlocked(|u| Ok(u.wallet.mnemonic.phrase() == typed.as_str()))
    }

    /// Change the local wallet-file password after verifying the old one.
    ///
    /// The JoinMarket daemon wallet password is *not* rotated: the daemon
    /// client exposes no change-password endpoint yet. The result says so
    /// explicitly; wiring full rotation needs that endpoint (backend hook).
    /// Until then, do not present this as rotating every copy.
    pub fn change_password(
        &self,
        old_password: &str,
        new_password: &str,
    ) -> Result<ChangePasswordResult, GuiError> {
        check_password(old_password)?;
        check_new_password(new_password)?;
        let _op = self.begin_operation(OperationKind::Maintenance)?;
        let (path, passphrase) = self.with_unlocked(|u| {
            Ok((
                u.path.clone(),
                Zeroizing::new(u.wallet.bip39_passphrase_value().to_string()),
            ))
        })?;
        let wallet = UnlockedWallet::change_password(
            &path,
            old_password,
            new_password,
            &passphrase,
        )?;
        let fingerprint = wallet.fingerprint().ok();
        self.with_unlocked(|u| {
            u.wallet.file_version = wallet.file_version;
            Ok(())
        })?;
        Ok(ChangePasswordResult {
            fingerprint,
            jm_password_rotated: false,
            warning: "Local wallet password changed. The JoinMarket daemon wallet still uses the old password until daemon password rotation is available — keep the old password for JoinMarket unlock, or recover the wallet to reset both.".into(),
        })
    }

    // ----- read-only views --------------------------------------------------

    /// Balance for the dashboard without a new chain scan.
    ///
    /// After a successful sync this is built from the cached coins of that
    /// sync (same totals the dashboard showed), so callers such as the
    /// post-Send refresh never reset a funded wallet to 0. Before the first
    /// sync it is the local receive view, labelled as not yet synced.
    pub fn current_balance(&self) -> Result<WalletBalanceView, GuiError> {
        self.with_unlocked(|u| {
            if u.synced {
                return balance_from_cached_coins(
                    &u.wallet,
                    &u.coins,
                    "Balances from the last wallet sync — press Sync to refresh from the chain",
                );
            }
            Ok(local_receive_view(
                &u.wallet,
                "local view — waiting for Neutrino chain data",
            )?)
        })
    }

    /// Show the next receive address WITHOUT consuming it (safe to call often).
    pub fn peek_receive_address(&self, mixdepth: u32) -> Result<String, GuiError> {
        self.with_unlocked(|u| {
            let md = Mixdepth::new(mixdepth, u.wallet.mixdepth_count)
                .ok_or_else(|| crate::Error::MixdepthOutOfRange)?;
            Ok(peek_receive_address(&u.wallet, md)?)
        })
    }

    /// Allocate a fresh receive address for a mixdepth and persist the index.
    pub fn new_receive_address(&self, mixdepth: u32) -> Result<ReceiveAddressInfo, GuiError> {
        self.touch_activity();
        self.with_unlocked(|u| {
            new_receive_address(&mut u.wallet, &u.path, mixdepth, &u.coins)
        })
    }

    /// Current unused receive address without advancing the index.
    pub fn current_receive_address(&self, mixdepth: u32) -> Result<ReceiveAddressInfo, GuiError> {
        self.with_unlocked(|u| {
            crate::gui_api::current_receive_address(&u.wallet, mixdepth, &u.coins)
        })
    }

    fn jm_data_dir_best_effort(&self) -> PathBuf {
        if let Ok(sync) = self.sync.try_lock() {
            if let Some(d) = sync.jm.config().data_dir.clone() {
                return d;
            }
        }
        jm_data_dir()
    }

    /// Coins of the last sync, grouped by mixdepth (annotated with remaining PoDLE mix attempts).
    pub fn list_coins(&self) -> Result<CoinListView, GuiError> {
        let data_dir = self.jm_data_dir_best_effort();
        let used = crate::podle::load_used_commitments(&data_dir);
        self.with_unlocked(|u| {
            let attempts = used.as_ref().map(|set| {
                crate::podle::remaining_attempts_by_utxo(
                    &u.wallet,
                    &u.coins,
                    set,
                    crate::podle::DEFAULT_PODLE_MAX_RETRIES,
                )
            });
            Ok(crate::gui_api::build_coin_list_with_podle(
                &u.wallet,
                &u.coins,
                u.synced,
                attempts.as_ref(),
            ))
        })
    }

    /// Check PoDLE eligibility (confirmations, 20% size rule, remaining attempts)
    /// for a pocket before Mix or Auto-Mix.
    pub fn podle_preflight(
        &self,
        mixdepth: u32,
        amount_sats: u64,
    ) -> Result<crate::podle::PodlePocketPreflight, GuiError> {
        let data_dir = self.jm_data_dir_best_effort();
        let used = crate::podle::load_used_commitments(&data_dir);
        self.with_unlocked(|u| {
            let usable = self.coins_excluding_pending_unknown(&u.name, &u.coins);
            Ok(crate::podle::check_pocket_podle_eligibility(
                &u.wallet,
                &usable,
                used.as_ref(),
                mixdepth,
                amount_sats,
            ))
        })
    }

    /// Primary JoinMarket log folder (`<jm_data_dir>/proc-logs`).
    pub fn log_folder_path(&self) -> PathBuf {
        let dir = crate::diagnostics::log_folder_path(&self.jm_data_dir_best_effort());
        let _ = std::fs::create_dir_all(&dir);
        dir
    }

    /// Export redacted daemon logs and Auto-Mix schedules into a ZIP archive.
    pub fn export_diagnostic_logs(&self) -> Result<crate::diagnostics::ExportLogsResult, GuiError> {
        let data_dir = self.jm_data_dir_best_effort();
        let ts = crate::scan_window::now_unix_seconds();
        let out_dir = data_dir.join("diagnostics");
        let zip_path = out_dir.join(format!("velum-logs-{ts}.zip"));
        crate::diagnostics::export_redacted_logs_zip(&data_dir, None, &zip_path)
            .map_err(GuiError::from)
    }

    /// Read decrypted per-wallet coin labels for the currently unlocked wallet.
    pub fn get_coin_labels(&self) -> Result<std::collections::BTreeMap<String, String>, GuiError> {
        self.with_unlocked(|u| {
            crate::coin_labels::load_coin_labels(&u.path, &u.wallet).map_err(GuiError::from)
        })
    }

    /// Set or clear one encrypted coin label for the currently unlocked wallet.
    pub fn set_coin_label(
        &self,
        utxo: &str,
        label: &str,
    ) -> Result<std::collections::BTreeMap<String, String>, GuiError> {
        let key = crate::coin_labels::normalize_utxo_key(utxo)
            .ok_or_else(|| GuiError::invalid("Invalid coin outpoint (expected txid:vout)."))?;
        let clean = crate::coin_labels::sanitize_label(label);
        self.with_unlocked(|u| {
            let mut map = crate::coin_labels::load_coin_labels(&u.path, &u.wallet)
                .unwrap_or_default();
            if clean.is_empty() {
                map.remove(&key);
            } else {
                map.insert(key, clean);
            }
            crate::coin_labels::save_coin_labels(&u.path, &u.wallet, &map)
                .map_err(GuiError::from)?;
            Ok(map)
        })
    }

    /// Merge legacy coin labels (e.g. migrated once from WebView localStorage)
    /// into this wallet's encrypted sidecar without overwriting existing labels.
    pub fn import_coin_labels(
        &self,
        incoming: std::collections::BTreeMap<String, String>,
    ) -> Result<std::collections::BTreeMap<String, String>, GuiError> {
        self.with_unlocked(|u| {
            let mut map = crate::coin_labels::load_coin_labels(&u.path, &u.wallet)
                .unwrap_or_default();
            let mut changed = false;
            for (raw_k, raw_v) in incoming {
                if let Some(k) = crate::coin_labels::normalize_utxo_key(&raw_k) {
                    let v = crate::coin_labels::sanitize_label(&raw_v);
                    if !v.is_empty() && !map.contains_key(&k) {
                        map.insert(k, v);
                        changed = true;
                    }
                }
            }
            if changed {
                crate::coin_labels::save_coin_labels(&u.path, &u.wallet, &map)
                    .map_err(GuiError::from)?;
            }
            Ok(map)
        })
    }

    /// Clear the frozen flag on a coin and ask JoinMarket to unfreeze it when possible.
    pub async fn unfreeze_coin(&self, utxo: &str) -> Result<String, GuiError> {
        let utxo = utxo.trim().to_string();
        if utxo.is_empty() || utxo.len() > 80 || !utxo.contains(':') {
            return Err(GuiError::invalid("utxo id must look like txid:vout"));
        }
        // recheck Tor immediately before daemon work; a local-only
        // unfreeze while JM still freezes the coin would mislead .
        self.require_tor_bootstrapped("unfreeze").await?;
        let (found, token, walletname) = self.with_unlocked(|u| {
            let mut hit = false;
            for c in u.coins.iter_mut() {
                if c.coin.utxo == utxo {
                    c.coin.frozen = false;
                    hit = true;
                }
            }
            Ok((hit, u.jm_token.clone(), u.jm_walletname.clone()))
        })?;
        if !found {
            return Err(GuiError::invalid("coin not found in the current wallet list"));
        }
        let sync = self.sync.lock().await;
        let client = match sync.jm.client() {
            Ok(c) => c,
            Err(_) => {
                return Ok(
                    "Local unfreeze applied. JoinMarket was not connected for a remote unfreeze."
                        .into(),
                );
            }
        };
        let (Some(token), Some(walletname)) = (token, walletname) else {
            return Ok(
                "Local unfreeze applied. Unlock JoinMarket session to sync the remote freeze flag."
                    .into(),
            );
        };
        let utxo_ref = utxo.as_str();
        match self
            .call_jm_with_refresh(&client, &walletname, &token, |c, w, t| async move {
                c.freeze_utxo(w, &t, utxo_ref, false).await
            })
            .await
        {
            Ok(()) => Ok("Unfrozen — coin can be spent or mixed.".into()),
            Err(_) => Ok(
                "Local unfreeze applied; JoinMarket did not confirm it. Sync again if the coin still looks frozen."
                    .into(),
            ),
        }
    }

    /// Freeze a coin so it cannot be spent or mixed until unfrozen.
    /// Mirror of `unfreeze_coin`: local flag plus JoinMarket when possible.
    pub async fn freeze_coin(&self, utxo: &str) -> Result<String, GuiError> {
        let utxo = utxo.trim().to_string();
        if utxo.is_empty() || utxo.len() > 80 || !utxo.contains(':') {
            return Err(GuiError::invalid("utxo id must look like txid:vout"));
        }
        self.require_tor_bootstrapped("freeze").await?;
        let (found, token, walletname) = self.with_unlocked(|u| {
            let mut hit = false;
            for c in u.coins.iter_mut() {
                if c.coin.utxo == utxo {
                    c.coin.frozen = true;
                    hit = true;
                }
            }
            Ok((hit, u.jm_token.clone(), u.jm_walletname.clone()))
        })?;
        if !found {
            return Err(GuiError::invalid("coin not found in the current wallet list"));
        }
        let sync = self.sync.lock().await;
        let client = match sync.jm.client() {
            Ok(c) => c,
            Err(_) => {
                return Ok(
                    "Local freeze applied. JoinMarket was not connected for a remote freeze."
                        .into(),
                );
            }
        };
        let (Some(token), Some(walletname)) = (token, walletname) else {
            return Ok(
                "Local freeze applied. Unlock JoinMarket session to sync the remote freeze flag."
                    .into(),
            );
        };
        let utxo_ref = utxo.as_str();
        match self
            .call_jm_with_refresh(&client, &walletname, &token, |c, w, t| async move {
                c.freeze_utxo(w, &t, utxo_ref, true).await
            })
            .await
        {
            Ok(()) => Ok("Frozen — coin will not be spent or mixed.".into()),
            Err(_) => Ok(
                "Local freeze applied; JoinMarket did not confirm it. Sync again if the coin still looks unfrozen."
                    .into(),
            ),
        }
    }

    /// Recent activity from local Neutrino transaction history (no explorers).
    ///
    /// Conflicted replaced mempool transactions are omitted. Receive amounts sum
    /// outputs to wallet addresses; send amounts sum external (non-wallet) outputs.
    pub async fn recent_activity(&self) -> Result<ActivityView, GuiError> {
        let generation = self.lock_generation.load(Ordering::SeqCst);
        let (wallet_name, network, wallet_path) = self.with_unlocked(|u| {
            Ok((u.name.clone(), u.wallet.network, u.path.clone()))
        })?;
        // recheck + pinned/authenticated Neutrino client .
        if self.require_tor_bootstrapped("activity").await.is_err() {
            let mut view = ActivityView {
                items: Vec::new(),
                notes: vec!["Activity unavailable until Tor is bootstrapped".into()],
            };
            self.merge_wallet_pending_activity(&wallet_name, &mut view);
            return Ok(view);
        }
        let client = match self.neutrino_client().await {
            Ok(c) => c,
            Err(_) => {
                let mut view = ActivityView {
                    items: Vec::new(),
                    notes: vec![
                        "Activity unavailable until Neutrino responds over its authenticated channel".into(),
                    ],
                };
                self.merge_wallet_pending_activity(&wallet_name, &mut view);
                return Ok(view);
            }
        };
        let history = match client.transactions().await {
            Ok(h) => h,
            Err(e) => {
                let _ = e;
                let mut view = ActivityView {
                    items: Vec::new(),
                    notes: vec![
                        "Activity unavailable until Neutrino transaction history responds".into(),
                    ],
                };
                self.merge_wallet_pending_activity(&wallet_name, &mut view);
                return Ok(view);
            }
        };
        // Confirmation counts come from the Neutrino tip. If the tip
        // cannot be read, counts stay 0 — never invented.
        let tip_status = client.status().await.ok();
        let tip_height = tip_status.as_ref().map(|status| status.block_height).unwrap_or(0);
        let tip_synced = tip_status.as_ref().is_some_and(|status| status.synced);
        // Scope to the open wallet — Neutrino history is shared across wallets
        // in the same data folder. Do not delete Neutrino data to "fix" this.
        // Read the wallet after fetching history so addresses or coins added
        // during the network calls are included.
        let (mut view, window) = {
            let mut g = self.unlocked.lock().map_err(|_| internal())?;
            let same = g.as_ref().is_some_and(|u| {
                u.name == wallet_name && u.path == wallet_path && u.wallet.network == network
            });
            if !same || self.lock_generation.load(Ordering::SeqCst) != generation {
                return Err(GuiError::wallet_locked());
            }
            let u = g.as_mut().ok_or_else(GuiError::wallet_locked)?;
            let window = u.activity_addresses.window(&u.wallet, &u.coins, &history);
            let coins = u.coins.clone();
            drop(g);
            let mut view = crate::activity::activity_from_neutrino_history_with_coins(
                &history, network, 50, &window, &coins, tip_height,
            );
            crate::activity::label_activity_mixdepths(&mut view, &window);
            (view, window)
        };
        self.merge_wallet_pending_activity_with_window(&wallet_name, &mut view, &window);
        if view.items.iter().any(|item| item.timestamp.is_none()) {
            let identity = window.first().map(|w| w.address.as_str()).unwrap_or("");
            let scope = crate::activity_time::TimestampScope::new(
                wallet_path.clone(),
                network_name(network),
                identity,
            );
            crate::activity_time::fetch_block_times(&client, &scope, &view, tip_height).await;
            // Do not write metadata or attach timestamps after a lock or wallet switch.
            if let Ok(g) = self.unlocked.lock() {
                let same = g.as_ref().is_some_and(|u| {
                    u.name == wallet_name && u.path == wallet_path && u.wallet.network == network
                });
                if same && self.lock_generation.load(Ordering::SeqCst) == generation {
                    crate::activity_time::apply_timestamps(
                        &scope,
                        &mut view,
                        tip_height,
                        tip_synced,
                        now_unix_secs(),
                    );
                }
            }
        }
        Ok(view)
    }

    /// Explorer URL for one transaction, built from the unlocked
    /// session's network and a validated 64-hex txid. The Tauri layer
    /// opens exactly this URL; no generic URL ever crosses the bridge.
    pub fn explorer_tx_url(&self, txid: &str) -> Result<String, GuiError> {
        let network = self.with_unlocked(|u| Ok(u.wallet.network))?;
        explorer_tx_url(network, txid)
    }

    /// Validate a prospective spend (`txid:vout` ids). Does not spend anything.
    pub fn check_spend(&self, utxo_ids: &[String]) -> Result<SpendCheck, GuiError> {
        let ids = validate_utxo_ids(utxo_ids)?;
        self.with_unlocked(|u| Ok(check_spend_ids(&u.coins, &ids)))
    }

    pub fn hygiene_report(&self) -> Result<HygieneReport, GuiError> {
        self.with_unlocked(|u| hygiene_report(&u.wallet, &u.coins, u.synced))
    }

    /// Allocate a fresh change address (internal chain). No GUI button yet.
    pub fn new_change_address(&self, mixdepth: u32) -> Result<crate::hygiene::ChangeAddress, GuiError> {
        self.with_unlocked(|u| {
            crate::gui_api::new_change_address(&mut u.wallet, &u.path, mixdepth)
        })
    }

    // ----- backends ---------------------------------------------------------

    pub async fn backend_status(&self) -> BackendStatus {
        // Never queue behind a long backend start / sync: while the
        // orchestrator is busy (e.g. Tor bootstrapping during first-time
        // wallet creation) report progress read from the local Tor notice
        // log so the UI can still show live progress.
        match self.sync.try_lock() {
            Ok(mut sync) => sync.backend_status().await,
            Err(_) => busy_backend_status(),
        }
    }

    /// Background supervision tick (called periodically by the GUI while it
    /// runs, including while hidden in the tray). Detects a managed Tor or
    /// Neutrino that exited unexpectedly, or a daemon left on an earlier Tor
    /// SOCKS endpoint, and restarts the backends onto the verified live Tor
    /// endpoint without waiting for the next user action. Never queues
    /// behind a start/sync/shutdown in progress, never runs during an
    /// operation, and never starts backends that were not started before.
    /// Returns a short status line when it acted.
    pub async fn supervise_backends(&self) -> Option<String> {
        if self.backends_stopping.load(Ordering::SeqCst) {
            return None;
        }
        if !self.backends_started.load(Ordering::SeqCst) {
            return None;
        }
        if self.operation_active() || self.refresh_in_progress.load(Ordering::SeqCst) {
            return None;
        }
        let _transition = match self.backend_transition.try_lock() {
            Ok(g) => g,
            Err(_) => return None,
        };
        let mut sync = match self.sync.try_lock() {
            Ok(g) => g,
            Err(_) => return None,
        };
        let tor_ok = sync.tor.is_running().await && sync.tor.socks_ready();
        let neutrino_ok = sync.neutrino.is_running().await;
        let socks_mismatch = if tor_ok {
            sync.running_daemon_socks_mismatch().await
        } else {
            None
        };
        if tor_ok && neutrino_ok && socks_mismatch.is_none() {
            return None;
        }
        if self.backends_stopping.load(Ordering::SeqCst) {
            return None;
        }
        let reason = if !tor_ok {
            "Tor stopped unexpectedly"
        } else if !neutrino_ok {
            "Neutrino stopped unexpectedly"
        } else {
            "Tor SOCKS endpoint changed"
        };
        crate::logutil::notice("supervisor", &format!("{reason}; restarting backends"));
        match sync.start_backends(true).await {
            Ok(()) => Some(format!("{reason}; backends restarted")),
            Err(e) => Some(format!(
                "{reason}; automatic restart failed: {}",
                crate::logutil::scrub_for_log(&e.to_string())
            )),
        }
    }

    /// Start backends. While unlocked, aligns to the wallet network first.
    /// While locked this is only a rate-limited warmup on the already
    /// configured network: it cannot realign networks or churn processes
    /// . Refused while a Send/Mix/Maker/Sync operation is in flight.
    pub async fn start_backends(&self, start_jm: bool) -> Result<String, GuiError> {
    // serialise transitions; recheck inside the gate so a
        // start cannot slip between the check and the process change.
        let _transition = self.backend_transition.lock().await;
        if self.operation_active() {
            return Err(GuiError::invalid(
                "An operation is in progress — backends cannot be restarted now.",
            ));
        }
        let net = self
            .with_unlocked(|u| Ok(Some(u.wallet.network)))
            .unwrap_or(None);
        if net.is_none() {
            let mut last = self.last_locked_backend_start.lock().map_err(|_| internal())?;
            if let Some(prev) = *last {
                if prev.elapsed() < LOCKED_BACKEND_START_MIN_INTERVAL {
                    return Err(GuiError::invalid(
                        "Backends were just started — unlock a wallet to manage them.",
                    ));
                }
            }
            *last = Some(Instant::now());
        }
        if let Some(network) = net {
            {
                let mut sync = self.sync.lock().await;
                sync.ensure_wallet_network(network).await?;
            }
            self.verify_daemon_network(network, "backend start").await?;
            if let Ok(name) = self.with_unlocked(|u| Ok(u.name.clone())) {
                self.arm_scan_override(&name, network, None).await?;
            }
        } else {
            // Locked warmup: never start jmwalletd with an override.
            let mut sync = self.sync.lock().await;
            sync.set_desired_scan_start_height(None);
        }
        let mut sync = self.sync.lock().await;
        sync.start_backends(start_jm).await?;
        self.backends_started.store(true, Ordering::SeqCst);
        let aligned = sync.configured_backend_network().to_string();
        Ok(format!(
            "backends started on {aligned} (Tor + Neutrino; jmwalletd when portable runtime is present)"
        ))
    }

    pub async fn shutdown_backends(&self) -> Result<(), GuiError> {
        let _transition = self.backend_transition.lock().await;
        if self.tumbler_running_wallet_name().is_some()
            || self.auto_lock_deferred_by_activity()
        {
            return Err(GuiError::invalid(
                "A Mix, Auto-Mix or Maker Offer is active — stop it before shutting down backends.",
            ));
        }
        if self.operation_active() {
            return Err(GuiError::invalid(
                "An operation is in progress — backends cannot be stopped now.",
            ));
        }
        self.backends_started.store(false, Ordering::SeqCst);
        let mut sync = self.sync.lock().await;
        Ok(sync.shutdown().await?)
    }

    /// Backend shutdown for an explicit app quit, after the caller has
    /// made a bounded attempt to stop Auto-Mix. Unlike
    /// [`Self::shutdown_backends`] this proceeds even if a plan is still
    /// cancelling, because the process is exiting either way and a
    /// graceful daemon stop beats abandoning it.
    pub async fn shutdown_backends_for_quit(&self) -> Result<(), GuiError> {
        self.backends_stopping.store(true, Ordering::SeqCst);
        self.backends_started.store(false, Ordering::SeqCst);
        let _transition = self.backend_transition.lock().await;
        let mut sync = self.sync.lock().await;
        Ok(sync.shutdown().await?)
    }

    /// Re-authenticate with the password, scan the wallet window over Tor, and
    /// remember coins and advanced indices for this session (indices persisted).
    ///
    /// JoinMarket unlock/recover runs after Neutrino filters are caught up,
    /// after the Neutrino rescan slot is actually idle, and *before* this
    /// wallet's `/v1/rescan`, so JM's historical backfill is not started into
    /// a busy or stale slot. A later Retry in this process will not start a
    /// second recover if the first may still be in flight.
    pub async fn sync_wallet(&self, password: &str) -> Result<SyncReport, GuiError> {
        check_password(password)?;
        let _op = self.begin_operation(OperationKind::Sync)?;
        let (wallet_path, walletname, local_name, passphrase) = self.with_unlocked(|u| {
            Ok((
                u.path.clone(),
                u.jm_walletname.clone().unwrap_or_else(|| {
                    jm_walletname_for(&u.name).unwrap_or_else(|_| LEGACY_JM_WALLETNAME_FALLBACK.into())
                }),
                u.name.clone(),
                Zeroizing::new(u.wallet.bip39_passphrase_value().to_string()),
            ))
        })?;
        let generation = self.lock_generation.load(Ordering::SeqCst);
        let mut wallet =
            UnlockedWallet::unlock_with_passphrase(&wallet_path, password, &passphrase)?;

        // Coming back to a wallet after Lock wallet (or after another wallet
        // was open in the daemon): if the daemon still holds a *different*
        // wallet, release that session first so this wallet's unlock is not
        // refused.
        {
            let client = {
                let sync = self.sync.lock().await;
                sync.jm.client().ok()
            };
            if let Some(client) = client {
                if let Ok(state) = client.session().await {
                    if state.session
                        && !state.wallet_name.trim().is_empty()
                        && state.wallet_name != walletname
                    {
                        if let Some(running) = self.tumbler_running_wallet_name() {
                            if running != local_name {
                                return Err(GuiError::invalid(
                                    "Auto-Mix is running for another wallet — unlock that wallet and stop Auto-Mix before syncing this one.",
                                ));
                            }
                        }
                        let _ = self.release_jm_wallet_session().await;
                    }
                }
            }
        }

        {
            let mut sync = self.sync.lock().await;
            sync.ensure_wallet_network(wallet.network).await?;
        }
        // Strict verification before any Sync daemon work .
        self.verify_daemon_network(wallet.network, "Sync").await?;
        // Pending recovery/rescan override for this wallet only: arm
        // it before backends start so jmwalletd loads it at startup.
        // No pending entry means the desired override is cleared, so
        // a stale value can never reach this wallet.
        let pending_scan = self.pending_scan_for(&local_name, wallet.network);
        self.arm_scan_override(&local_name, wallet.network, None)
            .await?;
        let mut sync = self.sync.lock().await;
        sync.start_backends(true).await?;
        drop(sync);
        self.verify_daemon_network(wallet.network, "Sync").await?;
        let mut jm_client = {
            let sync = self.sync.lock().await;
            sync.jm.client().ok()
        };
        let mut jm_session_up = match &jm_client {
            Some(client) => client.session().await.is_ok(),
            None => false,
        };
        self.require_tor_bootstrapped("Sync").await?;

        let mut pre_notes = Vec::new();
        let neutrino_client = self.neutrino_client().await?;
        let synced_status = wait_for_neutrino_sync_for_network(
            &neutrino_client,
            &mut pre_notes,
            wallet.network,
        )
        .await
        .map_err(GuiError::from)?;
        // Do not start unlock/recover while Neutrino still holds the rescan slot
        // (auto-sync or a stale in-progress flag after filters already look caught up).
        wait_for_idle_rescan_slot(&neutrino_client, &mut pre_notes)
            .await
            .map_err(GuiError::from)?;

        // Resolve a preset/date birthday against the real tip now,
        // persist it as the wallet birthday (password is here), and
        // make sure jmwalletd loaded the override before recovery
        // starts — restarting it if it started without one.
        let mut resolved_scan_height: Option<u64> = None;
        if pending_scan.is_some() {
            let tip = if synced_status.filter_height > 0 {
                synced_status.filter_height
            } else {
                synced_status.block_height
            };
            let resolved = self
                .arm_scan_override(&local_name, wallet.network, Some(tip))
                .await?;
            if let Some(height) = resolved {
                resolved_scan_height = Some(height);
                if wallet.birthday_height != Some(height) {
                    wallet.birthday_height = Some(height);
                    wallet.save_encrypted(&wallet_path, password)?;
                    let _ = self.with_unlocked(|u| {
                        if u.name == local_name {
                            u.wallet.birthday_height = Some(height);
                        }
                        Ok(())
                    });
                }
                let restarted = {
                    let mut sync = self.sync.lock().await;
                    sync.apply_scan_start_height(Some(height)).await?
                };
                if restarted {
                    self.forget_jm_session();
                    jm_client = {
                        let sync = self.sync.lock().await;
                        sync.jm.client().ok()
                    };
                    jm_session_up = match &jm_client {
                        Some(client) => client.session().await.is_ok(),
                        None => false,
                    };
                }
                pre_notes.push(format!(
                    "scanning history from block {height} (wallet birthday / scan window)"
                ));
            }
        }

        // Unlock/recover only after the Neutrino rescan slot is idle.
        let mut jm_session: Option<(String, String)> = None;
        let mut jm_view = None;
        if jm_session_up {
            let phrase = wallet.mnemonic.phrase_zeroizing();
            // A previous unlock of another wallet must not block recover of
            // an imported wallet that JoinMarket does not have yet.
            let allow_recover = self.begin_jm_recover(&walletname);
            match jm_recover_and_display(
                jm_client.as_ref().expect("session up implies client"),
                &walletname,
                password,
                &phrase,
                &passphrase,
                allow_recover,
                wallet.network,
            )
            .await
            {
                Ok((token, view)) => {
                    self.finish_jm_recover(allow_recover, false, true);
                    pre_notes.push("jmwalletd display merged into balances".into());
                    jm_session = Some((token, walletname.clone()));
                    jm_view = Some(view);
                }
                Err(e) => {
                    let timed_out = jm_recover_timed_out(&e.to_string());
                    self.finish_jm_recover(allow_recover, timed_out, false);
                    let _ = e;
                    pre_notes.push("jmwalletd unlock/recover failed — balances are from Neutrino; check backend status".into());
                }
            }
        }

        let mut sync = self.sync.lock().await;
        // Keep-last-good: on any incomplete-sync error the cached
        // coin set and synced flag are left untouched and labelled stale
        // in the error, never replaced by a partial scan.
        let mut report = match sync.sync_wallet(&mut wallet).await {
            Ok(r) => r,
            Err(e) => {
                drop(sync);
                let stale = self
                    .with_unlocked(|u| Ok(u.synced))
                    .unwrap_or(false);
                let mut err = GuiError::from(e);
                if stale {
                    err.message = format!(
                        "{} Showing coins from the last successful Sync (stale).",
                        err.message
                    );
                }
                return Err(err);
            }
        };
        drop(sync);
        if !report.is_complete() {
            return Err(GuiError::new(
                GuiErrorKind::BackendUnavailable,
                "Sync incomplete — showing coins from the last successful Sync (stale).",
            ));
        }
        // Authoritative frozen merge after JM unlock, before caching.
        // The daemon UTXO id list is captured here: it (never the
        // Neutrino report coin list) is the daemon-side evidence
        // pending-unknown reconciliation may release against.
        let mut daemon_utxo_ids: Option<Vec<String>> = None;
        match (&jm_session, &jm_client) {
            (Some((token, name)), Some(client)) => {
                match client.list_utxos(name, token).await {
                    Ok(jm_utxos) => {
                        daemon_utxo_ids =
                            Some(jm_utxos.iter().map(|u| u.utxo.clone()).collect());
                        let merge =
                            apply_jm_frozen_flags_authoritative(&mut report.coins, &jm_utxos);
                        if merge.unknown_frozen > 0 {
                            pre_notes.push(format!(
                                "{} confirmed coin(s) not listed by JoinMarket were frozen until their freeze state is known",
                                merge.unknown_frozen
                            ));
                        }
                        // Fidelity bond UTXOs sit on P2WSH timelock addresses that Neutrino's
                        // BIP-84 P2WPKH scan does not watch; merge them from JoinMarket so
                        // bonds stay visible after every Sync without slowing down Neutrino.
                        let existing_ids: HashSet<String> = report
                            .coins
                            .iter()
                            .map(|c| c.coin.utxo.clone())
                            .collect();
                        for bond in jm_utxos
                            .iter()
                            .filter(|u| u.is_fidelity_bond() && !existing_ids.contains(&u.utxo))
                        {
                            report.coins.push(ClassifiedCoin {
                                coin: CoinRef {
                                    utxo: bond.utxo.clone(),
                                    mixdepth: bond.mixdepth,
                                    value_sats: bond.value,
                                    address: bond.address.clone(),
                                    confirmations: bond.confirmations,
                                    frozen: bond.frozen,
                                    locktime: bond.locktime.clone(),
                                },
                                change: false,
                                index: 0,
                            });
                        }
                    }
                    Err(_) => {
                        self.preserve_previous_frozen(&mut report.coins);
                        pre_notes.push(
                            "JoinMarket coin list unavailable — previously frozen coins stay frozen".into(),
                        );
                    }
                }
            }
            _ => {
                self.preserve_previous_frozen(&mut report.coins);
            }
        }
        // surface hidden-pending coin notes for the UI.
        if let Ok(mut g) = self.hidden_coin_notes.lock() {
            *g = report
                .notes
                .iter()
                .filter(|n| n.contains("hidden as spent"))
                .cloned()
                .collect();
        }

        // The user pressed Lock wallet (or locked and opened something else)
        // while this startup sync was still running: do not leave the daemon
        // wallet unlocked behind the chooser, and do not apply results.
        if self.sync_superseded_by_lock(generation, &local_name) {
            if let Some((token, name)) = jm_session.as_ref() {
                self.remember_jm_session(token, name);
                if !self.gui_unlocked_is(&local_name) {
                    let _ = self.release_jm_wallet_session().await;
                }
            }
            return Err(GuiError::wallet_locked());
        }
        // Reconcile pending-unknown sends BEFORE caching coins, so a
        // proven not-broadcast release is reflected in this Sync's coin
        // set and a proven broadcast moves inputs to pending-spent.
        // Evidence: daemon UTXO ids captured above (None = unreadable,
        // never release), Neutrino history (None = read failed, never
        // release), completed sync, plus age/block safeguards in core.
        {
            let history = neutrino_client.transactions().await.ok();
            let tip = if synced_status.block_height > 0 {
                Some(synced_status.block_height)
            } else if synced_status.filter_height > 0 {
                Some(synced_status.filter_height)
            } else {
                None
            };
            let notes = self.reconcile_pending_unknown_after_sync(
                &local_name,
                daemon_utxo_ids.as_deref(),
                history.as_deref(),
                report.is_complete(),
                tip,
            );
            pre_notes.extend(notes);
        }
        self.apply_sync_result_for_wallet(&local_name, None, &wallet, &report)?;

        report.notes.splice(0..0, pre_notes);
        if let Some(view) = jm_view {
            report.jm_ready = true;
            // Keep filtered Neutrino coin totals. JM display can still include
            // conflicted mempool ghosts; never copy those amounts back.
            for (slot, jm_md) in report.balance.mixdepths.iter_mut().zip(view.mixdepths.iter())
            {
                if slot.receive_address.is_none() {
                    slot.receive_address = jm_md.receive_address.clone();
                }
            }
            report.notes.push(
                "jmwalletd unlocked — dashboard totals from filtered Neutrino coins (JM display amounts ignored)"
                    .into(),
            );
        }
        let jm_recovered = jm_session.is_some();
        if let Some((token, name)) = jm_session {
            self.with_unlocked(|u| {
                self.remember_jm_session(&token, &name);
                u.jm_token = Some(token);
                u.jm_walletname = Some(name);
                Ok(())
            })?;
        }

        // Initial recovery/rescan scan finished: remove the scan
        // override so it can never affect another (or an older)
        // wallet. Only when JoinMarket recovery actually ran and the
        // rescan slot is idle with no error; otherwise the pending
        // entry stays and the next Sync resumes it.
        if pending_scan.is_some() {
            let rescan_clean = match neutrino_client.rescan_status().await {
                Ok(st) => {
                    !st.in_progress
                        && st
                            .last_error
                            .as_deref()
                            .map(str::trim)
                            .map(|e| e.is_empty())
                            .unwrap_or(true)
                }
                Err(_) => false,
            };
            if jm_recovered && rescan_clean {
                clear_pending_scan(&self.wallet_dir);
                let restarted = {
                    let mut sync = self.sync.lock().await;
                    sync.apply_scan_start_height(None).await
                };
                match restarted {
                    Ok(true) => {
                        // Daemon restarted without the override;
                        // re-unlock this wallet to restore the session.
                        self.forget_jm_session();
                        let client = {
                            let sync = self.sync.lock().await;
                            sync.jm.client().ok()
                        };
                        let phrase = wallet.mnemonic.phrase_zeroizing();
                        let reunlocked = match &client {
                            Some(client) => {
                                jm_recover_and_display(
                                    client,
                                    &walletname,
                                    password,
                                    &phrase,
                                    &passphrase,
                                    false,
                                    wallet.network,
                                )
                                .await
                                .ok()
                            }
                            None => None,
                        };
                        match reunlocked {
                            Some((token, _view)) => {
                                let _ = self.with_unlocked(|u| {
                                    self.remember_jm_session(&token, &walletname);
                                    u.jm_token = Some(token.clone());
                                    u.jm_walletname = Some(walletname.clone());
                                    Ok(())
                                });
                            }
                            None => {
                                let _ = self.with_unlocked(|u| {
                                    u.jm_token = None;
                                    Ok(())
                                });
                                report.notes.push(
                                    "scan window override removed; JoinMarket session will be restored on the next Sync".into(),
                                );
                            }
                        }
                    }
                    Ok(false) => {}
                    Err(_) => {
                        report.notes.push(
                            "scan window override removed from the pending state; it will be dropped from the JoinMarket config on the next backend start".into(),
                        );
                    }
                }
                if let Some(height) = resolved_scan_height {
                    report.notes.push(format!(
                        "history scanned from block {height}; scan window override removed"
                    ));
                }
            } else {
                report.notes.push(
                    "recovery scan window is still pending — Sync again to finish it before relying on older history".into(),
                );
            }
        }
        Ok(report)
    }

    /// Scan further back: widen history coverage to an earlier
    /// birthday. Widen-only — a start height that would not scan
    /// earlier than the stored birthday / completed coverage is
    /// refused. Runs a full Sync with the override armed, then the
    /// override is cleared like a completed recovery.
    pub async fn rescan_older_history(
        &self,
        password: &str,
        choice: BirthdayChoice,
    ) -> Result<RescanOlderResult, GuiError> {
        check_password(password)?;
        let (local_name, network, previous_birthday) = self.with_unlocked(|u| {
            Ok((u.name.clone(), u.wallet.network, u.wallet.birthday_height))
        })?;
        choice.validate(network).map_err(GuiError::from)?;
        let client = self.neutrino_client().await.map_err(|_| {
            GuiError::new(
                GuiErrorKind::BackendUnavailable,
                "Sync the wallet first so the current block height is known, then scan further back.",
            )
        })?;
        let status = client.status().await.map_err(GuiError::from)?;
        let tip = if status.filter_height > 0 {
            status.filter_height
        } else {
            status.block_height
        };
        if tip == 0 {
            return Err(GuiError::new(
                GuiErrorKind::BackendUnavailable,
                "Neutrino has not reported a block height yet — wait for sync, then scan further back.",
            ));
        }
        let height = choice
            .resolve(network, tip, crate::scan_window::now_unix_seconds())
            .map_err(GuiError::from)?;
        let last_start = client
            .rescan_status()
            .await
            .map(|st| st.last_start_height)
            .unwrap_or(0);
        check_widen_only(height, previous_birthday, last_start).map_err(GuiError::from)?;
        if let Some(pending) = self.pending_scan_for(&local_name, network) {
            if let Some(pending_height) = pending.resolved_height {
                if height >= pending_height {
                    return Err(GuiError::invalid(format!(
                        "that start height ({height}) would not scan any further back — a scan from block {pending_height} is already pending. Pick an earlier time."
                    )));
                }
            }
        }
        let mut pending = PendingScan::new(
            &local_name,
            backend_network_name(network),
            PendingScanKind::RescanOlder,
            choice,
        );
        pending.resolved_height = Some(height);
        self.save_pending_scan_scoped(&pending)?;
        let report = self.sync_wallet(password).await?;
        Ok(RescanOlderResult {
            scan_start_height: height,
            previous_birthday_height: previous_birthday,
            report,
        })
    }

    /// fallback when the JM coin list is unavailable: coins frozen in
    /// the last-good cache stay frozen in the new report.
    fn preserve_previous_frozen(&self, coins: &mut [ClassifiedCoin]) {
        let previously_frozen: HashSet<String> = self
            .with_unlocked(|u| {
                Ok(u.coins
                    .iter()
                    .filter(|c| c.coin.frozen)
                    .map(|c| c.coin.utxo.clone())
                    .collect())
            })
            .unwrap_or_default();
        for c in coins.iter_mut() {
            if previously_frozen.contains(&c.coin.utxo) {
                c.coin.frozen = true;
            }
        }
    }

    /// Hidden-pending coin notes from the last sync (surfacing).
    pub fn hidden_coin_notes(&self) -> Vec<String> {
        self.hidden_coin_notes
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    /// Fingerprint the spendable/preview-relevant coin set so background tip
    /// catch-up refreshes only invalidate armed Mix/Send previews when coins
    /// actually change (added/removed/frozen/value/maturity bucket), not on a
    /// no-op rescan or a mature coin gaining +1 confirmation.
    fn coin_set_fingerprint(
        coins: &[ClassifiedCoin],
    ) -> Vec<(String, u32, u64, String, bool, bool, u8)> {
        let mut fp: Vec<_> = coins
            .iter()
            .map(|c| {
                let maturity = if c.coin.confirmations == 0 {
                    0u8
                } else if c.coin.confirmations < crate::mix::TAKER_UTXO_AGE_CONFIRMATIONS {
                    1u8
                } else {
                    2u8
                };
                (
                    c.coin.utxo.clone(),
                    c.coin.mixdepth,
                    c.coin.value_sats,
                    c.coin.address.clone(),
                    c.coin.frozen,
                    c.change,
                    maturity,
                )
            })
            .collect();
        fp.sort();
        fp
    }

    /// Adopt a finished scan: persist advanced indices (monotonic, no password),
    /// merge them into the live wallet, and cache the coins for the UI.
    pub fn apply_sync_result(
        &self,
        scanned: &UnlockedWallet,
        report: &SyncReport,
    ) -> Result<(), GuiError> {
        let expected = self.with_unlocked(|u| Ok(u.name.clone()))?;
        self.apply_sync_result_for_wallet(&expected, None, scanned, report)
    }

    /// adopt a scan only for the exact wallet (name, and lock
    /// generation when given) it was started for, rechecked *inside*
    /// `with_unlocked` so a lock/switch between scan and apply can never
    /// merge another wallet's coins/indices into the open wallet.
    pub fn apply_sync_result_for_wallet(
        &self,
        expected_name: &str,
        expected_generation: Option<u64>,
        scanned: &UnlockedWallet,
        report: &SyncReport,
    ) -> Result<(), GuiError> {
        let spent: HashSet<String> = self
            .pending_spent
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default();
        let pending_locked: HashSet<String> = self
            .pending_unknown_for(expected_name)
            .iter()
            .flat_map(|p| p.input_utxo_ids.iter().cloned())
            .collect();
        let mut coins_changed = true;
        self.with_unlocked(|u| {
            if u.name != expected_name
                || u.wallet.network != scanned.network
                || expected_generation
                    .is_some_and(|g| g != self.lock_generation.load(Ordering::SeqCst))
            {
                return Err(GuiError::wallet_locked());
            }
            if let (Some(a), Some(b)) = (u.wallet.fingerprint().ok(), scanned.fingerprint().ok()) {
                if a != b {
                    return Err(GuiError::wallet_locked());
                }
            }
            u.wallet.merge_indices_from(scanned);
            u.wallet.persist_indices(&u.path)?;
            // A coin this session broadcast can never re-enter the cache as
            // spendable, even if a stale scan still lists it .
            let next_coins: Vec<ClassifiedCoin> = report
                .coins
                .iter()
                .filter(|c| {
                    !spent.contains(&c.coin.utxo) && !pending_locked.contains(&c.coin.utxo)
                })
                .cloned()
                .collect();
            coins_changed =
                Self::coin_set_fingerprint(&u.coins) != Self::coin_set_fingerprint(&next_coins);
            u.coins = next_coins;
            u.synced = true;
            Ok(())
        })?;
        if coins_changed {
            self.coin_version.fetch_add(1, Ordering::SeqCst);
        }
        Ok(())
    }


    /// Passwordless Neutrino tip catch-up for an already-unlocked session.
    ///
    /// After Mix/Send, Neutrino can sit at a higher tip than last_scanned_tip
    /// because auto-sync-watched is off. Settings Sync (password) still does a
    /// full unlock+scan; this path only watches the open wallet window, catches
    /// the tip up, and refreshes cached coins so the home balance updates.
    pub async fn refresh_wallet_tip(&self) -> Result<SyncReport, GuiError> {
        // Operation/refresh gate, both directions: claim the refresh
        // flag FIRST (begin_operation refuses while it is set), then
        // check for an operation that reserved before the flag. Either
        // the operation wins and this refresh retries on the next poll,
        // or the refresh wins and operations wait — the coin cache can
        // never be overwritten by a stale refresh mid-operation.
        if self
            .refresh_in_progress
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return Err(GuiError::invalid(
                "A balance refresh is already in progress.",
            ));
        }
        struct RefreshGate<'a>(&'a AtomicBool);
        impl Drop for RefreshGate<'_> {
            fn drop(&mut self) {
                self.0.store(false, Ordering::SeqCst);
            }
        }
        let _refresh_gate = RefreshGate(&self.refresh_in_progress);
        if self.operation_active() {
            return Err(GuiError::invalid(
                "An operation is in progress — balance refresh will retry shortly.",
            ));
        }
        let (local_name, mut wallet) = self.with_unlocked(|u| {
            Ok((u.name.clone(), u.wallet.snapshot()))
        })?;
        let generation = self.lock_generation.load(Ordering::SeqCst);
        self.verify_daemon_network(wallet.network, "Sync").await?;
        self.require_tor_bootstrapped("Sync").await?;
        let client = self.neutrino_client().await?;
        let mut notes = Vec::new();
        let status = wait_for_neutrino_sync_for_network(&client, &mut notes, wallet.network)
            .await
            .map_err(GuiError::from)?;
        wait_for_idle_rescan_slot(&client, &mut notes)
            .await
            .map_err(GuiError::from)?;

        // On error the last-good cache is untouched (keep-last-good).
        let mut classified = catch_up_wallet_tip(&client, &mut wallet, &status, &mut notes)
            .await
            .map_err(GuiError::from)?;
        self.preserve_previous_frozen(&mut classified.coins);
        // surfacing: name coins hidden by pending spends.
        if let Ok(history) = client.transactions().await {
            let previous: Vec<ClassifiedCoin> =
                self.with_unlocked(|u| Ok(u.coins.clone())).unwrap_or_default();
            for hidden in hidden_spent_coins(&previous, &history)
                .into_iter()
                .filter(|h| !h.hiding_confirmed)
                .take(5)
            {
                notes.push(format!(
                    "coin {} hidden as spent by pending transaction {}; if that transaction never confirms, Sync again to recheck",
                    hidden.utxo, hidden.hiding_txid
                ));
            }
        }

        if self.sync_superseded_by_lock(generation, &local_name)
            || self.lock_generation.load(Ordering::SeqCst) != generation
            || !self.gui_unlocked_is(&local_name)
        {
            return Err(GuiError::wallet_locked());
        }
        // a Neutrino tip refresh must never wipe fidelity bond
        // UTXOs (P2WSH timelock addresses are outside the BIP-84 scan);
        // merge/preserve previously known bond coins.
        {
            let previous: Vec<ClassifiedCoin> =
                self.with_unlocked(|u| Ok(u.coins.clone())).unwrap_or_default();
            let present: HashSet<String> = classified
                .coins
                .iter()
                .map(|c| c.coin.utxo.clone())
                .collect();
            for bond in previous
                .into_iter()
                .filter(|c| c.coin.is_fidelity_bond() && !present.contains(&c.coin.utxo))
            {
                classified.coins.push(bond);
            }
        }
        // Tip refresh can prove a broadcast from history, but absence
        // here never releases locked coins: no daemon UTXO evidence is
        // gathered on this path and sync_complete stays false. Inputs
        // appearing in this Neutrino report alone prove nothing.
        {
            let history = client.transactions().await.ok();
            let rec_notes = self.reconcile_pending_unknown_after_sync(
                &local_name,
                None,
                history.as_deref(),
                false,
                None,
            );
            notes.extend(rec_notes);
        }
        // Recheck before applying coins: an operation that somehow
        // reserved after the refresh started wins, and this refresh's
        // coin set is discarded rather than applied over it.
        if self.operation_active() {
            return Err(GuiError::invalid(
                "An operation started during balance refresh — refresh discarded, will retry shortly.",
            ));
        }

        let coins: Vec<CoinRef> = classified.coins.iter().map(|c| c.coin.clone()).collect();
        let mut receive = Vec::with_capacity(wallet.mixdepth_count as usize);
        for i in 0..wallet.mixdepth_count {
            receive.push((Mixdepth(i), peek_receive_address(&wallet, Mixdepth(i))?));
        }
        let balance = balance_view_from_coins(&receive, &coins, &status, wallet.network);
        let reuse = find_reuse(&coins);

        let tor_ready = {
            let sync = self.sync.lock().await;
            sync.tor.socks_ready()
        };
        let jm_ready = self.with_unlocked(|u| Ok(u.jm_token.is_some()))?;

        let report = SyncReport {
            balance,
            tor_ready,
            neutrino_ready: true,
            jm_ready,
            neutrino_status: Some(status),
            notes,
            coins: classified.coins,
            reuse,
        };
        self.apply_sync_result_for_wallet(&local_name, Some(generation), &wallet, &report)?;
        Ok(report)
    }

    // ----- Mix (taker CoinJoin) ----------------------------------------------

    /// THE Mainnet Mix/Maker switch. In the Mainnet beta build this guard
    /// allows Mix and Maker on every wallet network, including Bitcoin
    /// mainnet alongside Signet. It stays the single switch so a later
    /// release can restrict networks again in one place — every Mix/Offer
    /// entry point calls it.
    ///
    /// Allowing Mainnet here does NOT relax network isolation: strict
    /// daemon-network verification (`verify_daemon_network`) is still
    /// enforced before Send/Mix/Offer/Sync, so a daemon configured for
    /// Signet can never serve a Mainnet wallet and vice versa. Preview-bound
    /// confirmation for Send, Mix, and Maker is unchanged.
    fn mix_network_guard(_network: Network) -> Result<(), GuiError> {
        Ok(())
    }

    /// Fail closed unless Tor allows traffic and Neutrino + jmwalletd are ready.
    fn mix_backend_guard(status: &BackendStatus) -> Result<(), GuiError> {
        if status.fail_closed || !status.network_allowed {
            return Err(GuiError::new(
                GuiErrorKind::TorRequired,
                status.summary.clone(),
            ));
        }
        if !status.neutrino.state.is_ready() {
            let detail = if status.neutrino.detail.is_empty() {
                "Neutrino light client is not ready".to_string()
            } else {
                status.neutrino.detail.clone()
            };
            return Err(GuiError::new(
                GuiErrorKind::BackendUnavailable,
                format!("Mix needs Neutrino ready — {detail}"),
            ));
        }
        if !status.jm.state.is_ready() {
            let detail = if status.jm.detail.is_empty() {
                "jmwalletd is not running".to_string()
            } else {
                status.jm.detail.clone()
            };
            return Err(GuiError::new(
                GuiErrorKind::BackendUnavailable,
                format!("Mix needs jmwalletd running — {detail}"),
            ));
        }
        Ok(())
    }

    /// Build the Mix selection: locktime is preserved by
    /// cloning the coin (a bond can never be stripped into eligibility),
    /// pending-unknown inputs are excluded/refused, and the receive vs
    /// change groups are pinned via `choose_mix_group`/`eligible_mix_coins`
    /// so the daemon never coin-selects across groups or into bonds.
    /// Returns (selection, network name, group disclosure).
    fn build_mix_selection(
        &self,
        mixdepth: u32,
        amount_sats: u64,
        counterparties: Option<u32>,
        utxo_ids: Option<&[String]>,
    ) -> Result<(MixSelection, String, Option<String>), GuiError> {
        let wallet_name = self.with_unlocked(|u| Ok(u.name.clone()))?;
        if let Some(ids) = utxo_ids {
            self.require_no_pending_unknown_ids(&wallet_name, ids)?;
        }
        let pending = self.pending_unknown_for(&wallet_name);
        self.with_unlocked(|u| {
            Self::mix_network_guard(u.wallet.network)?;
            let md = Mixdepth::new(mixdepth, u.wallet.mixdepth_count)
                .ok_or_else(|| crate::Error::MixdepthOutOfRange)?;
            let cps_raw = counterparties.unwrap_or(DEFAULT_COUNTERPARTIES);
            let cps = crate::mix::validate_counterparties(cps_raw, u.wallet.network)?;
            let policy = PinnedTakerPolicy::for_network(u.wallet.network);
            let usable: Vec<ClassifiedCoin> = exclude_pending_unknown(&u.coins, &pending)
                .into_iter()
                .cloned()
                .collect();
            let mut disclosure = None;
            let coins: Vec<CoinRef> = if let Some(ids) = utxo_ids {
                let mut seen = HashSet::new();
                let mut out = Vec::new();
                for id in ids {
                    if !seen.insert(id.as_str()) {
                        continue;
                    }
                    let Some(c) = usable.iter().find(|c| c.coin.utxo == *id) else {
                        return Err(GuiError::invalid(
                            "unknown coin id for Mix \u{2014} Sync and re-select",
                        ));
                    };
                    // Clone preserves locktime/frozen/confirmations exactly.
                    out.push(c.coin.clone());
                }
                out
            } else {
                // Groups: cleaner receive-chain first, change second.
                // Eligibility + coverage decide, never label alone.
                let receive_group: Vec<CoinRef> = usable
                    .iter()
                    .filter(|c| c.coin.mixdepth == mixdepth && !c.change)
                    .map(|c| c.coin.clone())
                    .collect();
                let change_group: Vec<CoinRef> = usable
                    .iter()
                    .filter(|c| c.coin.mixdepth == mixdepth && c.change)
                    .map(|c| c.coin.clone())
                    .collect();
                match choose_mix_group(
                    &[receive_group.clone(), change_group.clone()],
                    amount_sats,
                    cps,
                    None,
                    &policy,
                ) {
                    Some(choice) => {
                        disclosure = choice.disclosure.clone();
                        let group = if choice.group_index == 0 {
                            &receive_group
                        } else {
                            &change_group
                        };
                        let chosen: HashSet<&str> =
                            choice.coin_ids.iter().map(String::as_str).collect();
                        eligible_mix_coins(group, md)
                            .into_iter()
                            .filter(|c| chosen.contains(c.utxo.as_str()))
                            .collect()
                    }
                    None => Vec::new(),
                }
            };
            let mut selection = if coins.is_empty() {
                // No eligible pinned coins: daemon-selected placeholder.
                // Preview/start refuse via require_mix_amount_fits /
                // eligibility before any POST .
                let mut s = MixSelection::sweep_mixdepth(md, MixDestination::InternalNext);
                s.amount_sats = amount_sats;
                s
            } else {
                MixSelection {
                    coins,
                    amount_sats,
                    destination: MixDestination::InternalNext,
                    counterparties: cps,
                    txfee: None,
                }
            };
            selection.counterparties = cps;
            let net = network_name(u.wallet.network).to_string();
            Ok((selection, net, disclosure))
        })
    }

    /// When amount 0 would sweep more than the makers that still accept us can
    /// mix, switch to the largest fixed amount those makers can take.
    /// The leftover stays in the source pocket. Returns a note when it changes.
    async fn fit_sweep_to_available_makers(
        &self,
        mixdepth: u32,
        selection: &mut MixSelection,
        prefetched: Option<&crate::orderbook::OrderbookSnapshot>,
    ) -> Option<String> {
        if selection.amount_sats != 0 {
            return None;
        }
        let input_sats = self.mix_sweep_estimate_sats(mixdepth, selection).ok()?;
        if input_sats == 0 {
            return None;
        }
        let fetched_holder;
        let snap = if let Some(s) = prefetched {
            s
        } else {
            let client = self.orderbook_client().await.ok()?;
            let (_source, snap) = client.fetch_snapshot().await;
            fetched_holder = snap.ok()?;
            &fetched_holder
        };
        let (data_dir, network) = {
            let sync = self.sync.lock().await;
            (
                sync.jm
                    .config()
                    .data_dir
                    .clone()
                    .unwrap_or_else(jm_data_dir),
                sync.jm.config().network.clone(),
            )
        };
        let policy = crate::mix::PinnedTakerPolicy::for_network_name(&network);
        let ignored = load_ignored_maker_nicks(&data_dir);
        let partial = partial_amount_when_sweep_cannot_fill_with_policy(
            &snap.offers,
            &ignored,
            selection.counterparties,
            input_sats,
            &policy,
        )?;
        selection.amount_sats = partial;
        Some(format!(
            "Mixing the whole pocket cannot find enough makers that will accept it. Mixing {partial} sats instead; the rest stays in this pocket."
        ))
    }


    /// JoinMarket will not mix a coin until it has `taker_utxo_age`
    /// confirmations (default 5). Say that before Preview or Confirm, instead
    /// of letting the daemon fail afterwards with a technical message.
    fn refuse_mix_before_coin_age(
        &self,
        mixdepth: u32,
        selection: &MixSelection,
    ) -> Result<(), GuiError> {
        const MIN_CONFIRMATIONS: u32 = 5;
        let confirmations = self.with_unlocked(|u| {
            let pinned: Vec<u32> = selection
                .coins
                .iter()
                .filter(|c| !c.utxo.is_empty() && !c.frozen)
                .map(|c| c.confirmations)
                .collect();
            if !pinned.is_empty() {
                return Ok(pinned);
            }
            let in_md: Vec<_> = u
                .coins
                .iter()
                .filter(|c| {
                    c.coin.mixdepth == mixdepth && !c.coin.frozen && c.coin.confirmations > 0
                })
                .collect();
            let has_change = in_md.iter().any(|c| c.change);
            let has_receive = in_md.iter().any(|c| !c.change);
            let chosen: Vec<u32> = if has_change && has_receive {
                in_md
                    .iter()
                    .filter(|c| !c.change)
                    .map(|c| c.coin.confirmations)
                    .collect()
            } else {
                in_md.iter().map(|c| c.coin.confirmations).collect()
            };
            Ok(chosen)
        })?;
        if confirmations.is_empty() || confirmations.iter().any(|n| *n >= MIN_CONFIRMATIONS) {
            return Ok(());
        }
        let oldest = confirmations.iter().copied().max().unwrap_or(0);
        let oldest_label = if oldest == 1 {
            "1 confirmation".to_string()
        } else {
            format!("{oldest} confirmations")
        };
        Err(GuiError::invalid(format!(
            "Coins in this pocket need 5 confirmations before they can be mixed. The oldest has {oldest_label}. Wait for more confirmations, then try again."
        )))
    }

    fn set_mix_status(&self, phase: MixRunPhase, message: String) {
        let _ = self.with_unlocked(|u| {
            let run_id = u.mix_status.run_id.clone();
            u.mix_status = MixStatusView {
                error: if phase == MixRunPhase::Failed {
                    Some(message.clone())
                } else {
                    None
                },
                phase,
                run_id,
                txid: None,
                message,
            };
            Ok(())
        });
    }

    /// Confirm-panel preview: hygiene + fee disclosure, no address allocation, no daemon POST.
    pub async fn preview_mix(
        &self,
        mixdepth: u32,
        amount_sats: u64,
        counterparties: Option<u32>,
        utxo_ids: Option<Vec<String>>,
    ) -> Result<MixPreview, GuiError> {
        self.touch_activity();
        let utxo_ids = match utxo_ids {
            Some(ids) => Some(validate_utxo_ids(&ids)?),
            None => None,
        };
        // Locked / Mainnet first so the UI gets a clear, actionable error.
        let (mut selection, net, group_disclosure) =
            self.build_mix_selection(mixdepth, amount_sats, counterparties, utxo_ids.as_deref())?;
        let status = self.backend_status().await;
        Self::mix_backend_guard(&status)?;
        self.refuse_mix_before_coin_age(mixdepth, &selection)?;
        self.check_mix_amount(mixdepth, &selection)?;
        // Fetch the live orderbook snapshot ONCE and reuse it for both sweep
        // fitting and live orderbook attachment so Max never double-fetches over Tor.
        let prefetched_ob = match self.orderbook_client().await {
            Ok(client) => Some(client.fetch_snapshot().await),
            Err(_) => None,
        };
        let prefetched_snap = prefetched_ob
            .as_ref()
            .and_then(|(_, res)| res.as_ref().ok());
        // Sweep fitting happens only here, at preview . Confirm
        // executes this exact amount via the binding, never a re-fit.
        let partial_note = self
            .fit_sweep_to_available_makers(mixdepth, &mut selection, prefetched_snap)
            .await;
        let sweep_estimate = self.mix_sweep_estimate_sats(mixdepth, &selection).ok();
        let mut preview = self.with_unlocked(|u| {
            Ok(preview_mix_selection_with_estimate(
                &u.wallet,
                &selection,
                &net,
                sweep_estimate,
            )?)
        })?;
        if let Some(note) = partial_note {
            preview.notes.push(note);
        }
        // group disclosure + destination warning surface in
        // the confirm panel warnings (destination warning also added by
        // preview_mix_selection; de-duplicated here).
        if let Some(d) = &group_disclosure {
            if !preview.warnings.contains(d) {
                preview.warnings.push(d.clone());
            }
        }
        if let Some(dest) = preview.destination_mixdepth {
            if let Some(w) = destination_pocket_warning(mixdepth, dest) {
                if !preview.warnings.contains(&w) {
                    preview.warnings.push(w);
                }
            }
        }

        // Best-effort live book from localhost watcher / JM proxy. Fail closed to
        // an explicit unavailable summary — never invent offers. Usable-maker counts
        // use the same Neutrino + bondless-fee prefilters Confirm applies.
        let cps = preview.counterparties;
        let amt = preview.amount_sats;
        preview = self
            .attach_live_orderbook_with_snapshot(preview, amt, cps, sweep_estimate, prefetched_ob)
            .await;
        // repeat-maker warning against the previous round's nicks.
        if let Some(ob) = preview.orderbook.as_ref() {
            let mut current: Vec<String> = Vec::new();
            for offer in &ob.offers {
                if !current.contains(&offer.counterparty) {
                    current.push(offer.counterparty.clone());
                }
                if current.len() >= cps as usize {
                    break;
                }
            }
            let previous = self
                .previous_maker_nicks
                .lock()
                .map(|g| g.clone())
                .unwrap_or_default();
            if let Some(warning) = maker_overlap_warning(&previous, &current) {
                if !preview.warnings.contains(&warning) {
                    preview.warnings.push(warning);
                }
            }
        }
        // PoDLE preflight when a JM session exists; Start rechecks
        // after unlock regardless, before any CoinJoin POST.
        preview = self.attach_podele_if_session(preview, mixdepth, &selection).await?;
        // Bind confirmation to this exact preview: amount after fit,
        // counterparties, pinned coins, and the coin-cache version.
        let wallet_name = self.with_unlocked(|u| Ok(u.name.clone()))?;
        let mut coin_ids: Vec<String> = selection
            .coins
            .iter()
            .filter(|c| !c.utxo.is_empty())
            .map(|c| c.utxo.clone())
            .collect();
        coin_ids.sort();
        if let Ok(mut g) = self.previews.lock() {
            g.mix = Some(MixSnapshot {
                wallet_name,
                mixdepth,
                requested_amount_sats: amount_sats,
                amount_after_fit_sats: selection.amount_sats,
                counterparties: selection.counterparties,
                requested_utxo_ids: utxo_ids,
                coin_ids,
                sweep_estimate_sats: sweep_estimate,
                binding: preview.binding.clone(),
                coin_version: self.coin_version.load(Ordering::SeqCst),
                created: Instant::now(),
                fingerprint: Some(mix_preview_fingerprint(&preview)),
                group_disclosure,
            });
        }
        Ok(preview)
    }

    /// Attach PoDLE preflight from daemon UTXOs when a JM token exists.
    /// Exhausted tries refuse the preview; no session yet means the
    /// check is deferred to Start (after unlock, before POST) and the
    /// preview says so instead of implying tries were verified.
    async fn attach_podele_if_session(
        &self,
        preview: MixPreview,
        mixdepth: u32,
        selection: &MixSelection,
    ) -> Result<MixPreview, GuiError> {
        let (token, walletname) = self.with_unlocked(|u| {
            Ok((u.jm_token.clone(), u.jm_walletname.clone()))
        })?;
        let (Some(token), Some(walletname)) = (token, walletname) else {
            let mut preview = preview;
            preview.warnings.push(
                "Privacy-proof (PoDLE) tries will be checked when Mix starts, after JoinMarket unlock.".into(),
            );
            return Ok(preview);
        };
        let client = {
            let sync = self.sync.lock().await;
            match sync.jm.client() {
                Ok(c) => c,
                Err(_) => return Ok(preview),
            }
        };
        match client.list_utxos(&walletname, &token).await {
            Ok(utxos) => {
                let ids: Vec<String> = selection
                    .coins
                    .iter()
                    .filter(|c| !c.utxo.is_empty())
                    .map(|c| c.utxo.clone())
                    .collect();
                let preflight = crate::jm_client::podele_preflight(
                    &utxos,
                    mixdepth,
                    if ids.is_empty() { None } else { Some(&ids) },
                );
                attach_podele_preflight(preview, &preflight).map_err(GuiError::from)
            }
            Err(_) => {
                let mut preview = preview;
                preview.warnings.push(
                    "Privacy-proof (PoDLE) tries could not be checked at preview; they will be checked when Mix starts.".into(),
                );
                Ok(preview)
            }
        }
    }

    /// Mix amount sanity at preview/confirm: fixed amounts must not exceed
    /// the selected/pocket total and must not be dust.
    fn check_mix_amount(&self, mixdepth: u32, selection: &MixSelection) -> Result<(), GuiError> {
        let (network, wallet_name) =
            self.with_unlocked(|u| Ok((u.wallet.network, u.name.clone())))?;
        let pending = self.pending_unknown_for(&wallet_name);
        let available = self.with_unlocked(|u| {
            let usable: Vec<ClassifiedCoin> = exclude_pending_unknown(&u.coins, &pending)
                .into_iter()
                .cloned()
                .collect();
            let pinned: Vec<&CoinRef> = selection
                .coins
                .iter()
                .filter(|c| !c.utxo.is_empty())
                .collect();
            if pinned.is_empty() {
                // Daemon-selected path: eligible total only .
                let flat: Vec<CoinRef> = usable.iter().map(|c| c.coin.clone()).collect();
                Ok(mix_available_sats(&flat, Mixdepth(mixdepth)))
            } else {
                Ok(pinned
                    .iter()
                    .filter(|c| crate::mix::coin_is_mix_eligible(c))
                    .fold(0u64, |a, c| a.saturating_add(c.value_sats)))
            }
        })?;
        if selection.amount_sats == 0 {
            if available == 0 {
                return Err(GuiError::invalid(
                    "No eligible coins in this pocket to Mix \u{2014} coins must be confirmed (at least 5 confirmations), unfrozen and not timelocked. Sync and preview again.",
                ));
            }
            return Ok(());
        }
        if selection.amount_sats < crate::mix::MIN_MIX_AMOUNT_SATS {
            return Err(GuiError::invalid(
                "Mix amount is below the minimum \u{2014} choose a larger amount or sweep the pocket",
            ));
        }
        require_mix_amount_fits(
            selection.amount_sats,
            selection.counterparties,
            selection.txfee,
            available,
            &PinnedTakerPolicy::for_network(network),
        )
        .map_err(GuiError::from)
    }

    /// Sweep size for the fee preview. When Mix selected specific inputs,
    /// count only those coins so leftover change left out of the Mix is not
    /// included in the estimated size.
    fn mix_sweep_estimate_sats(
        &self,
        mixdepth: u32,
        selection: &MixSelection,
    ) -> Result<u64, GuiError> {
        if selection.coins.iter().any(|c| !c.utxo.is_empty()) {
            return Ok(selection
                .coins
                .iter()
                .filter(|c| crate::mix::coin_is_mix_eligible(c))
                .fold(0u64, |a, c| a.saturating_add(c.value_sats)));
        }
        self.mixdepth_available_sats(mixdepth)
    }

    /// Sum confirmed, unfrozen, non-fidelity-bond coins in one mixdepth for sweep size estimates.
    fn mixdepth_available_sats(&self, mixdepth: u32) -> Result<u64, GuiError> {
        let wallet_name = self.with_unlocked(|u| Ok(u.name.clone()))?;
        let pending = self.pending_unknown_for(&wallet_name);
        self.with_unlocked(|u| {
            let flat: Vec<CoinRef> = exclude_pending_unknown(&u.coins, &pending)
                .into_iter()
                .map(|c| c.coin.clone())
                .collect();
            Ok(mix_available_sats(&flat, Mixdepth(mixdepth)))
        })
    }

    async fn attach_live_orderbook(
        &self,
        preview: MixPreview,
        amount_sats: u64,
        counterparties: u32,
        sweep_estimate_sats: Option<u64>,
    ) -> MixPreview {
        self.attach_live_orderbook_with_snapshot(
            preview,
            amount_sats,
            counterparties,
            sweep_estimate_sats,
            None,
        )
        .await
    }

    async fn attach_live_orderbook_with_snapshot(
        &self,
        preview: MixPreview,
        amount_sats: u64,
        counterparties: u32,
        sweep_estimate_sats: Option<u64>,
        prefetched: Option<(OrderbookSource, crate::error::Result<crate::orderbook::OrderbookSnapshot>)>,
    ) -> MixPreview {
        let estimate = if amount_sats == 0 {
            sweep_estimate_sats
        } else {
            None
        };
        let (data_dir, network) = {
            let sync = self.sync.lock().await;
            (
                sync.jm
                    .config()
                    .data_dir
                    .clone()
                    .unwrap_or_else(jm_data_dir),
                sync.jm.config().network.clone(),
            )
        };
        let policy = crate::mix::PinnedTakerPolicy::for_network_name(&network);
        let ignored = load_ignored_maker_nicks(&data_dir);
        let fetched = match prefetched {
            Some(pair) => Ok(pair),
            None => match self.orderbook_client().await {
                Ok(client) => Ok(client.fetch_snapshot().await),
                Err(e) => Err(e),
            },
        };
        match fetched {
            Ok((source, result)) => {
                let summary = match result {
                    Ok(snap) => summarize_for_mix_with_policy(
                        Some(&snap),
                        source,
                        amount_sats,
                        counterparties,
                        estimate,
                        &ignored,
                        &policy,
                    ),
                    Err(_) => summarize_for_mix_with_policy(
                        None,
                        OrderbookSource::Unavailable,
                        amount_sats,
                        counterparties,
                        estimate,
                        &ignored,
                        &policy,
                    ),
                };
                attach_orderbook_summary(preview, summary)
            }
            Err(_) => attach_orderbook_summary(
                preview,
                summarize_for_mix_with_policy(
                    None,
                    OrderbookSource::Unavailable,
                    amount_sats,
                    counterparties,
                    estimate,
                    &ignored,
                    &policy,
                ),
            ),
        }
    }

    /// Shared loopback order-book client (watcher first, JM proxy fallback).
    async fn orderbook_client(&self) -> Result<OrderbookClient, GuiError> {
        let jm_url = {
            let sync = self.sync.lock().await;
            Some(sync.jm.config().base_url.clone())
        };
        OrderbookClient::new(OrderbookClientConfig {
            watcher_base_url: format!(
                "http://127.0.0.1:{}",
                crate::orderbook::DEFAULT_ORDERBOOK_WATCHER_PORT
            ),
            jm_proxy_base_url: jm_url,
            timeout: std::time::Duration::from_secs(5),
        })
        .map_err(GuiError::from)
    }

    /// Orderbook tab: live browse of the same localhost book Mix Preview uses.
    /// Requires an unlocked wallet (tab lives in unlocked chrome). When the
    /// watcher/proxy is down, returns an explicit unavailable view — never invents offers.
    pub async fn browse_orderbook(&self) -> Result<OrderbookBrowseView, GuiError> {
        // Ensure unlocked without needing coin state.
        self.with_unlocked(|_| Ok(()))?;
        // : never query a possibly-squatted watcher port when Tor is
        // not bootstrapped; return an explicit unavailable view instead.
        if self.require_tor_bootstrapped("order book").await.is_err() {
            return Ok(crate::orderbook::summarize_for_browse(
                None,
                crate::orderbook::OrderbookSource::Unavailable,
            ));
        }
        match self.orderbook_client().await {
            Ok(client) => Ok(fetch_orderbook_browse(&client).await),
            Err(_) => Ok(crate::orderbook::summarize_for_browse(
                None,
                crate::orderbook::OrderbookSource::Unavailable,
            )),
        }
    }

    /// Start a taker CoinJoin. Requires the wallet password for a fresh JM unlock
    /// for this call only — the password is not stored for auto-start.
    pub async fn start_mix(
        &self,
        password: &str,
        mixdepth: u32,
        amount_sats: u64,
        counterparties: Option<u32>,
        utxo_ids: Option<Vec<String>>,
    ) -> Result<MixStartResult, GuiError> {
        check_password(password)?;
        let utxo_ids = match utxo_ids {
            Some(ids) => Some(validate_utxo_ids(&ids)?),
            None => None,
        };
        let _op = self.begin_operation(OperationKind::Mix)?;
        let generation = self.lock_generation.load(Ordering::SeqCst);
        let (mut selection, net, _group_disclosure) =
            self.build_mix_selection(mixdepth, amount_sats, counterparties, utxo_ids.as_deref())?;
        // Confirm must match the preview snapshot exactly . The amount
        // after sweep-fitting comes from the snapshot; it is never re-fit
        // against a changed order book at confirm time.
        let snapshot = {
            let mut g = self.previews.lock().map_err(|_| internal())?;
            g.mix.take()
        };
        let wallet_name = self.with_unlocked(|u| Ok(u.name.clone()))?;
        let mut coin_ids: Vec<String> = selection
            .coins
            .iter()
            .filter(|c| !c.utxo.is_empty())
            .map(|c| c.utxo.clone())
            .collect();
        coin_ids.sort();
        let snapshot = match snapshot {
            Some(s)
                if s.wallet_name == wallet_name
                    && s.mixdepth == mixdepth
                    && s.requested_amount_sats == amount_sats
                    && s.counterparties == selection.counterparties
                    && s.requested_utxo_ids == utxo_ids
                    && s.coin_ids == coin_ids
                    && s.coin_version == self.coin_version.load(Ordering::SeqCst)
                    && s.created.elapsed() <= PREVIEW_TTL =>
            {
                s
            }
            _ => return Err(preview_required("Mix")),
        };
        selection.amount_sats = snapshot.amount_after_fit_sats;
        self.refuse_mix_before_coin_age(mixdepth, &selection)?;
        self.check_mix_amount(mixdepth, &selection)?;
        let status = self.backend_status().await;
        Self::mix_backend_guard(&status)?;
        let wallet_network = self.with_unlocked(|u| Ok(u.wallet.network))?;
        Self::mix_network_guard(wallet_network)?;
        self.verify_daemon_network(wallet_network, "Mix").await?;
        self.require_tor_bootstrapped("Mix").await?;
        self.enforce_scan_override_scope().await?;
        // duplicate-start gate: exactly one Starting transition.
        let mix_guard = self
            .mix_gate
            .try_begin()
            .map_err(|e| GuiError::invalid(e.to_string()))?;
        let partial_note = if snapshot.requested_amount_sats == 0
            && snapshot.amount_after_fit_sats != 0
        {
            Some(format!(
                "Mixing {} sats as previewed; the rest stays in this pocket.",
                snapshot.amount_after_fit_sats
            ))
        } else {
            None
        };

        let binding = match snapshot.binding.clone() {
            Some(b) => b,
            None => return Err(preview_required("Mix")),
        };
        let sweep_estimate = snapshot.sweep_estimate_sats;
        let mut preview = match self.with_unlocked(|u| {
            Self::mix_network_guard(u.wallet.network)?;
            // executed selection must match the previewed binding
            // exactly (amount after fit, coins, makers, destination).
            verify_mix_preview_binding(&binding, &u.wallet, &selection, &net)
                .map_err(|_| preview_required("Mix"))?;
            u.mix_status = MixStatusView {
                phase: MixRunPhase::Starting,
                run_id: None,
                txid: None,
                error: None,
                message: "Starting Mix (taker CoinJoin)…".into(),
            };
            Ok(preview_mix_selection_with_estimate(
                &u.wallet,
                &selection,
                &net,
                sweep_estimate,
            )?)
        }) {
            Ok(p) => p,
            Err(e) => {
                self.set_mix_status(MixRunPhase::Failed, e.message.clone());
                return Err(e);
            }
        };
        let preview_amt = preview.amount_sats;
        let preview_cps = preview.counterparties;
        preview = self
            .attach_live_orderbook(preview, preview_amt, preview_cps, sweep_estimate)
            .await;
        if let Some(note) = partial_note {
            preview.notes.push(note);
        }
        if let Some(d) = &snapshot.group_disclosure {
            if !preview.warnings.contains(d) {
                preview.warnings.push(d.clone());
            }
        }
        // second-confirm materiality: recompute the sweep receive
        // estimate fresh; any material change (amount incl. sweep
        // receive, makers, fees, pocket, coin count) re-arms the snapshot
        // with the refreshed preview and demands a second explicit
        // confirm instead of executing unseen terms.
        {
            let fresh_estimate = self.mix_sweep_estimate_sats(mixdepth, &selection).ok();
            let mut refreshed = preview.clone();
            if refreshed.sweep {
                refreshed.fees.sweep_estimate_sats = fresh_estimate;
            }
            let after = mix_preview_fingerprint(&refreshed);
            if let Some(before) = &snapshot.fingerprint {
                if mix_preview_materially_changed(before, &after) {
                    if let Ok(mut g) = self.previews.lock() {
                        let mut rearmed = snapshot.clone();
                        rearmed.fingerprint = Some(after);
                        rearmed.sweep_estimate_sats = fresh_estimate;
                        rearmed.binding = preview.binding.clone();
                        rearmed.created = Instant::now();
                        rearmed.coin_version = self.coin_version.load(Ordering::SeqCst);
                        g.mix = Some(rearmed);
                    }
                    self.set_mix_status(
                        MixRunPhase::Failed,
                        "Mix terms changed since preview \u{2014} review the refreshed preview and confirm again.".into(),
                    );
                    let mut e = preview_required("Mix");
                    e.message = "Mix terms changed materially since preview (amount, fees or sweep receive estimate). Review the refreshed preview and confirm again \u{2014} nothing was started.".into();
                    return Err(e);
                }
            }
        }
        // fail-closed orderbook gate (thin book everywhere; unavailable
        // book on mainnet). No Expert override is wired in the UI yet.
        if let Err(e) = require_orderbook_for_mix(
            preview.orderbook.as_ref(),
            wallet_network == Network::Bitcoin,
            false,
        ) {
            let err = GuiError::invalid(e.to_string());
            let _ = self.with_unlocked(|u| {
                u.mix_status = MixStatusView {
                    phase: MixRunPhase::Failed,
                    run_id: None,
                    txid: None,
                    error: Some(err.message.clone()),
                    message: err.message.clone(),
                };
                Ok(())
            });
            return Err(err);
        }

        let (wallet_path, walletname) = self.with_unlocked(|u| {
            Ok((
                u.path.clone(),
                u.jm_walletname.clone().unwrap_or_else(|| {
                    jm_walletname_for(&u.name).unwrap_or_else(|_| LEGACY_JM_WALLETNAME_FALLBACK.into())
                }),
            ))
        })?;

        // Re-unlock local wallet with the provided password (not stored).
        let passphrase = self.session_passphrase()?;
        let mut wallet = match UnlockedWallet::unlock_with_passphrase(
            &wallet_path,
            password,
            &passphrase,
        ) {
            Ok(w) => w,
            Err(e) => {
                let err = GuiError::from(e);
                self.set_mix_status(MixRunPhase::Failed, err.message.clone());
                return Err(err);
            }
        };
        Self::mix_network_guard(wallet.network)?;
        if wallet.network != wallet_network {
            self.set_mix_status(
                MixRunPhase::Failed,
                "wallet network changed since preview — preview again".into(),
            );
            return Err(GuiError::invalid(
                "wallet network changed since preview — preview again",
            ));
        }

        // Clone the loopback client and drop the sync lock before long
        // recover/unlock or coinjoin calls so Check status can still run.
        let client = {
            let sync = self.sync.lock().await;
            sync.jm.client().map_err(GuiError::from)?
        };
        // Ensure daemon answers before spending effort on auth.
        client.session().await.map_err(|_| {
            GuiError::new(
                GuiErrorKind::BackendUnavailable,
                "JoinMarket daemon is not responding. It may be busy scanning addresses; wait until Neutrino is idle, or restart the daemon.",
            )
        })?;

        let phrase = wallet.mnemonic.phrase_zeroizing();
        // Prefer unlock. Recover this wallet only if this name has not already
        // tried recover and no other recover may still be in flight.
        let allow_recover = self.begin_jm_recover(&walletname);
        let token = match self.jm_unlock_or_recover_session(
            &client,
            &walletname,
            password,
            &phrase,
            &passphrase,
            allow_recover,
        )
        .await
        {
            Ok(token) => {
                self.finish_jm_recover(allow_recover, false, true);
                token
            }
            Err(e) => {
                let timed_out = jm_recover_timed_out(&e.message);
                self.finish_jm_recover(allow_recover, timed_out, false);
                self.set_mix_status(MixRunPhase::Failed, e.message.clone());
                return Err(e);
            }
        };

        // PoDLE recheck after unlock, before commitment/POST: exhausted
        // tries refuse here; a fresh preview is required after any auth
        // failure because tries may have been consumed.
        match client.list_utxos(&walletname, &token).await {
            Ok(utxos) => {
                let ids: Vec<String> = selection
                    .coins
                    .iter()
                    .filter(|c| !c.utxo.is_empty())
                    .map(|c| c.utxo.clone())
                    .collect();
                let preflight = crate::jm_client::podele_preflight(
                    &utxos,
                    mixdepth,
                    if ids.is_empty() { None } else { Some(&ids) },
                );
                // fresh daemon UTXOs must still match the
                // previewed selection exactly before any POST.
                if let Err(e) = verify_daemon_utxos_for_mix(
                    &coins_from_jm_utxos(&utxos),
                    &selection,
                    wallet_network,
                ) {
                    let err = GuiError::from(e);
                    self.set_mix_status(MixRunPhase::Failed, err.message.clone());
                    return Err(err);
                }
                if let Err(e) = self.require_no_pending_unknown_ids(&wallet_name, &ids) {
                    self.set_mix_status(MixRunPhase::Failed, e.message.clone());
                    return Err(e);
                }
                match attach_podele_preflight(preview, &preflight) {
                    Ok(p) => preview = p,
                    Err(e) => {
                        let err = GuiError::from(e);
                        self.set_mix_status(MixRunPhase::Failed, err.message.clone());
                        return Err(err);
                    }
                }
            }
            Err(_) => {
                let err = GuiError::new(
                    GuiErrorKind::BackendUnavailable,
                    "Could not check privacy-proof (PoDLE) tries; refusing to Mix until JoinMarket coin list responds. Preview again before retrying.",
                );
                self.set_mix_status(MixRunPhase::Failed, err.message.clone());
                return Err(err);
            }
        }

        let data_dir = {
            let sync = self.sync.lock().await;
            sync.jm
                .config()
                .data_dir
                .clone()
                .unwrap_or_else(jm_data_dir)
        };
        if let Err(e) = ensure_commitment_history_for_mix(&data_dir, &walletname) {
            let err = commitment_history_error(e);
            self.set_mix_status(MixRunPhase::Failed, err.message.clone());
            return Err(err);
        }

        // bound prepare: only the previewed selection can execute.
        let prepared = match prepare_mix_bound(&mut wallet, &walletname, &selection, &binding, &net)
        {
            Ok(p) => p,
            Err(e) => {
                let err = GuiError::from(e);
                self.set_mix_status(MixRunPhase::Failed, err.message.clone());
                return Err(err);
            }
        };
        // Refuse to start a CoinJoin if the wallet was locked while awaiting
        // daemon unlock / orderbook / PoDLE checks.
        if self.lock_generation.load(Ordering::SeqCst) != generation
            || !self.gui_unlocked_is(&wallet_name)
        {
            self.remember_jm_session(&token, &walletname);
            return Err(GuiError::wallet_locked());
        }

        // Persist destination index advance before the daemon call.
        wallet.persist_indices(&wallet_path)?;

        let flow = MixFlow::new(client, token.clone());
        // reconciling start: a lost POST response is reconciled against
        // daemon status, never blindly retried into a second CoinJoin.
        let started = match flow
            .start_reconciling(&prepared, 10, Duration::from_secs(2))
            .await
        {
            Ok(s) => {
                mix_guard.confirm_running(&s.run_id);
                s
            }
            Err(e) => {
                let err = GuiError::from(e);
                if err.message.contains("outcome is unknown") {
                    mix_guard.confirm_unknown();
                    self.set_mix_status(MixRunPhase::Unknown, err.message.clone());
                } else {
                    self.set_mix_status(MixRunPhase::Failed, err.message.clone());
                }
                return Err(err);
            }
        };
        // remember this round's maker nicks for overlap warnings.
        if let Some(ob) = preview.orderbook.as_ref() {
            let mut nicks: Vec<String> = Vec::new();
            for offer in &ob.offers {
                if !nicks.contains(&offer.counterparty) {
                    nicks.push(offer.counterparty.clone());
                }
                if nicks.len() >= preview.counterparties as usize {
                    break;
                }
            }
            if let Ok(mut g) = self.previous_maker_nicks.lock() {
                *g = nicks;
            }
        }

        let status_view = MixStatusView {
            phase: MixRunPhase::Running,
            run_id: Some(started.run_id.clone()),
            txid: None,
            error: None,
            message: format!(
                "Mix started (run {}). Maker fees will be paid to JoinMarket counterparties; this wallet charges 0.",
                started.run_id
            ),
        };

        // The CoinJoin has started: report that truthfully even if the user
        // locked mid-start. Record the token for later release either way.
        self.remember_jm_session(&token, &walletname);
        let locked_during = self.lock_generation.load(Ordering::SeqCst) != generation
            || !self.gui_unlocked_is(&wallet_name);
        let mut status_view = status_view;
        if locked_during {
            status_view.message = format!(
                "Mix started (run {}) while the wallet was locked. Unlock to follow it; the JoinMarket session will be released on lock.",
                started.run_id
            );
            self.set_lock_warning(status_view.message.clone());
        } else {
            let _ = self.with_unlocked(|u| {
                u.wallet.merge_indices_from(&wallet);
                u.jm_token = Some(token.clone());
                u.jm_walletname = Some(walletname.clone());
                u.mix_status = status_view.clone();
                Ok(())
            });
        }
        self.drain_pending_jm_release().await;

        Ok(MixStartResult {
            run_id: started.run_id,
            status: status_view,
            preview,
        })
    }

    /// Poll taker status for the last Mix run (simple result / error — no progress UI).
    pub async fn mix_status(&self) -> Result<MixStatusView, GuiError> {
    // polling an active Mix is backend activity.
        if self.auto_lock_deferred_by_activity() {
            self.touch_activity();
        }
        let (token, walletname, run_id, cached) = self.with_unlocked(|u| {
            Ok((
                u.jm_token.clone(),
                u.jm_walletname.clone(),
                u.mix_status.run_id.clone(),
                u.mix_status.clone(),
            ))
        })?;
        let Some(token) = token else {
            return Ok(cached);
        };
        let Some(walletname) = walletname else {
            return Ok(cached);
        };
        let sync = self.sync.lock().await;
        let client = match sync.jm.client() {
            Ok(c) => c,
            Err(_) => return Ok(cached),
        };
        let session_idle = client
            .session()
            .await
            .map(|s| !s.coinjoin_in_process)
            .unwrap_or(false);
        let flow = MixFlow::new(client, token);
        // only this run's status counts; another run's result/txid is
        // never adopted.
        let st = match &run_id {
            Some(expected) => match flow.status_for_run(&walletname, expected).await {
                Ok(Some(s)) => s,
                Ok(None) => {
                    drop(sync);
                    let mut view = cached;
                    if view.phase == MixRunPhase::Unknown {
                        view.message =
                            "Mix start outcome is still unknown — check status again; do not retry Mix yet.".into();
                    }
                    return Ok(view);
                }
                Err(_) => {
                    drop(sync);
                    let mut view = cached;
                    view.message = "Could not read Mix status — check backend status".into();
                    return Ok(view);
                }
            },
            None => match flow.status(&walletname).await {
                Ok(s) => s,
                Err(_) => {
                    drop(sync);
                    let mut view = cached;
                    view.message = "Could not read Mix status — check backend status".into();
                    return Ok(view);
                }
            },
        };
        drop(sync);

        // gate reconciliation: classify the daemon status, and
        // only a confirmed-idle daemon (not running + no CoinJoin in
        // session) clears Unknown/Stopping/Running to Idle.
        let gate_phase = self.mix_gate.note_daemon_status(st.running, st.status.as_deref());
        let confirmed_idle = !st.running && session_idle;
        let gate_phase = if confirmed_idle
            && matches!(
                gate_phase,
                MixGatePhase::Unknown | MixGatePhase::Stopping | MixGatePhase::Running
            ) {
            self.mix_gate.reconcile_confirmed_idle(true)
        } else {
            gate_phase
        };
        let phase = match crate::mix::classify_taker_status(st.running, st.status.as_deref()) {
            crate::mix::TakerStatusClass::Complete => MixRunPhase::Complete,
            crate::mix::TakerStatusClass::Failed => MixRunPhase::Failed,
            crate::mix::TakerStatusClass::Cancelled => MixRunPhase::Cancelled,
            crate::mix::TakerStatusClass::Running => MixRunPhase::Running,
            crate::mix::TakerStatusClass::Idle => {
                if st.txid.is_some() {
                    MixRunPhase::Complete
                } else if confirmed_idle || run_id.is_none() {
                    MixRunPhase::Idle
                } else {
                    MixRunPhase::Unknown
                }
            }
            crate::mix::TakerStatusClass::UnknownTerminal => {
                if gate_phase == MixGatePhase::Idle && confirmed_idle {
                    // Outcome string unknown but daemon confirmed idle:
                    // gate is clear; surface Unknown once, never wedge.
                    MixRunPhase::Unknown
                } else {
                    MixRunPhase::Unknown
                }
            }
        };
        let message = match phase {
            MixRunPhase::Complete => "Mix complete — updating balances from the chain.".into(),
            MixRunPhase::Failed => st
                .error
                .clone()
                .unwrap_or_else(|| "Mix failed".into()),
            MixRunPhase::Cancelled => "Mix cancelled.".into(),
            MixRunPhase::Running | MixRunPhase::Starting => {
                "Mix running — check status again shortly.".into()
            }
            MixRunPhase::Stopping => "Stopping Mix — waiting for the daemon to confirm.".into(),
            MixRunPhase::Unknown => {
                "Mix outcome unknown — check status again; do not retry yet.".into()
            }
            MixRunPhase::Idle => MixStatusView::idle().message,
        };
        if phase == MixRunPhase::Running {
            if let Some(id) = st.run_id.as_deref().or(run_id.as_deref()) {
                self.mix_gate.mark_running(id);
            }
        }
        let view = MixStatusView {
            phase,
            run_id: st.run_id.or(run_id),
            txid: st.txid,
            // daemon error text scrubbed before display.
            error: st
                .error
                .as_deref()
                .map(crate::logutil::scrub_daemon_error_text),
            message: crate::logutil::scrub_daemon_error_text(&message),
        };
        if let Some(ref txid) = view.txid {
            if crate::addresses::is_valid_txid(txid) {
                if let Ok(wname) = self.with_unlocked(|u| Ok(u.name.clone())) {
                    self.record_pending_activity(
                        &wname,
                        crate::activity::LocalPendingActivity {
                            txid: txid.clone(),
                            direction: "mix".into(),
                            amount_sats: 0,
                            fee_sats: None,
                            source_mixdepth: None,
                            dest_mixdepth: None,
                            destination: None,
                            timestamp: now_unix_secs(),
                            label: Some("CoinJoin Mix".into()),
                        },
                    );
                }
            }
        }
        let _ = self.with_unlocked(|u| {
            u.mix_status = view.clone();
            Ok(())
        });
        Ok(view)
    }

    /// Abort an in-progress taker CoinJoin when possible. A stop
    /// acknowledgement alone is not "cancelled": poll until the daemon
    /// confirms the run ended, else report Unknown .
    pub async fn stop_mix(&self) -> Result<MixStatusView, GuiError> {
        self.touch_activity();
        let (token, walletname, run_id, cached) = self.with_unlocked(|u| {
            Ok((
                u.jm_token.clone(),
                u.jm_walletname.clone(),
                u.mix_status.run_id.clone(),
                u.mix_status.clone(),
            ))
        })?;
        // idle/terminal Stop is a no-op; Stop while Starting is
        // refused (the start POST outcome must land first). Validate
        // before mutating any state.
        if matches!(
            cached.phase,
            MixRunPhase::Idle
                | MixRunPhase::Complete
                | MixRunPhase::Failed
                | MixRunPhase::Cancelled
        ) && !matches!(
            self.mix_gate.phase(),
            MixGatePhase::Starting
                | MixGatePhase::Running
                | MixGatePhase::Stopping
                | MixGatePhase::Unknown
        ) {
            return Ok(cached);
        }
        if cached.phase == MixRunPhase::Starting
            || self.mix_gate.phase() == MixGatePhase::Starting
        {
            return Err(GuiError::invalid(
                "Mix is still starting \u{2014} wait for it to start or fail before stopping it.",
            ));
        }
        let token = token.ok_or_else(|| {
            GuiError::new(
                GuiErrorKind::BackendUnavailable,
                "no JoinMarket session \u{2014} Sync or start Mix first",
            )
        })?;
        let walletname = walletname.ok_or_else(|| {
            GuiError::invalid("JoinMarket wallet name missing \u{2014} Sync first")
        })?;
        self.mix_gate.mark_stopping();
        self.set_mix_status(
            MixRunPhase::Stopping,
            "Stopping Mix — waiting for the daemon to confirm.".into(),
        );
        let client = {
            let sync = self.sync.lock().await;
            sync.jm.client().map_err(GuiError::from)?
        };
        let flow = MixFlow::new(client, token);
        let view = match &run_id {
            Some(id) => match flow
                .stop_and_confirm(&walletname, id, 15, Duration::from_secs(2))
                .await
            {
                Ok(st) => {
                    let phase = match st.status.as_deref() {
                        Some("complete") => MixRunPhase::Complete,
                        Some("failed") => MixRunPhase::Failed,
                        _ => MixRunPhase::Cancelled,
                    };
                    match phase {
                        MixRunPhase::Complete => self.mix_gate.mark_complete(),
                        MixRunPhase::Failed => self.mix_gate.mark_failed(),
                        _ => self.mix_gate.mark_cancelled(),
                    }
                    MixStatusView {
                        phase,
                        run_id: Some(id.clone()),
                        txid: st.txid,
                        error: st.error,
                        message: "Mix stopped — the daemon confirmed it is no longer running."
                            .into(),
                    }
                }
                Err(e) => {
                    self.mix_gate.mark_unknown();
                    MixStatusView {
                        phase: MixRunPhase::Unknown,
                        run_id: Some(id.clone()),
                        txid: None,
                        error: Some(crate::logutil::scrub_daemon_error_text(&e.to_string())),
                        message: "Stop requested but not confirmed — the CoinJoin may still finish. Do not spend or re-mix these coins until status confirms it ended.".into(),
                    }
                }
            },
            None => match flow.stop(&walletname).await {
                Ok(()) => {
                    self.mix_gate.mark_cancelled();
                    MixStatusView {
                        phase: MixRunPhase::Cancelled,
                        run_id: None,
                        txid: None,
                        error: None,
                        message: "Mix stop requested.".into(),
                    }
                }
                Err(e) => {
                    self.mix_gate.mark_unknown();
                    MixStatusView {
                        phase: MixRunPhase::Unknown,
                        run_id: None,
                        txid: None,
                        error: Some(crate::logutil::scrub_daemon_error_text(&e.to_string())),
                        message: "Stop outcome unknown — check Mix status before retrying.".into(),
                    }
                }
            },
        };
        self.with_unlocked(|u| {
            u.mix_status = view.clone();
            Ok(())
        })?;
        Ok(view)
    }


    // ----- Send (direct payment) ---------------------------------------------

    /// Confirm-panel Send preview: hygiene + destination checks, no broadcast.
    ///
    /// Follows the unlocked wallet's network (including Mainnet when that is the
    /// wallet network). Does **not** apply [`Self::mix_network_guard`].
    pub async fn preview_send(
        &self,
        destination: &str,
        amount_sats: u64,
        mixdepth: u32,
        utxo_ids: Option<Vec<String>>,
        mode: Option<&str>,
    ) -> Result<SendPreview, GuiError> {
        self.preview_send_with_fee(destination, amount_sats, mixdepth, utxo_ids, mode, None)
            .await
    }

    /// Like [`Self::preview_send`], with an optional network fee
    /// choice (Economy/Normal/Fast/Custom) bound into the preview:
    /// changing the fee after preview invalidates the snapshot.
    #[allow(clippy::too_many_arguments)]
    pub async fn preview_send_with_fee(
        &self,
        destination: &str,
        amount_sats: u64,
        mixdepth: u32,
        utxo_ids: Option<Vec<String>>,
        mode: Option<&str>,
        fee_choice: Option<SendFeeChoice>,
    ) -> Result<SendPreview, GuiError> {
        self.touch_activity();
        let destination = validate_destination(destination)?.to_string();
        let utxo_ids = match utxo_ids {
            Some(ids) if !ids.is_empty() => Some(validate_utxo_ids(&ids)?),
            _ => None,
        };
        let mode_str = mode.unwrap_or("easy").trim().to_ascii_lowercase();
        let mode = SpendUiMode::parse(&mode_str);
        // Hygiene-only preview (like check_spend). Broadcast still needs backends
        // via start_send. No Mix Mainnet guard — wallet network is used as-is.
        // Amount 0 means sweep only because this preview says so explicitly
        // (`preview.sweep`); confirm is bound to this snapshot server-side,
        // so a form edit or parse failure after preview cannot become a
        // different payment ().
        // explicit sweep: amount 0 reaches here only via the UI Max
        // control; it is passed as an explicit sweep flag, never as an
        // ambiguous zero amount.
        let explicit_sweep = amount_sats == 0;
        // pending-unknown inputs can never enter a new preview.
        {
            let wallet_name = self.with_unlocked(|u| Ok(u.name.clone()))?;
            if let Some(ids) = &utxo_ids {
                self.require_no_pending_unknown_ids(&wallet_name, ids)?;
            }
        }
        let (preview, wallet_name, resolved_utxo_ids) = self.with_unlocked(|u| {
            let usable = self.coins_excluding_pending_unknown(&u.name, &u.coins);
            let preview = preview_send_selection_explicit_with_fee(
                &u.wallet,
                &usable,
                &destination,
                if explicit_sweep { None } else { Some(amount_sats) },
                explicit_sweep,
                mixdepth,
                utxo_ids.as_deref(),
                mode,
                fee_choice.as_ref(),
            )?;
            let resolved = if !preview.selected_utxo_ids.is_empty() {
                preview.selected_utxo_ids.clone()
            } else {
                match &utxo_ids {
                    Some(ids) => ids.clone(),
                    None => crate::send::auto_send_utxo_ids(
                        &usable,
                        preview.mixdepth,
                        preview.amount_sats,
                    )
                    .unwrap_or_default(),
                }
            };
            Ok((preview, u.name.clone(), resolved))
        })?;
        if let Ok(mut g) = self.previews.lock() {
            g.send = Some(SendSnapshot {
                wallet_name,
                destination: preview.destination.clone(),
                amount_sats,
                mixdepth,
                requested_utxo_ids: utxo_ids,
                resolved_utxo_ids,
                mode: mode_str,
                selected_total_sats: preview.selected_total_sats,
                selected_utxo_count: preview.selected_utxo_count,
                requires_privacy_ack: preview.requires_privacy_ack,
                sweep: preview.sweep,
                preview_binding: preview.preview_binding.clone(),
                fee_choice,
                coin_version: self.coin_version.load(Ordering::SeqCst),
                created: Instant::now(),
                allow_same_pocket_refresh: false,
            });
        }
        // Always return the structured preview; UI disables Confirm when
        // check.allowed is false. Callers that want a hard error can inspect blocks.
        Ok(preview)
    }

    /// Preview a one-click "Refresh coins" same-pocket sweep for `mixdepth`.
    ///
    /// Sweeps confirmed spendable coins in `mixdepth` to a fresh receive address
    /// in the same pocket so they receive fresh PoDLE mix attempts after 5
    /// confirmations. Normal sends still block same-pocket destinations.
    pub async fn preview_refresh_coins(
        &self,
        mixdepth: u32,
        fee_choice: Option<SendFeeChoice>,
    ) -> Result<SendPreview, GuiError> {
        self.touch_activity();
        let (preview, wallet_name, resolved_utxo_ids) = self.with_unlocked(|u| {
            let usable = self.coins_excluding_pending_unknown(&u.name, &u.coins);
            let addr_info = crate::gui_api::current_receive_address(&u.wallet, mixdepth, &u.coins)?;
            let preview = crate::send::preview_refresh_coins_selection(
                &u.wallet,
                &usable,
                &addr_info.address,
                mixdepth,
                fee_choice.as_ref(),
            )?;
            let resolved = preview.selected_utxo_ids.clone();
            Ok((preview, u.name.clone(), resolved))
        })?;
        if let Ok(mut g) = self.previews.lock() {
            g.send = Some(SendSnapshot {
                wallet_name,
                destination: preview.destination.clone(),
                amount_sats: 0,
                mixdepth,
                requested_utxo_ids: Some(resolved_utxo_ids.clone()),
                resolved_utxo_ids,
                mode: "expert".into(),
                selected_total_sats: preview.selected_total_sats,
                selected_utxo_count: preview.selected_utxo_count,
                requires_privacy_ack: preview.requires_privacy_ack,
                sweep: true,
                preview_binding: preview.preview_binding.clone(),
                fee_choice,
                coin_version: self.coin_version.load(Ordering::SeqCst),
                created: Instant::now(),
                allow_same_pocket_refresh: true,
            });
        }
        Ok(preview)
    }

    /// Confirm and broadcast a previously previewed "Refresh coins" sweep.
    pub async fn start_refresh_coins(
        &self,
        password: &str,
        mixdepth: u32,
        fee_choice: Option<SendFeeChoice>,
    ) -> Result<SendBroadcastResult, GuiError> {
        let (destination, utxo_ids) = {
            let g = self.previews.lock().map_err(|_| internal())?;
            match &g.send {
                Some(s) if s.allow_same_pocket_refresh && s.mixdepth == mixdepth => {
                    (s.destination.clone(), s.requested_utxo_ids.clone())
                }
                _ => return Err(preview_required("coin refresh")),
            }
        };
        self.start_send_inner(
            password,
            &destination,
            0,
            mixdepth,
            utxo_ids,
            Some("expert"),
            true,
            fee_choice,
            true,
        )
        .await
    }

    /// Broadcast a direct payment via JoinMarket `taker/direct-send`.
    ///
    /// Password unlocks JoinMarket for this call only. Hygiene blocks always
    /// refuse. Expert mode with privacy warnings requires `privacy_ack == true`.
    /// Does **not** apply the Mix Mainnet guard — uses the wallet network as-is.
    pub async fn start_send(
        &self,
        password: &str,
        destination: &str,
        amount_sats: u64,
        mixdepth: u32,
        utxo_ids: Option<Vec<String>>,
        mode: Option<&str>,
        privacy_ack: bool,
    ) -> Result<SendBroadcastResult, GuiError> {
        self.start_send_with_fee(
            password,
            destination,
            amount_sats,
            mixdepth,
            utxo_ids,
            mode,
            privacy_ack,
            None,
        )
        .await
    }

    /// Like [`Self::start_send`], with the fee choice that was bound
    /// into the preview. A different fee than previewed is refused
    /// with `preview_required`, exactly like an amount edit.
    #[allow(clippy::too_many_arguments)]
    pub async fn start_send_with_fee(
        &self,
        password: &str,
        destination: &str,
        amount_sats: u64,
        mixdepth: u32,
        utxo_ids: Option<Vec<String>>,
        mode: Option<&str>,
        privacy_ack: bool,
        fee_choice: Option<SendFeeChoice>,
    ) -> Result<SendBroadcastResult, GuiError> {
        self.start_send_inner(
            password,
            destination,
            amount_sats,
            mixdepth,
            utxo_ids,
            mode,
            privacy_ack,
            fee_choice,
            false,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn start_send_inner(
        &self,
        password: &str,
        destination: &str,
        amount_sats: u64,
        mixdepth: u32,
        utxo_ids: Option<Vec<String>>,
        mode: Option<&str>,
        privacy_ack: bool,
        fee_choice: Option<SendFeeChoice>,
        allow_same_pocket_refresh: bool,
    ) -> Result<SendBroadcastResult, GuiError> {
        check_password(password)?;
        let destination = validate_destination(destination)?.to_string();
        let utxo_ids = match utxo_ids {
            Some(ids) if !ids.is_empty() => Some(validate_utxo_ids(&ids)?),
            _ => None,
        };
        let mode_str = mode.unwrap_or("easy").trim().to_ascii_lowercase();
        let mode = SpendUiMode::parse(&mode_str);
        let _op = self.begin_operation(OperationKind::Send)?;
        let generation = self.lock_generation.load(Ordering::SeqCst);
        // Confirm must match the preview snapshot exactly: same
        // destination, amount, pocket, coins, and mode, on the same coin
        // cache. Anything else demands a fresh preview.
        let snapshot = {
            let g = self.previews.lock().map_err(|_| internal())?;
            g.send.clone()
        };
        let (wallet_name, wallet_network) =
            self.with_unlocked(|u| Ok((u.name.clone(), u.wallet.network)))?;
        let snapshot = match snapshot {
            Some(s)
                if s.wallet_name == wallet_name
                    && s.destination == destination
                    && s.amount_sats == amount_sats
                    && s.mixdepth == mixdepth
                    && s.requested_utxo_ids == utxo_ids
                    && s.mode == mode_str
                    && s.fee_choice == fee_choice
                    && s.allow_same_pocket_refresh == allow_same_pocket_refresh
                    && s.coin_version == self.coin_version.load(Ordering::SeqCst)
                    && s.created.elapsed() <= PREVIEW_TTL =>
            {
                s
            }
            _ => return Err(preview_required("payment")),
        };
        let status = self.backend_status().await;
        Self::mix_backend_guard(&status)?;
        // Strict daemon-network verification before Send . Send itself
        // follows the wallet network (no Mix Mainnet guard).
        self.verify_daemon_network(wallet_network, "Send").await?;
        self.require_tor_bootstrapped("Send").await?;
        self.enforce_scan_override_scope().await?;

        if let Some(ids) = &utxo_ids {
            self.require_no_pending_unknown_ids(&wallet_name, ids)?;
        }
        self.require_no_pending_unknown_ids(&wallet_name, &snapshot.resolved_utxo_ids)?;
        let preview = self.with_unlocked(|u| {
            let usable = self.coins_excluding_pending_unknown(&u.name, &u.coins);
            let explicit_sweep = amount_sats == 0;
            let preview = if allow_same_pocket_refresh {
                crate::send::preview_refresh_coins_selection(
                    &u.wallet,
                    &usable,
                    &destination,
                    mixdepth,
                    fee_choice.as_ref(),
                )?
            } else {
                preview_send_selection_explicit_with_fee(
                    &u.wallet,
                    &usable,
                    &destination,
                    if explicit_sweep { None } else { Some(amount_sats) },
                    explicit_sweep,
                    mixdepth,
                    utxo_ids.as_deref(),
                    mode,
                    fee_choice.as_ref(),
                )?
            };
            if !preview.fee_matches(fee_choice.as_ref()) {
                return Err(preview_required("payment"));
            }
            // confirm binding + revalidation against current coins.
            preview
                .require_matches_confirm(
                    &destination,
                    amount_sats,
                    explicit_sweep,
                    mixdepth,
                    utxo_ids.as_deref(),
                    mode,
                )
                .map_err(|_| preview_required("payment"))?;
            let preview = revalidate_preview(&u.wallet, &usable, &preview)
                .map_err(|_| preview_required("payment"))?;
            // Recomputed preview must still describe the confirmed payment.
            if preview.selected_total_sats != snapshot.selected_total_sats
                || preview.selected_utxo_count != snapshot.selected_utxo_count
                || preview.requires_privacy_ack != snapshot.requires_privacy_ack
                || preview.sweep != snapshot.sweep
                || preview.destination != snapshot.destination
                || preview.preview_binding != snapshot.preview_binding
            {
                return Err(preview_required("payment"));
            }
            if !preview.check.allowed {
                if let Some(b) = preview.check.blocks.first() {
                    return Err(GuiError::from_hygiene(b.clone()));
                }
                return Err(GuiError::invalid("Send selection is blocked"));
            }
            if preview.requires_privacy_ack && !privacy_ack {
                return Err(GuiError::invalid(
                    "This send needs an explicit privacy acknowledgement before confirming",
                ));
            }
            Ok(preview)
        })?;

        let (wallet_path, walletname) = self.with_unlocked(|u| {
            Ok((
                u.path.clone(),
                u.jm_walletname.clone().unwrap_or_else(|| {
                    jm_walletname_for(&u.name).unwrap_or_else(|_| LEGACY_JM_WALLETNAME_FALLBACK.into())
                }),
            ))
        })?;

        let passphrase = self.session_passphrase()?;
        let mut wallet =
            UnlockedWallet::unlock_with_passphrase(&wallet_path, password, &passphrase)?;
        // No mix_network_guard here — Send follows the wallet network.
        if wallet.network != wallet_network {
            return Err(GuiError::invalid(
                "wallet network changed since preview — preview again",
            ));
        }

        let client = {
            let sync = self.sync.lock().await;
            sync.jm.client().map_err(GuiError::from)?
        };
        client.session().await.map_err(|_| {
            GuiError::new(
                GuiErrorKind::BackendUnavailable,
                "JoinMarket daemon is not responding. Wait until Neutrino is idle, or restart the daemon.",
            )
        })?;

        let phrase = wallet.mnemonic.phrase_zeroizing();
        let allow_recover = self.begin_jm_recover(&walletname);
        let token = match self.jm_unlock_or_recover_session(
            &client,
            &walletname,
            password,
            &phrase,
            &passphrase,
            allow_recover,
        )
        .await
        {
            Ok(token) => {
                self.finish_jm_recover(allow_recover, false, true);
                token
            }
            Err(e) => {
                let timed_out = jm_recover_timed_out(&e.message);
                self.finish_jm_recover(allow_recover, timed_out, false);
                return Err(e);
            }
        };
        // Inputs are the preview-resolved set, never recomputed after the
        // long daemon unlock .
        let input_utxos = if snapshot.resolved_utxo_ids.is_empty() {
            None
        } else {
            Some(snapshot.resolved_utxo_ids.clone())
        };
        let broadcast_inputs = input_utxos.clone().unwrap_or_default();
        // explicit outcome. Unknown stores the pending-unknown
        // lock, disarms previews (snapshot already consumed) and returns
        // the structured unknown-outcome error — a retry can never
        // double-pay because those inputs stay excluded until Sync
        // reconciles them.
        // Consume the armed Send snapshot atomically right before broadcast
        // so pre-broadcast errors (wrong password, missing privacy ack, or
        // transient backend failure) never destroy a valid preview, while
        // replay / double-broadcast remains impossible.
        if self.lock_generation.load(Ordering::SeqCst) != generation
            || !self.gui_unlocked_is(&wallet_name)
        {
            self.remember_jm_session(&token, &walletname);
            return Err(GuiError::wallet_locked());
        }
        {
            let mut g = self.previews.lock().map_err(|_| internal())?;
            let consumed = g.send.take();
            match consumed {
                Some(s)
                    if s.wallet_name == wallet_name
                        && s.preview_binding == snapshot.preview_binding
                        && s.coin_version == self.coin_version.load(Ordering::SeqCst)
                        && s.created.elapsed() <= PREVIEW_TTL => {}
                _ => return Err(preview_required("payment")),
            }
        }
        let send_outcome = match broadcast_direct_send_outcome(
            &client,
            &walletname,
            &token,
            &preview,
            input_utxos.clone(),
        )
        .await
        {
            SendBroadcastOutcome::RejectedBeforeBroadcast { ref reason }
                if crate::jm_client::is_token_expired_message(reason) =>
            {
                if let Some(refreshed) = self
                    .force_refresh_jm_token(&client, &walletname, &token)
                    .await
                {
                    broadcast_direct_send_outcome(
                        &client,
                        &walletname,
                        &refreshed,
                        &preview,
                        input_utxos,
                    )
                    .await
                } else {
                    SendBroadcastOutcome::RejectedBeforeBroadcast {
                        reason: reason.clone(),
                    }
                }
            }
            other => other,
        };
        let mut result = match send_outcome {
            SendBroadcastOutcome::Broadcast(result) => {
                let (direction, dest_md, label) = if let Some(ref loc) = preview.own_destination {
                    (
                        "self_transfer".to_string(),
                        Some(loc.mixdepth),
                        Some(crate::activity::internal_transfer_label(
                            Some(preview.mixdepth),
                            Some(loc.mixdepth),
                        )),
                    )
                } else {
                    ("send".to_string(), None, None)
                };
                let sent_sats = preview
                    .estimated_recipient_sats
                    .unwrap_or(preview.amount_sats);
                self.record_pending_activity(
                    &wallet_name,
                    crate::activity::LocalPendingActivity {
                        txid: result.txid.clone(),
                        direction,
                        amount_sats: sent_sats,
                        fee_sats: result.fee_sats.or(Some(preview.estimated_fee_sats)),
                        source_mixdepth: Some(preview.mixdepth),
                        dest_mixdepth: dest_md,
                        destination: Some(preview.destination.clone()),
                        timestamp: now_unix_secs(),
                        label,
                    },
                );
                result
            }
            SendBroadcastOutcome::Unknown { reason, pending } => {
                self.store_pending_unknown(&wallet_name, pending);
                self.remember_jm_session(&token, &walletname);
                let _ = self.with_unlocked(|u| {
                    if u.name == wallet_name {
                        u.jm_token = Some(token.clone());
                        u.jm_walletname = Some(walletname.clone());
                    }
                    Ok(())
                });
                self.set_lock_warning(
                    "SEND_OUTCOME_UNKNOWN: a payment outcome is unknown \u{2014} do not resend. Sync to reconcile before sending again."
                        .into(),
                );
                return Err(GuiError::send_outcome_unknown(&reason));
            }
            SendBroadcastOutcome::RejectedBeforeBroadcast { reason } => {
                return Err(GuiError::invalid(
                    crate::logutil::scrub_daemon_error_text(&reason),
                ));
            }
        };
        // Broadcast succeeded: queue the tray notification now (the
        // GUI poll shows it even if the window is hidden).
        let sent_amount = if preview.sweep {
            preview.estimated_recipient_sats
        } else {
            Some(preview.amount_sats)
        };
        self.queue_notification_with_amount(
            sent_notification(sent_amount, self.hide_amounts()),
            sent_amount,
        );

        // own-wallet destination must be allocated past so it is
        // never re-offered as the current receive address. Persist
        // indices; failure is a loud note, never a reason to re-send.
        if preview.own_destination.is_some() {
            match allocate_destination_if_own(
                &mut wallet,
                Mixdepth(preview.mixdepth),
                &preview.destination,
            ) {
                Ok(Some(_)) => {
                    if wallet.persist_indices(&wallet_path).is_err() {
                        result.verification_note = format!(
                            "{} WARNING: destination address allocation could not be persisted; do not reuse that address.",
                            result.verification_note
                        );
                    }
                }
                Ok(None) => {
                    // The preview may have identified a known coin beyond the
                    // normal derivation range. Still mark that address used.
                    if let Some(loc) = preview.own_destination {
                        let slot = loc.mixdepth as usize;
                        if slot < wallet.mixdepth_count as usize && loc.index < crate::addresses::MAX_WINDOW_INDEX {
                            if wallet.next_receive_index.len() <= slot {
                                wallet.next_receive_index.resize(wallet.mixdepth_count as usize, 0);
                            }
                            wallet.next_receive_index[slot] =
                                wallet.next_receive_index[slot].max(loc.index + 1);
                            if wallet.persist_indices(&wallet_path).is_err() {
                                result.verification_note = format!(
                                    "{} WARNING: destination address allocation could not be persisted; do not reuse that address.",
                                    result.verification_note
                                );
                            }
                        }
                    }
                }
                Err(_) => {
                    result.verification_note = format!(
                        "{} WARNING: destination address allocation failed; do not reuse that address.",
                        result.verification_note
                    );
                }
            }
        }
        // post-broadcast verification from Neutrino history hex when
        // available. Mismatch is a loud warning on a broadcast payment,
        // never an error inviting a retry/double-pay.
        if let Ok(nc) = self.neutrino_client().await {
            if let Ok(history) = nc.transactions().await {
                if let Some(record) = history
                    .iter()
                    .find(|r| r.txid == result.txid && !r.hex.trim().is_empty())
                {
                    match verify_broadcast_tx(&wallet, &preview, &record.hex) {
                        Ok(v) if v.verified => {
                            result.verified = true;
                            if let Some(fee) = v.fee_sats {
                                result.fee_sats = Some(fee);
                            }
                            result.verification_note =
                                "Broadcast transaction verified against the preview (inputs, destination, change pocket, fee cap).".into();
                        }
                        Ok(v) => {
                            result.verified = false;
                            result.verification_note = format!(
                                "WARNING: broadcast transaction does not match the preview: {}. Do not send again; check Activity/Sync.",
                                v.problems.join("; ")
                            );
                            result.message =
                                "Payment broadcast, but verification failed — do not send again.".into();
                        }
                        Err(_) => {
                            result.verification_note = format!(
                                "{} Broadcast transaction could not be decoded for verification.",
                                result.verification_note
                            );
                        }
                    }
                }
            }
        }
        // Merge any allocation advance into the live session wallet.
        let _ = self.with_unlocked(|u| {
            u.wallet.merge_indices_from(&wallet);
            Ok(())
        });

        // Payment has broadcast: from here the outcome is success with this
        // txid, even if the user locked mid-send. Never report failure for
        // a payment that left (that invites a double-pay).
        if let Ok(mut g) = self.pending_spent.lock() {
            g.extend(broadcast_inputs);
        }
        self.remember_jm_session(&token, &walletname);
        let locked_during = self.lock_generation.load(Ordering::SeqCst) != generation
            || !self.gui_unlocked_is(&wallet_name);
        if locked_during {
            let message = format!(
                "Payment broadcast while the wallet was locked. txid {} — do not send again.",
                result.txid
            );
            self.set_lock_warning(message.clone());
            self.drain_pending_jm_release().await;
            return Ok(SendBroadcastResult {
                message,
                balance: None,
                coins: None,
                refresh_note:
                    "Wallet locked during Send; unlock and Sync to refresh balances.".into(),
                coins_refreshed: false,
                ..result
            });
        }
        let spent_now: HashSet<String> = self
            .pending_spent
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default();
        let _ = self.with_unlocked(|u| {
            u.jm_token = Some(token.clone());
            u.jm_walletname = Some(walletname.clone());
            u.coins.retain(|c| !spent_now.contains(&c.coin.utxo));
            Ok(())
        });
        self.coin_version.fetch_add(1, Ordering::SeqCst);

        // Re-read the coin list from JoinMarket (same token, no password) so the
        // dashboard and Coins tab reflect the broadcast when JM already sees it.
        // On failure keep the last-sync coins; never invent or subtract amounts.
        let jm_coins = match client.list_utxos(&walletname, &token).await {
            Ok(utxos) => Some(utxos),
            Err(_) => None,
        };
        // Best-effort conflict filter so JM mempool ghosts cannot re-enter the cache.
        let history = match self.neutrino_client().await {
            Ok(nc) => nc.transactions().await.ok(),
            Err(_) => None,
        };
        let (balance, coins, refresh_note, coins_refreshed) = self.with_unlocked(|u| {
            let mut refreshed = false;
            if let Some(utxos) = jm_coins {
                // An empty JoinMarket list while we still hold cached coins is
                // ambiguous (JM may not have loaded its wallet yet). Keep the
                // last-sync coins rather than showing an invented zero.
                if !utxos.is_empty() || u.coins.is_empty() {
                    let mut next = classified_from_jm_utxos(&u.wallet, &utxos);
                    if let Some(ref hist) = history {
                        let (filtered, report) = filter_conflicted_mempool_coins(next, hist);
                        next = filtered;
                        let _ = report;
                        let (filtered, spent_dropped) = drop_coins_spent_by_history(next, hist);
                        next = filtered;
                        let _ = spent_dropped;
                    }
                    let spent: HashSet<String> = self
                        .pending_spent
                        .lock()
                        .map(|g| g.clone())
                        .unwrap_or_default();
                    let pending_locked: HashSet<String> = self
                        .pending_unknown_for(&u.name)
                        .iter()
                        .flat_map(|p| p.input_utxo_ids.iter().cloned())
                        .collect();
                    next.retain(|c| {
                        !spent.contains(&c.coin.utxo) && !pending_locked.contains(&c.coin.utxo)
                    });
                    u.coins = next;
                    u.synced = true;
                    refreshed = true;
                }
            }
            let note = if refreshed {
                "Coin list re-read from JoinMarket after the broadcast. It can lag the chain until the payment is seen — press Sync for a fresh scan."
            } else if u.synced {
                "Showing coins from the last Sync. The chain view may not include this payment yet — press Sync to refresh."
            } else {
                "No synced coin list yet — press Sync to load coins from the chain."
            };
            let status = if refreshed {
                "Coin list re-read from JoinMarket after Send — may lag the chain; press Sync for a fresh scan"
            } else if u.synced {
                "Balances from the last wallet sync — may not include the recent Send; press Sync to refresh"
            } else {
                "local view — waiting for Neutrino chain data"
            };
            let balance = if u.synced {
                balance_from_cached_coins(&u.wallet, &u.coins, status)?
            } else {
                local_receive_view(&u.wallet, status)?
            };
            let coins = build_coin_list(&u.wallet, &u.coins, u.synced);
            Ok((balance, coins, note.to_string(), refreshed))
        })?;

        Ok(SendBroadcastResult {
            message: if result.verified {
                format!("Payment broadcast and verified. txid {}", result.txid)
            } else if result.message.contains("verification failed")
                || result.message.contains("fee exceeded")
            {
                format!("{} txid {}", result.message, result.txid)
            } else {
                format!("Payment broadcast. txid {}", result.txid)
            },
            balance: Some(balance),
            coins: Some(coins),
            refresh_note,
            coins_refreshed,
            ..result
        })
    }

    // ----- Maker (opt-in Offer liquidity) ------------------------------------

    /// Plain-language explainer for the Offer liquidity opt-in (no daemon call).
    pub fn maker_explainer(&self) -> &'static str {
        MAKER_OPT_IN_EXPLAINER
    }

    /// Current Maker status (session-local; polls JM session when a token exists).
    pub async fn maker_status(&self) -> Result<MakerStatusView, GuiError> {
        if self.auto_lock_deferred_by_activity() {
            self.touch_activity();
        }
        let (token, walletname, cached) = self.with_unlocked(|u| {
            Ok((
                u.jm_token.clone(),
                u.jm_walletname.clone(),
                u.maker_status.clone(),
            ))
        })?;
        // No JM session yet — return idle/cached without inventing an offering state.
        let (Some(_token), Some(walletname)) = (token, walletname) else {
            return Ok(cached);
        };
        let sync = self.sync.lock().await;
        let client = match sync.jm.client() {
            Ok(c) => c,
            Err(_) => return Ok(cached),
        };
        let sess = match client.session().await {
            Ok(s) => s,
            Err(e) => {
                let mut view = cached;
                let _ = e;
                view.message = "Could not read Maker status — check backend status".into();
                return Ok(view);
            }
        };
        drop(sync);

        // Identity first: maker_running (and gate reconciliation) is
        // only trusted when the daemon session verifiably belongs to
        // this wallet. A different/absent daemon wallet must never flip
        // this wallet to Offering or Idle.
        if !maker_session_identity_trusted(&sess, &walletname) {
            let mut view = cached;
            view.message =
                "Maker status could not be verified for this wallet — the JoinMarket session belongs to a different wallet or none is open. Sync this wallet, then check Offer status again."
                    .into();
            view.error = Some(view.message.clone());
            return Ok(view);
        }
        let offering = sess.maker_running;
        // gate reconciliation: confirmed daemon state resets a
        // wedged Offering/Stopping/Unknown gate; a Starting gate is left
        // to the in-flight start call.
        if cached.phase != MakerRunPhase::Starting {
            self.maker_gate.reconcile(Some(offering));
        } else if offering {
            self.maker_gate.reconcile(Some(true));
        }
        let (phase, message) = if offering {
            (
                MakerRunPhase::Offering,
                "Offering liquidity — coins stay under your control. Stop anytime.".to_string(),
            )
        } else if cached.phase == MakerRunPhase::Starting {
            (
                MakerRunPhase::Starting,
                cached.message.clone(),
            )
        } else if cached.phase == MakerRunPhase::Failed {
            (MakerRunPhase::Failed, cached.message.clone())
        } else if cached.phase == MakerRunPhase::Unknown {
            // Daemon says not offering now: unknown resolves to idle.
            (
                MakerRunPhase::Idle,
                "Offer is not running on the daemon.".to_string(),
            )
        } else if cached.phase == MakerRunPhase::Stopping {
            (MakerRunPhase::Idle, MakerStatusView::idle().message)
        } else {
            (
                MakerRunPhase::Idle,
                MakerStatusView::idle().message,
            )
        };
        let failed = phase == MakerRunPhase::Failed;
        let view = MakerStatusView {
            phase,
            offering,
            error: if failed {
                cached.error.clone()
            } else {
                None
            },
            message,
            offer: cached.offer.clone(),
        };
        let _ = self.with_unlocked(|u| {
            u.maker_status = view.clone();
            Ok(())
        });
        Ok(view)
    }

    fn advertisable_bond_check(
        &self,
        network: Network,
        bondless_zero_fee: bool,
    ) -> Result<crate::maker::AdvertisableBondCheck, GuiError> {
        let (wallet_path, coins) =
            self.with_unlocked(|u| Ok((u.path.clone(), u.coins.clone())))?;
        let records = crate::fidelity_bond::load_bond_records_result(&wallet_path)
            .map_err(GuiError::from)?;
        let summary = crate::fidelity_bond::build_fidelity_bond_summary_for_network(
            &coins,
            &records,
            crate::scan_window::now_unix_seconds() as i64,
            network_name(network),
        );
        Ok(check_advertisable_bond(&summary, network, bondless_zero_fee))
    }

    /// backend calculator validation for the UI.
    pub fn maker_calculator_validation(
        &self,
        inputs: &crate::maker::MakerCalculatorInputs,
    ) -> Result<crate::maker::MakerCalculatorValidation, GuiError> {
        crate::gui_api::maker_calculator_validation(inputs)
    }

    /// lock preset assessment (actual days) for a month count.
    pub fn bond_lock_preset(
        &self,
        months: u32,
    ) -> Result<crate::fidelity_bond::BondLockAssessment, GuiError> {
        crate::gui_api::bond_lock_preset(
            crate::scan_window::now_unix_seconds() as i64,
            months,
        )
    }

    /// Preview the Maker offer and bind confirmation to it. The UI calls
    /// this when the Offer panel is shown and again before Start;
    /// `start_maker` requires the snapshot. Eligible balance and the
    /// full explainer are part of the preview .
    pub fn preview_maker(
        &self,
        overrides: Option<MakerOfferOverrides>,
    ) -> Result<MakerStatusView, GuiError> {
        self.touch_activity();
        let (wallet_name, network) =
            self.with_unlocked(|u| Ok((u.name.clone(), u.wallet.network)))?;
        Self::mix_network_guard(network)?;
        let eligible = self.eligible_maker_balance()?;
        if eligible == 0 {
            return Err(GuiError::invalid(maker_plain_language_error(
                "Wallet has no confirmed coins to offer.",
            )));
        }
        let offer =
            resolve_maker_offer_with_balance(overrides.as_ref(), eligible).map_err(GuiError::from)?;
        let offer_display = offer_view(&offer);
        // advertisable-bond check against cached coins + records.
        let bondless = overrides.as_ref().is_some_and(|o| o.bondless_zero_fee);
        let check = self.advertisable_bond_check(network, bondless)?;
        let ack_required = !check.may_start_without_ack;
        if let Ok(mut g) = self.previews.lock() {
            g.maker = Some(MakerSnapshot {
                wallet_name,
                offer_summary: offer_display.summary.clone(),
                created: Instant::now(),
                filtered_offer_warning: check.warning.clone(),
                filtered_ack_required: ack_required,
            });
        }
        let mut message = format!(
            "Offer preview: {}. Eligible confirmed balance: {} sats. {}",
            offer_display.summary, eligible, MAKER_OPT_IN_EXPLAINER
        );
        if let Some(w) = &check.warning {
            message.push(' ');
            message.push_str(w);
            if ack_required {
                message.push_str(
                    " Starting requires an explicit acknowledgement that this paid offer may be filtered.",
                );
            }
        }
        Ok(MakerStatusView {
            phase: MakerRunPhase::Idle,
            offering: false,
            error: None,
            message,
            offer: Some(offer_display),
        })
    }

    /// Start Maker (yield-generator) after explicit user opt-in.
    ///
    /// Password unlocks JoinMarket for **this call only** — never stored, never
    /// used to auto-start on unlock or launch. Fails closed on Mainnet / down
    /// backends / invalid offer / concurrent Mix.
    pub async fn start_maker(
        &self,
        password: &str,
        overrides: Option<MakerOfferOverrides>,
    ) -> Result<MakerStatusView, GuiError> {
        self.start_maker_with_ack(password, overrides, false).await
    }

    /// Like [`Self::start_maker`], with the explicit
    /// acknowledgement for a paid offer that takers may filter because
    /// no advertisable fidelity bond exists. Without it, such a start
    /// is refused (preview not consumed) with code
    /// `filtered_offer_ack_required`.
    pub async fn start_maker_with_ack(
        &self,
        password: &str,
        overrides: Option<MakerOfferOverrides>,
        filtered_offer_ack: bool,
    ) -> Result<MakerStatusView, GuiError> {
        check_password(password)?;
        // Bounds-check overrides first (invalid fees refuse even locked).
        let _bounds = crate::maker::resolve_maker_offer(overrides.as_ref())
            .map_err(GuiError::from)?;
        let _op = self.begin_operation(OperationKind::Maker)?;
        let generation = self.lock_generation.load(Ordering::SeqCst);

        let (wallet_name, network) =
            self.with_unlocked(|u| Ok((u.name.clone(), u.wallet.network)))?;
        Self::mix_network_guard(network)?;
        // Backend/Tor/daemon-network refusals come before balance and
        // preview consumption, so a down backend never eats the preview.
        let status = self.backend_status().await;
        Self::mix_backend_guard(&status)?;
        self.verify_daemon_network(network, "Offer liquidity").await?;
        self.require_tor_bootstrapped("Offer liquidity").await?;
        self.enforce_scan_override_scope().await?;
        // eligible-balance check against the actual offer.
        let eligible = self.eligible_maker_balance()?;
        if eligible == 0 {
            return Err(GuiError::invalid(maker_plain_language_error(
                "Wallet has no confirmed coins to offer. Receive coins, wait for confirmations, and Sync first.",
            )));
        }
        let offer =
            resolve_maker_offer_with_balance(overrides.as_ref(), eligible).map_err(GuiError::from)?;
        let offer_display = offer_view(&offer);
        // recheck advertisable bond at Start; a filtered paid
        // offer needs the explicit ack. Refusal does not consume preview.
        let bondless = overrides.as_ref().is_some_and(|o| o.bondless_zero_fee);
        let check = self.advertisable_bond_check(network, bondless)?;
        if !check.may_start_without_ack && !filtered_offer_ack {
            let mut e = GuiError::invalid(
                check.warning.clone().unwrap_or_else(|| {
                    "This paid offer may be filtered without an advertisable fidelity bond. Acknowledge that explicitly to start anyway.".into()
                }),
            );
            e.code = "filtered_offer_ack_required".into();
            return Err(e);
        }
        // Offer preview is always required (UI previews on panel open and
        // again before Start); confirm must match it exactly.
        {
            let mut g = self.previews.lock().map_err(|_| internal())?;
            match g.maker.take() {
                Some(s)
                    if s.wallet_name == wallet_name
                        && s.offer_summary == offer_display.summary
                        && s.created.elapsed() <= PREVIEW_TTL
                        && (!s.filtered_ack_required || filtered_offer_ack) => {}
                _ => return Err(preview_required("offer")),
            }
        }
        let maker_guard = self
            .maker_gate
            .try_begin()
            .map_err(|e| GuiError::invalid(e.to_string()))?;

        self.with_unlocked(|u| {
            u.maker_status = MakerStatusView {
                phase: MakerRunPhase::Starting,
                offering: false,
                error: None,
                message: "Starting Offer liquidity (Maker)…".into(),
                offer: Some(offer_display.clone()),
            };
            Ok(())
        })?;

        let (wallet_path, walletname) = self.with_unlocked(|u| {
            Ok((
                u.path.clone(),
                u.jm_walletname.clone().unwrap_or_else(|| {
                    jm_walletname_for(&u.name).unwrap_or_else(|_| LEGACY_JM_WALLETNAME_FALLBACK.into())
                }),
            ))
        })?;

        let passphrase = self.session_passphrase()?;
        let wallet =
            UnlockedWallet::unlock_with_passphrase(&wallet_path, password, &passphrase)?;
        Self::mix_network_guard(wallet.network)?;
        if wallet.network != network {
            return Err(GuiError::invalid(
                "wallet network changed since preview — preview again",
            ));
        }

        let client = {
            let sync = self.sync.lock().await;
            sync.jm.client().map_err(GuiError::from)?
        };
        let sess = client.session().await.map_err(|_| {
            GuiError::new(
                GuiErrorKind::BackendUnavailable,
                "JoinMarket daemon is not responding",
            )
        })?;
        if sess.maker_running {
            let err = GuiError::invalid("Maker is already running on the daemon — Stop first");
            let _ = self.with_unlocked(|u| {
                u.maker_status = MakerStatusView {
                    phase: MakerRunPhase::Failed,
                    offering: true,
                    error: Some(err.message.clone()),
                    message: err.message.clone(),
                    offer: Some(offer_display.clone()),
                };
                Ok(())
            });
            return Err(err);
        }
        if sess.coinjoin_in_process {
            let err = GuiError::invalid(
                "A CoinJoin is already in process — finish or Stop Mix before offering liquidity",
            );
            let _ = self.with_unlocked(|u| {
                u.maker_status = MakerStatusView {
                    phase: MakerRunPhase::Failed,
                    offering: false,
                    error: Some(err.message.clone()),
                    message: err.message.clone(),
                    offer: Some(offer_display.clone()),
                };
                Ok(())
            });
            return Err(err);
        }

        let phrase = wallet.mnemonic.phrase_zeroizing();
        let allow_recover = self.begin_jm_recover(&walletname);
        let token = match self.jm_unlock_or_recover_session(
            &client,
            &walletname,
            password,
            &phrase,
            &passphrase,
            allow_recover,
        )
        .await
        {
            Ok(t) => {
                self.finish_jm_recover(allow_recover, false, true);
                t
            }
            Err(e) => {
                let timed_out = jm_recover_timed_out(&e.message);
                self.finish_jm_recover(allow_recover, timed_out, false);
                let _ = self.with_unlocked(|u| {
                    u.maker_status = MakerStatusView {
                        phase: MakerRunPhase::Failed,
                        offering: false,
                        error: Some(e.message.clone()),
                        message: e.message.clone(),
                        offer: Some(offer_display.clone()),
                    };
                    Ok(())
                });
                return Err(e);
            }
        };
        drop(wallet);

        if self.lock_generation.load(Ordering::SeqCst) != generation
            || !self.gui_unlocked_is(&wallet_name)
        {
            self.remember_jm_session(&token, &walletname);
            return Err(GuiError::wallet_locked());
        }

        if let Err(e) = client
            .start_maker_and_confirm(&walletname, &token, &offer, 3, Duration::from_millis(800))
            .await
        {
            // Ambiguous transport failure: maker may be offering. Report
            // Unknown via status check rather than plain Failed.
            let ambiguous = client
                .session()
                .await
                .map(|s| s.maker_running)
                .unwrap_or(false);
            if ambiguous {
                maker_guard.confirm_unknown();
                let view = MakerStatusView {
                    phase: MakerRunPhase::Unknown,
                    offering: true,
                    error: Some("Maker start outcome unknown".into()),
                    message: "Maker may already be offering — check Offer status before retrying.".into(),
                    offer: Some(offer_display.clone()),
                };
                self.remember_jm_session(&token, &walletname);
                let _ = self.with_unlocked(|u| {
                    u.maker_status = view.clone();
                    u.jm_walletname = Some(walletname.clone());
                    Ok(())
                });
                return Ok(view);
            }
            let msg = match e {
                crate::error::Error::JmApi(ref detail) if detail.contains("stopped immediately") => {
                    "Maker stopped immediately after starting \u{2014} check wallet balance, offer settings, and backend status.".to_string()
                }
                ref other => {
                    let plain = maker_plain_language_error(&other.to_string());
                    if plain.is_empty() || plain.len() > 240 {
                        "Could not start Maker \u{2014} the JoinMarket daemon refused or is unavailable. Check backend status and try again.".to_string()
                    } else {
                        plain
                    }
                }
            };
            let view = MakerStatusView {
                phase: MakerRunPhase::Failed,
                offering: false,
                error: Some(msg.clone()),
                message: msg.clone(),
                offer: Some(offer_display.clone()),
            };
            self.remember_jm_session(&token, &walletname);
            let _ = self.with_unlocked(|u| {
                u.maker_status = view.clone();
                u.jm_token = Some(token.clone());
                u.jm_walletname = Some(walletname.clone());
                Ok(())
            });
            return Err(GuiError::new(GuiErrorKind::BackendUnavailable, msg));
        }

        maker_guard.confirm_offering();
        // Maker is offering on the daemon: report that truthfully even if
        // the user locked mid-start, and record the token for release.
        self.remember_jm_session(&token, &walletname);
        let locked_during = self.lock_generation.load(Ordering::SeqCst) != generation
            || !self.gui_unlocked_is(&wallet_name);
        let mut view = MakerStatusView {
            phase: MakerRunPhase::Offering,
            offering: true,
            error: None,
            message: format!(
                "Offering liquidity. {}. Coins stay on this device — Stop anytime. This session only; never auto-starts.",
                offer_display.summary
            ),
            offer: Some(offer_display),
        };
        if locked_during {
            view.message = "Offer liquidity started while the wallet was locked. Unlock to stop it; the JoinMarket session will be released on lock.".into();
            self.set_lock_warning(view.message.clone());
        } else {
            let _ = self.with_unlocked(|u| {
                u.jm_token = Some(token.clone());
                u.jm_walletname = Some(walletname.clone());
                u.maker_status = view.clone();
                Ok(())
            });
        }
        self.drain_pending_jm_release().await;
        Ok(view)
    }


    /// Stop Maker when a JM session token exists. Fail closed if missing.
    pub async fn stop_maker(&self) -> Result<MakerStatusView, GuiError> {
        self.touch_activity();
        // validate before mutating; idle Stop is a no-op
        // (even without a token) and can never wedge the gate at
        // Stopping or fail on a post-stop lock check.
        let (token, walletname, cached) = self.with_unlocked(|u| {
            Ok((
                u.jm_token.clone(),
                u.jm_walletname.clone(),
                u.maker_status.clone(),
            ))
        })?;
        if matches!(cached.phase, MakerRunPhase::Idle | MakerRunPhase::Failed)
            && !matches!(
                self.maker_gate.phase(),
                MakerRunPhase::Offering | MakerRunPhase::Unknown | MakerRunPhase::Stopping
            )
        {
            return Ok(cached);
        }
        if cached.phase == MakerRunPhase::Starting
            || self.maker_gate.phase() == MakerRunPhase::Starting
        {
            return Err(GuiError::invalid(
                "Offer liquidity is still starting \u{2014} wait for it to start or fail before stopping it.",
            ));
        }
        let token = token.ok_or_else(|| {
            GuiError::new(
                GuiErrorKind::BackendUnavailable,
                "no JoinMarket session \u{2014} Sync or start Offer first",
            )
        })?;
        let walletname = walletname.ok_or_else(|| {
            GuiError::invalid("JoinMarket wallet name missing \u{2014} Sync first")
        })?;
        if !self.maker_gate.try_begin_stop() {
            // Gate was reset (lock/status) while cached phase says
            // Offering/Unknown: re-arm then claim the stop transition.
            if matches!(cached.phase, MakerRunPhase::Offering | MakerRunPhase::Unknown) {
                self.maker_gate.mark_offering();
                let _ = self.maker_gate.try_begin_stop();
            } else if self.maker_gate.phase() == MakerRunPhase::Stopping {
                return Ok(cached);
            }
        }
        let cached_offer = cached.offer.clone();
        let _ = self.with_unlocked(|u| {
            u.maker_status.phase = MakerRunPhase::Stopping;
            u.maker_status.message = "Stopping Offer liquidity\u{2026}".into();
            Ok(())
        });
        let client = {
            let sync = self.sync.lock().await;
            sync.jm.client().map_err(GuiError::from)?
        };
        // poll until the daemon confirms the maker stopped.
        let view = match self
            .call_jm_with_refresh(&client, &walletname, &token, |c, w, t| async move {
                c.stop_maker_and_confirm(w, &t, 15, Duration::from_secs(2))
                    .await
            })
            .await
        {
            Ok(()) => {
                self.maker_gate.mark_idle();
                MakerStatusView {
                    phase: MakerRunPhase::Idle,
                    offering: false,
                    error: None,
                    message: "Offer stopped — daemon confirmed not offering. Mix remains available.".into(),
                    offer: cached_offer,
                }
            }
            Err(e) => {
                self.maker_gate.mark_unknown();
                MakerStatusView {
                    phase: MakerRunPhase::Unknown,
                    offering: true,
                    error: Some(crate::logutil::scrub_daemon_error_text(&e.to_string())),
                    message: "Stop requested but not confirmed \u{2014} the maker may still be offering. Check Offer status before starting Mix/Send.".into(),
                    offer: cached_offer,
                }
            }
        };
        // No post-stop lock failure: the daemon outcome is reported
        // truthfully even if the GUI locked during the stop.
        let _ = self.with_unlocked(|u| {
            u.maker_status = view.clone();
            Ok(())
        });
        Ok(view)
    }

    /// guards shared by every bond operation, matching
    /// `start_maker`: network guard, backend guard, strict daemon-network
    /// verification, Tor bootstrap recheck, scan-override scope.
    async fn bond_guards(&self, network: Network, context: &str) -> Result<(), GuiError> {
        Self::mix_network_guard(network)?;
        let status = self.backend_status().await;
        Self::mix_backend_guard(&status)?;
        self.verify_daemon_network(network, context).await?;
        self.require_tor_bootstrapped(context).await?;
        self.enforce_scan_override_scope().await?;
        Ok(())
    }

    fn bond_session_current(&self, generation: u64, wallet_name: &str) -> bool {
        self.lock_generation.load(Ordering::SeqCst) == generation
            && self.gui_unlocked_is(wallet_name)
    }

    /// Begin a bond operation: operation lock, guards, local
    /// re-unlock, JoinMarket unlock, and a lock-generation check *before*
    /// the token is remembered. If the GUI locked mid-unlock, the daemon
    /// session is locked again instead of being remembered.
    async fn bond_begin(
        &self,
        password: &str,
        context: &str,
    ) -> Result<(OperationGuard<'_>, BondAuth), GuiError> {
        check_password(password)?;
        let op = self.begin_operation(OperationKind::Bond)?;
        let generation = self.lock_generation.load(Ordering::SeqCst);
        let (wallet_path, walletname, local_name, network, mixdepth_count) =
            self.with_unlocked(|u| {
                Ok((
                    u.path.clone(),
                    u.jm_walletname.clone().unwrap_or_else(|| {
                        jm_walletname_for(&u.name)
                            .unwrap_or_else(|_| LEGACY_JM_WALLETNAME_FALLBACK.into())
                    }),
                    u.name.clone(),
                    u.wallet.network,
                    u.wallet.mixdepth_count,
                ))
            })?;
        self.bond_guards(network, context).await?;
        let passphrase = self.session_passphrase()?;
        let wallet = UnlockedWallet::unlock_with_passphrase(&wallet_path, password, &passphrase)?;
        Self::mix_network_guard(wallet.network)?;
        if wallet.network != network {
            return Err(GuiError::invalid(
                "wallet network changed \u{2014} preview again",
            ));
        }
        let client = {
            let sync = self.sync.lock().await;
            sync.jm.client().map_err(GuiError::from)?
        };
        client.session().await.map_err(|_| {
            GuiError::new(
                GuiErrorKind::BackendUnavailable,
                "JoinMarket daemon is not responding \u{2014} check backend status and try again.",
            )
        })?;
        let phrase = wallet.mnemonic.phrase_zeroizing();
        let allow_recover = self.begin_jm_recover(&walletname);
        let token = match self.jm_unlock_or_recover_session(
            &client,
            &walletname,
            password,
            &phrase,
            &passphrase,
            allow_recover,
        )
        .await
        {
            Ok(tok) => {
                self.finish_jm_recover(allow_recover, false, true);
                tok
            }
            Err(e) => {
                let timed_out = jm_recover_timed_out(&e.message);
                self.finish_jm_recover(allow_recover, timed_out, false);
                return Err(e);
            }
        };
        drop(wallet);
        if !self.bond_session_current(generation, &local_name) {
            // Locked/switched mid-unlock: release, never remember.
            let _ = self.jm_lock_with_token(&client, &walletname, &token).await;
            return Err(GuiError::wallet_locked());
        }
        self.remember_jm_session(&token, &walletname);
        let _ = self.with_unlocked(|u| {
            if u.name == local_name {
                u.jm_token = Some(token.clone());
                u.jm_walletname = Some(walletname.clone());
            }
            Ok(())
        });
        Ok((
            op,
            BondAuth {
                client,
                token,
                walletname,
                wallet_path,
                local_name,
                network,
                mixdepth_count,
                generation,
            },
        ))
    }

    /// Lock-generation check immediately before a bond broadcast.
    fn bond_ensure_current(&self, auth: &BondAuth) -> Result<(), GuiError> {
        if self.bond_session_current(auth.generation, &auth.local_name) {
            Ok(())
        } else {
            Err(GuiError::wallet_locked())
        }
    }

    /// Bond direct-send with unknown handling: an ambiguous
    /// broadcast locks the inputs pending-unknown and returns the
    /// structured unknown-outcome error, never a retryable failure.
    async fn bond_direct_send(
        &self,
        auth: &BondAuth,
        req: &crate::jm_client::DirectSendRequest,
    ) -> Result<crate::jm_client::DirectSendResult, GuiError> {
        self.bond_ensure_current(auth)?;
        match auth
            .client
            .direct_send_outcome(&auth.walletname, &auth.token, req)
            .await
        {
            crate::jm_client::DirectSendOutcome::Broadcast(result) => Ok(result),
            crate::jm_client::DirectSendOutcome::Unknown { reason } => {
                let inputs = req.input_utxos.clone().unwrap_or_default();
                self.store_pending_unknown(
                    &auth.local_name,
                    PendingUnknownSend {
                        input_utxo_ids: inputs.clone(),
                        destination: req.destination.clone(),
                        amount_sats: req.amount_sats,
                        sweep: req.amount_sats == 0,
                        mixdepth: req.mixdepth,
                        preview_binding: format!(
                            "bond:{}:{}",
                            req.destination,
                            inputs.join(",")
                        ),
                        reason: reason.clone(),
                        created_unix_seconds: crate::scan_window::now_unix_seconds(),
                        created_tip_height: None,
                        quarantined_corrupt: false,
                    },
                );
                Err(GuiError::send_outcome_unknown(&reason))
            }
            crate::jm_client::DirectSendOutcome::RejectedBeforeBroadcast { reason } => Err(
                GuiError::invalid(crate::logutil::scrub_daemon_error_text(&reason)),
            ),
        }
    }

    fn bond_refresh_coins(&self, auth: &BondAuth, updated: Vec<crate::jm_client::JmUtxo>) {
        let _ = self.with_unlocked(|u| {
            if u.name != auth.local_name {
                return Ok(());
            }
            u.jm_token = Some(auth.token.clone());
            u.jm_walletname = Some(auth.walletname.clone());
            if !updated.is_empty() || u.coins.is_empty() {
                let spent: HashSet<String> = self
                    .pending_spent
                    .lock()
                    .map(|g| g.clone())
                    .unwrap_or_default();
                let pending_locked: HashSet<String> = self
                    .pending_unknown_for(&u.name)
                    .iter()
                    .flat_map(|p| p.input_utxo_ids.iter().cloned())
                    .collect();
                let mut next = classified_from_jm_utxos(&u.wallet, &updated);
                next.retain(|c| {
                    !spent.contains(&c.coin.utxo) && !pending_locked.contains(&c.coin.utxo)
                });
                u.coins = next;
                u.synced = true;
            }
            Ok(())
        });
        self.coin_version.fetch_add(1, Ordering::SeqCst);
    }

    /// Summarize all known fidelity bond UTXOs and locally registered bond records.
    pub async fn fidelity_bond_summary(&self) -> Result<crate::fidelity_bond::FidelityBondSummaryView, GuiError> {
        if self.auto_lock_deferred_by_activity() {
            self.touch_activity();
        }
        let (wallet_path, network, jm_session) = self.with_unlocked(|u| {
            let sess = match (&u.jm_token, &u.jm_walletname) {
                (Some(t), Some(w)) => Some((t.clone(), w.clone())),
                _ => None,
            };
            Ok((u.path.clone(), u.wallet.network, sess))
        })?;

        // Best-effort live UTXO refresh from JoinMarket so newly confirmed or
        // newly registered bonds appear immediately without waiting for Neutrino.
        if let Some((token, walletname)) = jm_session {
            let client = {
                let sync = self.sync.lock().await;
                sync.jm.client().ok()
            };
            if let Some(client) = client {
                if let Ok(utxos) = client.list_utxos(&walletname, &token).await {
                    let _ = self.with_unlocked(|u| {
                        let existing: HashSet<String> =
                            u.coins.iter().map(|c| c.coin.utxo.clone()).collect();
                        for bond in utxos.iter().filter(|x| x.is_fidelity_bond()) {
                            if let Some(slot) = u.coins.iter_mut().find(|c| c.coin.utxo == bond.utxo) {
                                slot.coin.confirmations = bond.confirmations;
                                slot.coin.frozen = bond.frozen;
                                slot.coin.locktime = bond.locktime.clone();
                            } else if !existing.contains(&bond.utxo) {
                                u.coins.push(ClassifiedCoin {
                                    coin: CoinRef {
                                        utxo: bond.utxo.clone(),
                                        mixdepth: bond.mixdepth,
                                        value_sats: bond.value,
                                        address: bond.address.clone(),
                                        confirmations: bond.confirmations,
                                        frozen: bond.frozen,
                                        locktime: bond.locktime.clone(),
                                    },
                                    change: false,
                                    index: 0,
                                });
                            }
                        }
                        Ok(())
                    });
                }
            }
        }

        // quarantine errors surface; records filtered to
        // this wallet's network; bond error rows pass through in the view.
        let records = crate::fidelity_bond::load_bond_records_result(&wallet_path)
            .map_err(GuiError::from)?;
        let now_unix = crate::scan_window::now_unix_seconds() as i64;
        self.with_unlocked(|u| {
            Ok(crate::fidelity_bond::build_fidelity_bond_summary_for_network(
                &u.coins,
                &records,
                now_unix,
                network_name(network),
            ))
        })
    }

    /// Generate/register a timelocked fidelity bond address for a lock
    /// preset in nominal months (actual-days assessment applies).
    pub async fn create_fidelity_bond_address_for_lock_months(
        &self,
        password: &str,
        months: u32,
    ) -> Result<crate::fidelity_bond::CreateBondAddressResult, GuiError> {
        let now_unix = crate::scan_window::now_unix_seconds() as i64;
        let (lockdate, _days) =
            crate::fidelity_bond::lockdate_for_lock_months(now_unix, months)
                .map_err(GuiError::from)?;
        self.create_fidelity_bond_address(password, &lockdate).await
    }

    /// Generate/register a timelocked fidelity bond address for a future `YYYY-MM` month.
    pub async fn create_fidelity_bond_address(
        &self,
        password: &str,
        lockdate: &str,
    ) -> Result<crate::fidelity_bond::CreateBondAddressResult, GuiError> {
        let now_unix = crate::scan_window::now_unix_seconds() as i64;
        let locktime_unix = crate::fidelity_bond::validate_future_lockdate(lockdate, now_unix)
            .map_err(GuiError::from)?;
        let assessment = crate::fidelity_bond::assess_bond_lock(lockdate, now_unix)
            .map_err(GuiError::from)?;
        let lockdate_norm = lockdate.trim().to_string();
        let (_op, auth) = self.bond_begin(password, "fidelity bond").await?;

        let address = auth
            .client
            .get_timelock_address(&auth.walletname, &auth.token, &lockdate_norm)
            .await
            .map_err(GuiError::from)?;
        let address =
            crate::fidelity_bond::validate_timelock_address_for_network(&address, auth.network)
                .map_err(GuiError::from)?;

        let created_height = match self.neutrino_client().await {
            Ok(nc) => nc.status().await.ok().and_then(|s| if s.block_height > 0 { Some(s.block_height as u32) } else { None }),
            Err(_) => None,
        };
        let record = crate::fidelity_bond::FidelityBondRecord {
            lockdate: lockdate_norm.clone(),
            address: address.clone(),
            created_height,
            network: auth.network.to_string(),
            created_at_unix: now_unix,
        };
        // Persistence errors propagate: never claim registration succeeded.
        crate::fidelity_bond::upsert_bond_record(&auth.wallet_path, record)
            .map_err(GuiError::from)?;

        let daemon_coins = auth
            .client
            .list_utxos(&auth.walletname, &auth.token)
            .await
            .ok()
            .map(|list| coins_from_jm_utxos(&list));
        let funded = crate::fidelity_bond::bond_funded_state(
            daemon_coins.as_deref(),
            &address,
        );
        let mut warning = crate::fidelity_bond::SINGLE_DEPOSIT_WARNING.to_string();
        warning.push_str(&format!(
            " Bonds under {} sats have very little fidelity weight, and fund plus sweep network fees may exceed what they can earn.",
            crate::maker::MIN_ECONOMIC_BOND_SATS
        ));
        if let Some(w) = assessment.warning {
            warning.push(' ');
            warning.push_str(&w);
        }
        if funded == crate::fidelity_bond::BondFundedState::Unknown {
            warning.push_str(
                " Whether this address is already funded could not be confirmed \u{2014} Sync and check before funding.",
            );
        }
        Ok(crate::fidelity_bond::CreateBondAddressResult {
            lockdate: lockdate_norm,
            locktime_unix,
            unlock_date_utc: crate::fidelity_bond::format_utc_date(locktime_unix),
            address,
            already_funded: funded == crate::fidelity_bond::BondFundedState::Funded,
            warning,
        })
    }

    /// Fund a newly created fidelity bond address from an existing pocket (single-deposit enforced).
    pub async fn fund_fidelity_bond(
        &self,
        password: &str,
        source_mixdepth: u32,
        amount_sats: u64,
        bond_address: &str,
        lockdate: &str,
        fee_rate_sats_per_vb: Option<u64>,
    ) -> Result<FundBondOutcome, GuiError> {
        let now_unix = crate::scan_window::now_unix_seconds() as i64;
        let _ = crate::fidelity_bond::validate_future_lockdate(lockdate, now_unix)
            .map_err(GuiError::from)?;
        let addr = bond_address.trim();
        if addr.is_empty() {
            return Err(GuiError::invalid("Fidelity bond address is required."));
        }
        if amount_sats < 10_000 {
            return Err(GuiError::invalid(
                "Fidelity bond amount must be at least 10,000 sats.",
            ));
        }
        // Fee-rate ceiling validated before any daemon work .
        let reserve_rate = fee_rate_sats_per_vb.unwrap_or(5);
        let _ = validate_bond_fee(Some(reserve_rate), 500, amount_sats).map_err(GuiError::from)?;

        let (_op, auth) = self.bond_begin(password, "fidelity bond funding").await?;
        if !Mixdepth(source_mixdepth).is_valid_for(auth.mixdepth_count) {
            return Err(GuiError::invalid("Invalid source pocket for funding bond."));
        }
        // re-derive the timelock address for this lockdate in
        // this call and require an exact match with the supplied address.
        let derived = auth
            .client
            .get_timelock_address(&auth.walletname, &auth.token, lockdate.trim())
            .await
            .map_err(GuiError::from)?;
        let destination = crate::fidelity_bond::verify_bond_fund_destination(
            &derived,
            addr,
            lockdate.trim(),
            auth.network,
        )
        .map_err(GuiError::from)?;

        let utxos = auth
            .client
            .list_utxos(&auth.walletname, &auth.token)
            .await
            .map_err(GuiError::from)?;
        // Single-deposit, fail-closed on unknown daemon state.
        crate::fidelity_bond::bond_funded_state(
            Some(&coins_from_jm_utxos(&utxos)),
            &destination,
        )
        .require_not_funded()
        .map_err(GuiError::from)?;

        let pending_locked: HashSet<String> = self
            .pending_unknown_for(&auth.local_name)
            .iter()
            .flat_map(|p| p.input_utxo_ids.iter().cloned())
            .collect();
        // Classify daemon coins against this wallet so cleaner
        // (receive-chain) and change groups are never merged, and use
        // the same eligibility as Mix (unfrozen, non-bond, at least 5
        // confirmations — a 1-confirmation coin is never chosen).
        let classified = {
            let snapshot = self.with_unlocked(|u| Ok(u.wallet.snapshot()))?;
            classified_from_jm_utxos(&snapshot, &utxos)
        };
        let Some((chosen_ids, fee_estimate)) = select_bond_fund_inputs(
            &classified,
            source_mixdepth,
            amount_sats,
            reserve_rate,
            &pending_locked,
        )?
        else {
            return Err(GuiError::invalid(
                "The source pocket does not have enough eligible coins in a single coin group to fund this bond plus its network fee. Eligible coins are unfrozen, non-bond and at least 5 confirmations old, and cleaner/change groups are never combined. Receive coins, wait for confirmations, Sync, or choose another pocket.",
            ));
        };

        let txfee = fee_rate_sats_per_vb.map(|r| r.saturating_mul(1_000));
        let req = crate::jm_client::DirectSendRequest {
            mixdepth: source_mixdepth,
            amount_sats,
            destination: destination.clone(),
            txfee,
            input_utxos: Some(chosen_ids),
            rbf: Some(true),
        };
        let res = self.bond_direct_send(&auth, &req).await?;
        if let Ok(wname) = self.with_unlocked(|u| Ok(u.name.clone())) {
            self.record_pending_activity(
                &wname,
                crate::activity::LocalPendingActivity {
                    txid: res.txid.clone(),
                    direction: "bond".into(),
                    amount_sats,
                    fee_sats: res.fee_sats,
                    source_mixdepth: Some(source_mixdepth),
                    dest_mixdepth: None,
                    destination: Some(destination.clone()),
                    timestamp: now_unix_secs(),
                    label: Some(format!("Fidelity bond (from Pocket {source_mixdepth})")),
                },
            );
        }
        if let Ok(updated) = auth.client.list_utxos(&auth.walletname, &auth.token).await {
            self.bond_refresh_coins(&auth, updated);
        }
        Ok(FundBondOutcome {
            warning: bond_economics_warning(amount_sats, fee_estimate),
            result: crate::fidelity_bond::FundBondResult {
                txid: res.txid,
                address: destination,
                lockdate: lockdate.trim().to_string(),
                source_mixdepth,
                amount_sats,
                fee_sats: res.fee_sats,
            },
        })
    }

    /// Sweep an expired fidelity bond to a fresh address in the chosen
    /// pocket (Pocket 0 included when the user explicitly picks it).
    pub async fn sweep_expired_fidelity_bond(
        &self,
        password: &str,
        utxo_id: &str,
        destination_mixdepth: u32,
        fee_rate_sats_per_vb: Option<u64>,
    ) -> Result<crate::fidelity_bond::SweepBondResult, GuiError> {
        self.sweep_expired_fidelity_bond_with_destination(
            password,
            utxo_id,
            destination_mixdepth,
            fee_rate_sats_per_vb,
            None,
        )
        .await
    }

    /// Sweep with an optional external destination (UI sends
    /// `externalAddress` only when typed). Absent/blank = fresh unused
    /// receive address in `destination_mixdepth`, allocated by the
    /// daemon wallet. Present = validated for network/script
    /// (`validate_bond_sweep_destination`) and bound into this call's
    /// broadcast exactly as confirmed; result returns txid + destination.
    pub async fn sweep_expired_fidelity_bond_with_destination(
        &self,
        password: &str,
        utxo_id: &str,
        destination_mixdepth: u32,
        fee_rate_sats_per_vb: Option<u64>,
        external_address: Option<&str>,
    ) -> Result<crate::fidelity_bond::SweepBondResult, GuiError> {
        let uid = utxo_id.trim();
        if uid.is_empty() {
            return Err(GuiError::invalid("Fidelity bond UTXO id is required."));
        }
        let (network, md_count) =
            self.with_unlocked(|u| Ok((u.wallet.network, u.wallet.mixdepth_count)))?;
        let external = crate::fidelity_bond::validate_bond_sweep_destination(
            external_address,
            network,
        )
        .map_err(GuiError::from)?;
        if external.is_none() && !Mixdepth(destination_mixdepth).is_valid_for(md_count) {
            return Err(GuiError::invalid(format!(
                "Destination pocket for sweeping an expired bond must be Pocket 0 to {}.",
                md_count.saturating_sub(1)
            )));
        }
        let (_op, auth) = self.bond_begin(password, "fidelity bond sweep").await?;
        let utxos = auth
            .client
            .list_utxos(&auth.walletname, &auth.token)
            .await
            .map_err(GuiError::from)?;
        let bond = utxos
            .iter()
            .find(|u| u.utxo == uid)
            .ok_or_else(|| GuiError::invalid("Fidelity bond UTXO was not found in the wallet."))?;
        let locktime_str = bond.locktime.as_deref().filter(|s| !s.trim().is_empty()).ok_or_else(|| {
            GuiError::invalid("Selected UTXO is not a fidelity bond.")
        })?;
        let locktime_unix = crate::fidelity_bond::parse_jm_locktime(locktime_str).ok_or_else(|| {
            GuiError::invalid("Could not parse fidelity bond locktime.")
        })?;
        let now_unix = crate::scan_window::now_unix_seconds() as i64;
        if !crate::fidelity_bond::is_locktime_expired(locktime_unix, now_unix) {
            return Err(GuiError::invalid(format!(
                "This fidelity bond is still timelocked until {} (plus a 2-hour Bitcoin BIP113 median-time safety margin).",
                crate::fidelity_bond::format_utc_date(locktime_unix)
            )));
        }
        if bond.frozen {
            return Err(GuiError::invalid(
                "This fidelity bond UTXO is frozen \u{2014} unfreeze it in Coins before sweeping.",
            ));
        }
        let bond_value = bond.value;
        let _ = validate_bond_fee(fee_rate_sats_per_vb, 200, bond_value)
            .map_err(GuiError::from)?;

        let destination = match external {
            Some(addr) => addr,
            None => auth
                .client
                .new_address(&auth.walletname, &auth.token, Mixdepth(destination_mixdepth))
                .await
                .map_err(GuiError::from)?,
        };
        let txfee = fee_rate_sats_per_vb.map(|r| r.saturating_mul(1_000));
        let req = crate::jm_client::DirectSendRequest {
            mixdepth: 0,
            amount_sats: 0,
            destination: destination.clone(),
            txfee,
            input_utxos: Some(vec![uid.to_string()]),
            rbf: Some(true),
        };
        let res = self.bond_direct_send(&auth, &req).await?;
        if let Ok(updated) = auth.client.list_utxos(&auth.walletname, &auth.token).await {
            self.bond_refresh_coins(&auth, updated);
        }
        Ok(crate::fidelity_bond::SweepBondResult {
            txid: res.txid,
            destination,
            destination_mixdepth,
            amount_sats: bond_value,
            fee_sats: res.fee_sats,
        })
    }

    /// Re-register a fidelity bond lock month (`YYYY-MM`, past or future) so a user who
    /// restored from a seed on a new PC can rediscover their bond.
    pub async fn recover_fidelity_bond_month(
        &self,
        password: &str,
        lockdate: &str,
    ) -> Result<crate::fidelity_bond::FidelityBondSummaryView, GuiError> {
        let _ = crate::fidelity_bond::validate_lockdate(lockdate).map_err(GuiError::from)?;
        let lockdate_norm = lockdate.trim().to_string();
        let (_op, auth) = self.bond_begin(password, "fidelity bond recovery").await?;
        let address = auth
            .client
            .get_timelock_address(&auth.walletname, &auth.token, &lockdate_norm)
            .await
            .map_err(GuiError::from)?;
        let address =
            crate::fidelity_bond::validate_timelock_address_for_network(&address, auth.network)
                .map_err(GuiError::from)?;
        let record = crate::fidelity_bond::FidelityBondRecord {
            lockdate: lockdate_norm,
            address,
            created_height: None,
            network: auth.network.to_string(),
            created_at_unix: crate::scan_window::now_unix_seconds() as i64,
        };
        crate::fidelity_bond::upsert_bond_record(&auth.wallet_path, record)
            .map_err(GuiError::from)?;
        drop(_op);
        self.fidelity_bond_summary().await
    }

    /// Maker earnings outcome: unavailable is distinguished
    /// from a genuinely empty report, never shown as "0 CoinJoins".
    pub async fn yieldgen_report_outcome(
        &self,
    ) -> Result<crate::fidelity_bond::YieldgenReportOutcome, GuiError> {
        let token = self.with_unlocked(|u| Ok(u.jm_token.clone()))?;
        let Some(token) = token else {
            return Ok(crate::fidelity_bond::YieldgenReportOutcome::Unavailable {
                reason: "no JoinMarket session yet".into(),
            });
        };
        let client = {
            let sync = self.sync.lock().await;
            match sync.jm.client() {
                Ok(c) => c,
                Err(_) => {
                    return Ok(crate::fidelity_bond::YieldgenReportOutcome::Unavailable {
                        reason: "JoinMarket daemon unavailable".into(),
                    })
                }
            }
        };
        let walletname = self
            .with_unlocked(|u| Ok(u.jm_walletname.clone()))
            .ok()
            .flatten()
            .unwrap_or_default();
        let active = if walletname.is_empty() {
            token.clone()
        } else {
            self.fresh_jm_token(&client, &walletname, &token).await
        };
        let first = client.get_yieldgen_report_outcome(&active).await;
        if let crate::fidelity_bond::YieldgenReportOutcome::Unavailable { ref reason } = first {
            if !walletname.is_empty() && crate::jm_client::is_token_expired_message(reason) {
                if let Some(refreshed) = self
                    .force_refresh_jm_token(&client, &walletname, &active)
                    .await
                {
                    return Ok(client.get_yieldgen_report_outcome(&refreshed).await);
                }
            }
        }
        Ok(first)
    }

    /// Fetch Maker earnings history. Unavailable is an error with an
    /// explicit message, not a fabricated empty report .
    pub async fn yieldgen_report(&self) -> Result<crate::fidelity_bond::YieldgenReportView, GuiError> {
        match self.yieldgen_report_outcome().await? {
            crate::fidelity_bond::YieldgenReportOutcome::Available(report) => Ok(report),
            outcome @ crate::fidelity_bond::YieldgenReportOutcome::Unavailable { .. } => {
                let mut e = GuiError::new(
                    GuiErrorKind::BackendUnavailable,
                    outcome.display_message(),
                );
                e.code = "yieldgen_unavailable".into();
                Err(e)
            }
        }
    }

    // ----- Auto-Mix (Tumbler) ------------------------------------------------
    //
    // The plan runs in the daemon for hours or days. This session only
    // creates/starts/stops it and mirrors its status. The destination is
    // always a fresh address of this wallet's final pocket, allocated
    // here; the user never supplies one. Auto-Mix is mutually exclusive
    // with single Mix, Maker Offer, Send, and Sync (checked in
    // `begin_operation` from the cached plan, and again by the daemon,
    // whose refusal message is surfaced unchanged).

    /// Daemon auth for a tumbler call. With `allow_locked`, the retained
    /// daemon session may be used while the GUI is locked (quit and
    /// post-lock refresh only; never to return plan data to the UI).
    async fn tumbler_auth(
        &self,
        allow_locked: bool,
    ) -> Result<(
        crate::jm_client::JmClient,
        String,
        String,
        String,
        u32,
    ), GuiError> {
        let (local_name, token, walletname, destination_mixdepth) = if allow_locked {
            // Read directly: enforcing auto-lock here would defeat the
            // quit/refresh paths that must work while locked or idle.
            let direct = self.unlocked.lock().ok().and_then(|g| {
                g.as_ref().map(|u| {
                    (
                        u.name.clone(),
                        u.jm_token.clone(),
                        u.jm_walletname.clone(),
                        u.tumbler_status
                            .as_ref()
                            .map(|plan| plan.destination_mixdepth)
                            .unwrap_or_else(|| {
                                crate::tumbler::destination_mixdepth(&u.wallet)
                            }),
                    )
                })
            });
            match direct {
                Some(v) => v,
                None => {
                    let local_name = self
                        .tumbler_running_wallet_name()
                        .ok_or_else(GuiError::wallet_locked)?;
                    let (token, walletname) = match self.remembered_jm_session() {
                        Some((t, n)) => (Some(t), Some(n)),
                        None => (None, None),
                    };
                    (
                        local_name,
                        token,
                        walletname,
                        crate::tumbler::TUMBLER_DESTINATION_MIXDEPTH,
                    )
                }
            }
        } else {
            self.with_unlocked(|u| {
                Ok((
                    u.name.clone(),
                    u.jm_token.clone(),
                    u.jm_walletname.clone(),
                    u.tumbler_status
                        .as_ref()
                        .map(|plan| plan.destination_mixdepth)
                        .unwrap_or_else(|| crate::tumbler::destination_mixdepth(&u.wallet)),
                ))
            })?
        };
        let walletname = match walletname {
            Some(n) => n,
            None => jm_walletname_for(&local_name).unwrap_or_else(|_| LEGACY_JM_WALLETNAME_FALLBACK.into()),
        };
        let token = match token {
            Some(t) => Some(t),
            None => self
                .remembered_jm_session()
                .filter(|(_, n)| *n == walletname)
                .map(|(t, _)| t),
        };
        let token = token.ok_or_else(|| {
            let mut e = GuiError::new(
                GuiErrorKind::BackendUnavailable,
                "No JoinMarket session yet — Sync the wallet first, then try Auto-Mix again.",
            );
            e.code = "jm_session_required".into();
            e
        })?;
        let client = {
            let sync = self.sync.lock().await;
            sync.jm.client().map_err(tumbler_error)?
        };
        Ok((client, token, walletname, local_name, destination_mixdepth))
    }

    /// Mirror a plan (or its absence) into the session cache and the
    /// running-plan flag that protects lock/sleep/quit handling.
    fn cache_tumbler_plan(&self, local_name: &str, plan: Option<&TumblerPlanView>) {
        match plan {
            Some(plan) if plan.is_running() => self.set_tumbler_running(Some(local_name)),
            _ => {
                if self.tumbler_running_wallet_name().as_deref() == Some(local_name) {
                    self.set_tumbler_running(None);
                }
            }
        }
        if let Ok(mut g) = self.unlocked.lock() {
            if let Some(u) = g.as_mut() {
                if u.name == local_name {
                    u.tumbler_status = plan.cloned();
                }
            }
        }
    }

    fn cached_tumbler_plan(&self) -> Option<TumblerPlanView> {
        self.unlocked
            .lock()
            .ok()
            .and_then(|g| g.as_ref().and_then(|u| u.tumbler_status.clone()))
    }

    /// Backend/Tor/network guards shared by plan creation and start,
    /// mirroring single Mix: fail closed unless Tor, Neutrino, and
    /// jmwalletd are ready and verifiably on the wallet network.
    async fn tumbler_backend_guards(&self, context: &str) -> Result<(), GuiError> {
        let network = self.with_unlocked(|u| Ok(u.wallet.network))?;
        Self::mix_network_guard(network)?;
        let status = self.backend_status().await;
        Self::mix_backend_guard(&status)?;
        self.verify_daemon_network(network, context).await?;
        self.require_tor_bootstrapped(context).await?;
        self.enforce_scan_override_scope().await?;
        Ok(())
    }

    /// Create an Auto-Mix plan (preview): allocate one fresh final-pocket
    /// destination of this wallet and ask the daemon to build the plan.
    /// Nothing runs until [`Self::tumbler_start`].
    pub async fn tumbler_create_plan(
        &self,
        parameters: Option<TumblerParameters>,
        force: bool,
    ) -> Result<TumblerPlanView, GuiError> {
        self.tumbler_create_plan_with_target(parameters, force, None)
            .await
    }

    /// Like [`Self::tumbler_create_plan`], with an optional target
    /// pocket the plan sweeps into. The destination is still a fresh
    /// unused wallet-owned address allocated in wallet-core from
    /// that pocket — never user-typed, never the shown Receive
    /// address. `parameters.schedule_preset` (`standard` / `faster`
    /// `maximum_privacy`) expands to real schedule parameters.
    pub async fn tumbler_create_plan_with_target(
        &self,
        parameters: Option<TumblerParameters>,
        force: bool,
        target_mixdepth: Option<u32>,
    ) -> Result<TumblerPlanView, GuiError> {
        Ok(self
            .tumbler_create_plan_detailed(parameters, force, target_mixdepth)
            .await?
            .plan)
    }

    /// Create with eligibility/warnings/preset hints/fee fields surfaced.
    pub async fn tumbler_create_plan_detailed(
        &self,
        parameters: Option<TumblerParameters>,
        force: bool,
        target_mixdepth: Option<u32>,
    ) -> Result<TumblerCreateResult, GuiError> {
        if let Some(params) = &parameters {
            params.validate().map_err(tumbler_error)?;
            params.expanded().map_err(tumbler_error)?;
        }
        if let Some(target) = target_mixdepth {
            self.with_unlocked(|u| {
                crate::tumbler::destination_mixdepth_for(&u.wallet, Some(target))?;
                Ok(())
            })?;
        }
        let _op = self.begin_operation(OperationKind::Tumbler)?;
        if self
            .cached_tumbler_plan()
            .is_some_and(|plan| plan.is_running())
        {
            return Err(GuiError::invalid(
                "Auto-Mix is already running — stop it before creating a new plan.",
            ));
        }
        self.tumbler_backend_guards("Auto-Mix").await?;
        let (client, token, walletname, local_name, _) = self.tumbler_auth(false).await?;
        // Refuse before allocating (and burning) a destination when the
        // daemon would refuse anyway: a running plan, a pending plan
        // without force, or an unreachable daemon.
        match client.tumbler_status(&walletname, &token).await {
            Ok(Some(existing)) => {
                let running = existing.is_running();
                let pending = existing.status.eq_ignore_ascii_case("pending");
                self.cache_tumbler_plan(&local_name, Some(&existing));
                if running {
                    return Err(GuiError::invalid(
                        "Auto-Mix is already running — stop it before creating a new plan.",
                    ));
                }
                if pending && !force {
                    return Err(GuiError::invalid(
                        "An Auto-Mix plan is already waiting to start. Start it, delete it, or create a new plan to replace it.",
                    ));
                }
            }
            Ok(None) => {}
            Err(e) => return Err(tumbler_error(e)),
        }
        // creating with different parameters than the bound
        // pending plan invalidates the old binding immediately.
        {
            let params_now = parameters.clone().unwrap_or_default();
            if let Ok(mut g) = self.tumbler_binding.lock() {
                if let Some((name, binding, bound_params)) = g.as_ref() {
                    if *name == local_name
                        && crate::tumbler::tumbler_parameters_hash(&params_now)
                            != binding.parameters_hash
                    {
                        let _ = bound_params;
                        *g = None;
                    }
                }
            }
        }
        // eligibility: unfrozen, non-bond, >=5 confirmations,
        // reaching the minimum CoinJoin amount.
        let eligibility = self.with_unlocked(|u| {
            if !u.synced {
                return Err(GuiError::invalid(
                    "Sync the wallet before creating an Auto-Mix plan, so its coins and fresh addresses are known.",
                ));
            }
            let flat: Vec<CoinRef> = self
                .coins_excluding_pending_unknown(&u.name, &u.coins)
                .iter()
                .map(|c| c.coin.clone())
                .collect();
            Ok(crate::tumbler::tumbler_eligibility(
                &flat,
                parameters.as_ref().and_then(|p| p.mincjamount_sats),
            ))
        })?;
        if !eligibility.eligible {
            return Err(GuiError::invalid(eligibility.message.clone()));
        }
        // target warning vs highest funded eligible source pocket.
        let mut warnings: Vec<String> = Vec::new();
        {
            let (target, highest) = self.with_unlocked(|u| {
                let target = crate::tumbler::destination_mixdepth_for(&u.wallet, target_mixdepth)?;
                let highest = u
                    .coins
                    .iter()
                    .filter(|c| crate::mix::coin_is_mix_eligible(&c.coin))
                    .map(|c| c.coin.mixdepth)
                    .max();
                Ok((target, highest))
            })?;
            if let Some(w) = crate::tumbler::tumbler_destination_warning(target, highest) {
                warnings.push(w);
            }
        }
        let (destination, destination_mixdepth) =
            self.tumbler_destination_for_create(&local_name, target_mixdepth)?;
        let params_for_binding = parameters.clone().unwrap_or_default();
        let mut plan = match self
            .call_jm_with_refresh(&client, &walletname, &token, |c, w, t| {
                let dest = destination.clone();
                let params = parameters.clone();
                async move {
                    c.tumbler_create_plan(
                        w,
                        &t,
                        std::slice::from_ref(&dest),
                        params.as_ref(),
                        force,
                    )
                    .await
                }
            })
            .await
        {
            Ok(plan) => plan,
            Err(e) => {
                // Transport-error reconciliation: if the daemon did
                // create the plan for our destination, adopt + bind it
                // instead of reporting a failure the user might retry
                // into a second plan.
                match self
                    .call_jm_with_refresh(&client, &walletname, &token, |c, w, t| async move {
                        c.tumbler_status(w, &t).await
                    })
                    .await
                {
                    Ok(Some(existing))
                        if existing.destinations.iter().any(|d| d == &destination) =>
                    {
                        existing
                    }
                    _ => return Err(tumbler_error(e)),
                }
            }
        };
        plan.destination_mixdepth = destination_mixdepth;
        plan.refresh_derived();
        // Bind Start to this exact plan/destination/parameters, with
        // the longer Auto-Mix TTL (see TUMBLER_BINDING_TTL_SECONDS).
        if let Ok(mut g) = self.tumbler_binding.lock() {
            let mut binding = crate::tumbler::TumblerPlanBinding::new(
                &plan,
                &destination,
                destination_mixdepth,
                &params_for_binding,
                crate::scan_window::now_unix_seconds() as i64,
            );
            binding.ttl_seconds = TUMBLER_BINDING_TTL_SECONDS;
            *g = Some((local_name.clone(), binding, params_for_binding));
        }
        if let Ok(mut g) = self.tumbler_reusable_destination.lock() {
            *g = Some((
                local_name.clone(),
                destination.clone(),
                destination_mixdepth,
            ));
        }
        if let Ok(mut g) = self.tumbler_last_warnings.lock() {
            *g = warnings.clone();
        }
        self.cache_tumbler_plan(&local_name, Some(&plan));
        Ok(TumblerCreateResult {
            fee_estimate_sats: plan.fee_estimate_sats,
            fee_cap_sats: plan.fee_cap_sats,
            plan,
            warnings,
            eligibility,
            preset_hints: crate::tumbler::tumbler_schedule_presets().into_iter().collect(),
        })
    }

    /// Destination for a new plan: reuse the previous plan's
    /// never-shown, still-unused destination when wallet and target
    /// pocket match (expiry or a settings edit must not burn a fresh
    /// address on every recreate; the address was disclosed only to
    /// the local daemon in a plan that never started). Otherwise
    /// allocate a fresh unused wallet-owned address as before. A
    /// candidate that now holds a coin is never reused.
    fn tumbler_destination_for_create(
        &self,
        local_name: &str,
        target_mixdepth: Option<u32>,
    ) -> Result<(String, u32), GuiError> {
        self.with_unlocked(|u| {
            let target_md =
                crate::tumbler::destination_mixdepth_for(&u.wallet, target_mixdepth)?;
            let known: HashSet<String> =
                u.coins.iter().map(|c| c.coin.address.clone()).collect();
            let candidate = self
                .tumbler_reusable_destination
                .lock()
                .ok()
                .and_then(|g| g.clone())
                .filter(|(name, _, md)| name == local_name && *md == target_md)
                .map(|(_, addr, _)| addr)
                .or_else(|| {
                    self.tumbler_binding
                        .lock()
                        .ok()
                        .and_then(|g| g.clone())
                        .filter(|(name, binding, _)| {
                            name == local_name
                                && binding.destination_mixdepth == target_md
                        })
                        .map(|(_, binding, _)| binding.destination)
                });
            if let Some(addr) = candidate {
                if !known.contains(&addr) {
                    return Ok((addr, target_md));
                }
                if let Ok(mut g) = self.tumbler_reusable_destination.lock() {
                    *g = None;
                }
            }
            crate::tumbler::allocate_tumbler_destination_to(
                &mut u.wallet,
                &u.path,
                &known,
                Some(target_md),
            )
        })
    }

    /// Edit hook: any Auto-Mix settings edit in the UI invalidates the
    /// pending plan binding, so Start refuses until the plan is
    /// recreated with the new settings. The unused destination is kept
    /// for that recreate instead of being burned.
    pub fn tumbler_invalidate_plan_binding(&self) {
        let previous = self
            .tumbler_binding
            .lock()
            .ok()
            .and_then(|mut g| g.take());
        if let Some((name, binding, _)) = previous {
            if let Ok(mut g) = self.tumbler_reusable_destination.lock() {
                *g = Some((name, binding.destination, binding.destination_mixdepth));
            }
        }
    }

    /// Last Auto-Mix create warnings (target pocket etc.).
    pub fn tumbler_last_warnings(&self) -> Vec<String> {
        self.tumbler_last_warnings
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    /// Start the pending Auto-Mix plan. The password is verified exactly
    /// like single Mix (local wallet re-unlock, then JoinMarket unlock)
    /// and is not retained; the daemon runner holds what it needs.
    pub async fn tumbler_start(
        &self,
        password: &str,
    ) -> Result<TumblerPlanView, GuiError> {
        self.tumbler_start_with_parameters(password, None).await
    }

    /// Start, verifying the binding against the parameters the UI
    /// currently shows (when supplied): any edit since create refuses.
    pub async fn tumbler_start_with_parameters(
        &self,
        password: &str,
        parameters: Option<TumblerParameters>,
    ) -> Result<TumblerPlanView, GuiError> {
        check_password(password)?;
        let _op = self.begin_operation(OperationKind::Tumbler)?;
        let generation = self.lock_generation.load(Ordering::SeqCst);
        if self
            .cached_tumbler_plan()
            .is_some_and(|plan| plan.is_running())
        {
            return Err(GuiError::invalid("Auto-Mix is already running."));
        }
        self.tumbler_backend_guards("Auto-Mix").await?;
        let (wallet_path, walletname, local_name, passphrase, wallet_network) =
            self.with_unlocked(|u| {
                Ok((
                    u.path.clone(),
                    u.jm_walletname.clone().unwrap_or_else(|| {
                        jm_walletname_for(&u.name).unwrap_or_else(|_| LEGACY_JM_WALLETNAME_FALLBACK.into())
                    }),
                    u.name.clone(),
                    Zeroizing::new(u.wallet.bip39_passphrase_value().to_string()),
                    u.wallet.network,
                ))
            })?;
        // Re-unlock the local wallet with the provided password (not stored).
        let wallet =
            UnlockedWallet::unlock_with_passphrase(&wallet_path, password, &passphrase)
                .map_err(GuiError::from)?;
        Self::mix_network_guard(wallet.network)?;
        if wallet.network != wallet_network {
            return Err(GuiError::invalid(
                "wallet network changed — create the Auto-Mix plan again",
            ));
        }
        let client = {
            let sync = self.sync.lock().await;
            sync.jm.client().map_err(tumbler_error)?
        };
        client.session().await.map_err(|_| {
            GuiError::new(
                GuiErrorKind::BackendUnavailable,
                "JoinMarket daemon is not responding. It may be busy scanning addresses; wait until Neutrino is idle, or restart the daemon.",
            )
        })?;
        let phrase = wallet.mnemonic.phrase_zeroizing();
        let allow_recover = self.begin_jm_recover(&walletname);
        let token = match self.jm_unlock_or_recover_session(
            &client,
            &walletname,
            password,
            &phrase,
            &passphrase,
            allow_recover,
        )
        .await
        {
            Ok(token) => {
                self.finish_jm_recover(allow_recover, false, true);
                token
            }
            Err(e) => {
                let timed_out = jm_recover_timed_out(&e.message);
                self.finish_jm_recover(allow_recover, timed_out, false);
                return Err(e);
            }
        };
        self.remember_jm_session(&token, &walletname);
        let _ = self.with_unlocked(|u| {
            if u.name == local_name {
                u.jm_token = Some(token.clone());
                u.jm_walletname = Some(walletname.clone());
            }
            Ok(())
        });
        // Auto-Mix runs taker rounds inside the daemon, which refuses to
        // start when cmtdata/commitments.json is missing. Initialize it
        // through the same official, fail-closed check Single Mix uses
        // (imported seeds with only chain-reconstructed history included).
        let data_dir = {
            let sync = self.sync.lock().await;
            sync.jm
                .config()
                .data_dir
                .clone()
                .unwrap_or_else(jm_data_dir)
        };
        if let Err(e) = ensure_commitment_history_for_mix(&data_dir, &walletname) {
            return Err(commitment_history_error(e));
        }
        // Start is bound to the previewed plan/destination/
        // parameters within its TTL. No binding (settings edited, plan
        // created in an earlier session, expired) refuses with a
        // recreate-the-plan message — never a silent stale start.
        {
            let bound = self
                .tumbler_binding
                .lock()
                .ok()
                .and_then(|g| g.clone())
                .filter(|(name, _, _)| *name == local_name);
            let Some((_name, binding, bound_params)) = bound else {
                return Err(GuiError::invalid(
                    "This Auto-Mix plan was not previewed in this session, or its settings changed. Discard it and create a fresh plan so coins and settings are re-checked.",
                ));
            };
            let current = client
                .tumbler_status(&walletname, &token)
                .await
                .map_err(tumbler_error)?
                .ok_or_else(|| {
                    GuiError::invalid(
                        "No Auto-Mix plan exists on the daemon \u{2014} create a plan first.",
                    )
                })?;
            let verify_params = parameters.as_ref().unwrap_or(&bound_params);
            binding
                .verify_start(
                    &current,
                    verify_params,
                    crate::scan_window::now_unix_seconds() as i64,
                )
                .map_err(GuiError::from)?;
            if current.destination_mixdepth != binding.destination_mixdepth
                && current.destinations.iter().all(|d| d != &binding.destination)
            {
                return Err(GuiError::invalid(
                    "Auto-Mix destination changed since this plan was created; discard the plan and create a new one.",
                ));
            }
            // Preflight the starting taker phase for PoDLE exhaustion so Auto-Mix
            // fails fast with a plain Refresh-coins fix instead of burning 30/60/90 min retries.
            if let Some(first_taker) = current
                .phases
                .iter()
                .find(|p| p.kind == "taker_coinjoin" && p.mixdepth.is_some())
            {
                let start_md = first_taker.mixdepth.unwrap_or(0);
                let start_amt = first_taker.amount.unwrap_or(0);
                let used = crate::podle::load_used_commitments(&data_dir);
                if let Ok(preflight) = self.with_unlocked(|u| {
                    let usable = self.coins_excluding_pending_unknown(&u.name, &u.coins);
                    Ok(crate::podle::check_pocket_podle_eligibility(
                        &u.wallet,
                        &usable,
                        used.as_ref(),
                        start_md,
                        start_amt,
                    ))
                }) {
                    if !preflight.eligible
                        && preflight.reason == Some(crate::podle::PodleBlockReason::AttemptsExhausted)
                    {
                        let mut err = GuiError::new(
                            GuiErrorKind::Hygiene,
                            format!(
                                "Pocket {start_md} coins have used all mix attempts and need a quick refresh before Auto-Mix can start."
                            ),
                        );
                        err.code = "PODLE_EXHAUSTED".into();
                        return Err(err);
                    }
                }
            }
        }
        if self.lock_generation.load(Ordering::SeqCst) != generation
            || !self.gui_unlocked_is(&local_name)
        {
            self.remember_jm_session(&token, &walletname);
            return Err(GuiError::wallet_locked());
        }
        // The daemon enforces mutual exclusion with CoinJoin/maker here;
        // its refusal message is surfaced (scrubbed) unchanged in meaning.
        if let Err(e) = self
            .call_jm_with_refresh(&client, &walletname, &token, |c, walletname, token| async move {
                c.tumbler_start(&walletname, &token).await
            })
            .await
        {
            // transport-error reconciliation via status.
            let status_result = client.tumbler_status(&walletname, &token).await;
            let (status_opt, query_ok) = match &status_result {
                Ok(plan) => (plan.as_ref(), true),
                Err(_) => (None, false),
            };
            match crate::tumbler::reconcile_tumbler_start(status_opt, query_ok) {
                crate::tumbler::TumblerReconcile::AdoptRunning { .. } => {
                    // Fall through to the running-plan readback below.
                }
                crate::tumbler::TumblerReconcile::NotRunning => {
                    return Err(tumbler_error(e));
                }
                crate::tumbler::TumblerReconcile::StillUnknown => {
                    // Treat as running for safety (sleep/mutual exclusion).
                    self.set_tumbler_running(Some(&local_name));
                    if let Ok(mut g) = self.tumbler_reusable_destination.lock() {
                        *g = None;
                    }
                    let mut err = GuiError::new(
                        GuiErrorKind::BackendUnavailable,
                        "Auto-Mix start outcome is unknown \u{2014} the plan may already be running. Check Auto-Mix status before doing anything else; do not start it again.",
                    );
                    err.code = "tumbler_start_unknown".into();
                    err.unknown_outcome = true;
                    err.outcome_unknown = true;
                    return Err(err);
                }
            }
        }
        // From here the plan is running even if reading it back fails:
        // lock/sleep/quit protections must already be in force. The
        // destination may now receive coins, so it is never reused.
        self.set_tumbler_running(Some(&local_name));
        if let Ok(mut g) = self.tumbler_reusable_destination.lock() {
            *g = None;
        }
        match client.tumbler_status(&walletname, &token).await {
            Ok(Some(mut plan)) => {
                plan.destination_mixdepth = self
                    .cached_tumbler_plan()
                    .map(|cached| cached.destination_mixdepth)
                    .unwrap_or_else(|| {
                        self.with_unlocked(|u| {
                            Ok(crate::tumbler::destination_mixdepth(&u.wallet))
                        })
                        .unwrap_or(crate::tumbler::TUMBLER_DESTINATION_MIXDEPTH)
                    });
                plan.refresh_derived();
                self.cache_tumbler_plan(&local_name, Some(&plan));
                Ok(plan)
            }
            _ => match self.cached_tumbler_plan() {
                Some(mut plan) => {
                    // Start was accepted (202); report the cached plan as
                    // running rather than claiming the start failed.
                    plan.status = "running".into();
                    plan.stale = false;
                    plan.refresh_derived();
                    self.cache_tumbler_plan(&local_name, Some(&plan));
                    Ok(plan)
                }
                None => Err(GuiError::new(
                    GuiErrorKind::BackendUnavailable,
                    "Auto-Mix started, but its status could not be read — check Auto-Mix status before doing anything else.",
                )),
            },
        }
    }

    /// Current Auto-Mix plan, or `None` when the daemon has no plan for
    /// this wallet. Daemon failures are errors, never an invented `None`.
    pub async fn tumbler_status(&self) -> Result<Option<TumblerPlanView>, GuiError> {
        if self.auto_lock_deferred_by_activity() {
            self.touch_activity();
        }
        self.tumbler_status_inner(false).await
    }

    async fn tumbler_status_inner(
        &self,
        allow_locked: bool,
    ) -> Result<Option<TumblerPlanView>, GuiError> {
        let (client, token, walletname, local_name, destination_mixdepth) =
            self.tumbler_auth(allow_locked).await?;
        let plan = self
            .call_jm_with_refresh(&client, &walletname, &token, |c, w, t| async move {
                c.tumbler_status(w, &t).await
            })
            .await
            .map_err(tumbler_error)?;
        match plan {
            Some(mut plan) => {
                plan.destination_mixdepth = destination_mixdepth;
                plan.refresh_derived();
                self.cache_tumbler_plan(&local_name, Some(&plan));
                Ok(Some(plan))
            }
            None => {
                self.cache_tumbler_plan(&local_name, None);
                if let Ok(mut g) = self.tumbler_binding.lock() {
                    if g.as_ref().is_some_and(|(name, _, _)| *name == local_name) {
                        *g = None;
                    }
                }
                Ok(None)
            }
        }
    }

    /// Resume Auto-Mix after a user-confirmed "Refresh coins" reaches 5 confirmations.
    ///
    /// Uses the existing unlocked JoinMarket session token (never requires storing
    /// a password in the UI). Deletes any failed plan, creates a fresh plan for the
    /// remaining funded pockets, and starts it immediately.
    pub async fn tumbler_resume_after_refresh(
        &self,
        target_mixdepth: Option<u32>,
        parameters: Option<TumblerParameters>,
    ) -> Result<TumblerPlanView, GuiError> {
        self.touch_activity();
        self.tumbler_backend_guards("Auto-Mix").await?;
        let (client, token, walletname, local_name, _dest_md) = self.tumbler_auth(false).await?;
        // Remove any prior terminal plan before creating the continuation plan.
        if let Ok(Some(existing)) = self
            .call_jm_with_refresh(&client, &walletname, &token, |c, w, t| async move {
                c.tumbler_status(w, &t).await
            })
            .await
        {
            if existing.is_running() {
                return Ok(existing);
            }
            let _ = self
                .call_jm_with_refresh(&client, &walletname, &token, |c, w, t| async move {
                    c.tumbler_delete_plan(w, &t).await
                })
                .await;
        }
        let created = self
            .tumbler_create_plan_detailed(parameters.clone(), true, target_mixdepth)
            .await?
            .plan;
        // Verify PoDLE preflight on the new plan's starting pocket before launching.
        let data_dir = self.jm_data_dir_best_effort();
        if let Some(first_taker) = created
            .phases
            .iter()
            .find(|p| p.kind == "taker_coinjoin" && p.mixdepth.is_some())
        {
            let start_md = first_taker.mixdepth.unwrap_or(0);
            let start_amt = first_taker.amount.unwrap_or(0);
            let used = crate::podle::load_used_commitments(&data_dir);
            let preflight = self.with_unlocked(|u| {
                let usable = self.coins_excluding_pending_unknown(&u.name, &u.coins);
                Ok(crate::podle::check_pocket_podle_eligibility(
                    &u.wallet,
                    &usable,
                    used.as_ref(),
                    start_md,
                    start_amt,
                ))
            })?;
            if !preflight.eligible {
                return Err(GuiError::invalid(
                    preflight
                        .summary
                        .unwrap_or_else(|| "Coins are not ready to mix yet.".to_string()),
                ));
            }
        }
        self.call_jm_with_refresh(&client, &walletname, &token, |c, w, t| async move {
            c.tumbler_start(w, &t).await
        })
        .await
        .map_err(tumbler_error)?;
        self.set_tumbler_running(Some(&local_name));
        let mut plan = self
            .call_jm_with_refresh(&client, &walletname, &token, |c, w, t| async move {
                c.tumbler_status(w, &t).await
            })
            .await
            .map_err(tumbler_error)?
            .unwrap_or(created);
        plan.refresh_derived();
        self.cache_tumbler_plan(&local_name, Some(&plan));
        Ok(plan)
    }

    /// Stop Auto-Mix (cooperative) and return the plan as the daemon
    /// reports it after a bounded wait for the cancellation to land.
    /// A still-`running` view means the stop is in progress, not done.
    pub async fn tumbler_stop(&self) -> Result<TumblerPlanView, GuiError> {
        self.touch_activity();
        self.tumbler_stop_inner(false).await
    }

    async fn tumbler_stop_inner(
        &self,
        allow_locked: bool,
    ) -> Result<TumblerPlanView, GuiError> {
        let (client, token, walletname, local_name, destination_mixdepth) =
            self.tumbler_auth(allow_locked).await?;
        self.call_jm_with_refresh(&client, &walletname, &token, |c, w, t| async move {
            c.tumbler_stop(w, &t).await
        })
        .await
        .map_err(tumbler_error)?;
        let mut last: Option<TumblerPlanView> = None;
        for attempt in 0..6 {
            if attempt > 0 {
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
            match self
                .call_jm_with_refresh(&client, &walletname, &token, |c, w, t| async move {
                    c.tumbler_status(w, &t).await
                })
                .await
            {
                Ok(Some(mut plan)) => {
                    plan.destination_mixdepth = destination_mixdepth;
                    plan.refresh_derived();
                    let running = plan.is_running();
                    self.cache_tumbler_plan(&local_name, Some(&plan));
                    last = Some(plan);
                    if !running {
                        break;
                    }
                }
                Ok(None) => {
                    self.cache_tumbler_plan(&local_name, None);
                    break;
                }
                Err(_) => break,
            }
        }
        match last {
            Some(plan) => Ok(plan),
            None => self.cached_tumbler_plan().ok_or_else(|| {
                GuiError::new(
                    GuiErrorKind::BackendUnavailable,
                    "Auto-Mix stop was requested, but its status could not be read — check Auto-Mix status.",
                )
            }),
        }
    }

    /// Delete a non-running Auto-Mix plan.
    pub async fn tumbler_delete_plan(&self) -> Result<(), GuiError> {
        self.touch_activity();
        if self
            .cached_tumbler_plan()
            .is_some_and(|plan| plan.is_running())
        {
            return Err(GuiError::invalid(
                "Auto-Mix is running — stop it before deleting the plan.",
            ));
        }
        let (client, token, walletname, local_name, _) = self.tumbler_auth(false).await?;
        self.call_jm_with_refresh(&client, &walletname, &token, |c, w, t| async move {
            c.tumbler_delete_plan(w, &t).await
        })
        .await
        .map_err(tumbler_error)?;
        self.cache_tumbler_plan(&local_name, None);
        self.tumbler_invalidate_plan_binding();
        // Explicit delete discards the destination too.
        if let Ok(mut g) = self.tumbler_reusable_destination.lock() {
            *g = None;
        }
        Ok(())
    }

    /// Bounded-stop hook for app quit: stop a running plan even when the
    /// GUI is locked (retained daemon session). No-op when none runs.
    pub async fn stop_tumbler_for_quit(&self) -> Result<(), GuiError> {
        let running = self.tumbler_running_wallet_name().is_some()
            || self
                .cached_tumbler_plan()
                .is_some_and(|plan| plan.is_running());
        if !running {
            return Ok(());
        }
        self.tumbler_stop_inner(true).await.map(|_| ())
    }

    /// After the GUI locked with Auto-Mix retained: if the plan has
    /// finished, release the daemon session kept open for it. Daemon
    /// errors keep the retained state and retry on the next timer tick.
    async fn refresh_tumbler_after_lock(&self) {
        match self.tumbler_status_inner(true).await {
            Ok(_) => {
                if self.tumbler_running_wallet_name().is_none() {
                    let _ = self.release_jm_wallet_session().await;
                }
            }
            Err(_) => {}
        }
    }

    /// True while a Mix, Auto-Mix, or Maker Offer is active and the
    /// machine must not sleep. Synchronous and side-effect free (no
    /// auto-lock enforcement), for the Tauri keep-awake poll.
    pub fn keep_awake_needed(&self) -> bool {
        if self.tumbler_running_wallet_name().is_some() {
            return true;
        }
        self.unlocked
            .lock()
            .map(|g| {
                g.as_ref().is_some_and(|u| {
                    matches!(
                        u.mix_status.phase,
                        MixRunPhase::Starting
                            | MixRunPhase::Running
                            | MixRunPhase::Stopping
                            | MixRunPhase::Unknown
                    ) || matches!(
                        u.maker_status.phase,
                        MakerRunPhase::Starting
                            | MakerRunPhase::Offering
                            | MakerRunPhase::Stopping
                            | MakerRunPhase::Unknown
                    ) || u
                        .tumbler_status
                        .as_ref()
                        .is_some_and(|plan| plan.is_running())
                })
            })
            .unwrap_or(false)
    }

    /// Refresh whichever long-running activity is cached as active, then
    /// report whether sleep must still be prevented. Only polls the
    /// daemon while something is believed active; idle costs nothing.
    pub async fn refresh_keep_awake_state(&self) -> bool {
        if !self.keep_awake_needed() {
            return false;
        }
        let (unlocked, mix_active, maker_active, tumbler_active) = self
            .unlocked
            .lock()
            .map(|g| match g.as_ref() {
                Some(u) => (
                    true,
                    matches!(
                        u.mix_status.phase,
                        MixRunPhase::Starting
                            | MixRunPhase::Running
                            | MixRunPhase::Stopping
                            | MixRunPhase::Unknown
                    ),
                    matches!(
                        u.maker_status.phase,
                        MakerRunPhase::Starting
                            | MakerRunPhase::Offering
                            | MakerRunPhase::Stopping
                            | MakerRunPhase::Unknown
                    ),
                    u.tumbler_status
                        .as_ref()
                        .is_some_and(|plan| plan.is_running()),
                ),
                None => (false, false, false, false),
            })
            .unwrap_or((false, false, false, false));
        if tumbler_active || self.tumbler_running_wallet_name().is_some() {
            let _ = self.tumbler_status_inner(true).await;
        }
        if unlocked && mix_active {
            let _ = self.mix_status().await;
        }
        if unlocked && maker_active {
            let _ = self.maker_status().await;
        }
        self.keep_awake_needed()
    }

}


/// Unlock the existing JoinMarket wallet for a Mix start.
///
/// Prefer `unlock` when the wallet file already exists; never start a second
/// recover in the same process if Sync already attempted one.
async fn jm_unlock_or_recover_for_mix_tokens(
    client: &crate::jm_client::JmClient,
    walletname: &str,
    password: &str,
    seedphrase: &str,
    bip39_passphrase: &str,
    allow_recover: bool,
) -> Result<crate::jm_client::JmAuthTokens, GuiError> {
    use std::time::Duration;

    fn mix_auth_err(e: crate::error::Error) -> GuiError {
        // Coarse message: daemon bodies/URLs never reach the UI. The
        // timeout marker is kept so jm_recover_timed_out still works.
        let raw = e.to_string();
        let message = if raw.contains("error sending request") || raw.contains("timed out") {
            "could not unlock JoinMarket wallet — the daemon is not responding (timed out). It may be busy scanning addresses. Wait until Neutrino is idle, or restart the daemon.".to_string()
        } else {
            "could not unlock JoinMarket wallet — check the password and backend status, then try again.".to_string()
        };
        GuiError::new(GuiErrorKind::BackendUnavailable, message)
    }

    let timeout = if cfg!(test) {
        Duration::from_secs(5)
    } else {
        Duration::from_secs(crate::sync::JM_AUTH_HTTP_TIMEOUT_SECS)
    };
    client
        .unlock_or_recover_with_wait(
            walletname,
            password,
            seedphrase,
            bip39_passphrase,
            allow_recover,
            timeout,
        )
        .await
        .map_err(mix_auth_err)
}

/// Session-side guard against stale / fake-ready sync progress: an
/// "idle / Wallet is ready / 100%" snapshot is only believed when
/// Neutrino itself reports synced. Otherwise it is downgraded to an
/// honest indeterminate state — never a fake percentage, never ready.
/// True only when a daemon session is live and belongs to the expected
/// JoinMarket wallet, so its maker state may be trusted for that wallet.
/// Choose bond-funding inputs from one coin group only: cleaner
/// (receive-chain) coins first, change coins only if the cleaner group
/// alone cannot fill amount + fee reserve. Groups are never merged.
/// Eligibility matches Mix (unfrozen, non-bond, at least 5
/// confirmations), so 1-confirmation coins are excluded. The reserve
/// vsize counts the P2WSH timelock output at 43 vB (not 31) plus a
/// 31 vB P2WPKH change output. Returns `(input_ids, fee_estimate)`.
fn select_bond_fund_inputs(
    classified: &[ClassifiedCoin],
    source_mixdepth: u32,
    amount_sats: u64,
    reserve_rate: u64,
    pending_locked: &HashSet<String>,
) -> Result<Option<(Vec<String>, u64)>, GuiError> {
    for change_group in [false, true] {
        let mut eligible: Vec<&ClassifiedCoin> = classified
            .iter()
            .filter(|c| {
                c.change == change_group
                    && c.coin.mixdepth == source_mixdepth
                    && crate::mix::coin_is_mix_eligible(&c.coin)
                    && !pending_locked.contains(&c.coin.utxo)
            })
            .collect();
        eligible.sort_by(|a, b| {
            b.coin
                .value_sats
                .cmp(&a.coin.value_sats)
                .then_with(|| a.coin.utxo.cmp(&b.coin.utxo))
        });
        let mut chosen_ids = Vec::new();
        let mut sum = 0u64;
        for coin in eligible {
            chosen_ids.push(coin.coin.utxo.clone());
            sum = sum.saturating_add(coin.coin.value_sats);
            let vsize = 11 + 68 * (chosen_ids.len() as u64) + 43 + 31;
            let (fee_estimate, reserve) =
                validate_bond_fee(Some(reserve_rate), vsize, amount_sats)
                    .map_err(GuiError::from)?;
            if sum >= amount_sats.saturating_add(reserve) {
                return Ok(Some((chosen_ids, fee_estimate)));
            }
        }
    }
    Ok(None)
}

fn maker_session_identity_trusted(
    sess: &crate::jm_client::JmSession,
    expected_walletname: &str,
) -> bool {
    sess.is_ready() && sess.verify_wallet_name(expected_walletname).is_ok()
}

fn sanitize_sync_progress(
    mut progress: SyncProgress,
    neutrino_synced: Option<bool>,
) -> SyncProgress {
    if progress.phase == "idle" && neutrino_synced != Some(true) {
        progress.phase = "starting".into();
        progress.in_progress = true;
        progress.percent = None;
        progress.message = "Starting wallet services\u{2026}".into();
    }
    if let Some(pct) = progress.percent {
        if !pct.is_finite() || !(0.0..=100.0).contains(&pct) {
            progress.percent = None;
        }
    }
    progress
}

/// Balance view from the session's cached coins (last sync or a JoinMarket
/// re-read), keeping the wallet's next receive addresses. Frozen and
/// unconfirmed coins count toward the total but not toward `available`
/// (same rule as Coins spendable / Neutrino `balance_view_from_coins`).
fn balance_from_cached_coins(
    wallet: &UnlockedWallet,
    coins: &[ClassifiedCoin],
    sync_status: impl Into<String>,
) -> Result<WalletBalanceView, GuiError> {
    let mut view = local_receive_view(wallet, sync_status)?;
    let mut total = 0u64;
    let mut available = 0u64;
    let mut incoming_total = 0u64;
    for slot in view.mixdepths.iter_mut() {
        let mut bal = 0u64;
        let mut avail = 0u64;
        let mut incoming = 0u64;
        let mut incoming_count = 0u32;
        for c in coins.iter().filter(|c| c.coin.mixdepth == slot.mixdepth) {
            bal = bal.saturating_add(c.coin.value_sats);
            if c.coin.is_fidelity_bond() {
                // Timelocked fidelity bond UTXOs are never spendable in Send/Mix/Overview.
                continue;
            }
            if !c.coin.frozen && c.coin.confirmations > 0 {
                // Match Coins spendable: confirmed and not frozen.
                avail = avail.saturating_add(c.coin.value_sats);
            } else if !c.coin.frozen && c.coin.confirmations == 0 {
                incoming = incoming.saturating_add(c.coin.value_sats);
                incoming_count = incoming_count.saturating_add(1);
            }
        }
        slot.balance_sats = bal;
        slot.available_sats = avail;
        slot.incoming_sats = incoming;
        slot.incoming_coin_count = incoming_count;
        total = total.saturating_add(bal);
        available = available.saturating_add(avail);
        incoming_total = incoming_total.saturating_add(incoming);
    }
    view.total_sats = total;
    view.available_sats = available;
    view.incoming_sats = incoming_total;
    Ok(view)
}

/// Classify JoinMarket UTXOs (`GET /wallet/{name}/utxos`) for the coin cache.
///
/// The derivation window gives mixdepth / chain / index for known addresses.
/// For an address outside the window (for example JM-created change past the
/// gap), fall back to JM's own `mixdepth` and BIP32 path chain component.
fn classified_from_jm_utxos(
    wallet: &UnlockedWallet,
    utxos: &[crate::jm_client::JmUtxo],
) -> Vec<ClassifiedCoin> {
    let window =
        crate::addresses::address_window(wallet, crate::addresses::DEFAULT_GAP_LIMIT)
            .unwrap_or_default();
    utxos
        .iter()
        .map(|u| {
            let (mixdepth, change, index) =
                match crate::addresses::locate_in_window(&window, &u.address) {
                    Some(loc) => (loc.mixdepth, loc.change, loc.index),
                    None => {
                        let parts: Vec<&str> = u.path.trim_end_matches('/').split('/').collect();
                        let change = parts
                            .len()
                            .checked_sub(2)
                            .and_then(|i| parts.get(i))
                            .map(|c| c.trim_end_matches(['\'', 'h']) == "1")
                            .unwrap_or(!u.external && !u.path.is_empty());
                        let index = parts
                            .last()
                            .and_then(|c| c.trim_end_matches(['\'', 'h']).parse::<u32>().ok())
                            .unwrap_or(0);
                        (u.mixdepth, change, index)
                    }
                };
            ClassifiedCoin {
                coin: CoinRef {
                    utxo: u.utxo.clone(),
                    mixdepth,
                    value_sats: u.value,
                    address: u.address.clone(),
                    confirmations: u.confirmations,
                    frozen: u.frozen,
                    locktime: u.locktime.clone(),
                },
                change,
                index,
            }
        })
        .collect()
}


/// Map a tumbler daemon error for the GUI, preserving the daemon's own
/// message ("Wallet has no confirmed coins to tumble.", "A coinjoin or
/// maker service is already running.") instead of the generic daemon
/// failure other calls show. The client already bounds the message and
/// redacts seed material; transport errors stay generic.
/// Map commitment-history failures to a GUI error that keeps the authored,
/// secret-free guidance (restore previous history / init tool missing)
/// instead of the generic "daemon returned an error" text.
fn commitment_history_error(e: crate::error::Error) -> GuiError {
    use crate::error::Error;
    match e {
        Error::JmApi(m) if m.starts_with("Commitment history") => {
            GuiError::new(GuiErrorKind::InvalidInput, m)
        }
        Error::BinaryNotFound(what) => GuiError::new(
            GuiErrorKind::BackendUnavailable,
            format!(
                "Commitment history could not be initialized: {what} was not found in this installation. Reinstall Velum Wallet, then try Mix again."
            ),
        ),
        Error::Process(m) if m.contains("init-commitment-history") => GuiError::new(
            GuiErrorKind::BackendUnavailable,
            format!(
                "Commitment history could not be initialized: {}",
                crate::logutil::scrub_daemon_error_text(&m)
            ),
        ),
        other => GuiError::from(other),
    }
}

fn tumbler_error(e: crate::error::Error) -> GuiError {
    use crate::error::Error;
    match e {
        Error::JmApi(m) => {
            // Client format: "{action} status {code} {reason}: {message}".
            let (head, message) = match m.split_once(": ") {
                Some((h, msg)) if !msg.trim().is_empty() => (h, msg.trim().to_string()),
                _ => ("", "the JoinMarket daemon returned an error — check backend status and try again".to_string()),
            };
            let code: Option<u16> = head
                .split_whitespace()
                .find_map(|w| w.parse::<u16>().ok());
            let kind = match code {
                Some(400 | 404 | 409 | 422) => GuiErrorKind::InvalidInput,
                _ => GuiErrorKind::BackendUnavailable,
            };
            // daemon message scrubbed before display.
            GuiError::new(kind, crate::logutil::scrub_daemon_error_text(&message))
        }
        Error::Http(_) => GuiError::new(
            GuiErrorKind::BackendUnavailable,
            "JoinMarket daemon is not responding — check backend status and try again.",
        ),
        other => GuiError::from(other),
    }
}

fn internal() -> GuiError {
    GuiError::new(crate::gui_api::GuiErrorKind::Internal, "internal error")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::addresses::address_window;
    use crate::gui_api::GuiErrorKind;
    use crate::hygiene::HygieneCode;
    use crate::mixdepth::CoinRef;
    use tempfile::TempDir;

    pub(super) const PW: &str = "unit-test-password";

    pub(super) fn session() -> (TempDir, GuiSession) {
        let dir = TempDir::new().unwrap();
        let s = GuiSession::new(dir.path().join("wallets"), TorPolicy::default()).unwrap();
        (dir, s)
    }

    #[test]
    fn recover_guard_allows_a_different_imported_wallet_after_unlock() {
        let (_dir, session) = session();
        assert!(session.begin_jm_recover("privacy-wallet"));
        // Unlock of the existing wallet finished. A later imported wallet that
        // JoinMarket does not have yet must still be allowed to recover.
        session.finish_jm_recover(true, false, true);
        assert!(!session.begin_jm_recover("privacy-wallet"));
        assert!(session.begin_jm_recover("importcheck"));
        session.finish_jm_recover(true, false, true);
        assert!(!session.begin_jm_recover("importcheck"));
    }

    #[test]
    fn recover_guard_blocks_another_recover_while_one_timed_out() {
        let (_dir, session) = session();
        assert!(session.begin_jm_recover("privacy-wallet"));
        session.finish_jm_recover(true, true, false);
        assert!(!session.begin_jm_recover("importcheck"));
        // A later successful unlock means the daemon is usable again.
        session.finish_jm_recover(false, false, true);
        assert!(session.begin_jm_recover("importcheck"));
    }

    pub(super) fn report_with(coins: Vec<ClassifiedCoin>) -> SyncReport {
        SyncReport {
            balance: crate::local_receive_view(
                &UnlockedWallet::create(
                    &TempDir::new().unwrap().path().join("x.wallet"),
                    PW,
                    MnemonicLength::Words12,
                    Network::Bitcoin,
                    5,
                )
                .unwrap(),
                "t",
            )
            .unwrap(),
            tor_ready: true,
            neutrino_ready: true,
            jm_ready: false,
            neutrino_status: None,
            notes: vec![],
            coins,
            reuse: vec![],
        }
    }

    /// Coin at the real derived address, so classification matches the wallet.
    pub(super) fn coin_at(w: &UnlockedWallet, md: u32, change: bool, index: u32, n: u32, v: u64) -> ClassifiedCoin {
        let win = address_window(w, 60).unwrap();
        let e = win
            .iter()
            .find(|e| e.mixdepth == md && e.change == change && e.index == index)
            .unwrap();
        ClassifiedCoin {
            coin: CoinRef {
                utxo: format!("{n:064x}:0"),
                mixdepth: md,
                value_sats: v,
                address: e.address.clone(),
                confirmations: 6,
                frozen: false,
                locktime: None,
            },
            change,
            index,
        }
    }

    #[test]
    fn commands_refuse_while_locked_with_structured_error() {
        let (_d, s) = session();
        for e in [
            s.current_balance().unwrap_err(),
            s.list_coins().unwrap_err(),
            s.new_receive_address(0).unwrap_err(),
            s.check_spend(&[]).unwrap_err(),
            s.hygiene_report().unwrap_err(),
            s.peek_receive_address(0).unwrap_err(),
        ] {
            assert_eq!(e.kind, GuiErrorKind::WalletLocked);
        }
    }

    #[test]
    fn create_validates_input_and_does_not_overwrite() {
        let (_d, s) = session();
        assert_eq!(
            s.create_wallet("short", 12, "bitcoin").unwrap_err().kind,
            GuiErrorKind::InvalidInput
        );
        assert!(s.create_wallet(PW, 13, "bitcoin").is_err());
        assert!(s.create_wallet(PW, 12, "nonsense").is_err());
        let created = s.create_wallet(PW, 12, "bitcoin").unwrap();
        assert_eq!(created.mnemonic.split_whitespace().count(), 12);
        // While unlocked, create is refused (lock first); after lock, the
        // existing-name refusal applies.
        let again = s.create_wallet(PW, 12, "bitcoin").unwrap_err();
        assert!(again.message.contains("Lock the open wallet"));
        s.lock_wallet().unwrap();
        let again = s.create_wallet(PW, 12, "bitcoin").unwrap_err();
        assert!(again.message.contains("already exists"));
    }

    #[test]
    fn create_reports_missing_or_failed_joinmarket_runtime_clearly() {
        let missing = jm_create_unavailable_message(
            false,
            None,
            "JoinMarket session not ready after 60s (error sending request for url (http://127.0.0.1:28183/api/v1/session))",
        );
        assert!(missing.starts_with("The JoinMarket runtime is missing"), "{missing}");
        // No daemon URL/path detail leaks into the UI message.
        assert!(!missing.contains("127.0.0.1"), "{missing}");
        assert!(!missing.contains("jmwalletd.exe"), "{missing}");

        let failed = jm_create_unavailable_message(
            true,
            Some("jmwalletd started but API not ready: timed out"),
            "JoinMarket session not ready after 60s (session=false wallet_name=None)",
        );
        assert!(failed.starts_with("JoinMarket failed to start"), "{failed}");
        assert!(!failed.contains("session=false"), "{failed}");
        assert!(!failed.contains("is missing"), "{failed}");
    }

    #[tokio::test]
    async fn joinmarket_create_rejects_24_words_without_recovering() {
        let (_d, s) = session();
        let err = s
            .create_wallet_with_joinmarket(PW, 24, "signet", "default")
            .await
            .unwrap_err();
        assert_eq!(err.kind, GuiErrorKind::InvalidInput);
        assert!(err.message.contains("12-word"), "{}", err.message);
        assert!(!s.wallet_path().exists());
    }

    #[test]
    fn recover_does_not_invent_commitment_history() {
        let (_created_dir, created_session) = session();
        let created = created_session.create_wallet(PW, 12, "signet").unwrap();
        let recover_dir = TempDir::new().unwrap();
        let recover = GuiSession::new(
            recover_dir.path().to_path_buf(),
            TorPolicy::default(),
        )
        .unwrap();
        recover
            .recover_wallet(PW, &created.mnemonic, "signet", false)
            .unwrap();
        assert!(recover.wallet_path().is_file());
        assert!(!recover_dir
            .path()
            .join("cmtdata")
            .join("commitments.json")
            .exists());
        assert!(!crate::commitment_history::commitments_path(recover_dir.path()).exists());
    }

    #[test]
    fn new_receive_address_per_mixdepth_is_fresh_and_survives_relock() {
        let (_d, s) = session();
        s.create_wallet(PW, 12, "bitcoin").unwrap();
        let a0 = s.new_receive_address(0).unwrap();
        let a0b = s.new_receive_address(0).unwrap();
        let a3 = s.new_receive_address(3).unwrap();
        assert_ne!(a0.address, a0b.address);
        assert_ne!(a0.address, a3.address);
        assert_eq!(a3.label, "Mixdepth 3");
        assert_eq!(s.new_receive_address(9).unwrap_err().code, "mixdepth_out_of_range");

        // Peek shows the address currently offered and never consumes it.
        // After New address, that offered address is the one just returned.
        let peek1 = s.peek_receive_address(0).unwrap();
        let peek2 = s.peek_receive_address(0).unwrap();
        assert_eq!(peek1, peek2);
        assert_ne!(peek1, a0.address);
        assert_eq!(peek1, a0b.address);

        // Simulate an app restart: lock, unlock from disk, then ask again.
        s.lock_wallet().unwrap();
        s.unlock_wallet(PW).unwrap();
        let after = s.new_receive_address(0).unwrap();
        assert_ne!(after.address, peek1);
        assert_eq!(after.index, 3);
    }

    #[test]
    fn coin_list_and_spend_check_use_synced_coins() {
        let (_d, s) = session();
        s.create_wallet(PW, 12, "bitcoin").unwrap();
        let before = s.list_coins().unwrap();
        assert!(!before.synced && before.total_sats == 0);

        let (md0, md1) = s
            .with_unlocked(|u| {
                Ok((
                    coin_at(&u.wallet, 0, false, 0, 1, 10_000),
                    coin_at(&u.wallet, 1, true, 2, 2, 20_000),
                ))
            })
            .unwrap();
        let scanned = UnlockedWallet::unlock(&s.wallet_path(), PW).unwrap();
        s.apply_sync_result(&scanned, &report_with(vec![md0.clone(), md1.clone()]))
            .unwrap();

        let view = s.list_coins().unwrap();
        assert!(view.synced);
        assert_eq!(view.total_sats, 30_000);
        assert_eq!(view.mixdepths[0].coins.len(), 1);
        assert_eq!(view.mixdepths[1].coins[0].chain, "change");

        let blocked = s
            .check_spend(&[md0.coin.utxo.clone(), md1.coin.utxo.clone()])
            .unwrap();
        assert!(!blocked.allowed);
        assert_eq!(blocked.blocks[0].code, HygieneCode::CrossMixdepthMerge);
        let ok = s.check_spend(&[md1.coin.utxo.clone()]).unwrap();
        assert!(ok.allowed);
        assert_eq!(ok.mixdepth, Some(1));
        assert!(s.hygiene_report().unwrap().blocks.is_empty());
    }

    #[test]
    fn current_balance_uses_cached_coins_after_sync_instead_of_zero() {
        let (_d, s) = session();
        s.create_wallet(PW, 12, "signet").unwrap();
        let before = s.current_balance().unwrap();
        assert_eq!(before.total_sats, 0);
        assert!(before.sync_status.contains("waiting for Neutrino"));

        let (md0, md2) = s
            .with_unlocked(|u| {
                let mut frozen = coin_at(&u.wallet, 2, false, 1, 3, 5_000);
                frozen.coin.frozen = true;
                Ok((coin_at(&u.wallet, 0, false, 0, 1, 10_000), frozen))
            })
            .unwrap();
        let scanned = UnlockedWallet::unlock(&s.wallet_path(), PW).unwrap();
        s.apply_sync_result(&scanned, &report_with(vec![md0, md2]))
            .unwrap();

        let bal = s.current_balance().unwrap();
        assert_eq!(bal.total_sats, 15_000);
        assert_eq!(bal.available_sats, 10_000, "frozen coin is not available");
        assert_eq!(bal.mixdepths[0].balance_sats, 10_000);
        assert_eq!(bal.mixdepths[2].balance_sats, 5_000);
        assert!(bal.mixdepths[0].receive_address.is_some());
        assert!(bal.sync_status.contains("last wallet sync"));
    }

    #[test]
    fn current_balance_excludes_unconfirmed_from_available() {
        let (_d, s) = session();
        s.create_wallet(PW, 12, "signet").unwrap();
        let (confirmed, pending) = s
            .with_unlocked(|u| {
                Ok((
                    coin_at(&u.wallet, 0, false, 0, 3, 789_025),
                    {
                        let mut c = coin_at(&u.wallet, 0, false, 1, 1, 12_345);
                        c.coin.confirmations = 0;
                        c
                    },
                ))
            })
            .unwrap();
        let scanned = UnlockedWallet::unlock(&s.wallet_path(), PW).unwrap();
        s.apply_sync_result(&scanned, &report_with(vec![confirmed, pending]))
            .unwrap();
        let bal = s.current_balance().unwrap();
        assert_eq!(bal.total_sats, 801_370);
        assert_eq!(bal.available_sats, 789_025);
        assert_eq!(bal.mixdepths[0].available_sats, 789_025);
    }

    #[test]
    fn jm_utxos_are_classified_by_window_with_path_fallback() {
        let (_d, s) = session();
        s.create_wallet(PW, 12, "signet").unwrap();
        s.with_unlocked(|u| {
            let known = coin_at(&u.wallet, 1, true, 3, 1, 7_000);
            let utxos = vec![
                crate::jm_client::JmUtxo {
                    utxo: known.coin.utxo.clone(),
                    address: known.coin.address.clone(),
                    path: String::new(),
                    label: String::new(),
                    value: 7_000,
                    tries: 0,
                    tries_remaining: 0,
                    external: true,
                    mixdepth: 1,
                    confirmations: 2,
                    frozen: false,
                    locktime: None,
                },
                crate::jm_client::JmUtxo {
                    utxo: "ff:1".into(),
                    address: "tb1qoutsidewindow".into(),
                    path: "m/84'/1'/4'/1/9".into(),
                    label: String::new(),
                    value: 3_000,
                    tries: 0,
                    tries_remaining: 0,
                    external: false,
                    mixdepth: 4,
                    confirmations: 0,
                    frozen: true,
                    locktime: None,
                },
            ];
            let out = classified_from_jm_utxos(&u.wallet, &utxos);
            assert_eq!(out.len(), 2);
            assert_eq!(out[0].coin.mixdepth, 1);
            assert!(out[0].change);
            assert_eq!(out[0].index, 3);
            assert_eq!(out[1].coin.mixdepth, 4);
            assert!(out[1].change, "path chain component 1 is the change chain");
            assert_eq!(out[1].index, 9);
            assert!(out[1].coin.frozen);
            assert_eq!(out[1].coin.confirmations, 0);
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn apply_sync_result_persists_advanced_indices() {
        let (_d, s) = session();
        s.create_wallet(PW, 12, "bitcoin").unwrap();
        let mut scanned = UnlockedWallet::unlock(&s.wallet_path(), PW).unwrap();
        scanned.next_receive_index[2] = 7;
        scanned.next_change_index[2] = 3;
        s.apply_sync_result(&scanned, &report_with(vec![])).unwrap();
        s.lock_wallet().unwrap();
        let re = s.unlock_wallet(PW).unwrap();
        assert_eq!(re.mixdepth_count, 5);
        let (r, c) = s
            .with_unlocked(|u| Ok((u.wallet.next_receive_index[2], u.wallet.next_change_index[2])))
            .unwrap();
        assert_eq!((r, c), (7, 3));
        // The next fresh address continues after the funded index (no reuse).
        assert_eq!(s.new_receive_address(2).unwrap().index, 8);
    }

    #[tokio::test]
    async fn backend_status_is_secret_free_and_reports_stopped_before_sync() {
        let (_d, s) = session();
        let st = s.backend_status().await;
        assert!(st.tor_required);
        let json = serde_json::to_string(&st).unwrap();
        assert!(!json.to_lowercase().contains("token"));
        assert!(!st.summary.is_empty());
    }

    /// Tauri requires `Send + Sync` state and `Send` async command futures; a
    /// std mutex guard held across an await would break the GUI build, which
    /// cannot be compiled on every dev machine. Guard it here.
    #[test]
    fn session_and_async_commands_are_send() {
        fn assert_send<T: Send>(_: &T) {}
        fn assert_sync_send<T: Send + Sync>() {}
        assert_sync_send::<GuiSession>();
        let (_d, s) = session();
        assert_send(&s.sync_wallet("x"));
        assert_send(&s.start_backends(false));
        assert_send(&s.backend_status());
        assert_send(&s.shutdown_backends());
    }

    #[tokio::test]
    async fn shutdown_without_start_is_ok() {
        let (_d, s) = session();
        s.shutdown_backends().await.unwrap();
    }

    #[test]
    fn create_result_debug_is_redacted_and_summary_has_no_phrase() {
        let (_d, s) = session();
        let created = s.create_wallet(PW, 12, "bitcoin").unwrap();
        assert_eq!(created.network, "bitcoin");
        assert!(!format!("{created:?}").contains(&created.mnemonic));
        s.lock_wallet().unwrap();
        let sum = s.unlock_wallet(PW).unwrap();
        assert_eq!(sum.network, "bitcoin");
        let shown = serde_json::to_string(&sum).unwrap();
        assert!(!shown.contains(&created.mnemonic));
    }

    #[test]
    fn multi_wallet_create_list_select_and_no_silent_overwrite() {
        let (_d, s) = session();
        s.create_wallet_named(PW, 12, "signet", "default").unwrap();
        s.lock_wallet().unwrap();
        s.create_wallet_named(PW, 12, "signet", "travel").unwrap();
        s.lock_wallet().unwrap();

        let list = s.list_wallets().unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].name, "default");
        assert_eq!(list[1].name, "travel");

        let st = s.session_status().unwrap();
        assert!(st.wallet_exists);
        assert!(!st.unlocked);
        assert!(st.selected_wallet.is_none());
        assert_eq!(st.wallets.len(), 2);

        let st = s.select_wallet("travel").unwrap();
        assert_eq!(st.selected_wallet.as_deref(), Some("travel"));
        assert_eq!(st.network.as_deref(), Some("signet"));

        let sum = s.unlock_wallet(PW).unwrap();
        assert_eq!(sum.name, "travel");
        assert_eq!(sum.network, "signet");

        s.lock_wallet().unwrap();
        let err = s.create_wallet_named(PW, 12, "signet", "travel").unwrap_err();
        assert!(err.message.contains("already exists"), "{}", err.message);
    }

    #[test]
    fn recover_into_new_name_does_not_require_replace() {
        let (_d, s) = session();
        let created = s.create_wallet_named(PW, 12, "regtest", "default").unwrap();
        s.lock_wallet().unwrap();
        let sum = s
            .recover_wallet_named(PW, &created.mnemonic, "regtest", false, "imported")
            .unwrap();
        assert_eq!(sum.name, "imported");
        assert_eq!(s.list_wallets().unwrap().len(), 2);
        // Original default still present and unlockable.
        s.lock_wallet().unwrap();
        s.select_wallet("default").unwrap();
        let orig = s.unlock_wallet(PW).unwrap();
        assert_eq!(orig.name, "default");
    }

    #[test]
    fn session_status_tracks_first_run_locked_and_unlocked_network() {
        let (_d, s) = session();
        let st = s.session_status().unwrap();
        assert!(!st.wallet_exists);
        assert!(!st.unlocked);
        assert_eq!(st.network, None);

        s.create_wallet(PW, 12, "regtest").unwrap();
        let st = s.session_status().unwrap();
        assert!(st.wallet_exists);
        assert!(st.unlocked);
        assert_eq!(st.network.as_deref(), Some("regtest"));

        let st = s.lock_wallet().unwrap();
        assert!(st.wallet_exists);
        assert!(!st.unlocked);
        assert!(st.selected_wallet.is_none());
        // Chooser has no selected wallet yet — network comes after select/unlock.
        assert_eq!(st.network, None);
        assert_eq!(st.wallets.len(), 1);

        // Single wallet: unlock without an explicit select still works.
        let sum = s.unlock_wallet(PW).unwrap();
        assert_eq!(sum.name, "default");
        assert_eq!(sum.network, "regtest");
        assert_eq!(s.session_status().unwrap().network.as_deref(), Some("regtest"));
    }

    #[test]
    fn recover_refuses_to_overwrite_without_confirmation() {
        let (_d, s) = session();
        let created = s.create_wallet(PW, 12, "signet").unwrap();
        s.lock_wallet().unwrap();
        let err = s
            .recover_wallet(PW, &created.mnemonic, "signet", false)
            .unwrap_err();
        assert_eq!(err.kind, GuiErrorKind::InvalidInput);
        // File still unlocks as the original wallet.
        let sum = s.unlock_wallet(PW).unwrap();
        assert_eq!(sum.network, "signet");
    }

    /// Mirrors the Coins screen: list → select across mixdepths → dry-run check
    /// → hygiene report → backend status. Exercises the structured error path
    /// the UI renders, without Tauri.
    #[test]
    fn coins_view_flow_blocks_cross_mixdepth_and_keeps_empty_depths() {
        let (_d, s) = session();
        s.create_wallet(PW, 12, "bitcoin").unwrap();
        let unsynced = s.list_coins().unwrap();
        assert!(!unsynced.synced);
        assert_eq!(unsynced.mixdepths.len(), 5);
        assert!(unsynced.mixdepths.iter().all(|m| m.coins.is_empty()));

        let (md0, md1, md1b) = s
            .with_unlocked(|u| {
                Ok((
                    coin_at(&u.wallet, 0, false, 0, 1, 10_000),
                    coin_at(&u.wallet, 1, false, 0, 2, 20_000),
                    coin_at(&u.wallet, 1, true, 0, 3, 5_000),
                ))
            })
            .unwrap();
        let scanned = UnlockedWallet::unlock(&s.wallet_path(), PW).unwrap();
        s.apply_sync_result(
            &scanned,
            &report_with(vec![md0.clone(), md1.clone(), md1b.clone()]),
        )
        .unwrap();

        let view = s.list_coins().unwrap();
        assert!(view.synced);
        assert_eq!(view.mixdepths.len(), 5, "empty mixdepths must stay visible");
        assert!(view.mixdepths[2].coins.is_empty());
        assert!(view.mixdepths[3].coins.is_empty());
        assert!(view.mixdepths[4].coins.is_empty());
        assert_eq!(view.mixdepths[0].coins.len(), 1);
        assert_eq!(view.mixdepths[1].coins.len(), 2);
        assert!(view.mixdepths[0].hygiene_note.contains("separate"));
        // Never merge: MD0 coin must not appear under MD1.
        assert!(view.mixdepths[1]
            .coins
            .iter()
            .all(|c| c.utxo != md0.coin.utxo));

        let blocked = s
            .check_spend(&[md0.coin.utxo.clone(), md1.coin.utxo.clone()])
            .unwrap();
        assert!(!blocked.allowed);
        assert_eq!(blocked.blocks[0].code, HygieneCode::CrossMixdepthMerge);
        let json = serde_json::to_value(&blocked).unwrap();
        assert_eq!(json["blocks"][0]["severity"], "block");
        assert_eq!(json["blocks"][0]["code"], "cross_mixdepth_merge");

        let ok = s
            .check_spend(&[md1.coin.utxo.clone(), md1b.coin.utxo.clone()])
            .unwrap();
        assert!(ok.allowed);
        assert_eq!(ok.mixdepth, Some(1));

        let hy = s.hygiene_report().unwrap();
        assert!(hy.synced);
        assert!(hy.blocks.is_empty());

        // Gap warning appears once indices run far ahead of funded coins.
        s.with_unlocked(|u| {
            u.wallet.next_receive_index[4] = 50;
            Ok(())
        })
        .unwrap();
        let hy = s.hygiene_report().unwrap();
        assert!(hy.warnings.iter().any(|w| w.code == HygieneCode::GapLimit));

        let ch = s.new_change_address(3).unwrap();
        assert_eq!(ch.mixdepth, 3);
        assert!(ch.address.starts_with("bc1q"));
    }

    #[tokio::test]
    async fn backend_status_fail_closed_when_tor_binary_missing() {
        use crate::supervisor::ComponentState;
        use crate::tor::{TorConfig, TorManager, TorPolicy};
        use std::path::PathBuf;
        use std::time::Duration;

        let dir = TempDir::new().unwrap();
        let policy = TorPolicy::default();
        let tor_cfg = TorConfig {
            binary: PathBuf::from("/nonexistent/tor-binary-for-test"),
            socks_host: "127.0.0.1".into(),
            socks_port: 0, // nothing listening
            data_dir: dir.path().join("tor"),
            extra_torrc: vec![],
        };
        let mut tor = TorManager::new(policy.clone(), tor_cfg)
            .with_restart_policy(crate::supervisor::RestartPolicy::immediate(0))
            .with_startup_timeout(Duration::from_millis(50));
        let err = tor.ensure_running().await.unwrap_err();
        assert!(matches!(err, crate::Error::TorRequired | crate::Error::BinaryNotFound(_) | crate::Error::Process(_) | crate::Error::BackendUnavailable(_)));
        let st = tor.status().await;
        assert!(
            matches!(st.state, ComponentState::Failed | ComponentState::Backoff | ComponentState::Stopped),
            "state={:?}",
            st.state
        );
        let assembled = crate::supervisor::BackendStatus::assemble(
            st,
            crate::supervisor::ComponentStatus::new("neutrino", ComponentState::Stopped, "not started"),
            crate::supervisor::ComponentStatus::new("jmwalletd", ComponentState::Stopped, "not started"),
            true,
        );
        assert!(assembled.fail_closed);
        assert!(!assembled.network_allowed);

        assert!(assembled.summary.to_lowercase().contains("fail-closed") || assembled.summary.to_lowercase().contains("blocked"));
    }

    #[test]
    fn mix_backend_guard_requires_neutrino_and_jm() {
        let ready = |name: &str| {
            crate::supervisor::ComponentStatus::new(name, crate::supervisor::ComponentState::Running, "ok")
        };
        let stopped = |name: &str| {
            crate::supervisor::ComponentStatus::new(name, crate::supervisor::ComponentState::Stopped, "down")
        };
        let ok = BackendStatus::assemble(ready("tor"), ready("neutrino"), ready("jmwalletd"), true);
        assert!(GuiSession::mix_backend_guard(&ok).is_ok());

        let no_jm = BackendStatus::assemble(ready("tor"), ready("neutrino"), stopped("jmwalletd"), true);
        let err = GuiSession::mix_backend_guard(&no_jm).unwrap_err();
        assert_eq!(err.kind, GuiErrorKind::BackendUnavailable);
        assert!(err.message.contains("jmwalletd"));

        let no_n = BackendStatus::assemble(ready("tor"), stopped("neutrino"), ready("jmwalletd"), true);
        let err = GuiSession::mix_backend_guard(&no_n).unwrap_err();
        assert_eq!(err.kind, GuiErrorKind::BackendUnavailable);
        assert!(err.message.to_lowercase().contains("neutrino"));

        let blocked = BackendStatus::assemble(stopped("tor"), ready("neutrino"), ready("jmwalletd"), true);
        let err = GuiSession::mix_backend_guard(&blocked).unwrap_err();
        assert_eq!(err.kind, GuiErrorKind::TorRequired);
        assert!(err.fail_closed);
    }

    #[test]
    fn mix_network_guard_allows_signet_and_mainnet_beta() {
        // Mainnet beta: Mix/Offer allowed on Signet and Bitcoin mainnet
        // (and test networks). Daemon-network verification stays strict.
        assert!(GuiSession::mix_network_guard(Network::Signet).is_ok());
        assert!(GuiSession::mix_network_guard(Network::Regtest).is_ok());
        assert!(GuiSession::mix_network_guard(Network::Testnet).is_ok());
        assert!(GuiSession::mix_network_guard(Network::Bitcoin).is_ok());
    }

    #[tokio::test]
    async fn preview_send_blocks_cross_mixdepth_without_mainnet_guard() {
        let (_dir, s) = session();
        // Mainnet wallet — Send must still allow preview hygiene (not Mix-blocked).
        let created = s.create_wallet(PW, 12, "bitcoin").unwrap();
        assert_eq!(created.network, "bitcoin");
        s.lock_wallet().unwrap();
        s.unlock_wallet(PW).unwrap();
        let (md0, md1) = s
            .with_unlocked(|u| {
                let md0 = coin_at(&u.wallet, 0, false, 0, 2, 20_000);
                let md1 = coin_at(&u.wallet, 1, false, 0, 3, 30_000);
                u.coins = vec![md0.clone(), md1.clone()];
                u.synced = true;
                Ok((md0, md1))
            })
            .unwrap();
        let dest = s.peek_receive_address(2).unwrap();
        let preview = s
            .preview_send(
                &dest,
                10_000,
                0,
                Some(vec![md0.coin.utxo.clone(), md1.coin.utxo.clone()]),
                Some("easy"),
            )
            .await
            .unwrap();
        assert!(!preview.check.allowed);
        assert!(
            preview
                .check
                .blocks
                .iter()
                .any(|b| b.code == HygieneCode::CrossMixdepthMerge),
            "{preview:?}"
        );
        // Contrast: in the Mainnet beta the Mix selection builder no longer
        // refuses Mainnet (daemon-network verification still applies later).
        let (_sel, net, _disc) = s.build_mix_selection(0, 10_000, Some(4), None).unwrap();
        assert_eq!(net, "bitcoin");
    }

    #[tokio::test]
    async fn preview_mix_refuses_locked_and_down_backends_and_allows_mainnet_beta() {
        let (_d, s) = session();
        let err = s.preview_mix(0, 0, None, None).await.unwrap_err();
        assert_eq!(err.kind, GuiErrorKind::WalletLocked);

        s.create_wallet(PW, 12, "bitcoin").unwrap();
        // Backends are down first in a fresh session — fail closed on the
        // backend/Tor gate. Mainnet itself is allowed in the beta build.
        let err = s.preview_mix(0, 10_000, Some(4), None).await.unwrap_err();
        assert!(
            matches!(
                err.kind,
                GuiErrorKind::BackendUnavailable | GuiErrorKind::TorRequired
            ),
            "kind={:?} msg={}",
            err.kind,
            err.message
        );
        assert!(!err.message.to_lowercase().contains("mainnet"), "{}", err.message);

        // Selection builder on a Mainnet wallet is no longer refused by the
        // network switch in the beta build.
        let (_sel, net, _disc) = s.build_mix_selection(0, 10_000, Some(4), None).unwrap();
        assert_eq!(net, "bitcoin");
    }

    #[tokio::test]
    async fn browse_orderbook_locked_then_unavailable_without_inventing() {
        let (_d, s) = session();
        let err = s.browse_orderbook().await.unwrap_err();
        assert_eq!(err.kind, GuiErrorKind::WalletLocked);

        s.create_wallet(PW, 12, "signet").unwrap();
        let view = s.browse_orderbook().await.expect("unlocked browse");
        assert!(!view.available);
        assert_eq!(view.offer_count, 0);
        assert!(view.offers.is_empty());
        assert_eq!(view.project_fee_sats, 0);
        assert!(
            view.headline.to_lowercase().contains("not ready")
                || view.detail.to_lowercase().contains("watcher")
        );
    }

    #[tokio::test]
    async fn preview_mix_on_signet_fails_closed_when_jm_down() {
        let (_d, s) = session();
        s.create_wallet(PW, 12, "signet").unwrap();
        let err = s.preview_mix(0, 50_000, Some(4), None).await.unwrap_err();
        assert!(
            matches!(
                err.kind,
                GuiErrorKind::BackendUnavailable | GuiErrorKind::TorRequired
            ),
            "kind={:?} msg={}",
            err.kind,
            err.message
        );
        assert!(
            err.message.to_lowercase().contains("jmwalletd")
                || err.message.to_lowercase().contains("neutrino")
                || err.message.to_lowercase().contains("tor")
                || err.fail_closed
        );
    }

    #[test]
    fn mix_status_idle_while_unlocked_without_run() {
        let (_d, s) = session();
        s.create_wallet(PW, 12, "signet").unwrap();
        let st = s.with_unlocked(|u| Ok(u.mix_status.clone())).unwrap();
        assert_eq!(st.phase, MixRunPhase::Idle);
        assert!(st.message.to_lowercase().contains("idle"));
        let fees = crate::mix_fee_disclosure(100_000, 4);
        assert_eq!(fees.project_fee_sats, 0);
    }

    #[test]
    fn maker_status_idle_after_unlock_never_auto_starts() {
        let (_d, s) = session();
        s.create_wallet(PW, 12, "signet").unwrap();
        let st = s.with_unlocked(|u| Ok(u.maker_status.clone())).unwrap();
        assert_eq!(st.phase, MakerRunPhase::Idle);
        assert!(!st.offering);
        assert!(st.message.to_lowercase().contains("never auto-starts") || st.message.to_lowercase().contains("not offering"));
        assert!(s.maker_explainer().contains("optional"));
        // Relock + unlock still idle (role is per-session, never persisted as running).
        s.lock_wallet().unwrap();
        s.unlock_wallet(PW).unwrap();
        let st2 = s.with_unlocked(|u| Ok(u.maker_status.clone())).unwrap();
        assert_eq!(st2.phase, MakerRunPhase::Idle);
        assert!(!st2.offering);
    }

    #[tokio::test]
    async fn start_maker_refuses_locked_and_down_backends_on_mainnet_and_signet() {
        let (_d, s) = session();
        let err = s.start_maker(PW, None).await.unwrap_err();
        assert_eq!(err.kind, GuiErrorKind::WalletLocked);

        // Mainnet beta: a Mainnet wallet is not refused for its network;
        // with backends down it fails closed on the backend/Tor gate.
        s.create_wallet(PW, 12, "bitcoin").unwrap();
        let err = s.start_maker(PW, None).await.unwrap_err();
        assert!(
            matches!(
                err.kind,
                GuiErrorKind::BackendUnavailable | GuiErrorKind::TorRequired
            ),
            "kind={:?} msg={}",
            err.kind,
            err.message
        );
        assert!(!err.message.to_lowercase().contains("mainnet"), "{}", err.message);

        let (_d2, s2) = session();
        s2.create_wallet(PW, 12, "signet").unwrap();
        let err = s2.start_maker(PW, None).await.unwrap_err();
        assert!(
            matches!(
                err.kind,
                GuiErrorKind::BackendUnavailable | GuiErrorKind::TorRequired
            ),
            "kind={:?} msg={}",
            err.kind,
            err.message
        );
    }

    #[tokio::test]
    async fn start_maker_refuses_invalid_zero_fee_overrides() {
        let (_d, s) = session();
        s.create_wallet(PW, 12, "signet").unwrap();
        let err = s
            .start_maker(
                PW,
                Some(MakerOfferOverrides {
                    cjfee_r: Some("0".into()),
                    ..Default::default()
                }),
            )
            .await
            .unwrap_err();
        assert!(
            err.message.to_lowercase().contains("fee"),
            "{}",
            err.message
        );
    }

    #[test]
    fn session_mix_futures_are_send() {
        fn assert_send<T: Send>(_: &T) {}
        let (_d, s) = session();
        assert_send(&s.preview_mix(0, 0, None, None));
        assert_send(&s.start_mix(PW, 0, 0, None, None));
        assert_send(&s.mix_status());
        assert_send(&s.stop_mix());
        assert_send(&s.maker_status());
        assert_send(&s.start_maker(PW, None));
        assert_send(&s.stop_maker());
    }


    #[test]
    fn recover_with_birthday_arms_pending_scan_scoped_to_wallet() {
        let (_d, s) = session();
        let phrase =
            "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";
        // Invalid choice refuses before any wallet is written.
        let err = s
            .recover_wallet_named_with_birthday(
                PW,
                phrase,
                "",
                "signet",
                false,
                "",
                Some(BirthdayChoice::CustomHeight { height: 0 }),
            )
            .unwrap_err();
        assert!(err.message.contains("scan start height"));
        assert!(!s.session_status().unwrap().wallet_exists);

        let summary = s
            .recover_wallet_named_with_birthday(
                PW,
                phrase,
                "",
                "signet",
                false,
                "",
                Some(BirthdayChoice::CustomHeight { height: 12_345 }),
            )
            .unwrap();
        assert_eq!(summary.birthday_height, Some(12_345));
        assert_eq!(summary.scan_start_height, Some(12_345));
        assert!(summary.recovery_scan_pending);
        let status = s.session_status().unwrap();
        assert_eq!(status.birthday_height, Some(12_345));
        assert!(status.recovery_scan_pending);
        let pending = s.pending_scan_for(&summary.name, Network::Signet).unwrap();
        assert_eq!(pending.resolved_height, Some(12_345));
        // Scoped: another wallet/network does not see it.
        assert!(s.pending_scan_for("other", Network::Signet).is_none());
        assert!(s.pending_scan_for(&summary.name, Network::Bitcoin).is_none());
    }

    #[test]
    fn recover_with_preset_waits_for_tip_and_plain_recover_clears_stale() {
        let (_d, s) = session();
        let phrase =
            "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";
        let summary = s
            .recover_wallet_named_with_birthday(
                PW,
                phrase,
                "",
                "signet",
                false,
                "",
                Some(BirthdayChoice::Last30Days),
            )
            .unwrap();
        // Height resolves at Sync when the tip is known.
        assert_eq!(summary.birthday_height, None);
        assert!(summary.recovery_scan_pending);
        assert_eq!(
            s.pending_scan_for(&summary.name, Network::Signet)
                .unwrap()
                .resolved_height,
            None
        );
        // A fresh plain recovery of the same wallet clears the stale
        // pending entry so it cannot leak into a normal sync.
        s.lock_wallet().unwrap();
        let summary = s
            .recover_wallet_named_with_birthday(
                PW,
                phrase,
                "",
                "signet",
                true,
                "",
                None,
            )
            .unwrap();
        assert!(!summary.recovery_scan_pending);
        assert!(s.pending_scan_for(&summary.name, Network::Signet).is_none());
    }

    #[tokio::test]
    async fn send_fee_change_after_preview_requires_fresh_preview() {
        let (_d, s) = session();
        s.create_wallet(PW, 12, "signet").unwrap();
        let dest = s.peek_receive_address(0).unwrap();
        let preview = s
            .preview_send_with_fee(
                &dest,
                10_000,
                0,
                None,
                Some("easy"),
                Some(SendFeeChoice::Normal),
            )
            .await
            .unwrap();
        assert_eq!(preview.fee_option, "normal");
        assert_eq!(preview.fee_txfee, Some(3));
        // Same payment, different fee: refused at the snapshot gate.
        let err = s
            .start_send_with_fee(
                PW,
                &dest,
                10_000,
                0,
                None,
                Some("easy"),
                false,
                Some(SendFeeChoice::Fast),
            )
            .await
            .unwrap_err();
        assert_eq!(err.code, "preview_required");
        // Preview again and confirm with the same fee: passes the
        // snapshot gate (fails later at the backend guard).
        let _ = s
            .preview_send_with_fee(
                &dest,
                10_000,
                0,
                None,
                Some("easy"),
                Some(SendFeeChoice::Normal),
            )
            .await
            .unwrap();
        let err = s
            .start_send_with_fee(
                PW,
                &dest,
                10_000,
                0,
                None,
                Some("easy"),
                false,
                Some(SendFeeChoice::Normal),
            )
            .await
            .unwrap_err();
        assert_ne!(err.code, "preview_required");
    }

    #[tokio::test]
    async fn notifications_toggle_hide_amounts_and_progress_without_backends() {
        let (_d, s) = session();
        assert!(s.notifications_enabled());
        assert!(!s.hide_amounts());
        s.queue_notification(sent_notification(Some(100_000), false));
        assert_eq!(s.drain_notifications().len(), 1);
        // Disabling clears anything queued and stops queueing.
        s.queue_notification(sent_notification(Some(100_000), false));
        s.set_notifications_enabled(false);
        assert!(s.drain_notifications().is_empty());
        s.queue_notification(sent_notification(Some(100_000), false));
        assert!(s.drain_notifications().is_empty());
        assert!(s.poll_notifications().await.is_empty());
        s.set_hide_amounts(true);
        assert!(s.hide_amounts());
        assert!(s.session_status().unwrap().hide_amounts);
        assert!(!s.session_status().unwrap().notifications_enabled);
        // No backends: indeterminate starting progress, no paths.
        let progress = s.sync_progress().await;
        assert_eq!(progress.phase, "starting");
        assert!(progress.percent.is_none());
        assert!(!progress.message.contains('/'));
    }

    #[tokio::test]
    async fn tumbler_invalid_preset_or_target_refused_before_daemon() {
        let (_d, s) = session();
        s.create_wallet(PW, 12, "signet").unwrap();
        let mut params = TumblerParameters::default();
        params.schedule_preset = Some("turbo".into());
        let err = s
            .tumbler_create_plan_with_target(Some(params), false, None)
            .await
            .unwrap_err();
        assert!(err.message.contains("schedule preset"));
        let err = s
            .tumbler_create_plan_with_target(None, false, Some(99))
            .await
            .unwrap_err();
        assert!(err.message.contains("target pocket"));
    }

    /// Standard BIP39 test vector (not a real wallet).
    const TEST_PHRASE: &str =
        "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";

    #[test]
    fn reveal_recovery_phrase_needs_unlocked_wallet_and_correct_password() {
        let (_d, s) = session();
        s.recover_wallet(PW, TEST_PHRASE, "signet", false).unwrap();

        // Unlocked + right password: the phrase comes back.
        let shown = s.reveal_recovery_phrase(PW).unwrap();
        assert_eq!(shown.mnemonic, TEST_PHRASE);
        assert!(!format!("{shown:?}").contains("abandon"));

        // Unlocked + wrong / empty password: error, no words.
        let err = s.reveal_recovery_phrase("not-the-password").unwrap_err();
        assert_eq!(err.code, "wrong_password");
        assert!(!err.message.contains("abandon"));
        let err = s.reveal_recovery_phrase("").unwrap_err();
        assert!(!err.message.contains("abandon"));

        // Locked: refused even with the right password.
        s.lock_wallet().unwrap();
        let err = s.reveal_recovery_phrase(PW).unwrap_err();
        assert_eq!(err.kind, crate::gui_api::GuiErrorKind::WalletLocked);
        assert!(!err.message.contains("abandon"));
    }
}

#[cfg(test)]
mod lock_release_tests {
    use super::*;
    use std::sync::atomic::AtomicBool;
    use std::sync::Arc;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

    /// Fake jmwalletd holding one unlocked wallet session.
    struct FakeDaemon {
        unlocked: Arc<AtomicBool>,
        lock_hits: Arc<std::sync::atomic::AtomicUsize>,
    }

    impl Respond for FakeDaemon {
        fn respond(&self, req: &Request) -> ResponseTemplate {
            let p = req.url.path();
            if p == "/api/v1/session" {
                let on = self.unlocked.load(Ordering::SeqCst);
                return ResponseTemplate::new(200).set_body_json(serde_json::json!({
                    "session": on,
                    "wallet_name": if on { "privacy-wallet" } else { "" },
                }));
            }
            if p.ends_with("/lock") {
                self.lock_hits.fetch_add(1, Ordering::SeqCst);
                let auth = req
                    .headers
                    .get("authorization")
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("");
                if auth != "Bearer tok-default" {
                    return ResponseTemplate::new(401);
                }
                self.unlocked.store(false, Ordering::SeqCst);
                return ResponseTemplate::new(200)
                    .set_body_json(serde_json::json!({"walletname": "privacy-wallet"}));
            }
            if p == "/api/v1/wallet/create" {
                if self.unlocked.load(Ordering::SeqCst) {
                    return ResponseTemplate::new(401)
                        .set_body_json(serde_json::json!({"message": "Wallet already unlocked."}));
                }
                self.unlocked.store(true, Ordering::SeqCst);
                return ResponseTemplate::new(201).set_body_json(serde_json::json!({
                    "walletname": "isoltest",
                    "token": "tok-isoltest",
                    "refresh_token": "refresh-isoltest",
                    "seedphrase": "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about",
                }));
            }
            ResponseTemplate::new(404)
        }
    }

    async fn session_with_daemon(
        unlocked: bool,
    ) -> (tempfile::TempDir, GuiSession, MockServer, Arc<AtomicBool>, Arc<std::sync::atomic::AtomicUsize>) {
        let server = MockServer::start().await;
        let flag = Arc::new(AtomicBool::new(unlocked));
        let hits = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        Mock::given(method("GET"))
            .respond_with(FakeDaemon { unlocked: flag.clone(), lock_hits: hits.clone() })
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/api/v1/wallet/create"))
            .respond_with(FakeDaemon { unlocked: flag.clone(), lock_hits: hits.clone() })
            .mount(&server)
            .await;
        let dir = tempfile::TempDir::new().unwrap();
        let policy = TorPolicy::default();
        let mut sync = SyncOrchestrator::new(policy.clone()).unwrap();
        sync.jm.config_mut().base_url = server.uri();
        sync.jm.config_mut().no_tls = true;
        let s = GuiSession::with_orchestrator(dir.path().join("wallets"), policy, sync);
        (dir, s, server, flag, hits)
    }

    #[tokio::test]
    async fn lock_releases_joinmarket_daemon_wallet_session() {
        let (_d, s, _srv, unlocked, hits) = session_with_daemon(true).await;
        s.create_wallet("unit-test-password", 12, "signet").unwrap();
        s.with_unlocked(|u| {
            u.jm_token = Some("tok-default".into());
            u.jm_walletname = Some("privacy-wallet".into());
            Ok(())
        })
        .unwrap();

        let st = s.lock_wallet_and_release().await.unwrap();
        assert!(!st.unlocked);
        assert_eq!(hits.load(Ordering::SeqCst), 1, "daemon lock called with the session token");
        assert!(!unlocked.load(Ordering::SeqCst), "daemon wallet session released");
    }

    #[tokio::test]
    async fn create_after_lock_releases_leftover_daemon_session_first() {
        // Simulate the old behaviour: GUI locked but daemon still unlocked.
        let (_d, s, _srv, unlocked, hits) = session_with_daemon(true).await;
        s.create_wallet("unit-test-password", 12, "signet").unwrap();
        s.remember_jm_session("tok-default", "privacy-wallet");
        s.lock_wallet().unwrap();
        assert!(unlocked.load(Ordering::SeqCst));

        // Backends cannot start in unit tests (no Tor); exercise the release
        // step that create runs before POST /wallet/create.
        assert!(s.release_jm_wallet_session().await);
        assert_eq!(hits.load(Ordering::SeqCst), 1);
        assert!(!unlocked.load(Ordering::SeqCst));

        let client = { s.sync.lock().await.jm.client().unwrap() };
        let auth = client.wallet_create("isoltest", "another-password", "").await;
        assert!(auth.is_ok(), "create succeeds once the previous session is released");
    }

    #[tokio::test]
    async fn release_without_token_leaves_foreign_daemon_alone() {
        let (_d, s, _srv, unlocked, hits) = session_with_daemon(true).await;
        // No token remembered and jmwalletd was not started by this app.
        assert!(!s.release_jm_wallet_session().await);
        assert_eq!(hits.load(Ordering::SeqCst), 0);
        assert!(unlocked.load(Ordering::SeqCst));
    }
}

#[cfg(test)]
mod integration_tests {
    use super::*;
    use super::tests::{coin_at, report_with, session, PW};

    #[test]
    fn create_recover_unlock_refuse_while_unlocked() {
        let (_d, s) = session();
        let created = s.create_wallet(PW, 12, "signet").unwrap();
        assert!(s.create_wallet_named(PW, 12, "signet", "travel").is_err());
        assert!(s
            .recover_wallet_named(PW, &created.mnemonic, "signet", false, "travel")
            .is_err());
        assert!(s.unlock_wallet(PW).is_err());
        s.lock_wallet().unwrap();
        assert!(s.unlock_wallet(PW).is_ok());
    }

    #[test]
    fn password_policy_applies_to_new_passwords_only() {
        let (_d, s) = session();
        assert!(s.create_wallet("12345678", 12, "signet").is_err());
        assert!(s.create_wallet("password1234", 12, "signet").is_err());
        s.create_wallet(PW, 12, "signet").unwrap();
        // Change password: weak new refused, strong accepted, fingerprint same.
        assert!(s.change_password(PW, "short").is_err());
        assert!(s.change_password("wrong-old-password", "new-long-password-1").is_err());
        let fp_before = s.session_status().unwrap().fingerprint;
        let res = s.change_password(PW, "new-long-password-1").unwrap();
        assert!(!res.jm_password_rotated);
        assert_eq!(res.fingerprint, fp_before);
        s.lock_wallet().unwrap();
        assert!(s.unlock_wallet(PW).is_err());
        assert!(s.unlock_wallet("new-long-password-1").is_ok());
    }

    #[test]
    fn operation_guard_is_single_flight_and_phase_aware() {
        let (_d, s) = session();
        s.create_wallet(PW, 12, "signet").unwrap();
        {
            let _op = s.begin_operation(OperationKind::Send).unwrap();
            assert!(s.begin_operation(OperationKind::Send).is_err());
            assert!(s.begin_operation(OperationKind::Mix).is_err());
            assert!(s.begin_operation(OperationKind::Maker).is_err());
            assert!(s.begin_operation(OperationKind::Sync).is_err());
        }
        // Maker offering blocks Send/Mix but not Sync.
        s.with_unlocked(|u| {
            u.maker_status.phase = MakerRunPhase::Offering;
            u.maker_status.offering = true;
            Ok(())
        })
        .unwrap();
        assert!(s.begin_operation(OperationKind::Send).is_err());
        assert!(s.begin_operation(OperationKind::Mix).is_err());
        assert!(s.begin_operation(OperationKind::Sync).is_ok());
        // Mix running blocks Send/Maker/Sync.
        s.with_unlocked(|u| {
            u.maker_status.phase = MakerRunPhase::Idle;
            u.maker_status.offering = false;
            u.mix_status.phase = MixRunPhase::Running;
            Ok(())
        })
        .unwrap();
        assert!(s.begin_operation(OperationKind::Send).is_err());
        assert!(s.begin_operation(OperationKind::Maker).is_err());
        assert!(s.begin_operation(OperationKind::Sync).is_err());
    }

    #[tokio::test]
    async fn auto_lock_locks_idle_session() {
        let (_d, s) = session();
        s.create_wallet(PW, 12, "signet").unwrap();
        s.set_auto_lock(Some(Duration::from_millis(1)));
        // Backdate activity so the deadline has passed.
        *s.last_activity.lock().unwrap() = Instant::now() - Duration::from_secs(60);
        assert!(s.auto_lock_if_idle().await);
        assert!(!s.session_status().unwrap().unlocked);
        assert!(s.current_balance().is_err());
    }

    #[tokio::test]
    async fn send_confirm_must_match_preview_snapshot() {
        let (_d, s) = session();
        let created = s.create_wallet(PW, 12, "signet").unwrap();
        let _ = created;
        // No preview at all: confirm refuses before any daemon work.
        let dest = s.peek_receive_address(0).unwrap();
        let err = s
            .start_send(PW, &dest, 10_000, 0, None, Some("easy"), false)
            .await
            .unwrap_err();
        assert_eq!(err.code, "preview_required");
        // Preview A, confirm B (different amount): refuses.
        let _ = s
            .preview_send(&dest, 10_000, 0, None, Some("easy"))
            .await
            .unwrap();
        let err = s
            .start_send(PW, &dest, 0, 0, None, Some("easy"), false)
            .await
            .unwrap_err();
        assert_eq!(err.code, "preview_required", "sweep after fixed preview must refuse");
        // Preview then confirm identical: passes the snapshot gate and fails
        // later at backend guard (no daemon in tests), not preview_required.
        let _ = s
            .preview_send(&dest, 10_000, 0, None, Some("easy"))
            .await
            .unwrap();
        let err = s
            .start_send(PW, &dest, 10_000, 0, None, Some("easy"), false)
            .await
            .unwrap_err();
        assert_ne!(err.code, "preview_required");
        // Regression (0.5.2 Bug #8): a pre-broadcast failure (such as backend
        // guard or wrong password) must NOT destroy the armed preview snapshot,
        // so retrying Confirm with the same previewed details still passes the
        // snapshot gate instead of failing with preview_required.
        let err_retry = s
            .start_send(PW, &dest, 10_000, 0, None, Some("easy"), false)
            .await
            .unwrap_err();
        assert_ne!(err_retry.code, "preview_required");
    }

    #[tokio::test]
    async fn mix_confirm_must_match_preview_snapshot() {
        let (_d, s) = session();
        s.create_wallet(PW, 12, "signet").unwrap();
        // No preview: refuses before daemon work.
        let err = s.start_mix(PW, 0, 50_000, Some(4), None).await.unwrap_err();
        assert_eq!(err.code, "preview_required");
    }

    #[test]
    fn apply_sync_result_keeps_coin_version_when_coins_unchanged() {
        let (_d, s) = session();
        s.create_wallet(PW, 12, "signet").unwrap();
        let wallet = s.with_unlocked(|u| Ok(u.wallet.snapshot())).unwrap();
        let c1 = coin_at(&wallet, 3, false, 0, 10, 200_000);
        s.apply_sync_result(&wallet, &report_with(vec![c1.clone()])).unwrap();
        let v1 = s.coin_version.load(Ordering::SeqCst);

        // Identical coin set or mature coin gaining +1 confirmation must NOT bump coin_version.
        let mut c1_older = c1.clone();
        c1_older.coin.confirmations = 11;
        s.apply_sync_result(&wallet, &report_with(vec![c1_older])).unwrap();
        assert_eq!(s.coin_version.load(Ordering::SeqCst), v1);

        // Crossing spendability/maturity or adding a coin MUST bump coin_version.
        let c2 = coin_at(&wallet, 3, true, 0, 0, 50_000);
        s.apply_sync_result(&wallet, &report_with(vec![c1.clone(), c2])).unwrap();
        let v2 = s.coin_version.load(Ordering::SeqCst);
        assert!(v2 > v1, "new coin must bump coin_version");

        // Unconfirmed coin confirming (0 -> 1) MUST bump coin_version.
        let c2_conf = coin_at(&wallet, 3, true, 0, 1, 50_000);
        s.apply_sync_result(&wallet, &report_with(vec![c1, c2_conf])).unwrap();
        assert!(s.coin_version.load(Ordering::SeqCst) > v2);
    }

    #[tokio::test]
    async fn daemon_network_verification_fails_closed_on_mismatch() {
        let (_d, s) = session();
        s.create_wallet(PW, 12, "signet").unwrap();
        // Default backend config is signet/jm/neutrino but the Neutrino
        // --network/--datadir args are not set until alignment, so strict
        // verification must fail closed rather than assume.
        assert!(s.verify_daemon_network(Network::Signet, "test").await.is_err());
        assert!(s.verify_daemon_network(Network::Bitcoin, "test").await.is_err());
        // Align exactly as ensure_wallet_network would, then it passes for
        // Signet and still refuses Mainnet.
        {
            let mut sync = s.sync.lock().await;
            sync.ensure_wallet_network(Network::Signet).await.unwrap();
        }
        assert!(s.verify_daemon_network(Network::Signet, "test").await.is_ok());
        assert!(s.verify_daemon_network(Network::Bitcoin, "test").await.is_err());
    }

    #[test]
    fn pending_spent_coins_cannot_reenter_cache() {
        let (_d, s) = session();
        s.create_wallet(PW, 12, "signet").unwrap();
        let wallet = s
            .with_unlocked(|u| Ok(u.wallet.snapshot()))
            .unwrap();
        let coin = coin_at(&wallet, 0, false, 0, 7, 50_000);
        let utxo = coin.coin.utxo.clone();
        s.pending_spent.lock().unwrap().insert(utxo.clone());
        let report = report_with(vec![coin]);
        s.apply_sync_result(&wallet, &report).unwrap();
        let coins = s.list_coins().unwrap();
        assert!(coins.mixdepths[0].coins.iter().all(|c| c.utxo != utxo));
    }

    #[test]
    fn passphrase_recover_unlock_and_backup_confirm() {
        let (_d, s) = session();
        let phrase = "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";
        let summary = s
            .recover_wallet_named_with_passphrase(PW, phrase, "TREZOR", "bitcoin", false, "default")
            .unwrap();
        assert!(summary.bip39_passphrase);
        assert!(summary.fingerprint.is_some());
        assert!(s.confirm_mnemonic_backup(phrase).unwrap());
        assert!(!s.confirm_mnemonic_backup("abandon abandon").unwrap());
        s.lock_wallet().unwrap();
        // Plain unlock fails closed with a passphrase-specific code.
        let err = s.unlock_wallet(PW).unwrap_err();
        assert_eq!(err.code, "passphrase_required");
        assert!(s.unlock_wallet_with_passphrase(PW, "wrong").is_err());
        let sum = s.unlock_wallet_with_passphrase(PW, "TREZOR").unwrap();
        assert_eq!(sum.fingerprint, summary.fingerprint);
    }

    #[test]
    fn reserved_wallet_name_refused_at_create() {
        let (_d, s) = session();
        assert!(s
            .create_wallet_named(PW, 12, "signet", "privacy-wallet")
            .is_err());
        assert!(s.create_wallet_named(PW, 12, "signet", "com9").is_err());
    }

    fn running_plan() -> TumblerPlanView {
        let mut plan = TumblerPlanView {
            plan_id: "p1".into(),
            status: "running".into(),
            ..Default::default()
        };
        plan.refresh_derived();
        plan
    }

    #[test]
    fn explorer_url_comes_from_unlocked_session_network() {
        let txid = "a10513ff4e49b8331360ee221bf5b63f72459e435e2a9a77bdd0cddc1bd351ac";
        let (_d, s) = session();
        assert_eq!(
            s.explorer_tx_url(txid).unwrap_err().kind,
            GuiErrorKind::WalletLocked,
            "locked: no network to pick from"
        );
        s.create_wallet(PW, 12, "signet").unwrap();
        assert_eq!(
            s.explorer_tx_url(txid).unwrap(),
            format!("https://mempool.space/signet/tx/{txid}")
        );
        assert!(s.explorer_tx_url("not-a-txid").is_err());
        assert!(s.explorer_tx_url(&format!("{txid}/../../etc")).is_err());
    }

    #[test]
    fn tumbler_running_blocks_mix_send_maker_sync_and_keeps_awake() {
        let (_d, s) = session();
        let created = s.create_wallet(PW, 12, "signet").unwrap();
        assert!(!s.keep_awake_needed());
        s.cache_tumbler_plan(&created.name, Some(&running_plan()));
        assert!(s.keep_awake_needed(), "Auto-Mix must prevent sleep");
        for kind in [
            OperationKind::Mix,
            OperationKind::Send,
            OperationKind::Maker,
            OperationKind::Sync,
            OperationKind::Maintenance,
        ] {
            let err = match s.begin_operation(kind) {
                Ok(_) => panic!("{kind:?} must refuse while Auto-Mix runs"),
                Err(e) => e,
            };
            assert!(err.message.contains("Auto-Mix is running"), "{}", err.message);
        }
        // Auto-Mix control calls themselves (stop) stay possible.
        assert!(s.begin_operation(OperationKind::Tumbler).is_ok());
        // Plan ends: exclusion and keep-awake clear.
        let mut done = running_plan();
        done.status = "completed".into();
        s.cache_tumbler_plan(&created.name, Some(&done));
        assert!(!s.keep_awake_needed());
        assert!(s.begin_operation(OperationKind::Sync).is_ok());
    }

    #[tokio::test]
    async fn auto_lock_defers_while_tumbler_mix_or_maker_active() {
        // : idle auto-lock NEVER interrupts active
        // Mix/Auto-Mix/Maker, matching UI/manual.
        let (_d, s) = session();
        let created = s.create_wallet(PW, 12, "signet").unwrap();
        s.cache_tumbler_plan(&created.name, Some(&running_plan()));
        s.set_auto_lock(Some(Duration::from_millis(1)));
        *s.last_activity.lock().unwrap() = Instant::now() - Duration::from_secs(60);
        assert!(!s.auto_lock_if_idle().await, "must defer while Auto-Mix runs");
        assert!(s.session_status().unwrap().unlocked);
        assert_eq!(s.session_status().unwrap().auto_lock_in_seconds, None);
        assert!(s.keep_awake_needed());
        assert!(!s.release_jm_wallet_session().await, "release must refuse mid-plan");
        assert!(s.shutdown_backends().await.is_err());
        // Plan ends: idle lock proceeds again.
        let mut done = running_plan();
        done.status = "completed".into();
        s.cache_tumbler_plan(&created.name, Some(&done));
        *s.last_activity.lock().unwrap() = Instant::now() - Duration::from_secs(60);
        assert!(s.auto_lock_if_idle().await);
        assert!(!s.session_status().unwrap().unlocked);

        // Mix Running and Maker Offering defer too.
        let (_d2, s2) = session();
        s2.create_wallet(PW, 12, "signet").unwrap();
        s2.set_auto_lock(Some(Duration::from_millis(1)));
        s2.with_unlocked(|u| {
            u.mix_status.phase = MixRunPhase::Running;
            Ok(())
        })
        .unwrap();
        *s2.last_activity.lock().unwrap() = Instant::now() - Duration::from_secs(60);
        assert!(!s2.auto_lock_if_idle().await, "Mix Running defers");
        s2.with_unlocked(|u| {
            u.mix_status.phase = MixRunPhase::Idle;
            u.maker_status.phase = MakerRunPhase::Offering;
            Ok(())
        })
        .unwrap();
        *s2.last_activity.lock().unwrap() = Instant::now() - Duration::from_secs(60);
        assert!(!s2.auto_lock_if_idle().await, "Maker Offering defers");
        s2.with_unlocked(|u| {
            u.maker_status.phase = MakerRunPhase::Unknown;
            Ok(())
        })
        .unwrap();
        *s2.last_activity.lock().unwrap() = Instant::now() - Duration::from_secs(60);
        assert!(!s2.auto_lock_if_idle().await, "Maker Unknown defers");
    }

    #[tokio::test]
    async fn manual_lock_retains_daemon_for_tumbler() {
        let (_d, s) = session();
        let created = s.create_wallet(PW, 12, "signet").unwrap();
        s.cache_tumbler_plan(&created.name, Some(&running_plan()));
        let status = s.lock_wallet_and_release().await.unwrap();
        assert!(!status.unlocked);
        assert!(
            status.lock_warning.as_deref().unwrap_or("").contains("Auto-Mix keeps running"),
            "{:?}",
            status.lock_warning
        );
        assert!(s.tumbler_running_wallet_name().is_some());
    }

    #[tokio::test]
    async fn tumbler_calls_refuse_locked_and_invalid_params() {
        let (_d, s) = session();
        assert_eq!(
            s.tumbler_status().await.unwrap_err().kind,
            GuiErrorKind::WalletLocked
        );
        s.create_wallet(PW, 12, "signet").unwrap();
        // Invalid parameters are refused before any daemon work.
        let err = s
            .tumbler_create_plan(
                Some(TumblerParameters {
                    maker_count_min: Some(9),
                    maker_count_max: Some(5),
                    ..Default::default()
                }),
                false,
            )
            .await
            .unwrap_err();
        assert!(err.message.contains("maker count"), "{}", err.message);
        // Empty password never starts anything.
        assert!(s.tumbler_start("").await.is_err());
        // No JoinMarket session yet: status says so instead of "no plan".
        let err = s.tumbler_status().await.unwrap_err();
        assert_eq!(err.code, "jm_session_required", "{}", err.message);
    }

    #[test]
    fn tumbler_start_initializes_commitment_history_before_daemon_start() {
        let src = include_str!("gui_session.rs");
        let start = src
            .find("pub async fn tumbler_start(")
            .expect("tumbler_start");
        let body = &src[start..];
        let end = body.find("\n    // Current Auto-Mix plan").unwrap_or(body.len());
        let body = &body[..end];
        let check = body
            .find("ensure_commitment_history_for_mix(&data_dir, &walletname)")
            .expect("tumbler_start must run the commitment-history check");
        let daemon = body
            .find(".tumbler_start(&walletname, &token)")
            .expect("daemon tumbler_start call");
        assert!(
            check < daemon,
            "commitment history must be ensured before Auto-Mix starts"
        );
    }

    #[test]
    fn commitment_history_errors_keep_restore_guidance() {
        let e = commitment_history_error(crate::error::Error::JmApi(
            "Commitment history is missing at x. Restore trusted history.".into(),
        ));
        assert!(e.message.contains("Restore trusted history"), "{}", e.message);
        let e = commitment_history_error(crate::error::Error::BinaryNotFound(
            "jm-init-commitment-history.py".into(),
        ));
        assert!(
            e.message.contains("jm-init-commitment-history.py"),
            "{}",
            e.message
        );
    }

    #[test]
    fn tumbler_error_preserves_daemon_message() {
        let e = tumbler_error(crate::error::Error::JmApi(
            "tumbler plan status 400 Bad Request: Wallet has no confirmed coins to tumble.".into(),
        ));
        assert_eq!(e.message, "Wallet has no confirmed coins to tumble.");
        assert_eq!(e.kind, GuiErrorKind::InvalidInput);
        let e = tumbler_error(crate::error::Error::JmApi(
            "tumbler start status 409 Conflict: A coinjoin or maker service is already running.".into(),
        ));
        assert_eq!(e.message, "A coinjoin or maker service is already running.");
        let e = tumbler_error(crate::error::Error::Http("error sending request".into()));
        assert_eq!(e.kind, GuiErrorKind::BackendUnavailable);
        assert!(!e.message.contains("error sending"), "{}", e.message);
    }

    #[test]
    fn pending_unknown_excludes_coins_and_reconciles() {
        let (_d, s) = session();
        let created = s.create_wallet(PW, 12, "signet").unwrap();
        let wallet = s.with_unlocked(|u| Ok(u.wallet.snapshot())).unwrap();
        let coin = coin_at(&wallet, 0, false, 0, 7, 100_000);
        let other = coin_at(&wallet, 0, false, 1, 8, 100_000);
        let locked_id = coin.coin.utxo.clone();
        s.apply_sync_result(&wallet, &report_with(vec![coin.clone(), other.clone()]))
            .unwrap();
        s.store_pending_unknown(
            &created.name,
            PendingUnknownSend {
                input_utxo_ids: vec![locked_id.clone()],
                destination: "tb1qexample".into(),
                amount_sats: 50_000,
                sweep: false,
                mixdepth: 0,
                preview_binding: "bind-1".into(),
                reason: "lost".into(),
                // Aged past the propagation safeguard.
                created_unix_seconds: crate::scan_window::now_unix_seconds() - 3600,
                created_tip_height: None,
                quarantined_corrupt: false,
            },
        );
        assert!(s.send_outcome_unknown_pending());
        assert!(s.session_status().unwrap().send_outcome_unknown);
        // Explicit selection of the locked coin refuses structured.
        let err = s
            .require_no_pending_unknown_ids(&created.name, &[locked_id.clone()])
            .unwrap_err();
        assert!(err.unknown_outcome && err.code == "SEND_OUTCOME_UNKNOWN");
        // Exclusion helper drops it, keeps the other.
        let usable = s.coins_excluding_pending_unknown(&created.name, &[coin, other]);
        assert_eq!(usable.len(), 1);
        assert_ne!(usable[0].coin.utxo, locked_id);
        // Mix selection never pins it.
        let (selection, _net, _disc) = s.build_mix_selection(0, 0, Some(4), None).unwrap();
        assert!(selection.coins.iter().all(|c| c.utxo != locked_id));
        // Neutrino-report-only presence (no daemon evidence) never
        // releases, even after a complete sync.
        let notes = s.reconcile_pending_unknown_after_sync(
            &created.name,
            None,
            Some(&[]),
            true,
            None,
        );
        assert!(notes.iter().any(|n| n.contains("still unknown")));
        assert!(s.send_outcome_unknown_pending());
        // Daemon UTXO presence + complete history + aged -> released.
        let daemon_ids = vec![locked_id.clone()];
        let notes = s.reconcile_pending_unknown_after_sync(
            &created.name,
            Some(&daemon_ids),
            Some(&[]),
            true,
            None,
        );
        assert!(notes.iter().any(|n| n.contains("did not broadcast")));
        assert!(!s.send_outcome_unknown_pending());
    }

    #[test]
    fn refresh_identity_and_sync_progress_sanitize() {
        let (_d, s) = session();
        let created = s.create_wallet(PW, 12, "signet").unwrap();
        let wallet = s.with_unlocked(|u| Ok(u.wallet.snapshot())).unwrap();
        // Wrong wallet name / generation refuses inside with_unlocked.
        assert!(s
            .apply_sync_result_for_wallet("other-wallet", None, &wallet, &report_with(vec![]))
            .is_err());
        let gen = s.lock_generation.load(Ordering::SeqCst);
        assert!(s
            .apply_sync_result_for_wallet(&created.name, Some(gen + 1), &wallet, &report_with(vec![]))
            .is_err());
        assert!(s
            .apply_sync_result_for_wallet(&created.name, Some(gen), &wallet, &report_with(vec![]))
            .is_ok());
        // Fake-ready progress downgraded unless Neutrino says synced.
        let ready = SyncProgress {
            phase: "idle".into(),
            in_progress: false,
            percent: Some(100.0),
            message: "Wallet is ready".into(),
            ..Default::default()
        };
        let out = sanitize_sync_progress(ready.clone(), Some(false));
        assert_eq!(out.phase, "starting");
        assert_eq!(out.percent, None);
        let out = sanitize_sync_progress(ready, Some(true));
        assert_eq!(out.phase, "idle");
    }

    #[test]
    fn notification_drain_rebuilds_body_with_current_hide_amounts() {
        let (_d, s) = session();
        s.set_hide_amounts(false);
        s.queue_notification_with_amount(sent_notification(Some(100_000), false), Some(100_000));
        // User hides amounts before the balloon drains.
        s.set_hide_amounts(true);
        let drained = s.drain_notifications();
        assert_eq!(drained.len(), 1);
        assert!(!drained[0].body.contains("100000"), "{}", drained[0].body);
        assert!(!drained[0].body.contains("0.001"), "{}", drained[0].body);
        // Visible again: amount present at drain.
        s.set_hide_amounts(false);
        s.queue_notification_with_amount(sent_notification(Some(100_000), true), Some(100_000));
        let drained = s.drain_notifications();
        assert!(drained[0].body.contains("100000"), "{}", drained[0].body);
    }

    #[tokio::test]
    async fn bond_operations_refuse_while_mix_active_and_stop_noops() {
        let (_d, s) = session();
        s.create_wallet(PW, 12, "signet").unwrap();
        // Idle stops are no-ops without a daemon session.
        assert_eq!(s.stop_mix().await.unwrap().phase, MixRunPhase::Idle);
        assert_eq!(s.stop_maker().await.unwrap().phase, MakerRunPhase::Idle);
        // Bond operation lock conflicts with a running Mix.
        s.with_unlocked(|u| {
            u.mix_status.phase = MixRunPhase::Running;
            Ok(())
        })
        .unwrap();
        let err = match s.begin_operation(OperationKind::Bond) {
            Ok(_) => panic!("bond must refuse while Mix runs"),
            Err(e) => e,
        };
        assert!(err.message.contains("Mix"), "{}", err.message);
        // Stop while Starting refused, state unmutated.
        s.with_unlocked(|u| {
            u.mix_status.phase = MixRunPhase::Starting;
            Ok(())
        })
        .unwrap();
        assert!(s.stop_mix().await.is_err());
        assert_eq!(
            s.with_unlocked(|u| Ok(u.mix_status.phase.clone())).unwrap(),
            MixRunPhase::Starting
        );
    }

    #[test]
    fn maker_preview_empty_wallet_plain_language_and_metadata() {
        let (_d, s) = session();
        s.create_wallet(PW, 12, "signet").unwrap();
        let err = s.preview_maker(None).unwrap_err();
        assert!(err.message.contains("no confirmed coins"), "{}", err.message);
        let meta = s.wallet_metadata().unwrap();
        assert_eq!(meta.makers_min, 1);
        assert_eq!(meta.pocket_max, 4);
        let status = s.session_status().unwrap();
        assert!(status.mix_ranges.is_some() && status.wallet_metadata.is_some());
        assert!(!status.send_outcome_unknown);
    }

    #[test]
    fn pending_unknown_survives_restart_and_corrupt_file_blocks_spending() {
        let (dir, s) = session();
        let created = s.create_wallet(PW, 12, "signet").unwrap();
        let locked_id = format!("{}:0", "a".repeat(64));
        s.store_pending_unknown(
            &created.name,
            PendingUnknownSend {
                input_utxo_ids: vec![locked_id.clone()],
                destination: "tb1qexample".into(),
                amount_sats: 50_000,
                sweep: false,
                mixdepth: 0,
                preview_binding: "bind-restart".into(),
                reason: "lost".into(),
                created_unix_seconds: crate::scan_window::now_unix_seconds(),
                created_tip_height: None,
                quarantined_corrupt: false,
            },
        );
        s.lock_wallet().unwrap();
        drop(s);
        // Fresh process/session over the same wallet dir: lock restored.
        let s2 = GuiSession::new(dir.path().join("wallets"), TorPolicy::default()).unwrap();
        s2.unlock_wallet(PW).unwrap();
        assert!(s2.send_outcome_unknown_pending());
        assert!(s2
            .require_no_pending_unknown_ids(&created.name, &[locked_id])
            .is_err());
        // Corrupt the persisted record: next unlock quarantines it and
        // blocks spend-class operations, while Sync stays available.
        let wallet_path = std::path::PathBuf::from(&created.path);
        let pending_path = crate::send::pending_unknown_path(&wallet_path);
        std::fs::write(&pending_path, "{corrupt").unwrap();
        s2.lock_wallet().unwrap();
        // In-memory entries from before must not mask the sentinel:
        // clear them as a fresh process would not have them.
        s2.pending_unknown_sends.lock().unwrap().clear();
        s2.unlock_wallet(PW).unwrap();
        assert!(s2.send_outcome_unknown_pending());
        assert!(s2.begin_operation(OperationKind::Send).is_err());
        assert!(s2.begin_operation(OperationKind::Mix).is_err());
        assert!(s2.begin_operation(OperationKind::Sync).is_ok());
    }

    #[test]
    fn refresh_in_progress_blocks_operations() {
        let (_d, s) = session();
        s.create_wallet(PW, 12, "signet").unwrap();
        s.refresh_in_progress.store(true, Ordering::SeqCst);
        let err = match s.begin_operation(OperationKind::Send) {
            Ok(_) => panic!("operation must refuse during refresh"),
            Err(e) => e,
        };
        assert!(err.message.contains("refresh"), "{}", err.message);
        s.refresh_in_progress.store(false, Ordering::SeqCst);
        assert!(s.begin_operation(OperationKind::Send).is_ok());
    }

    #[tokio::test]
    async fn unknown_outcome_auto_lock_deferral_is_capped() {
        let (_d, s) = session();
        s.create_wallet(PW, 12, "signet").unwrap();
        s.set_auto_lock(Some(Duration::from_millis(1)));
        // Running defers indefinitely, even with an old Unknown clock.
        s.with_unlocked(|u| {
            u.mix_status.phase = MixRunPhase::Running;
            Ok(())
        })
        .unwrap();
        *s.unknown_auto_lock_since.lock().unwrap() =
            Some(Instant::now() - UNKNOWN_AUTO_LOCK_DEFERRAL_CAP - Duration::from_secs(60));
        *s.last_activity.lock().unwrap() = Instant::now() - Duration::from_secs(3600);
        assert!(!s.auto_lock_if_idle().await, "Running must defer");
        assert!(s.session_status().unwrap().unlocked);
        // Unknown-only past the cap: GUI locks, daemon session retained
        // (no pending release), warning explains.
        s.with_unlocked(|u| {
            u.mix_status.phase = MixRunPhase::Unknown;
            Ok(())
        })
        .unwrap();
        *s.unknown_auto_lock_since.lock().unwrap() =
            Some(Instant::now() - UNKNOWN_AUTO_LOCK_DEFERRAL_CAP - Duration::from_secs(1));
        *s.last_activity.lock().unwrap() = Instant::now() - Duration::from_secs(3600);
        assert!(s.auto_lock_if_idle().await, "Unknown cap must lock");
        let status = s.session_status().unwrap();
        assert!(!status.unlocked);
        assert!(
            status.lock_warning.as_deref().unwrap_or("").contains("unknown"),
            "{:?}",
            status.lock_warning
        );
        assert!(!s.pending_jm_release.load(Ordering::SeqCst));
    }

    #[test]
    fn maker_session_identity_must_match_wallet() {
        let sess = |session: bool, name: &str| crate::jm_client::JmSession {
            session,
            maker_running: true,
            coinjoin_in_process: false,
            wallet_name: name.into(),
            rescanning: false,
            block_height: None,
            network: None,
        };
        assert!(maker_session_identity_trusted(&sess(true, "velum-a"), "velum-a"));
        assert!(maker_session_identity_trusted(&sess(true, "velum-a.jmdat"), "velum-a"));
        assert!(!maker_session_identity_trusted(&sess(true, "velum-b"), "velum-a"));
        assert!(!maker_session_identity_trusted(&sess(false, "velum-a"), "velum-a"));
        assert!(!maker_session_identity_trusted(&sess(true, ""), "velum-a"));
    }

    #[test]
    fn bond_fund_selection_never_merges_groups_or_uses_young_coins() {
        let (_d, s) = session();
        s.create_wallet(PW, 12, "signet").unwrap();
        let wallet = s.with_unlocked(|u| Ok(u.wallet.snapshot())).unwrap();
        let cleaner = coin_at(&wallet, 0, false, 0, 11, 60_000);
        let change = coin_at(&wallet, 0, true, 0, 12, 60_000);
        let mut young = coin_at(&wallet, 0, false, 1, 13, 1_000_000);
        young.coin.confirmations = 1;
        // Cleaner+change together would fill, young alone would fill:
        // neither may be used, so no selection.
        let none = select_bond_fund_inputs(
            &[cleaner.clone(), change.clone(), young],
            0,
            100_000,
            5,
            &HashSet::new(),
        )
        .unwrap();
        assert!(none.is_none());
        // A single eligible cleaner coin fills; reserve vsize counts
        // the 43 vB P2WSH bond output: (11+68+43+31)*5 = 765.
        let big = coin_at(&wallet, 0, false, 2, 14, 200_000);
        let (ids, fee) = select_bond_fund_inputs(
            &[big.clone(), change],
            0,
            100_000,
            5,
            &HashSet::new(),
        )
        .unwrap()
        .unwrap();
        assert_eq!(ids, vec![big.coin.utxo]);
        assert_eq!(fee, 765);
    }

    #[tokio::test]
    async fn sweep_to_pocket_zero_is_accepted_by_validation() {
        let (_d, s) = session();
        s.create_wallet(PW, 12, "signet").unwrap();
        // Pocket 0 must pass pocket validation; the call then fails at
        // backend guards (no daemon in tests), never with a pocket error.
        let err = s
            .sweep_expired_fidelity_bond_with_destination(PW, "aa:0", 0, None, None)
            .await
            .unwrap_err();
        assert!(!err.message.contains("Pocket 1"), "{}", err.message);
        assert!(!err.message.contains("Destination pocket"), "{}", err.message);
    }

    #[test]
    fn tumbler_invalidate_keeps_destination_for_recreate() {
        let (_d, s) = session();
        let created = s.create_wallet(PW, 12, "signet").unwrap();
        let dest = s.peek_receive_address(4).unwrap();
        *s.tumbler_binding.lock().unwrap() = Some((
            created.name.clone(),
            crate::tumbler::TumblerPlanBinding {
                plan_id: "p1".into(),
                destination: dest.clone(),
                destination_mixdepth: 4,
                parameters_hash: "h".into(),
                created_at_unix: 0,
                ttl_seconds: TUMBLER_BINDING_TTL_SECONDS,
            },
            TumblerParameters::default(),
        ));
        s.tumbler_invalidate_plan_binding();
        assert!(s.tumbler_binding.lock().unwrap().is_none());
        // Recreate for the same target reuses the unused destination.
        let (again, md) = s
            .tumbler_destination_for_create(&created.name, Some(4))
            .unwrap();
        assert_eq!(again, dest);
        assert_eq!(md, 4);
    }

    #[tokio::test]
    async fn jwt_proactive_refresh_renews_expiring_token_before_call() {
        use wiremock::matchers::{body_json, header, method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/api/v1/token"))
            .and(header("authorization", "Bearer soon-expiring"))
            .and(body_json(serde_json::json!({
                "grant_type": "refresh_token",
                "refresh_token": "ref-proactive"
            })))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "walletname": "w.jmdat",
                "token": "rotated-proactive",
                "refresh_token": "ref-proactive-2",
                "expires_in": 1800
            })))
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/api/v1/wallet/w.jmdat/tumbler/status"))
            .and(header("authorization", "Bearer rotated-proactive"))
            .respond_with(ResponseTemplate::new(404).set_body_json(serde_json::json!({
                "message": "No tumbler plan found"
            })))
            .expect(1)
            .mount(&server)
            .await;

        let dir = tempfile::tempdir().unwrap();
        let session = GuiSession::new(dir.path().to_path_buf(), TorPolicy::default()).unwrap();
        if let Ok(mut g) = session.jm_session.lock() {
            *g = Some(JmSessionTokens {
                token: "soon-expiring".into(),
                refresh_token: Some("ref-proactive".into()),
                expires_at: Some(Instant::now() + Duration::from_secs(30)),
                walletname: "w.jmdat".into(),
            });
        }
        let client = crate::jm_client::JmClient::new(crate::jm_client::JmClientConfig {
            base_url: server.uri(),
            accept_invalid_certs: true,
            ..Default::default()
        })
        .unwrap();
        let plan = session
            .call_jm_with_refresh(&client, "w.jmdat", "soon-expiring", |c, w, t| async move {
                c.tumbler_status(w, &t).await
            })
            .await
            .unwrap();
        assert!(plan.is_none());
        assert_eq!(
            session.remembered_jm_session(),
            Some(("rotated-proactive".into(), "w.jmdat".into()))
        );
    }

    #[tokio::test]
    async fn jwt_401_signature_expired_refreshes_and_retries_once() {
        use wiremock::matchers::{body_json, header, method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/api/v1/wallet/w.jmdat/tumbler/stop"))
            .and(header("authorization", "Bearer stale-tok"))
            .respond_with(ResponseTemplate::new(401).set_body_json(serde_json::json!({
                "message": "Signature has expired"
            })))
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/api/v1/token"))
            .and(header("authorization", "Bearer stale-tok"))
            .and(body_json(serde_json::json!({
                "grant_type": "refresh_token",
                "refresh_token": "ref-401"
            })))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "walletname": "w.jmdat",
                "token": "fresh-after-401",
                "refresh_token": "ref-401-next",
                "expires_in": 1800
            })))
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/api/v1/wallet/w.jmdat/tumbler/stop"))
            .and(header("authorization", "Bearer fresh-after-401"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "status": "stopped"
            })))
            .expect(1)
            .mount(&server)
            .await;

        let dir = tempfile::tempdir().unwrap();
        let session = GuiSession::new(dir.path().to_path_buf(), TorPolicy::default()).unwrap();
        if let Ok(mut g) = session.jm_session.lock() {
            *g = Some(JmSessionTokens {
                token: "stale-tok".into(),
                refresh_token: Some("ref-401".into()),
                expires_at: Some(Instant::now() + Duration::from_secs(1500)),
                walletname: "w.jmdat".into(),
            });
        }
        let client = crate::jm_client::JmClient::new(crate::jm_client::JmClientConfig {
            base_url: server.uri(),
            accept_invalid_certs: true,
            ..Default::default()
        })
        .unwrap();
        session
            .call_jm_with_refresh(&client, "w.jmdat", "stale-tok", |c, w, t| async move {
                c.tumbler_stop(w, &t).await
            })
            .await
            .unwrap();
        assert_eq!(
            session.remembered_jm_session(),
            Some(("fresh-after-401".into(), "w.jmdat".into()))
        );
    }
    #[tokio::test]
    async fn session_activity_and_preview_recognize_new_own_receive_address() {
        use bitcoin::{Amount, OutPoint, ScriptBuf, Sequence, Transaction, TxIn, TxOut, Witness};
        use std::str::FromStr;

        fn make_tx(prev: OutPoint, outputs: Vec<(String, u64)>) -> crate::neutrino_client::NeutrinoTxRecord {
            let tx = Transaction {
                version: bitcoin::transaction::Version::TWO,
                lock_time: bitcoin::absolute::LockTime::ZERO,
                input: vec![TxIn {
                    previous_output: prev,
                    script_sig: ScriptBuf::new(),
                    sequence: Sequence::MAX,
                    witness: Witness::new(),
                }],
                output: outputs.iter().map(|(a, v)| TxOut {
                    value: Amount::from_sat(*v),
                    script_pubkey: a.parse::<bitcoin::Address<bitcoin::address::NetworkUnchecked>>()
                        .unwrap().require_network(Network::Signet).unwrap().script_pubkey(),
                }).collect(),
            };
            crate::neutrino_client::NeutrinoTxRecord {
                txid: tx.compute_txid().to_string(),
                hex: bitcoin::consensus::encode::serialize_hex(&tx),
                height: 100,
                confirmed: true,
                addresses: outputs.iter().map(|(a, _)| a.clone()).collect(),
                direction: "receive".into(),
            }
        }

        let (_dir, s) = session();
        s.create_wallet(PW, 12, "signet").unwrap();
        let source = s.with_unlocked(|u| {
            let c = coin_at(&u.wallet, 3, false, 0, 3, 50_000);
            u.coins = vec![c.clone()];
            u.synced = true;
            Ok(c)
        }).unwrap();
        let fund = make_tx(
            OutPoint { txid: bitcoin::Txid::from_str(&"a".repeat(64)).unwrap(), vout: 0 },
            vec![(source.coin.address.clone(), 50_000)],
        );
        let mut source = source;
        source.coin.utxo = format!("{}:0", fund.txid);
        s.with_unlocked(|u| {
            u.coins = vec![source.clone()];
            // Prime the activity cache before the user generates a new address.
            let _ = GuiSession::build_session_activity(u, std::slice::from_ref(&fund), 100);
            Ok(())
        }).unwrap();

        let dest = s.new_receive_address(0).unwrap();
        let preview = s.preview_send(
            &dest.address, 20_000, 3, Some(vec![source.coin.utxo.clone()]), Some("easy"),
        ).await.unwrap();
        assert_eq!(preview.own_destination.map(|l| l.mixdepth), Some(0));

        let change = s.with_unlocked(|u| {
            Ok(crate::derivation::derive_address(
                &u.wallet.seed(), Network::Signet, u.wallet.address_type,
                crate::mixdepth::Mixdepth(3), true, 0,
            )?)
        }).unwrap();
        let mut transfer = make_tx(
            OutPoint { txid: bitcoin::Txid::from_str(&fund.txid).unwrap(), vout: 0 },
            vec![(dest.address.clone(), 20_000), (change, 29_700)],
        );
        transfer.confirmed = false;
        transfer.height = 0;

        let wallet_name = s.with_unlocked(|u| Ok(u.name.clone())).unwrap();
        // A local record that originally missed the destination is corrected
        // from the current wallet addresses.
        s.record_pending_activity(&wallet_name, crate::activity::LocalPendingActivity {
            txid: transfer.txid.clone(),
            direction: "send".into(),
            amount_sats: 20_000,
            fee_sats: Some(300),
            source_mixdepth: Some(3),
            dest_mixdepth: None,
            destination: Some(dest.address.clone()),
            timestamp: 1_700_000_000,
            label: None,
        });

        let check = |item: &crate::activity::ActivityItem| {
            assert_eq!(item.direction, "self_transfer");
            assert_eq!(item.amount_sats, 20_000);
            assert_eq!(item.mixdepths, vec![0, 3]);
            assert_eq!(item.label.as_deref(), Some("Internal transfer (Pocket 3 → Pocket 0)"));
        };

        for stage in 0..3 {
            if stage == 2 {
                transfer.confirmed = true;
                transfer.height = 101;
            }
            let history = if stage == 0 {
                vec![fund.clone()]
            } else {
                vec![fund.clone(), transfer.clone()]
            };
            let (mut view, window) = s.with_unlocked(|u| {
                Ok(GuiSession::build_session_activity(u, &history, 101))
            }).unwrap();
            s.merge_wallet_pending_activity_with_window(&wallet_name, &mut view, &window);
            check(view.items.iter().find(|i| i.txid == transfer.txid).unwrap());
        }

        // After locking and unlocking, history alone reconstructs the transfer.
        s.lock_wallet().unwrap();
        s.unlock_wallet(PW).unwrap();
        let history = vec![fund, transfer.clone()];
        let (view, _) = s.with_unlocked(|u| {
            Ok(GuiSession::build_session_activity(u, &history, 101))
        }).unwrap();
        check(view.items.iter().find(|i| i.txid == transfer.txid).unwrap());

        // Preview also recognizes a known coin beyond the normal lookup range.
        let far = s.with_unlocked(|u| {
            let address = crate::derivation::derive_address(
                &u.wallet.seed(), Network::Signet, u.wallet.address_type,
                crate::mixdepth::Mixdepth(0), false, 300,
            )?;
            let mut far = source.clone();
            far.coin.utxo = format!("{}:1", "b".repeat(64));
            far.coin.address = address.clone();
            far.coin.mixdepth = 0;
            far.index = 300;
            u.coins = vec![source.clone(), far];
            u.synced = true;
            Ok(address)
        }).unwrap();
        let preview = s.preview_send(
            &far, 20_000, 3, Some(vec![source.coin.utxo.clone()]), Some("easy"),
        ).await.unwrap();
        assert_eq!(preview.own_destination.map(|l| l.mixdepth), Some(0));
    }
}

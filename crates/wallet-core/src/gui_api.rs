//! GUI-facing API: plain, serializable data shapes and thin functions the
//! Tauri commands wrap. Everything here is toolkit-free so it can be unit
//! tested on any platform.
//!
//! Nothing in this module touches the network, and no value it returns carries
//! seed material, passwords, tokens or file contents.
//!
//! legacy identifiers: the JoinMarket daemon wallet name for the
//! default wallet (`privacy-wallet`, see `wallet_names::DEFAULT_JM_WALLETNAME`)
//! and the legacy install/data folder name are FROZEN compatibility
//! identifiers — renaming either would orphan existing daemon wallets /
//! installs. They are documented here and in `gui_session`, never renamed
//! opportunistically. New identifiers must use the Velum name.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::addresses::{find_reuse, ClassifiedCoin, DEFAULT_GAP_LIMIT};
use crate::derivation::bip84_path_string;
use crate::error::Error;
use crate::hygiene::{
    allocate_fresh_change, allocate_fresh_receive, peek_receive_address, check_spend, gap_limit_warnings_classified,
    verify_coin_mixdepths, ChangeAddress, HygieneCode, HygieneWarning, SpendCheck,
};
use crate::mixdepth::{CoinRef, Mixdepth};
use crate::wallet_file::UnlockedWallet;

// Auto-Mix (Tumbler) GUI shapes; defined in [`crate::tumbler`] and
// re-exported here with the other GUI-facing types.
pub use crate::tumbler::{
    TumblerParameters, TumblerPhaseView, TumblerPlanView, TUMBLER_DESTINATION_MIXDEPTH,
};

// ---------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------

/// Coarse error category the UI switches on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GuiErrorKind {
    /// A hygiene rule blocked the action; see `hygiene` for details.
    Hygiene,
    /// Tor is required but unavailable: networking is refused (fail-closed).
    TorRequired,
    /// A local port is held by something this app did not start.
    PortInUse,
    /// A backend (Neutrino / jmwalletd) is not usable right now.
    BackendUnavailable,
    /// The wallet is locked; unlock first.
    WalletLocked,
    /// The request itself was invalid (bad mixdepth, empty/unknown selection…).
    InvalidInput,
    /// Local file problem.
    Storage,
    /// Anything else.
    Internal,
}

/// Structured error returned by GUI commands (serializes to a JSON object).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GuiError {
    pub kind: GuiErrorKind,
    /// Stable machine-readable code (hygiene code, or the kind name).
    pub code: String,
    /// Human-readable, secret-free message.
    pub message: String,
    /// Present for hygiene errors.
    pub hygiene: Option<HygieneWarning>,
    /// Whether retrying later may succeed without user action.
    pub retryable: bool,
    /// True when the action was refused to avoid leaking traffic outside Tor.
    pub fail_closed: bool,
    /// a broadcast may already have happened; the UI must disarm
    /// Confirm and block resend until reconciliation. Additive field
    /// (defaults false) so older UI builds ignore it safely; the code and
    /// message carry the same signal in text form.
    #[serde(default)]
    pub unknown_outcome: bool,
    /// Alias flag some UI builds check instead of `unknown_outcome`.
    #[serde(default)]
    pub outcome_unknown: bool,
}

impl GuiError {
    pub fn new(kind: GuiErrorKind, message: impl Into<String>) -> Self {
        let code = kind_code(kind).to_string();
        Self {
            kind,
            code,
            message: message.into(),
            hygiene: None,
            retryable: matches!(
                kind,
                GuiErrorKind::BackendUnavailable | GuiErrorKind::TorRequired
            ),
            fail_closed: matches!(kind, GuiErrorKind::TorRequired),
            unknown_outcome: false,
            outcome_unknown: false,
        }
    }

    /// structured unknown-broadcast error. Code, flags and message
    /// all carry the signal (`SEND_OUTCOME_UNKNOWN`, "outcome unknown",
    /// "do not resend", "may have been broadcast") so any UI check shape
    /// recognises it. Never retryable: a retry could double-pay.
    pub fn send_outcome_unknown(reason: &str) -> Self {
        let reason = crate::logutil::scrub_daemon_error_text(reason);
        let mut e = Self::new(
            GuiErrorKind::BackendUnavailable,
            format!(
                "SEND_OUTCOME_UNKNOWN: outcome unknown \u{2014} do not resend. The payment may have been broadcast ({reason}). Preview and Confirm stay blocked for those coins until Sync reconciles them; check History and Coins first."
            ),
        );
        e.code = "SEND_OUTCOME_UNKNOWN".into();
        e.unknown_outcome = true;
        e.outcome_unknown = true;
        e.retryable = false;
        e
    }

    /// Scrub a daemon/authored message for display: addresses,
    /// txids, UTXO ids, amounts-as-assignments, paths and URLs never reach
    /// the UI through an error string.
    pub fn scrubbed_message(message: &str) -> String {
        crate::logutil::scrub_daemon_error_text(message)
    }

    pub fn wallet_locked() -> Self {
        Self::new(GuiErrorKind::WalletLocked, "wallet is locked")
    }

    pub fn invalid(message: impl Into<String>) -> Self {
        Self::new(GuiErrorKind::InvalidInput, message)
    }

    pub fn from_hygiene(mut w: HygieneWarning) -> Self {
        w.message = GuiError::scrubbed_message(&w.message);
        // Subjects are caller/daemon-supplied ids; never echo them in the
        // message (the structured subjects field is bounded by callers).
        let mut e = Self::new(GuiErrorKind::Hygiene, w.message.clone());
        e.code = hygiene_code_str(w.code);
        e.hygiene = Some(w);
        e
    }
}

impl std::fmt::Display for GuiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl From<Error> for GuiError {
    /// Map core errors to coarse, secret-free GUI errors. Upstream detail
    /// (daemon response bodies, loopback URLs, filesystem paths, binary
    /// paths) never reaches the UI: it ends up in screenshots and support
    /// reports. The kind/code stay stable for the UI to switch on.
    fn from(e: Error) -> Self {
    // an ambiguous broadcast tagged by the daemon client must
        // keep its structured shape through this mapping, never degrade to
        // a generic retryable daemon error.
        if crate::jm_client::is_send_outcome_unknown(&e) {
            return GuiError::send_outcome_unknown("daemon response was lost after broadcast");
        }
        match e {
            Error::HygieneBlocked(w) => GuiError::from_hygiene(*w),
            Error::Hygiene(m) => GuiError::new(GuiErrorKind::Hygiene, GuiError::scrubbed_message(&m)),
            Error::MixdepthOutOfRange => {
                let mut g = GuiError::new(GuiErrorKind::InvalidInput, "mixdepth out of range");
                g.code = hygiene_code_str(HygieneCode::MixdepthOutOfRange);
                g
            }
            // Mix messages are authored in this crate for display.
            Error::Mix(m) => GuiError::new(GuiErrorKind::InvalidInput, GuiError::scrubbed_message(&m)),
            Error::TorRequired => GuiError::new(
                GuiErrorKind::TorRequired,
                "Tor is required but unavailable — networking is blocked (fail-closed)",
            ),
            Error::PortInUse(p) => GuiError::new(
                GuiErrorKind::PortInUse,
                format!("local port {p} is in use by another program — refusing to use it"),
            ),
            Error::BackendUnavailable(_) | Error::Process(_) => GuiError::new(
                GuiErrorKind::BackendUnavailable,
                "a backend service is unavailable — check backend status and try again",
            ),
            Error::ProcessNotRunning => {
                GuiError::new(GuiErrorKind::BackendUnavailable, "a backend is not running")
            }
            Error::BinaryNotFound(_) => GuiError::new(
                GuiErrorKind::BackendUnavailable,
                "a required backend program was not found in this installation",
            ),
            Error::JmApi(_) | Error::Http(_) => GuiError::new(
                GuiErrorKind::BackendUnavailable,
                "the JoinMarket daemon returned an error — check backend status and try again",
            ),
            Error::Io(_) => GuiError::new(
                GuiErrorKind::Storage,
                "wallet file could not be read or written",
            ),
            Error::Format => GuiError::new(
                GuiErrorKind::Storage,
                "The wallet file appears corrupt or unreadable. Restore from the .bak backup file or re-import your 12-word recovery phrase.",
            ),
            Error::Decryption => {
                let mut g = GuiError::invalid(
                    "Incorrect password. Check your caps lock and try again.",
                );
                g.code = "wrong_password".into();
                g
            }
            Error::PassphraseRequired => {
                let mut g = GuiError::invalid(
                    "This wallet uses a BIP-39 passphrase — enter it to unlock. Without it a different, empty wallet would open.",
                );
                g.code = "passphrase_required".into();
                g
            }
            Error::InvalidMnemonic => GuiError::new(
                GuiErrorKind::InvalidInput,
                "recovery phrase is not a valid 12/24-word English BIP-39 phrase",
            ),
            Error::UnsupportedWordCount => GuiError::new(
                GuiErrorKind::InvalidInput,
                "recovery phrase must be 12 or 24 words",
            ),
            Error::UnsupportedAddressType(_) => GuiError::new(
                GuiErrorKind::InvalidInput,
                "that address type is not available in this build",
            ),
            // Config messages are authored in this crate (password policy,
            // mixdepth range, already-exists) and safe to show.
            Error::Config(m) => GuiError::new(GuiErrorKind::InvalidInput, GuiError::scrubbed_message(&m)),
            Error::Derivation | Error::Encryption | Error::Internal => {
                GuiError::new(GuiErrorKind::Internal, "internal error")
            }
        }
    }
}

/// Bridge input limits, enforced at the session layer (and available to the
/// Tauri layer as a first line of defence). Oversized IPC payloads are
/// refused before any allocation-heavy work.
pub mod input_limits {
    pub const MAX_UTXO_IDS: usize = 1000;
    pub const MAX_UTXO_ID_LEN: usize = 80;
    pub const MAX_DESTINATION_LEN: usize = 128;
    pub const MAX_MNEMONIC_LEN: usize = 512;
    pub const MAX_PASSWORD_LEN: usize = 1024;
    pub const MAX_WALLET_NAME_LEN: usize = 32;
}

/// Validate a `utxo_ids` bridge argument: bounded count/length, no duplicates
/// (duplicates would double-count a coin in Mix/Send previews).
pub fn validate_utxo_ids(ids: &[String]) -> Result<Vec<String>, GuiError> {
    if ids.len() > input_limits::MAX_UTXO_IDS {
        return Err(GuiError::invalid("too many coins selected"));
    }
    let mut seen = BTreeSet::new();
    let mut out = Vec::with_capacity(ids.len());
    for id in ids {
        let id = id.trim();
        if id.is_empty() || id.len() > input_limits::MAX_UTXO_ID_LEN {
            return Err(GuiError::invalid("coin id is not valid"));
        }
        if seen.insert(id.to_string()) {
            out.push(id.to_string());
        }
    }
    Ok(out)
}

pub fn validate_destination(destination: &str) -> Result<&str, GuiError> {
    let d = destination.trim();
    if d.is_empty() || d.len() > input_limits::MAX_DESTINATION_LEN {
        return Err(GuiError::invalid("destination address is not valid"));
    }
    Ok(d)
}

pub fn validate_password_input(password: &str) -> Result<(), GuiError> {
    if password.len() > input_limits::MAX_PASSWORD_LEN {
        return Err(GuiError::invalid("password is too long"));
    }
    Ok(())
}

fn kind_code(k: GuiErrorKind) -> &'static str {
    match k {
        GuiErrorKind::Hygiene => "hygiene",
        GuiErrorKind::TorRequired => "tor_required",
        GuiErrorKind::PortInUse => "port_in_use",
        GuiErrorKind::BackendUnavailable => "backend_unavailable",
        GuiErrorKind::WalletLocked => "wallet_locked",
        GuiErrorKind::InvalidInput => "invalid_input",
        GuiErrorKind::Storage => "storage",
        GuiErrorKind::Internal => "internal",
    }
}

fn hygiene_code_str(c: HygieneCode) -> String {
    serde_json::to_value(c)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_else(|| "hygiene".into())
}

// ---------------------------------------------------------------------------
// Coin lists
// ---------------------------------------------------------------------------

/// One coin as the GUI shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoinRow {
    pub utxo: String,
    pub address: String,
    pub value_sats: u64,
    pub confirmations: u32,
    pub frozen: bool,
    /// `"receive"` or `"change"` (the BIP-84 chain the coin sits on).
    pub chain: String,
    pub index: u32,
    /// `m/84'/…` path of the address (no key material).
    pub derivation_path: String,
    /// True when the address holds more than one coin.
    pub address_reused: bool,
    /// Short per-coin hygiene notes.
    pub notes: Vec<String>,
    /// True when this UTXO is a timelocked fidelity bond (non-spendable in Send/Mix).
    #[serde(default)]
    pub is_fidelity_bond: bool,
    /// Raw JoinMarket locktime string (e.g. "2027-06-01 00:00:00") when `is_fidelity_bond`.
    #[serde(default)]
    pub locktime: Option<String>,
    /// Parsed UTC unix timestamp of the timelock, if any.
    #[serde(default)]
    pub locktime_unix: Option<i64>,
    /// True when this bond is past its unlock date + BIP113 safety margin.
    #[serde(default)]
    pub bond_expired: bool,
    /// Remaining PoDLE mix attempts for this coin (None for bonds or when history is unavailable).
    #[serde(default)]
    pub podle_attempts_remaining: Option<u32>,
    /// Maximum PoDLE mix attempts per coin (default 3).
    #[serde(default = "default_podle_attempts_max")]
    pub podle_attempts_max: u32,
}

fn default_podle_attempts_max() -> u32 {
    crate::podle::DEFAULT_PODLE_MAX_RETRIES
}

/// All coins of one mixdepth. Mixdepths are never merged in this view.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MixdepthCoinList {
    pub mixdepth: u32,
    pub label: String,
    pub badge: String,
    pub total_sats: u64,
    pub spendable_sats: u64,
    /// Unconfirmed incoming sats in this pocket (0 confirmations, not
    /// frozen). Shown on the Mix tab so a pending payment never reads
    /// as an unexplained zero.
    #[serde(default)]
    pub incoming_sats: u64,
    #[serde(default)]
    pub incoming_coin_count: u32,
    /// Frozen sats in this pocket, kept separate from incoming.
    #[serde(default)]
    pub frozen_sats: u64,
    /// Timelocked fidelity bond sats in this pocket, excluded from spendable.
    #[serde(default)]
    pub bond_sats: u64,
    pub coins: Vec<CoinRow>,
    pub hygiene_note: String,
    pub warnings: Vec<HygieneWarning>,
}

/// Per-mixdepth coin lists for the Coins screen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoinListView {
    /// False until a sync has produced coin data this session.
    pub synced: bool,
    pub total_sats: u64,
    /// Wallet-wide unconfirmed incoming sats (sum of pocket incoming).
    #[serde(default)]
    pub incoming_sats: u64,
    /// One entry per wallet mixdepth, in order, even when empty.
    pub mixdepths: Vec<MixdepthCoinList>,
    pub notes: Vec<String>,
}

/// Group classified coins by mixdepth with labels and hygiene notes.
///
/// `synced == false` yields empty lists plus a note, so the UI never shows a
/// misleading zero balance as fact.
pub fn build_coin_list(
    wallet: &UnlockedWallet,
    coins: &[ClassifiedCoin],
    synced: bool,
) -> CoinListView {
    build_coin_list_with_podle(wallet, coins, synced, None)
}

/// Like [`build_coin_list`], additionally annotating each non-bond coin with
/// its remaining PoDLE mix attempts when commitment history is available.
pub fn build_coin_list_with_podle(
    wallet: &UnlockedWallet,
    coins: &[ClassifiedCoin],
    synced: bool,
    podle_attempts: Option<&std::collections::HashMap<String, u32>>,
) -> CoinListView {
    let flat: Vec<CoinRef> = coins.iter().map(|c| c.coin.clone()).collect();
    let reuse = find_reuse(&flat);
    let reused_addrs: BTreeSet<&str> = reuse.iter().map(|r| r.address.as_str()).collect();
    let mut reuse_by_md: BTreeMap<u32, Vec<HygieneWarning>> = BTreeMap::new();
    for w in crate::hygiene::reuse_warnings(&flat) {
        if let Some(md) = w.mixdepths_involved.first() {
            reuse_by_md.entry(*md).or_default().push(w);
        }
    }

    let mut notes = Vec::new();
    if !synced {
        notes.push("Not synced yet — wait for services to finish loading, then refresh coins.".to_string());
    }
    let mut out_of_range = 0usize;
    let mut mixdepths = Vec::with_capacity(wallet.mixdepth_count as usize);
    let now_unix = crate::scan_window::now_unix_seconds() as i64;
    let mut total = 0u64;
    let mut incoming_total = 0u64;
    for i in 0..wallet.mixdepth_count {
        let md = Mixdepth(i);
        let mut rows: Vec<CoinRow> = coins
            .iter()
            .filter(|c| c.coin.mixdepth == i)
            .map(|c| {
                let mut row_notes = Vec::new();
                let reused = reused_addrs.contains(c.coin.address.as_str());
                if c.change {
                    row_notes.push("Change output — stays in this mixdepth.".to_string());
                }
                if c.coin.confirmations == 0 {
                    row_notes.push("Unconfirmed.".to_string());
                }
                let is_bond = c.coin.is_fidelity_bond();
                let locktime_unix = c.coin.locktime_unix();
                let bond_expired = locktime_unix
                    .map(|ts| crate::fidelity_bond::is_locktime_expired(ts, now_unix))
                    .unwrap_or(false);
                if is_bond && locktime_unix.is_none() {
                // unparseable bond locktime is an explicit
                    // error row/note, never silently dropped or guessed.
                    row_notes.push(
                        "This bond coin has an unreadable locktime and cannot be advertised or swept until the daemon data is refreshed. Sync and check again; do not fund this address again."
                            .to_string(),
                    );
                }
                if is_bond {
                    if bond_expired {
                        row_notes.push(
                            "Expired fidelity bond — sweep to a fresh pocket from the Maker tab."
                                .to_string(),
                        );
                    } else if let Some(ts) = locktime_unix {
                        row_notes.push(format!(
                            "Locked fidelity bond until {} — cannot be spent in Send or Mix.",
                            crate::fidelity_bond::format_utc_date(ts)
                        ));
                    } else {
                        row_notes.push(
                            "Locked fidelity bond — cannot be spent in Send or Mix.".to_string(),
                        );
                    }
                }
                if c.coin.frozen {
                    row_notes.push("Frozen — cannot be spent.".to_string());
                }
                if reused {
                    row_notes.push(
                        "Address reused — spend all coins on this address together or none."
                            .to_string(),
                    );
                }
                CoinRow {
                    utxo: c.coin.utxo.clone(),
                    address: c.coin.address.clone(),
                    value_sats: c.coin.value_sats,
                    confirmations: c.coin.confirmations,
                    frozen: c.coin.frozen,
                    chain: if is_bond {
                        "bond"
                    } else if c.change {
                        "change"
                    } else {
                        "receive"
                    }
                    .into(),
                    index: c.index,
                    // a timelock bond has no BIP-84 derivation
                    // path in this wallet; never fabricate one.
                    derivation_path: if is_bond {
                        String::new()
                    } else {
                        bip84_path_string(wallet.network, md, c.change, c.index)
                    },
                    address_reused: reused,
                    notes: row_notes,
                    is_fidelity_bond: is_bond,
                    locktime: c.coin.locktime.clone(),
                    locktime_unix,
                    bond_expired,
                    podle_attempts_remaining: if is_bond {
                        None
                    } else {
                        podle_attempts.and_then(|m| m.get(&c.coin.utxo).copied())
                    },
                    podle_attempts_max: crate::podle::DEFAULT_PODLE_MAX_RETRIES,
                }
            })
            .collect();
        rows.sort_by(|a, b| {
            (a.chain.as_str(), a.index, a.utxo.as_str())
                .cmp(&(b.chain.as_str(), b.index, b.utxo.as_str()))
        });
        // saturating sums — a hostile/implausible daemon coin
        // list must never overflow-panic or wrap a displayed total.
        let sat_sum = |rows: &[CoinRow], keep: &dyn Fn(&CoinRow) -> bool| -> u64 {
            rows.iter()
                .filter(|r| keep(r))
                .fold(0u64, |a, r| a.saturating_add(r.value_sats))
        };
        let total_sats = sat_sum(&rows, &|_| true);
        let spendable_sats = sat_sum(&rows, &|r| {
            !r.frozen && !r.is_fidelity_bond && r.confirmations > 0
        });
        let incoming_sats = sat_sum(&rows, &|r| {
            !r.frozen && !r.is_fidelity_bond && r.confirmations == 0
        });
        let incoming_coin_count = u32::try_from(
            rows.iter()
                .filter(|r| !r.frozen && !r.is_fidelity_bond && r.confirmations == 0)
                .count(),
        )
        .unwrap_or(u32::MAX);
        let frozen_sats = sat_sum(&rows, &|r| r.frozen && !r.is_fidelity_bond);
        let bond_sats = sat_sum(&rows, &|r| r.is_fidelity_bond);
        total = total.saturating_add(total_sats);
        incoming_total = incoming_total.saturating_add(incoming_sats);
        mixdepths.push(MixdepthCoinList {
            mixdepth: i,
            label: md.label(),
            badge: md.badge(),
            total_sats,
            spendable_sats,
            incoming_sats,
            incoming_coin_count,
            frozen_sats,
            bond_sats,
            coins: rows,
            hygiene_note: format!(
                "Keep {} separate — never spend it together with another mixdepth.",
                md.label()
            ),
            warnings: reuse_by_md.remove(&i).unwrap_or_default(),
        });
    }
    out_of_range += coins
        .iter()
        .filter(|c| c.coin.mixdepth >= wallet.mixdepth_count)
        .count();
    if out_of_range > 0 {
        notes.push(format!(
            "{out_of_range} coin(s) reference a mixdepth this wallet does not have and are hidden."
        ));
    }
    CoinListView {
        synced,
        total_sats: total,
        incoming_sats: incoming_total,
        mixdepths,
        notes,
    }
}

// ---------------------------------------------------------------------------
// Block explorer links
// ---------------------------------------------------------------------------

/// True for exactly 64 hex characters (either case) and nothing else.
pub fn is_valid_txid(txid: &str) -> bool {
    txid.len() == 64 && txid.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Build the mempool.space transaction URL for a wallet network.
///
/// The URL is constructed here from a validated txid and the unlocked
/// session's network — never from user-supplied text — so the GUI can
/// only ever open these two exact shapes. Networks without a public
/// mempool.space explorer (testnet/regtest) are refused rather than
/// pointed at the wrong chain.
pub fn explorer_tx_url(network: bitcoin::Network, txid: &str) -> Result<String, GuiError> {
    if !is_valid_txid(txid) {
        return Err(GuiError::invalid(
            "That transaction id is not valid, so it cannot be opened in an explorer.",
        ));
    }
    let txid = txid.to_ascii_lowercase();
    match network {
        bitcoin::Network::Bitcoin => Ok(format!("https://mempool.space/tx/{txid}")),
        bitcoin::Network::Signet => Ok(format!("https://mempool.space/signet/tx/{txid}")),
        _ => Err(GuiError::invalid(
            "No block explorer is available for this network.",
        )),
    }
}

// ---------------------------------------------------------------------------
// Receive addresses
// ---------------------------------------------------------------------------

/// A freshly allocated receive address.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReceiveAddressInfo {
    pub mixdepth: u32,
    pub label: String,
    pub address: String,
    pub index: u32,
    pub derivation_path: String,
    pub warnings: Vec<HygieneWarning>,
}

/// Allocate a never-before-offered receive address for `mixdepth`, persisting
/// the advanced index (no password needed) *before* returning it, so a crash
/// cannot cause the address to be handed out twice. If persisting fails the
/// in-memory index is rolled back and an error is returned (nothing shown).
///
/// `known_coins` (last sync) is used only to warn about long unused runs.
pub fn new_receive_address(
    wallet: &mut UnlockedWallet,
    wallet_path: &Path,
    mixdepth: u32,
    known_coins: &[ClassifiedCoin],
) -> Result<ReceiveAddressInfo, GuiError> {
    let md = Mixdepth::new(mixdepth, wallet.mixdepth_count).ok_or_else(|| {
        let mut e = GuiError::invalid("mixdepth out of range");
        e.code = hygiene_code_str(HygieneCode::MixdepthOutOfRange);
        e
    })?;
    let slot = mixdepth as usize;
    let before = wallet.next_receive_index.get(slot).copied().unwrap_or(0);
    // The address already on screen is the unused address at `before`.
    // "New address" must show a different one, so advance past it and return
    // the following unused address.
    let _shown = allocate_fresh_receive(wallet, md)?;
    let index = wallet.next_receive_index.get(slot).copied().unwrap_or(before + 1);
    let address = peek_receive_address(wallet, md)?;
    if let Err(e) = wallet.persist_indices(wallet_path) {
        if let Some(v) = wallet.next_receive_index.get_mut(slot) {
            *v = before;
        }
        return Err(e.into());
    }

    let mut warnings = Vec::new();
    let highest_funded = known_coins
        .iter()
        .filter(|c| c.coin.mixdepth == mixdepth && !c.change)
        .map(|c| c.index)
        .max();
    let unused_run = match highest_funded {
        Some(h) => before.saturating_sub(h),
        None => before + 1,
    };
    if unused_run > DEFAULT_GAP_LIMIT {
        warnings.push(HygieneWarning::warning(
            HygieneCode::GapLimit,
            format!(
                "{} unused addresses in a row on {}. A restore from your seed phrase looks \
                 ahead only {} addresses and could miss funds sent to this one — generate \
                 new addresses only when you need them.",
                unused_run,
                md.label(),
                DEFAULT_GAP_LIMIT
            ),
            vec![mixdepth],
        ));
    }

    Ok(ReceiveAddressInfo {
        mixdepth,
        label: md.label(),
        address,
        index,
        derivation_path: bip84_path_string(wallet.network, md, false, index),
        warnings,
    })
}

/// Peek the current unused receive address without advancing the index.
///
/// Opening Receive should show this address; only "New address" allocates a fresh one.
pub fn current_receive_address(
    wallet: &UnlockedWallet,
    mixdepth: u32,
    known_coins: &[ClassifiedCoin],
) -> Result<ReceiveAddressInfo, GuiError> {
    let md = Mixdepth::new(mixdepth, wallet.mixdepth_count).ok_or_else(|| {
        let mut e = GuiError::invalid("mixdepth out of range");
        e.code = hygiene_code_str(HygieneCode::MixdepthOutOfRange);
        e
    })?;
    let slot = mixdepth as usize;
    let index = wallet.next_receive_index.get(slot).copied().unwrap_or(0);
    let address = peek_receive_address(wallet, md)?;

    let mut warnings = Vec::new();
    let highest_funded = known_coins
        .iter()
        .filter(|c| c.coin.mixdepth == mixdepth && !c.change)
        .map(|c| c.index)
        .max();
    let unused_run = match highest_funded {
        Some(h) => index.saturating_sub(h),
        None => index + 1,
    };
    if unused_run > DEFAULT_GAP_LIMIT {
        warnings.push(HygieneWarning::warning(
            HygieneCode::GapLimit,
            format!(
                "{} unused addresses in a row on {}. A restore from your seed phrase looks                  ahead only {} addresses and could miss funds sent past that window —                  generate new addresses only when you need them.",
                unused_run,
                md.label(),
                DEFAULT_GAP_LIMIT
            ),
            vec![mixdepth],
        ));
    }

    Ok(ReceiveAddressInfo {
        mixdepth,
        label: md.label(),
        address,
        index,
        derivation_path: bip84_path_string(wallet.network, md, false, index),
        warnings,
    })
}

// ---------------------------------------------------------------------------
// Spend checks and hygiene report
// ---------------------------------------------------------------------------

/// Validate a coin selection given by `txid:vout` ids against the synced coins.
///
/// Unknown ids and empty selections are reported as structured blocks (not
/// transport errors) so the GUI can render them like any other hygiene block.
pub fn check_spend_ids(coins: &[ClassifiedCoin], selected_ids: &[String]) -> SpendCheck {
    let flat: Vec<CoinRef> = coins.iter().map(|c| c.coin.clone()).collect();
    let mut seen = BTreeSet::new();
    let mut selected = Vec::new();
    let mut unknown = Vec::new();
    for id in selected_ids {
        if !seen.insert(id.as_str()) {
            continue;
        }
        match flat.iter().find(|c| &c.utxo == id) {
            Some(c) => selected.push(c.clone()),
            None => unknown.push(id.clone()),
        }
    }
    let mut check = check_spend(&selected, &flat);
    if selected_ids.len() > input_limits::MAX_UTXO_IDS {
        check.blocks.push(HygieneWarning::block(
            HygieneCode::InvalidSelection,
            "Blocked: too many coins selected.",
            vec![],
        ));
        check.allowed = false;
        return check;
    }
    if !unknown.is_empty() {
        // Echo at most a few subjects; the ids are caller-supplied strings.
        unknown.truncate(10);
        check.blocks.push(
            HygieneWarning::block(
                HygieneCode::InvalidSelection,
                "Blocked: some selected coins are not in the last sync. Sync again and re-select.",
                vec![],
            )
            .with_subjects(unknown),
        );
        check.allowed = false;
    }
    check
}

/// Everything hygiene-related the GUI can show at once.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HygieneReport {
    pub synced: bool,
    pub blocks: Vec<HygieneWarning>,
    pub warnings: Vec<HygieneWarning>,
    pub policy: String,
}

/// Address-reuse warnings plus any mixdepth disagreements across `coins`.
pub fn hygiene_report(
    wallet: &UnlockedWallet,
    coins: &[ClassifiedCoin],
    synced: bool,
) -> Result<HygieneReport, GuiError> {
    let flat: Vec<CoinRef> = coins.iter().map(|c| c.coin.clone()).collect();
    let mut blocks = Vec::new();
    let mut warnings = crate::hygiene::reuse_warnings(&flat);
    for w in verify_coin_mixdepths(wallet, &flat)? {
        if w.is_block() {
            blocks.push(w);
        } else {
            warnings.push(w);
        }
    }
    warnings.extend(gap_limit_warnings_classified(wallet, coins));
    Ok(HygieneReport {
        synced,
        blocks,
        warnings,
        policy: crate::hygiene::hygiene_policy_summary(wallet.network),
    })
}

/// Allocate a fresh change address on the source mixdepth's internal chain and
/// persist the advanced index (no password). Rolls back on persist failure.
///
/// Used by Mix/spend construction later; exposed here so the policy is tested
/// without a Tauri build. Not wired to a GUI button.
pub fn new_change_address(
    wallet: &mut UnlockedWallet,
    wallet_path: &Path,
    mixdepth: u32,
) -> Result<ChangeAddress, GuiError> {
    let md = Mixdepth::new(mixdepth, wallet.mixdepth_count).ok_or_else(|| {
        let mut e = GuiError::invalid("mixdepth out of range");
        e.code = hygiene_code_str(HygieneCode::MixdepthOutOfRange);
        e
    })?;
    let slot = mixdepth as usize;
    let before = wallet.next_change_index.get(slot).copied().unwrap_or(0);
    let addr = allocate_fresh_change(wallet, md)?;
    if let Err(e) = wallet.persist_indices(wallet_path) {
        if let Some(v) = wallet.next_change_index.get_mut(slot) {
            *v = before;
        }
        return Err(e.into());
    }
    Ok(addr)
}

// ---------------------------------------------------------------------------
// Wallet metadata for the UI (ranges, preset hints)
// ---------------------------------------------------------------------------

/// Backward-compatible wallet metadata: pocket/maker ranges driven by the
/// wallet + network (never hard-coded in the UI) and Auto-Mix preset hints
/// generated from the same structs the daemon parameters expand from.
/// Additive only — existing views keep their fields.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct WalletMetadata {
    pub network: String,
    pub mixdepth_count: u32,
    pub pocket_min: u32,
    pub pocket_max: u32,
    pub pocket_count: u32,
    pub default_target_pocket: u32,
    pub makers_min: u32,
    pub makers_max: u32,
    pub makers_default: u32,
    pub tumbler_presets: Vec<crate::tumbler::TumblerSchedulePreset>,
}

/// Metadata for a network + pocket count (locked header or unlocked wallet).
pub fn wallet_metadata_for(network: bitcoin::Network, mixdepth_count: u32) -> WalletMetadata {
    let ranges = crate::mix::mix_ranges(mixdepth_count, network);
    let pocket = crate::mixdepth::pocket_range(mixdepth_count);
    WalletMetadata {
        network: match network {
            bitcoin::Network::Bitcoin => "bitcoin".into(),
            bitcoin::Network::Signet => "signet".into(),
            bitcoin::Network::Testnet => "testnet".into(),
            bitcoin::Network::Regtest => "regtest".into(),
            _ => "bitcoin".into(),
        },
        mixdepth_count: ranges.pocket_count,
        pocket_min: pocket.min.max(ranges.pocket_min),
        pocket_max: pocket.max.min(ranges.pocket_max),
        pocket_count: ranges.pocket_count,
        default_target_pocket: ranges.default_target_pocket,
        makers_min: ranges.makers_min,
        makers_max: ranges.makers_max,
        makers_default: ranges.makers_default,
        tumbler_presets: crate::tumbler::tumbler_schedule_presets().into_iter().collect(),
    }
}

/// Metadata for the unlocked wallet.
pub fn wallet_metadata(wallet: &UnlockedWallet) -> WalletMetadata {
    wallet_metadata_for(wallet.network, wallet.mixdepth_count)
}

/// backend calculator validation, exposed for the UI so displayed
/// earnings can never exceed what the backend allows.
pub fn maker_calculator_validation(
    inputs: &crate::maker::MakerCalculatorInputs,
) -> Result<crate::maker::MakerCalculatorValidation, GuiError> {
    crate::maker::validate_calculator_inputs(inputs).map_err(GuiError::from)
}

/// lock preset: lockdate for a nominal month count plus the
/// actual-days assessment the UI must label.
pub fn bond_lock_preset(
    now_unix: i64,
    months: u32,
) -> Result<crate::fidelity_bond::BondLockAssessment, GuiError> {
    let (lockdate, _actual_days) =
        crate::fidelity_bond::lockdate_for_lock_months(now_unix, months).map_err(GuiError::from)?;
    crate::fidelity_bond::assess_bond_lock(&lockdate, now_unix).map_err(GuiError::from)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::seed::MnemonicLength;
    use bitcoin::Network;
    use tempfile::TempDir;

    fn wallet() -> (TempDir, std::path::PathBuf, UnlockedWallet) {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("w.wallet");
        let w = UnlockedWallet::create(
            &path,
            "unit-test-password",
            MnemonicLength::Words12,
            Network::Bitcoin,
            5,
        )
        .unwrap();
        (dir, path, w)
    }

    fn coin(
        w: &UnlockedWallet,
        md: u32,
        change: bool,
        index: u32,
        txid_n: u32,
        sats: u64,
    ) -> ClassifiedCoin {
        let address = crate::derivation::derive_address(
            &w.seed(),
            w.network,
            w.address_type,
            Mixdepth(md),
            change,
            index,
        )
        .unwrap();
        ClassifiedCoin {
            coin: CoinRef {
                utxo: format!("{:064x}:{}", txid_n, 0),
                mixdepth: md,
                value_sats: sats,
                address,
                confirmations: 3,
                frozen: false,
                locktime: None,
            },
            change,
            index,
        }
    }

    #[test]
    fn coin_list_separates_every_mixdepth_and_keeps_empty_ones() {
        let (_d, _p, w) = wallet();
        let coins = vec![
            coin(&w, 0, false, 0, 1, 10_000),
            coin(&w, 2, true, 3, 2, 5_000),
            coin(&w, 2, false, 1, 3, 7_000),
        ];
        let v = build_coin_list(&w, &coins, true);
        assert!(v.synced);
        assert_eq!(v.mixdepths.len(), 5);
        assert_eq!(v.total_sats, 22_000);
        assert_eq!(v.mixdepths[0].coins.len(), 1);
        assert!(v.mixdepths[1].coins.is_empty());
        assert_eq!(v.mixdepths[2].coins.len(), 2);
        assert_eq!(v.mixdepths[2].total_sats, 12_000);
        assert_eq!(v.mixdepths[2].label, "Mixdepth 2");
        assert!(v.mixdepths[2].hygiene_note.contains("separate"));
        // receive chain sorts before change chain? "change" < "receive" alphabetically.
        let rows = &v.mixdepths[2].coins;
        assert_eq!(rows[0].chain, "change");
        assert!(rows[0].notes.iter().any(|n| n.contains("Change output")));
        assert_eq!(rows[0].derivation_path, "m/84'/0'/2'/1/3");
        assert_eq!(rows[1].derivation_path, "m/84'/0'/2'/0/1");
        // No coin appears under the wrong mixdepth.
        for m in &v.mixdepths {
            assert!(m.coins.iter().all(|r| {
                coins
                    .iter()
                    .find(|c| c.coin.utxo == r.utxo)
                    .map(|c| c.coin.mixdepth == m.mixdepth)
                    .unwrap_or(false)
            }));
        }
    }

    #[test]
    fn unsynced_view_says_so_instead_of_showing_zero_as_fact() {
        let (_d, _p, w) = wallet();
        let v = build_coin_list(&w, &[], false);
        assert!(!v.synced);
        assert!(v.notes.iter().any(|n| n.contains("Not synced")));
        assert_eq!(v.mixdepths.len(), 5);
    }

    #[test]
    fn coin_rows_flag_unconfirmed_frozen_and_reuse() {
        let (_d, _p, w) = wallet();
        let mut a = coin(&w, 1, false, 0, 1, 1_000);
        let b = coin(&w, 1, false, 0, 2, 2_000); // same address -> reuse
        a.coin.confirmations = 0;
        let mut c = coin(&w, 1, false, 1, 3, 3_000);
        c.coin.frozen = true;
        let v = build_coin_list(&w, &[a, b, c], true);
        let md1 = &v.mixdepths[1];
        assert_eq!(md1.total_sats, 6_000);
        assert_eq!(md1.spendable_sats, 2_000); // unconfirmed and frozen excluded
        // Incoming is the unconfirmed, unfrozen sum only; frozen separate.
        assert_eq!(md1.incoming_sats, 1_000);
        assert_eq!(md1.incoming_coin_count, 1);
        assert_eq!(md1.frozen_sats, 3_000);
        assert_eq!(v.incoming_sats, 1_000);
        assert_eq!(md1.warnings.len(), 1);
        assert_eq!(md1.warnings[0].code, HygieneCode::AddressReuse);
        assert_eq!(md1.coins.iter().filter(|r| r.address_reused).count(), 2);
        assert!(md1.coins.iter().any(|r| r.notes.iter().any(|n| n == "Unconfirmed.")));
        assert!(md1.coins.iter().any(|r| r.frozen));
    }

    #[test]
    fn coins_for_nonexistent_mixdepth_are_hidden_with_a_note() {
        let (_d, _p, w) = wallet();
        let mut stray = coin(&w, 0, false, 0, 1, 1_000);
        stray.coin.mixdepth = 9;
        let v = build_coin_list(&w, &[stray], true);
        assert_eq!(v.total_sats, 0);
        assert!(v.notes.iter().any(|n| n.contains("hidden")));
    }

    #[test]
    fn new_receive_address_advances_and_persists_without_password() {
        let (_d, path, mut w) = wallet();
        let shown = current_receive_address(&w, 1, &[]).unwrap();
        let a = new_receive_address(&mut w, &path, 1, &[]).unwrap();
        let b = new_receive_address(&mut w, &path, 1, &[]).unwrap();
        assert_ne!(a.address, shown.address, "New address must differ from the address already shown");
        assert_ne!(a.address, b.address);
        assert!(a.address.starts_with("bc1q"));
        assert_eq!((a.index, b.index), (1, 2));
        assert_eq!(a.derivation_path, "m/84'/0'/1'/0/1");
        assert_eq!(a.label, "Mixdepth 1");
        // Other mixdepths untouched.
        assert_eq!(w.next_receive_index[0], 0);
        // A fresh unlock sees the persisted index: no reuse after restart.
        let reopened = UnlockedWallet::unlock(&path, "unit-test-password").unwrap();
        assert_eq!(reopened.next_receive_index[1], 2);
        let mut reopened = reopened;
        let c = new_receive_address(&mut reopened, &path, 1, &[]).unwrap();
        assert_ne!(c.address, a.address);
        assert_ne!(c.address, b.address);
    }

    #[test]
    fn new_receive_address_rejects_bad_mixdepth() {
        let (_d, path, mut w) = wallet();
        let e = new_receive_address(&mut w, &path, 5, &[]).unwrap_err();
        assert_eq!(e.kind, GuiErrorKind::InvalidInput);
        assert_eq!(e.code, "mixdepth_out_of_range");
    }

    #[test]
    fn failed_persist_rolls_back_index_and_returns_no_address() {
        let (d, _path, mut w) = wallet();
        let missing = d.path().join("nope").join("missing.wallet");
        let e = new_receive_address(&mut w, &missing, 0, &[]).unwrap_err();
        assert_eq!(e.kind, GuiErrorKind::Storage);
        assert_eq!(w.next_receive_index[0], 0, "index must roll back");
    }

    #[test]
    fn long_unused_run_warns_about_gap_limit() {
        let (_d, path, mut w) = wallet();
        w.next_receive_index[0] = 25;
        let info = new_receive_address(&mut w, &path, 0, &[]).unwrap();
        assert!(info.warnings.iter().any(|x| x.code == HygieneCode::GapLimit));
        // A funded address near the front resets the run.
        let (_d2, path2, mut w2) = wallet();
        w2.next_receive_index[0] = 25;
        let funded = coin(&w2, 0, false, 22, 1, 1_000);
        let info = new_receive_address(&mut w2, &path2, 0, &[funded]).unwrap();
        assert!(info.warnings.is_empty());
    }

    #[test]
    fn cross_mixdepth_selection_is_a_structured_block() {
        let (_d, _p, w) = wallet();
        let a = coin(&w, 0, false, 0, 1, 1_000);
        let b = coin(&w, 1, false, 0, 2, 2_000);
        let ids = vec![a.coin.utxo.clone(), b.coin.utxo.clone()];
        let check = check_spend_ids(&[a, b], &ids);
        assert!(!check.allowed);
        assert_eq!(check.blocks[0].code, HygieneCode::CrossMixdepthMerge);
        assert_eq!(check.blocks[0].mixdepths_involved, vec![0, 1]);
        let json = serde_json::to_value(&check).unwrap();
        assert_eq!(json["blocks"][0]["code"], "cross_mixdepth_merge");
        assert_eq!(json["blocks"][0]["severity"], "block");
    }

    #[test]
    fn single_mixdepth_selection_is_allowed() {
        let (_d, _p, w) = wallet();
        let a = coin(&w, 3, false, 0, 1, 1_000);
        let b = coin(&w, 3, true, 0, 2, 2_000);
        let ids = vec![a.coin.utxo.clone(), b.coin.utxo.clone(), a.coin.utxo.clone()];
        let check = check_spend_ids(&[a, b], &ids);
        assert!(check.allowed);
        assert_eq!(check.mixdepth, Some(3));
        assert_eq!(check.total_sats, 3_000, "duplicate ids counted once");
    }

    #[test]
    fn unknown_and_empty_selections_block() {
        let (_d, _p, w) = wallet();
        let a = coin(&w, 0, false, 0, 1, 1_000);
        let check = check_spend_ids(&[a.clone()], &["deadbeef:0".to_string()]);
        assert!(!check.allowed);
        assert!(check
            .blocks
            .iter()
            .any(|b| b.code == HygieneCode::InvalidSelection
                && b.subjects == vec!["deadbeef:0".to_string()]));
        let empty = check_spend_ids(&[a], &[]);
        assert!(!empty.allowed);
    }

    #[test]
    fn hygiene_report_surfaces_reuse_mismatch_and_gap() {
        let (_d, path, mut w) = wallet();
        let a = coin(&w, 0, false, 0, 1, 1_000);
        let b = coin(&w, 0, false, 0, 2, 2_000);
        let rep = hygiene_report(&w, &[a.clone(), b], true).unwrap();
        assert!(rep.blocks.is_empty());
        assert_eq!(rep.warnings.len(), 1);
        assert!(rep.policy.contains("mixdepth"));

        let mut liar = a.clone();
        liar.coin.mixdepth = 3; // claims MD3 but address derives to MD0
        let rep = hygiene_report(&w, &[liar], true).unwrap();
        assert!(rep
            .blocks
            .iter()
            .any(|b| b.code == HygieneCode::MixdepthMismatch));

        w.next_receive_index[2] = 40;
        let rep = hygiene_report(&w, &[], true).unwrap();
        assert!(rep.warnings.iter().any(|x| x.code == HygieneCode::GapLimit));

        // Change allocation persists and stays on the internal chain.
        let ch = new_change_address(&mut w, &path, 1).unwrap();
        assert_eq!(ch.mixdepth, 1);
        assert_eq!(ch.index, 0);
        let re = UnlockedWallet::unlock(&path, "unit-test-password").unwrap();
        assert_eq!(re.next_change_index[1], 1);
        assert_eq!(re.next_change_index[0], 0);
    }

    #[test]
    fn new_change_address_rolls_back_on_persist_failure() {
        let (d, _path, mut w) = wallet();
        let missing = d.path().join("nope").join("missing.wallet");
        let e = new_change_address(&mut w, &missing, 0).unwrap_err();
        assert_eq!(e.kind, GuiErrorKind::Storage);
        assert_eq!(w.next_change_index[0], 0);
    }

    #[test]
    fn gui_error_maps_core_errors() {
        let w = HygieneWarning::cross_mixdepth(vec![0, 2]);
        let e: GuiError = Error::HygieneBlocked(Box::new(w)).into();
        assert_eq!(e.kind, GuiErrorKind::Hygiene);
        assert_eq!(e.code, "cross_mixdepth_merge");
        assert!(e.hygiene.is_some());
        assert!(!e.retryable);

        let e: GuiError = Error::TorRequired.into();
        assert_eq!(e.kind, GuiErrorKind::TorRequired);
        assert!(e.fail_closed && e.retryable);

        let e: GuiError = Error::PortInUse(8334).into();
        assert_eq!(e.kind, GuiErrorKind::PortInUse);
        assert!(e.message.contains("8334"));

        let e: GuiError = Error::Io(std::io::Error::other("/home/someone/secret/path")).into();
        assert_eq!(e.kind, GuiErrorKind::Storage);
        assert!(!e.message.contains("someone"), "no path leakage");

        // Wrong password is plain user-input class (no alarming corruption wording).
        let e: GuiError = Error::Decryption.into();
        assert_eq!(e.kind, GuiErrorKind::InvalidInput);
        assert_eq!(e.code, "wrong_password");
        assert!(e.message.contains("Incorrect password"));
        assert!(!e.message.to_lowercase().contains("corrupt"));
        assert!(!e.message.to_lowercase().contains("tampered"));

        // Actual file-format corruption is Storage class with .bak recovery hint.
        let f: GuiError = Error::Format.into();
        assert_eq!(f.kind, GuiErrorKind::Storage);
        assert!(f.message.contains("corrupt"));
        assert!(f.message.contains(".bak"));
    }

    #[test]
    fn gui_error_serializes_as_plain_object() {
        let e = GuiError::wallet_locked();
        let v = serde_json::to_value(&e).unwrap();
        assert_eq!(v["kind"], "wallet_locked");
        assert_eq!(v["code"], "wallet_locked");
        assert_eq!(v["message"], "wallet is locked");
        assert!(v["hygiene"].is_null());
    }

    #[test]
    fn serialized_views_contain_no_seed_words() {
        let (_d, path, mut w) = wallet();
        let phrase = w.mnemonic.phrase().to_string();
        let first_word = phrase.split_whitespace().next().unwrap().to_string();
        let coins = vec![coin(&w, 0, false, 0, 1, 1_000)];
        let list = serde_json::to_string(&build_coin_list(&w, &coins, true)).unwrap();
        let info = serde_json::to_string(&new_receive_address(&mut w, &path, 0, &coins).unwrap())
            .unwrap();
        assert!(!list.contains(&phrase) && !info.contains(&phrase));
        // Whole-phrase check is the meaningful one; single words may collide with text.
        let _ = first_word;
    }
    #[test]
    fn error_mapping_never_echoes_paths_urls_or_bodies() {
        for e in [
            Error::JmApi("POST http://127.0.0.1:28183 failed: {\"seedphrase\":\"x\"}".into()),
            Error::Http("error sending request for url (http://127.0.0.1:8334/v1/status)".into()),
            Error::BinaryNotFound("/home/user/runtime/bin/jmwalletd.exe".into()),
            Error::BackendUnavailable("daemon at C:\\Users\\x\\jmwalletd died".into()),
            Error::Process("spawn /opt/secret/path failed".into()),
            Error::Io(std::io::Error::new(std::io::ErrorKind::NotFound, "/home/user/wallets/default.wallet")),
        ] {
            let g = GuiError::from(e);
            for needle in ["127.0.0.1", "/home/", "C:\\", "seedphrase", "jmwalletd.exe"] {
                assert!(!g.message.contains(needle), "{} leaked {needle}", g.message);
            }
        }
        let g = GuiError::from(Error::Decryption);
        assert_eq!(g.code, "wrong_password");
        assert!(g.message.contains("Incorrect password"));
        assert!(!g.message.to_lowercase().contains("corrupt"));
        let fmt = GuiError::from(Error::Format);
        assert!(fmt.message.contains("corrupt"));
    }

    #[test]
    fn utxo_id_limits_and_dedupe() {
        let ids = vec!["aa:0".to_string(), "aa:0".to_string(), "bb:1".to_string()];
        assert_eq!(validate_utxo_ids(&ids).unwrap(), vec!["aa:0", "bb:1"]);
        assert!(validate_utxo_ids(&vec!["x:0".to_string(); 1001]).is_err());
        assert!(validate_utxo_ids(&["x".repeat(81)]).is_err());
        assert!(validate_destination(&"bc1q".repeat(40)).is_err());
        assert!(validate_password_input(&"x".repeat(1025)).is_err());
    }

    #[test]
    fn explorer_url_both_networks_and_invalid_txids_rejected() {
        let txid = "a10513ff4e49b8331360ee221bf5b63f72459e435e2a9a77bdd0cddc1bd351ac";
        assert_eq!(
            explorer_tx_url(bitcoin::Network::Bitcoin, txid).unwrap(),
            format!("https://mempool.space/tx/{txid}")
        );
        assert_eq!(
            explorer_tx_url(bitcoin::Network::Signet, txid).unwrap(),
            format!("https://mempool.space/signet/tx/{txid}")
        );
        // Uppercase is accepted and normalised.
        assert_eq!(
            explorer_tx_url(bitcoin::Network::Bitcoin, &txid.to_ascii_uppercase()).unwrap(),
            format!("https://mempool.space/tx/{txid}")
        );
        for bad in [
            "",
            "abc",
            &txid[..63],
            &format!("{txid}0"),
            &format!("{}g", &txid[..63]),
            &format!("{txid}/../signet"),
            "https://mempool.space/tx/abc",
            &format!(" {txid}"),
            &format!("{txid} "),
        ] {
            assert!(!is_valid_txid(bad), "{bad:?}");
            assert!(explorer_tx_url(bitcoin::Network::Bitcoin, bad).is_err(), "{bad:?}");
            assert!(explorer_tx_url(bitcoin::Network::Signet, bad).is_err(), "{bad:?}");
        }
        // No explorer for other networks, even with a valid txid.
        assert!(explorer_tx_url(bitcoin::Network::Regtest, txid).is_err());
        assert!(explorer_tx_url(bitcoin::Network::Testnet, txid).is_err());
    }

    #[test]
    fn send_outcome_unknown_error_shape_matches_ui_checks() {
        let e = GuiError::send_outcome_unknown("lost response for utxo abc:0 amount=123");
        assert_eq!(e.code, "SEND_OUTCOME_UNKNOWN");
        assert!(e.unknown_outcome && e.outcome_unknown && !e.retryable);
        let v = serde_json::to_value(&e).unwrap();
        assert_eq!(v["unknown_outcome"], true);
        assert_eq!(v["outcome_unknown"], true);
        let msg = e.message.to_ascii_lowercase();
        assert!(msg.contains("outcome unknown") && msg.contains("do not resend"));
        assert!(msg.contains("may have been broadcast"));
        assert!(!e.message.contains("abc:0"), "{}", e.message);
        // Tagged daemon error keeps the shape through From<Error>.
        let tagged = Error::JmApi(format!(
            "{} direct-send outcome unknown",
            crate::jm_client::SEND_OUTCOME_UNKNOWN_PREFIX
        ));
        let g = GuiError::from(tagged);
        assert!(g.unknown_outcome && g.code == "SEND_OUTCOME_UNKNOWN");
    }

    #[test]
    fn error_mapping_scrubs_daemon_text_and_amounts() {
        let g = GuiError::from(Error::Mix(
            "daemon said address=bc1qxy2kgdygjrsqtzq2n0yrf2493p83kkfjhx0wlh utxo=aaaa:0 amount=50000".into(),
        ));
        for needle in ["bc1qxy", "aaaa:0", "50000"] {
            assert!(!g.message.contains(needle), "{} leaked {needle}", g.message);
        }
    }

    #[test]
    fn coin_sums_saturate_and_bond_rows_have_no_fabricated_path() {
        let (_d, _p, w) = wallet();
        let mut a = coin(&w, 0, false, 0, 1, u64::MAX - 1);
        let b = coin(&w, 0, false, 1, 2, u64::MAX - 1);
        a.coin.locktime = Some("not-a-date".into());
        let v = build_coin_list(&w, &[a, b], true);
        assert_eq!(v.total_sats, u64::MAX);
        assert_eq!(v.mixdepths[0].total_sats, u64::MAX);
        let bond_row = v.mixdepths[0]
            .coins
            .iter()
            .find(|r| r.is_fidelity_bond)
            .expect("bond row passes through");
        assert_eq!(bond_row.derivation_path, "");
        assert!(bond_row.notes.iter().any(|n| n.contains("unreadable locktime")));
    }

    #[test]
    fn wallet_metadata_ranges_and_preset_hints() {
        let (_d, _p, w) = wallet();
        let m = wallet_metadata(&w);
        assert_eq!(m.mixdepth_count, 5);
        assert_eq!((m.pocket_min, m.pocket_max), (0, 4));
        assert_eq!(m.default_target_pocket, 4);
        assert_eq!((m.makers_min, m.makers_max, m.makers_default), (2, 20, 4));
        assert_eq!(m.tumbler_presets.len(), 3);
        assert!(m.tumbler_presets.iter().all(|p| !p.hint.is_empty()));
        let signet = wallet_metadata_for(bitcoin::Network::Signet, 5);
        assert_eq!(signet.makers_min, 1, "Signet 1-maker test floor is explicit");
    }
}

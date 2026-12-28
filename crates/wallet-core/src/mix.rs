//! Core Mix (CoinJoin) flow against JoinMarket NG `jmwalletd`.
//!
//! This module prepares and tracks a taker CoinJoin. It does **not** invent a
//! custom CoinJoin protocol — it speaks the JAM-compatible HTTP API:
//!
//! - `GET  /api/v1/wallet/{name}/utxos`
//! - `POST /api/v1/wallet/{name}/taker/coinjoin` → 202 `{ "run_id": "…" }`
//! - `GET  /api/v1/wallet/{name}/taker/status`
//! - `GET  /api/v1/wallet/{name}/taker/stop`
//!
//! After a successful mix (`status == "complete"`), callers should refresh
//! mixdepth balances via `wallet_display` / Neutrino sync. Destination funds
//! land on the address supplied in the request (typically a fresh receive
//! address in the next mixdepth for an internal hop).
//!
//! GUI wiring lives in `gui_session` / the Windows Tauri commands; this
//! module stays toolkit-free CoinJoin prep + status handling.

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::hygiene::{allocate_fresh_receive, check_destination, require_single_mixdepth};
use crate::jm_client::{
    CoinJoinRequest, CoinJoinStarted, JmClient, JmUtxo, TakerStatus,
};
use crate::mixdepth::{CoinRef, Mixdepth, WalletBalanceView};
use crate::wallet_file::UnlockedWallet;

/// Default maker count requested for a beginner Mix.
/// Product default stays 4. Mainnet / testnet / regtest refuse counts below 2.
/// Signet allows an explicit temporary floor of 1 for CoinJoin path testing only.
pub const DEFAULT_COUNTERPARTIES: u32 = 4;

/// Minimum makers on Bitcoin mainnet (and non-Signet networks).
pub const MIN_COUNTERPARTIES: u32 = 2;

/// Temporary Signet-only Mix test floor. Never applied automatically; the user
/// must choose 1 explicitly. Does not change the product default of 4.
pub const MIN_COUNTERPARTIES_SIGNET_TEST: u32 = 1;

/// Maximum makers accepted by this wallet (JM-compatible upper bound).
pub const MAX_COUNTERPARTIES: u32 = 20;

/// Confirmations a coin needs before JoinMarket will mix it
/// (`taker_utxo_age`). Every selected coin must meet it, not just one.
pub const TAKER_UTXO_AGE_CONFIRMATIONS: u32 = 5;

/// Smallest fixed Mix amount (sats). Amount 0 remains a sweep.
pub const MIN_MIX_AMOUNT_SATS: u64 = 1_000;
/// Largest possible Mix amount (total supply, sats).
pub const MAX_MIX_AMOUNT_SATS: u64 = 21_000_000 * 100_000_000;

/// Taker policy pinned by this wallet. The preview mirrors these values, so
/// they must also be written into the managed daemon config and verified at
/// startup instead of relying on an external daemon's defaults drifting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PinnedTakerPolicy {
    pub max_cj_fee_abs_sats: u64,
    pub max_cj_fee_rel: &'static str,
    pub require_quantized_cj_fees: bool,
    pub bondless_require_zero_fee: bool,
    pub require_neutrino_compat: bool,
    pub taker_utxo_age: u32,
}

/// Mainnet (and non-Signet default) pinned taker policy: strict bondless
/// zero-fee protection, quantized public fee grid, 0.2% / 500 sat caps, and
/// mandatory Neutrino compatibility.
pub const PINNED_TAKER_POLICY_MAINNET: PinnedTakerPolicy = PinnedTakerPolicy {
    max_cj_fee_abs_sats: crate::orderbook::JM_MAX_CJ_FEE_ABS_SATS,
    max_cj_fee_rel: crate::orderbook::JM_MAX_CJ_FEE_REL,
    require_quantized_cj_fees: crate::orderbook::JM_REQUIRE_QUANTIZED_CJ_FEES,
    bondless_require_zero_fee: crate::orderbook::BONDLESS_REQUIRE_ZERO_FEE,
    require_neutrino_compat: crate::orderbook::REQUIRE_NEUTRINO_COMPAT,
    taker_utxo_age: TAKER_UTXO_AGE_CONFIRMATIONS,
};

/// Signet pinned taker policy: relaxes fee and bondless limits for the small
/// public Signet test book while keeping Neutrino compatibility mandatory.
pub const PINNED_TAKER_POLICY_SIGNET: PinnedTakerPolicy = PinnedTakerPolicy {
    max_cj_fee_abs_sats: crate::orderbook::JM_SIGNET_MAX_CJ_FEE_ABS_SATS,
    max_cj_fee_rel: crate::orderbook::JM_SIGNET_MAX_CJ_FEE_REL,
    require_quantized_cj_fees: crate::orderbook::JM_SIGNET_REQUIRE_QUANTIZED_CJ_FEES,
    bondless_require_zero_fee: crate::orderbook::JM_SIGNET_BONDLESS_REQUIRE_ZERO_FEE,
    require_neutrino_compat: crate::orderbook::REQUIRE_NEUTRINO_COMPAT,
    taker_utxo_age: TAKER_UTXO_AGE_CONFIRMATIONS,
};

/// Default pinned policy (Mainnet); kept as a const alias so existing callers
/// and order-book constants stay aligned.
pub const PINNED_TAKER_POLICY: PinnedTakerPolicy = PINNED_TAKER_POLICY_MAINNET;

impl PinnedTakerPolicy {
    /// Network-aware pinned taker policy. Only Signet relaxes fee/bondless
    /// limits; Mainnet and all other networks keep strict bond protection.
    pub fn for_network(network: bitcoin::Network) -> Self {
        match network {
            bitcoin::Network::Signet => PINNED_TAKER_POLICY_SIGNET,
            _ => PINNED_TAKER_POLICY_MAINNET,
        }
    }

    /// Network-aware pinned taker policy by daemon network name.
    pub fn for_network_name(network: &str) -> Self {
        if network.eq_ignore_ascii_case("signet") {
            PINNED_TAKER_POLICY_SIGNET
        } else {
            PINNED_TAKER_POLICY_MAINNET
        }
    }

    /// Worst-case maker fee for one counterparty under this policy's caps.
    pub fn worst_case_maker_fee_per_maker(&self, amount_sats: u64) -> u64 {
        crate::orderbook::worst_case_maker_fee_per_maker_for_policy(amount_sats, self)
    }

    /// Worst-case total maker fees under this policy's caps.
    pub fn worst_case_maker_fee_total(&self, amount_sats: u64, counterparties: u32) -> u64 {
        crate::orderbook::worst_case_maker_fee_total_for_policy(amount_sats, counterparties, self)
    }

    /// Human-readable percent form of `max_cj_fee_rel` (e.g. `"0.2%"`, `"0.5%"`).
    pub fn rel_fee_percent_display(&self) -> String {
        crate::orderbook::rel_fee_percent_display_str(self.max_cj_fee_rel)
            .unwrap_or_else(|| self.max_cj_fee_rel.to_string())
    }

    /// Managed-config lines pinning this policy under `[taker]`.
    /// Key names match `jmcore.settings.TakerSettings` exactly so `jmwalletd`
    /// logs zero unknown-config warnings. (`neutrino_compat` is enforced
    /// automatically by JM-NG when `[bitcoin] backend_type = "neutrino"`.)
    pub fn config_lines(&self) -> Vec<String> {
        vec![
            format!("max_cj_fee_abs = {}", self.max_cj_fee_abs_sats),
            format!("max_cj_fee_rel = \"{}\"", self.max_cj_fee_rel),
            format!(
                "require_quantized_cj_fees = {}",
                self.require_quantized_cj_fees
            ),
            format!(
                "bondless_require_zero_fee = {}",
                self.bondless_require_zero_fee
            ),
            format!("taker_utxo_age = {}", self.taker_utxo_age),
            format!("bare_pubkey_policy = \"{PINNED_BARE_PUBKEY_POLICY}\""),
        ]
    }

    /// Verify managed config text carries `[taker]` (never `[policy]`) and
    /// every pinned key under `[taker]` with the pinned value. Missing,
    /// misplaced, or different values fail closed.
    pub fn verify_config_text(&self, config_text: &str) -> Result<()> {
        let mut saw_taker = false;
        let mut current_section: Option<String> = None;
        let mut found: std::collections::HashMap<String, String> = Default::default();
        for line in config_text.lines() {
            let line = line.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            if line.starts_with('[') && line.ends_with(']') {
                let sec = line[1..line.len() - 1].trim().to_string();
                if sec == "policy" {
                    return Err(Error::Config(
                        "managed daemon config uses deprecated [policy] section; must use [taker]"
                            .into(),
                    ));
                }
                if sec == "taker" {
                    saw_taker = true;
                }
                current_section = Some(sec);
                continue;
            }
            if current_section.as_deref() == Some("taker") {
                if let Some((key, value)) = line.split_once('=') {
                    let k = key.trim().to_string();
                    if k == "require_neutrino_compat" {
                        return Err(Error::Config(
                            "managed daemon config [taker] must not contain unknown key require_neutrino_compat"
                                .into(),
                        ));
                    }
                    found.insert(k, value.trim().trim_matches('"').to_string());
                }
            }
        }
        if !saw_taker {
            return Err(Error::Config(
                "managed daemon config is missing [taker] section".into(),
            ));
        }
        for expected in self.config_lines() {
            let (key, value) = expected.split_once('=').unwrap();
            let expected_val = value.trim().trim_matches('"');
            match found.get(key.trim()) {
                Some(actual) if actual == expected_val => {}
                Some(actual) => {
                    return Err(Error::Config(format!(
                        "managed daemon config [taker].{} = {actual}, expected pinned {expected_val}",
                        key.trim(),
                    )))
                }
                None => {
                    return Err(Error::Config(format!(
                        "managed daemon config [taker] is missing pinned taker policy key {}",
                        key.trim()
                    )))
                }
            }
        }
        Ok(())
    }
}

/// Pinned `[taker] bare_pubkey_policy` for the managed daemon config
/// (JoinMarket NG 0.45.0 key). `strict` skips legacy makers whose
/// `!pubkey` carries only the encryption key unless `!fill` and
/// `!pubkey` arrive over the direct onion connection, so the wallet
/// never silently falls back to the upstream default (`direct`).
/// Rationale: docs/REPIN_0.45.0.md.
pub const PINNED_BARE_PUBKEY_POLICY: &str = "strict";

/// Allowlisted daemon network names. Anything else (including values with
/// quotes or newlines from the environment) is refused before it can be
/// interpolated into a config file.
pub fn validate_daemon_network_name(name: &str) -> Result<&str> {
    match name {
        "bitcoin" | "mainnet" | "signet" | "testnet" | "testnet4" | "regtest" => Ok(name),
        _ => Err(Error::Config(format!(
            "unsupported daemon network name: {name:?}"
        ))),
    }
}

/// Canonical network name for a wallet network.
pub fn daemon_network_name(network: bitcoin::Network) -> &'static str {
    match network {
        bitcoin::Network::Bitcoin => "mainnet",
        bitcoin::Network::Signet => "signet",
        bitcoin::Network::Regtest => "regtest",
        _ => "testnet",
    }
}

fn network_names_match(wallet: bitcoin::Network, daemon_name: &str) -> bool {
    match wallet {
        bitcoin::Network::Bitcoin => matches!(daemon_name, "bitcoin" | "mainnet"),
        bitcoin::Network::Signet => daemon_name == "signet",
        bitcoin::Network::Regtest => daemon_name == "regtest",
        _ => matches!(daemon_name, "testnet" | "testnet4"),
    }
}

/// Fail closed unless the daemon's configured network and data directory
/// match the wallet being mixed from. A mainnet wallet against a Signet
/// daemon (or the reverse) must never reach the CoinJoin POST, and
/// commitment history must come from the network-specific directory.
pub fn verify_daemon_network(
    wallet_network: bitcoin::Network,
    daemon_name: &str,
    daemon_data_dir: &std::path::Path,
    expected_data_dir: &std::path::Path,
) -> Result<()> {
    validate_daemon_network_name(daemon_name)?;
    if !network_names_match(wallet_network, daemon_name) {
        return Err(Error::Mix(format!(
            "daemon is configured for {daemon_name} but the wallet is {}; refusing to Mix until they match",
            daemon_network_name(wallet_network)
        )));
    }
    let same_dir = match (daemon_data_dir.canonicalize(), expected_data_dir.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => daemon_data_dir == expected_data_dir,
    };
    if !same_dir {
        return Err(Error::Mix(
            "daemon data directory does not match this network's directory; refusing to Mix"
                .into(),
        ));
    }
    Ok(())
}

/// Privacy warning when the maker count is below the product default on a
/// network where the anonymity set matters. Counts 2..20 stay allowed; the
/// user must see the trade-off instead of a silent weaker set.
pub fn counterparties_privacy_warning(
    counterparties: u32,
    network: bitcoin::Network,
) -> Option<String> {
    if network != bitcoin::Network::Signet && counterparties < DEFAULT_COUNTERPARTIES {
        Some(format!(
            "{counterparties} makers is below the default {DEFAULT_COUNTERPARTIES}: the anonymity set is weaker. Only continue if you understand the privacy trade-off."
        ))
    } else {
        None
    }
}

/// Warning when the same makers recur across rounds, linking successive
/// mixes. `previous` and `current` are counterparty nicks per round.
pub fn maker_overlap_warning(previous: &[String], current: &[String]) -> Option<String> {
    if previous.is_empty() || current.is_empty() {
        return None;
    }
    let prev: std::collections::HashSet<&str> = previous.iter().map(String::as_str).collect();
    let overlap = current.iter().filter(|n| prev.contains(n.as_str())).count();
    if overlap * 2 >= current.len() {
        Some(format!(
            "{overlap} of {} makers also took part in your previous Mix; repeating the same maker set can link successive mixes. Waiting for a different book is safer.",
            current.len()
        ))
    } else {
        None
    }
}

/// Lowest maker count allowed for Mix on this network.
pub fn min_counterparties(network: bitcoin::Network) -> u32 {
    match network {
        bitcoin::Network::Signet => MIN_COUNTERPARTIES_SIGNET_TEST,
        _ => MIN_COUNTERPARTIES,
    }
}

/// Validate an explicit maker count. Never auto-reduces when the book is thin.
pub fn validate_counterparties(counterparties: u32, network: bitcoin::Network) -> Result<u32> {
    let min = min_counterparties(network);
    if counterparties < min || counterparties > MAX_COUNTERPARTIES {
        let hint = if network == bitcoin::Network::Signet {
            " (Signet allows 1 only as an explicit Mix test; default remains 4)"
        } else {
            ""
        };
        return Err(Error::Mix(format!(
            "counterparties must be between {min} and {MAX_COUNTERPARTIES}{hint}"
        )));
    }
    Ok(counterparties)
}

/// Where CoinJoin outputs should be sent.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MixDestination {
    /// Fresh receive address in `(source + 1) % mixdepth_count`.
    InternalNext,
    /// Explicit bitcoin address (external withdraw after mix).
    Address(String),
}

/// User / GUI selection of coins for a Mix attempt.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MixSelection {
    pub coins: Vec<CoinRef>,
    /// Amount to mix in sats. `0` means sweep the selected inputs / mixdepth
    /// (JoinMarket NG semantics).
    pub amount_sats: u64,
    pub destination: MixDestination,
    /// Number of makers to request (validated per network; never auto-reduced).
    pub counterparties: u32,
    /// Optional miner fee override (JM `txfee` semantics). `None` = daemon policy.
    pub txfee: Option<u64>,
}

impl MixSelection {
    /// Build a selection that sweeps one mixdepth (auto coin-select on daemon).
    pub fn sweep_mixdepth(mixdepth: Mixdepth, destination: MixDestination) -> Self {
        Self {
            coins: vec![],
            amount_sats: 0,
            destination,
            counterparties: DEFAULT_COUNTERPARTIES,
            txfee: None,
        }
        .with_implied_mixdepth(mixdepth)
    }

    fn with_implied_mixdepth(mut self, mixdepth: Mixdepth) -> Self {
        // Placeholder coin so require_single_mixdepth can resolve when sweeping
        // without an explicit UTXO list — replaced during prepare when coins empty.
        if self.coins.is_empty() {
            self.coins.push(CoinRef {
                utxo: String::new(),
                mixdepth: mixdepth.0,
                value_sats: 0,
                address: String::new(),
                confirmations: 0,
                frozen: false,
                locktime: None,
            });
        }
        self
    }

    /// Source mixdepth after hygiene validation.
    pub fn source_mixdepth(&self) -> Result<Mixdepth> {
        if self.coins.len() == 1 && self.coins[0].utxo.is_empty() {
            return Ok(Mixdepth(self.coins[0].mixdepth));
        }
        let real: Vec<CoinRef> = self
            .coins
            .iter()
            .filter(|c| !c.utxo.is_empty())
            .cloned()
            .collect();
        if real.is_empty() {
            // Sweep-by-mixdepth path.
            if self.coins.len() == 1 {
                return Ok(Mixdepth(self.coins[0].mixdepth));
            }
            return Err(Error::Mix(
                "select coins from a single mixdepth or choose a mixdepth to sweep".into(),
            ));
        }
        require_single_mixdepth(&real)
    }
}

/// A selection that passed every backend Mix validation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidatedMixSelection {
    pub source_mixdepth: Mixdepth,
    pub counterparties: u32,
    /// Sorted explicit input UTXO ids (empty for daemon coin selection).
    pub selected_utxos: Vec<String>,
    /// Sum of explicit input values, when explicit coins were selected.
    pub input_total_sats: Option<u64>,
}

/// Validate a Mix selection completely, before preview or prepare:
/// duplicate ids refused, every selected coin old enough and unfrozen,
/// single mixdepth, fixed amount within bounds and covered by the inputs
/// plus worst-case maker fees (and any pinned miner fee).
pub fn validate_mix_selection(
    selection: &MixSelection,
    network: bitcoin::Network,
    mixdepth_count: u32,
) -> Result<ValidatedMixSelection> {
    let source = selection.source_mixdepth()?;
    if source.0 >= mixdepth_count {
        return Err(Error::MixdepthOutOfRange);
    }
    let counterparties = validate_counterparties(selection.counterparties, network)?;
    let real: Vec<&CoinRef> = selection
        .coins
        .iter()
        .filter(|c| !c.utxo.is_empty())
        .collect();
    let mut seen = std::collections::BTreeSet::new();
    for coin in &real {
        if coin.utxo.trim() != coin.utxo || coin.utxo.chars().any(char::is_whitespace) {
            return Err(Error::Mix("invalid coin id in Mix selection; refresh coins and preview again".into()));
        }
        if !seen.insert(coin.utxo.as_str()) {
            return Err(Error::Mix(
                "a coin was selected twice; duplicate inputs are refused".into(),
            ));
        }
        if coin.value_sats == 0 {
            return Err(Error::Mix(
                "a selected coin has no value; refresh coins and preview again".into(),
            ));
        }
    }
    let input_total_sats = if real.is_empty() {
        None
    } else {
        let owned: Vec<CoinRef> = real.iter().map(|c| (*c).clone()).collect();
        require_single_mixdepth(&owned)?;
        if owned.iter().any(|c| c.is_fidelity_bond()) {
            return Err(Error::Mix(
                "fidelity bond coins are timelocked and cannot be mixed; sweep an expired bond from the Maker tab"
                    .into(),
            ));
        }
        if owned.iter().any(|c| c.frozen) {
            return Err(Error::Mix(
                "frozen coins cannot be mixed; use Unfreeze on the coin in Coins, then try again"
                    .into(),
            ));
        }
        let young = owned
            .iter()
            .filter(|c| c.confirmations < TAKER_UTXO_AGE_CONFIRMATIONS)
            .count();
        if young > 0 {
            return Err(Error::Mix(format!(
                "{young} selected coin(s) have fewer than {TAKER_UTXO_AGE_CONFIRMATIONS} confirmations; JoinMarket will not mix a coin that young. Wait for more confirmations or select older coins."
            )));
        }
        let mut total: u64 = 0;
        for coin in &owned {
            total = total.checked_add(coin.value_sats).ok_or_else(|| {
                Error::Mix("selected coin total overflows; refresh coins".into())
            })?;
        }
        Some(total)
    };
    if selection.amount_sats != 0 {
        if selection.amount_sats < MIN_MIX_AMOUNT_SATS {
            return Err(Error::Mix(format!(
                "Mix amount must be at least {MIN_MIX_AMOUNT_SATS} sats (or 0 to sweep)"
            )));
        }
        if selection.amount_sats > MAX_MIX_AMOUNT_SATS {
            return Err(Error::Mix("Mix amount exceeds total possible supply".into()));
        }
        if let Some(total) = input_total_sats {
            let worst_fees = PinnedTakerPolicy::for_network(network)
                .worst_case_maker_fee_total(selection.amount_sats, counterparties);
            let miner_reserve = mix_miner_fee_reserve_sats(counterparties, selection.txfee)?;
            let needed = (selection.amount_sats as u128)
                + (worst_fees as u128)
                + (miner_reserve as u128);
            if needed > total as u128 {
                return Err(Error::Mix(
                    "Mix amount plus worst-case maker fees and the disclosed miner-fee reserve exceeds the selected eligible inputs; lower the amount or select more eligible coins".into(),
                ));
            }
        }
    }
    // Validate txfee units even for sweeps / daemon-selected inputs.
    let _ = mix_miner_fee_reserve_sats(counterparties, selection.txfee)?;
    let mut selected_utxos: Vec<String> = real.iter().map(|c| c.utxo.clone()).collect();
    selected_utxos.sort();
    Ok(ValidatedMixSelection {
        source_mixdepth: source,
        counterparties,
        selected_utxos,
        input_total_sats,
    })
}

/// Confirmation binding for a previewed Mix.
///
/// The token hashes everything the user confirmed — network, source and
/// destination mixdepths, the amount *after* any sweep fitting, maker
/// count, miner-fee pin, and the sorted input set — so Start can prove it
/// is executing exactly what was previewed. If the order book, coin set,
/// or amount changed in between, verification fails and the user previews
/// again instead of silently mixing a different amount.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MixPreviewBinding {
    pub token: String,
    pub network: String,
    pub source_mixdepth: u32,
    pub destination_mixdepth: Option<u32>,
    pub destination_label: String,
    pub amount_sats: u64,
    pub counterparties: u32,
    pub txfee: Option<u64>,
    pub selected_utxos: Vec<String>,
    pub input_total_sats: Option<u64>,
}

fn binding_token(canonical: &str) -> String {
    use bitcoin::hashes::{sha256, Hash};
    sha256::Hash::hash(canonical.as_bytes()).to_string()
}

impl MixPreviewBinding {
    fn canonical(&self) -> String {
        let mut out = String::from("velum-mix-preview-v1");
        let mut field = |value: &str| {
            out.push('|');
            out.push_str(&value.len().to_string());
            out.push(':');
            out.push_str(value);
        };
        field(&self.network);
        field(&self.source_mixdepth.to_string());
        field(
            &self
                .destination_mixdepth
                .map(|d| d.to_string())
                .unwrap_or_default(),
        );
        field(&self.destination_label);
        field(&self.amount_sats.to_string());
        field(&self.counterparties.to_string());
        field(&self.txfee.map(|t| t.to_string()).unwrap_or_default());
        for utxo in &self.selected_utxos {
            field(utxo);
        }
        field(
            &self
                .input_total_sats
                .map(|t| t.to_string())
                .unwrap_or_default(),
        );
        out
    }

    /// Recompute the token from the binding's own fields; a tampered or
    /// stale binding never verifies.
    pub fn token_is_authentic(&self) -> bool {
        binding_token(&self.canonical()) == self.token
    }
}

/// Build the confirmation binding for a selection exactly as previewed.
/// Call this *after* any sweep-to-partial fitting, with the fitted amount.
pub fn mix_preview_binding(
    wallet: &UnlockedWallet,
    selection: &MixSelection,
    network_name: &str,
) -> Result<MixPreviewBinding> {
    let validated =
        validate_mix_selection(selection, wallet.network, wallet.mixdepth_count)?;
    let (destination_mixdepth, destination_label) = match &selection.destination {
        MixDestination::InternalNext => {
            let dest = validated
                .source_mixdepth
                .next_internal(wallet.mixdepth_count)
                .ok_or(Error::MixdepthOutOfRange)?;
            (Some(dest.0), format!("internal-next:{}", dest.0))
        }
        MixDestination::Address(addr) => {
            if addr.trim().is_empty() {
                return Err(Error::Mix("destination address is empty".into()));
            }
            check_destination(wallet, validated.source_mixdepth, addr.trim())?;
            (None, format!("address:{}", addr.trim()))
        }
    };
    let mut binding = MixPreviewBinding {
        token: String::new(),
        network: network_name.to_string(),
        source_mixdepth: validated.source_mixdepth.0,
        destination_mixdepth,
        destination_label,
        amount_sats: selection.amount_sats,
        counterparties: validated.counterparties,
        txfee: selection.txfee,
        selected_utxos: validated.selected_utxos,
        input_total_sats: validated.input_total_sats,
    };
    binding.token = binding_token(&binding.canonical());
    Ok(binding)
}

/// Verify at Start that the selection about to execute is exactly the one
/// that was previewed. Any drift — amount re-fitted against a changed
/// book, different coins, different maker count — refuses with a
/// preview-again message. Start must never re-fit a sweep on its own;
/// it executes the previewed amount or nothing.
pub fn verify_mix_preview_binding(
    binding: &MixPreviewBinding,
    wallet: &UnlockedWallet,
    selection: &MixSelection,
    network_name: &str,
) -> Result<()> {
    if !binding.token_is_authentic() {
        return Err(Error::Mix(
            "Mix confirmation does not match a preview; preview again before confirming".into(),
        ));
    }
    let current = mix_preview_binding(wallet, selection, network_name)?;
    if current.token != binding.token {
        return Err(Error::Mix(
            "the Mix changed since preview (amount, coins, makers, or destination); preview again before confirming"
                .into(),
        ));
    }
    Ok(())
}

/// Concurrency/idempotency gate for Mix start transitions.
///
/// Exactly one caller may move Idle/terminal -> Starting; a second start,
/// or a start while Starting/Running/Stopping/Unknown, is refused instead
/// of POSTing a second CoinJoin. Dropping the guard while still Starting
/// records Failed, so no error exit can wedge the phase at Starting; an
/// ambiguous POST outcome is recorded as Unknown, never silently Failed.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MixGatePhase {
    Idle,
    Starting,
    Running,
    Stopping,
    Unknown,
    Failed,
    Complete,
    Cancelled,
}

#[derive(Debug)]
pub struct MixStartGate {
    inner: std::sync::Mutex<MixGateInner>,
}

#[derive(Debug)]
struct MixGateInner {
    phase: MixGatePhase,
    run_id: Option<String>,
}

impl Default for MixStartGate {
    fn default() -> Self {
        Self::new()
    }
}

impl MixStartGate {
    pub fn new() -> Self {
        Self {
            inner: std::sync::Mutex::new(MixGateInner {
                phase: MixGatePhase::Idle,
                run_id: None,
            }),
        }
    }

    pub fn phase(&self) -> MixGatePhase {
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).phase
    }

    pub fn run_id(&self) -> Option<String> {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .run_id
            .clone()
    }

    fn set(&self, phase: MixGatePhase, run_id: Option<String>) {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.phase = phase;
        if run_id.is_some() {
            inner.run_id = run_id;
        }
    }

    /// Atomically claim the start transition.
    pub fn try_begin(self: &std::sync::Arc<Self>) -> Result<MixStartGuard> {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        match inner.phase {
            MixGatePhase::Idle
            | MixGatePhase::Failed
            | MixGatePhase::Complete
            | MixGatePhase::Cancelled => {
                inner.phase = MixGatePhase::Starting;
                inner.run_id = None;
                Ok(MixStartGuard {
                    gate: self.clone(),
                    disarmed: false,
                })
            }
            other => Err(Error::Mix(format!(
                "a Mix is already {other:?}; refusing a duplicate start"
            ))),
        }
    }

    pub fn mark_running(&self, run_id: &str) {
        self.set(MixGatePhase::Running, Some(run_id.to_string()));
    }
    pub fn mark_stopping(&self) {
        self.set(MixGatePhase::Stopping, None);
    }
    pub fn mark_unknown(&self) {
        self.set(MixGatePhase::Unknown, None);
    }
    pub fn mark_failed(&self) {
        self.set(MixGatePhase::Failed, None);
    }
    pub fn mark_complete(&self) {
        self.set(MixGatePhase::Complete, None);
    }
    pub fn mark_cancelled(&self) {
        self.set(MixGatePhase::Cancelled, None);
    }
    pub fn mark_idle(&self) {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.phase = MixGatePhase::Idle;
        inner.run_id = None;
    }

    /// reset to Idle only on *confirmed* daemon idle (status not
    /// running AND session not in a CoinJoin). An unconfirmed/unknown
    /// status never clears Unknown/Stopping/Running, so a wedge cannot be
    /// cleared by guessing; a confirmed idle always clears it, so the gate
    /// cannot wedge for the session either. Returns the resulting phase.
    pub fn reconcile_confirmed_idle(&self, daemon_confirmed_idle: bool) -> MixGatePhase {
        if daemon_confirmed_idle {
            self.mark_idle();
        }
        self.phase()
    }

    /// classify a daemon taker-status string. Unknown strings are
    /// an explicit unknown-terminal state, never silently Running forever:
    /// callers must reconcile against session idle (see above) and surface
    /// "outcome unknown" until then.
    pub fn note_daemon_status(&self, running: bool, status: Option<&str>) -> MixGatePhase {
        match classify_taker_status(running, status) {
            TakerStatusClass::Running => {
                if self.phase() != MixGatePhase::Stopping {
                    self.set(MixGatePhase::Running, None);
                }
            }
            TakerStatusClass::Complete => self.mark_complete(),
            TakerStatusClass::Failed => self.mark_failed(),
            TakerStatusClass::Cancelled => self.mark_cancelled(),
            TakerStatusClass::Idle => self.mark_idle(),
            TakerStatusClass::UnknownTerminal => self.mark_unknown(),
        }
        self.phase()
    }
}

/// RAII guard for a claimed Mix start; see [`MixStartGate`].
#[derive(Debug)]
pub struct MixStartGuard {
    gate: std::sync::Arc<MixStartGate>,
    disarmed: bool,
}

impl MixStartGuard {
    /// The daemon accepted the CoinJoin; record Running with its run id.
    pub fn confirm_running(mut self, run_id: &str) {
        self.gate.mark_running(run_id);
        self.disarmed = true;
    }
    /// The POST outcome is ambiguous; record Unknown so no retry can
    /// double-start before status is reconciled.
    pub fn confirm_unknown(mut self) {
        self.gate.mark_unknown();
        self.disarmed = true;
    }
}

impl Drop for MixStartGuard {
    fn drop(&mut self) {
        if !self.disarmed && self.gate.phase() == MixGatePhase::Starting {
            self.gate.mark_failed();
        }
    }
}

/// Outcome of reconciling a CoinJoin POST whose response was lost.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AmbiguousStartOutcome {
    /// The daemon has a run; adopt it instead of starting another.
    AdoptRun { run_id: String },
    /// No run exists on the daemon; the POST did not take effect.
    NotRunning,
    /// Still cannot tell; do not retry until status is checked again.
    StillUnknown,
}

/// Decide what an ambiguous start means from daemon status + session.
/// Pure function so the retry policy is unit-testable without a daemon.
pub fn reconcile_ambiguous_start(
    status: Option<&TakerStatus>,
    session: Option<&crate::jm_client::JmSession>,
) -> AmbiguousStartOutcome {
    if let Some(status) = status {
        if status.running {
            if let Some(run_id) = status.run_id.clone().filter(|r| !r.trim().is_empty()) {
                return AmbiguousStartOutcome::AdoptRun { run_id };
            }
            return AmbiguousStartOutcome::StillUnknown;
        }
        if let Some(run_id) = status.run_id.clone().filter(|r| !r.trim().is_empty()) {
            // A finished run with an id is still the run we started; adopt
            // it so its outcome (complete/failed) is what gets reported.
            return AmbiguousStartOutcome::AdoptRun { run_id };
        }
    }
    if let Some(session) = session {
        if session.coinjoin_in_process {
            return AmbiguousStartOutcome::StillUnknown;
        }
        if status.is_some() {
            return AmbiguousStartOutcome::NotRunning;
        }
    }
    AmbiguousStartOutcome::StillUnknown
}

/// Fully prepared request ready to POST to jmwalletd.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PreparedMix {
    pub walletname: String,
    pub request: CoinJoinRequest,
    pub source_mixdepth: u32,
    /// Change (if any) is returned by the daemon to this mixdepth's internal chain.
    pub change_mixdepth: u32,
    pub destination_address: String,
    pub destination_mixdepth: Option<u32>,
    pub selected_utxos: Vec<String>,
}

/// Outcome after a successful CoinJoin completion + balance refresh.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MixCompletion {
    pub run_id: String,
    pub txid: Option<String>,
    pub broadcast_method: Option<String>,
    pub balance: WalletBalanceView,
}

/// Convert JM UTXO list entries into [`CoinRef`] values.
pub fn coins_from_jm_utxos(utxos: &[JmUtxo]) -> Vec<CoinRef> {
    utxos
        .iter()
        .map(|u| CoinRef {
            utxo: u.utxo.clone(),
            mixdepth: u.mixdepth,
            value_sats: u.value,
            address: u.address.clone(),
            confirmations: u.confirmations,
            frozen: u.frozen,
            locktime: u.locktime.clone(),
        })
        .collect()
}

/// Filter selectable (unfrozen, non-fidelity-bond) coins for one mixdepth.
pub fn select_coins_for_mixdepth(coins: &[CoinRef], mixdepth: Mixdepth) -> Vec<CoinRef> {
    coins
        .iter()
        .filter(|c| c.mixdepth == mixdepth.0 && !c.frozen && !c.is_fidelity_bond())
        .cloned()
        .collect()
}

/// Prepare a CoinJoin request. Validates hygiene and resolves destination.
///
/// When `selection.coins` lists real UTXOs, they are sent as `input_utxos`.
/// When sweeping a mixdepth with no explicit UTXOs, `input_utxos` is omitted
/// so jmwalletd performs automatic coin selection inside that mixdepth.
pub fn prepare_mix(
    wallet: &mut UnlockedWallet,
    walletname: &str,
    selection: &MixSelection,
) -> Result<PreparedMix> {
    // Full validation first: duplicates, coin age, frozen, amount bounds,
    // and amount-plus-worst-case-fees covered by the selected inputs. A
    // malformed Mix must fail here, never after destination allocation or
    // inside the daemon where it could consume a commitment try.
    let validated = validate_mix_selection(selection, wallet.network, wallet.mixdepth_count)?;
    let source = validated.source_mixdepth;
    let counterparties = validated.counterparties;
    let real_utxos: Vec<String> = selection
        .coins
        .iter()
        .filter(|c| !c.utxo.is_empty())
        .map(|c| c.utxo.clone())
        .collect();

    let (destination_address, destination_mixdepth) = match &selection.destination {
        MixDestination::Address(addr) => {
            if addr.trim().is_empty() {
                return Err(Error::Mix("destination address is empty".into()));
            }
            // Own addresses must be fresh receive addresses in another mixdepth.
            check_destination(wallet, source, addr.trim())?;
            (addr.trim().to_string(), None)
        }
        MixDestination::InternalNext => {
            let dest_md = source
                .next_internal(wallet.mixdepth_count)
                .ok_or(Error::MixdepthOutOfRange)?;
            let addr = allocate_fresh_receive(wallet, dest_md)?;
            (addr, Some(dest_md.0))
        }
    };

    let request = CoinJoinRequest {
        mixdepth: source.0,
        amount_sats: selection.amount_sats,
        counterparties,
        destination: destination_address.clone(),
        txfee: selection.txfee,
        input_utxos: if real_utxos.is_empty() {
            None
        } else {
            Some(real_utxos.clone())
        },
    };
    crate::jm_client::validate_coinjoin_request(&request)?;

    Ok(PreparedMix {
        walletname: walletname.to_string(),
        request,
        source_mixdepth: source.0,
        change_mixdepth: source.0,
        destination_address,
        destination_mixdepth,
        selected_utxos: real_utxos,
    })
}

/// Prepare only if the selection still matches the previewed binding.
/// This is the Start path: the executed amount is the previewed amount,
/// never a fresh sweep re-fit against a changed order book.
pub fn prepare_mix_bound(
    wallet: &mut UnlockedWallet,
    walletname: &str,
    selection: &MixSelection,
    binding: &MixPreviewBinding,
    network_name: &str,
) -> Result<PreparedMix> {
    verify_mix_preview_binding(binding, wallet, selection, network_name)?;
    prepare_mix(wallet, walletname, selection)
}

/// Drive a prepared Mix against a live (or mock) jmwalletd client.
pub struct MixFlow {
    client: JmClient,
    token: String,
}

impl MixFlow {
    pub fn new(client: JmClient, token: impl Into<String>) -> Self {
        Self {
            client,
            token: token.into(),
        }
    }

    /// List wallet UTXOs as selectable coins.
    pub async fn list_coins(&self, walletname: &str) -> Result<Vec<CoinRef>> {
        let utxos = self.client.list_utxos(walletname, &self.token).await?;
        Ok(coins_from_jm_utxos(&utxos))
    }

    /// POST taker/coinjoin (expects HTTP 202).
    ///
    /// Refuses first if the daemon already runs a CoinJoin or a maker from
    /// this wallet, so a duplicate start never reaches the POST.
    pub async fn start(&self, prepared: &PreparedMix) -> Result<CoinJoinStarted> {
        let session = self.client.session().await?;
        session.ensure_idle_for_coinjoin()?;
        self.client
            .start_coinjoin(&prepared.walletname, &self.token, &prepared.request)
            .await
    }

    /// Start, reconciling an ambiguous transport failure instead of
    /// reporting a plain error the user might retry into a second CoinJoin.
    ///
    /// If the POST response is lost, daemon status/session are polled: an
    /// existing run is adopted, a confirmed-idle daemon reports NotRunning,
    /// and anything else is an explicit unknown-outcome error. This never
    /// POSTs twice.
    pub async fn start_reconciling(
        &self,
        prepared: &PreparedMix,
        max_polls: u32,
        interval: std::time::Duration,
    ) -> Result<CoinJoinStarted> {
        match self.start(prepared).await {
            Ok(started) => Ok(started),
            Err(err) => {
                // Only a lost transport response is ambiguous. Definitive
                // rejections (daemon API errors, busy-session refusals,
                // validation) are returned as-is.
                if !matches!(err, Error::Http(_)) {
                    return Err(err);
                }
                for _ in 0..max_polls.max(1) {
                    let status = self.status(&prepared.walletname).await.ok();
                    let session = self.client.session().await.ok();
                    match reconcile_ambiguous_start(status.as_ref(), session.as_ref()) {
                        AmbiguousStartOutcome::AdoptRun { run_id } => {
                            return Ok(CoinJoinStarted { run_id });
                        }
                        AmbiguousStartOutcome::NotRunning => {
                            return Err(Error::Mix(format!(
                                "Mix start did not reach the daemon ({err}); no CoinJoin is running, so it is safe to preview and try again"
                            )));
                        }
                        AmbiguousStartOutcome::StillUnknown => {
                            tokio::time::sleep(interval).await;
                        }
                    }
                }
                Err(Error::Mix(format!(
                    "Mix start outcome is unknown ({err}); do not retry until taker status has been checked — a CoinJoin may already be running"
                )))
            }
        }
    }

    /// Status for one expected run only. A daemon status belonging to a
    /// different (earlier) run is ignored, never adopted as this run's
    /// outcome or txid.
    pub async fn status_for_run(
        &self,
        walletname: &str,
        expected_run_id: &str,
    ) -> Result<Option<TakerStatus>> {
        let status = self.status(walletname).await?;
        if status.run_id.as_deref() == Some(expected_run_id) {
            Ok(Some(status))
        } else {
            Ok(None)
        }
    }

    /// Request stop, then poll until the daemon confirms this run is no
    /// longer running. A stop acknowledgement alone is never reported as
    /// cancelled: a CoinJoin in signing/broadcast may still complete.
    pub async fn stop_and_confirm(
        &self,
        walletname: &str,
        run_id: &str,
        max_polls: u32,
        interval: std::time::Duration,
    ) -> Result<TakerStatus> {
        self.stop(walletname).await?;
        for _ in 0..max_polls.max(1) {
            if let Some(status) = self.status_for_run(walletname, run_id).await? {
                if !status.running {
                    return Ok(status);
                }
            } else {
                let session = self.client.session().await?;
                if !session.coinjoin_in_process {
                    return Ok(TakerStatus {
                        running: false,
                        status: Some("cancelled".into()),
                        txid: None,
                        error: None,
                        broadcast_method: None,
                        run_id: Some(run_id.to_string()),
                    });
                }
            }
            tokio::time::sleep(interval).await;
        }
        Err(Error::Mix(
            "stop requested but the CoinJoin is still finishing; do not spend or re-mix these coins until status confirms it ended"
                .into(),
        ))
    }

    /// Poll taker status; caller should match `run_id`.
    pub async fn status(&self, walletname: &str) -> Result<TakerStatus> {
        self.client.taker_status(walletname, &self.token).await
    }

    /// Stop an in-progress coinjoin attempt.
    pub async fn stop(&self, walletname: &str) -> Result<()> {
        self.client.stop_coinjoin(walletname, &self.token).await
    }

    /// After `status == "complete"`, refresh mixdepth balances from display.
    pub async fn refresh_balances(
        &self,
        walletname: &str,
        network: bitcoin::Network,
    ) -> Result<WalletBalanceView> {
        self.client
            .wallet_display(walletname, &self.token, network)
            .await
    }

    /// Convenience: wait until complete/failed/cancelled or timeout polls.
    pub async fn wait_until_done(
        &self,
        walletname: &str,
        run_id: &str,
        max_polls: u32,
        interval: std::time::Duration,
    ) -> Result<TakerStatus> {
        for _ in 0..max_polls {
            let st = self.status(walletname).await?;
            if st.run_id.as_deref() == Some(run_id) {
                if !st.running {
                    if let Some(status) = st.status.as_deref() {
                        if matches!(status, "complete" | "failed" | "cancelled") {
                            return Ok(st);
                        }
                    } else if st.txid.is_some() || st.error.is_some() {
                        return Ok(st);
                    }
                }
            }
            tokio::time::sleep(interval).await;
        }
        Err(Error::Mix(
            "timed out waiting for CoinJoin status (daemon still running or unresponsive)".into(),
        ))
    }

    /// Full success path: start → wait → refresh balances.
    pub async fn run_and_refresh(
        &self,
        prepared: &PreparedMix,
        max_polls: u32,
        interval: std::time::Duration,
        network: bitcoin::Network,
    ) -> Result<MixCompletion> {
        let started = self.start(prepared).await?;
        let st = self
            .wait_until_done(&prepared.walletname, &started.run_id, max_polls, interval)
            .await?;
        if st.status.as_deref() != Some("complete") {
            return Err(Error::Mix(format!(
                "CoinJoin did not complete (status={:?}, error={:?})",
                st.status, st.error
            )));
        }
        let balance = self.refresh_balances(&prepared.walletname, network).await?;
        Ok(MixCompletion {
            run_id: started.run_id,
            txid: st.txid,
            broadcast_method: st.broadcast_method,
            balance,
        })
    }
}

/// Illustrative relative maker-fee band used only for honest pre-confirm copy.
/// Live offers vary; exact fees are set when makers respond during CoinJoin.
/// Disclosure arithmetic is integer-only (0.01% = 1/10_000, 0.2% = 1/500);
/// these constants remain for display compatibility.
pub const ILLUSTRATIVE_REL_FEE_LOW: f64 = 0.0001; // 0.01%
pub const ILLUSTRATIVE_REL_FEE_HIGH: f64 = 0.002; // 0.2%

/// Clear taker-to-maker fee disclosure shown before the user confirms Mix.
///
/// JoinMarket makers earn these fees. This project charges **zero** operator
/// fees (`project_fee_sats` is always 0). Exact maker fees depend on which
/// offers are taken; the illustrative band is not a quote.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MixFeeDisclosure {
    /// Always 0 — this wallet does not take a CoinJoin operator fee.
    pub project_fee_sats: u64,
    pub counterparties: u32,
    /// Mix amount in sats (`0` = sweep).
    pub amount_sats: u64,
    pub is_sweep: bool,
    /// Lower illustrative maker-fee total in sats (None when amount unknown).
    pub illustrative_maker_fee_low_sats: Option<u64>,
    /// Upper illustrative maker-fee total in sats (None when amount unknown).
    pub illustrative_maker_fee_high_sats: Option<u64>,
    /// Worst-case maker fee for one counterparty under the pinned caps:
    /// `max(500 sats, 0.1% of amount)`. This is the bound that dominates
    /// small mixes, where the relative band alone understates the cost.
    #[serde(default)]
    pub worst_case_maker_fee_per_maker_sats: Option<u64>,
    /// Worst-case total maker fees for all counterparties at the pinned caps.
    #[serde(default)]
    pub worst_case_maker_fee_total_sats: Option<u64>,
    /// Pinned miner-fee bound in sats, when the user pinned `txfee`.
    /// `None` means daemon policy decides and the preview must say so.
    #[serde(default)]
    pub miner_fee_bound_sats: Option<u64>,
    /// Sweep size estimate the band/worst case were computed from, if any.
    #[serde(default)]
    pub sweep_estimate_sats: Option<u64>,
    /// One-line summary for the confirm panel.
    pub summary: String,
    /// Extra lines (miner fee note, who is paid, etc.).
    pub details: Vec<String>,
}

/// Build an honest maker-fee disclosure for the confirm step.
pub fn mix_fee_disclosure(amount_sats: u64, counterparties: u32) -> MixFeeDisclosure {
    mix_fee_disclosure_with_estimate(amount_sats, counterparties, None, None)
}

/// Disclosure with a sweep size estimate and an optional pinned miner fee.
/// Sweeps get a bounded band/worst case from the estimate instead of no
/// numbers at all; the worst case always uses the pinned per-maker caps.
pub fn mix_fee_disclosure_with_estimate(
    amount_sats: u64,
    counterparties: u32,
    sweep_estimate_sats: Option<u64>,
    txfee: Option<u64>,
) -> MixFeeDisclosure {
    mix_fee_disclosure_with_estimate_for_policy(
        amount_sats,
        counterparties,
        sweep_estimate_sats,
        txfee,
        &PINNED_TAKER_POLICY,
    )
}

/// Network-aware fee disclosure using the exact pinned taker policy for the
/// wallet's network.
pub fn mix_fee_disclosure_with_estimate_for_policy(
    amount_sats: u64,
    counterparties: u32,
    sweep_estimate_sats: Option<u64>,
    txfee: Option<u64>,
    policy: &PinnedTakerPolicy,
) -> MixFeeDisclosure {
    let cps = counterparties.clamp(1, MAX_COUNTERPARTIES);
    let is_sweep = amount_sats == 0;
    let effective = if is_sweep {
        sweep_estimate_sats.filter(|v| *v > 0)
    } else {
        Some(amount_sats)
    };
    let ceil_div = |numer: u128, denom: u128| -> u64 {
        numer.div_ceil(denom).min(u64::MAX as u128) as u64
    };
    let (low, high, worst_per, worst_total) = match effective {
        Some(amount) => {
            let lo = ceil_div(amount as u128 * cps as u128, 10_000).max(1);
            let hi = ceil_div(amount as u128 * cps as u128, 500).max(lo);
            (
                Some(lo),
                Some(hi),
                Some(policy.worst_case_maker_fee_per_maker(amount)),
                Some(policy.worst_case_maker_fee_total(amount, cps)),
            )
        }
        None => (None, None, None, None),
    };
    let cap_abs = policy.max_cj_fee_abs_sats;
    let cap_rel = policy.rel_fee_percent_display();
    let summary = match (is_sweep, effective) {
        (true, Some(estimate)) => format!(
            "You pay JoinMarket maker fees to about {cps} counterparties (not to this wallet). \
For a sweep of about {estimate} sats the illustrative band is ~{}–{} sats total, and the pinned worst case is {} sats total.",
            low.unwrap_or(0),
            high.unwrap_or(0),
            worst_total.unwrap_or(0)
        ),
        (true, None) => format!(
            "You pay JoinMarket maker fees to about {cps} counterparties (not to this wallet). \
Exact amounts depend on the offers taken for your sweep; each maker is capped at \
the greater of {cap_abs} sats or {cap_rel} of the mixed amount."
        ),
        (false, _) => format!(
            "You pay JoinMarket maker fees to about {cps} counterparties (not to this wallet). \
Illustrative band for {amount_sats} sats: ~{}–{} sats total. Pinned worst case: {} sats total.",
            low.unwrap_or(0),
            high.unwrap_or(0),
            worst_total.unwrap_or(0)
        ),
    };
    let miner_reserve = mix_miner_fee_reserve_sats(cps, txfee).unwrap_or(0);
    let miner_note = match txfee {
        Some(_) => format!(
            "Bitcoin miner fee: this preview reserves {miner_reserve} sats (estimated CoinJoin size {} vB at the pinned txfee rate; txfee above 1000 is sat/kvB, 1-1000 is a block target reserved at up to {} sat/vB).",
            mix_estimated_vsize(cps),
            MIX_MINER_FEE_RESERVE_RATE_SAT_VB
        ),
        None => format!(
            "Bitcoin miner fee is separate and set by daemon/network policy; this preview reserves {miner_reserve} sats (estimated CoinJoin size {} vB at up to {} sat/vB) so the amount can fill. If the network fee rate is higher, the Mix may need a smaller amount.",
            mix_estimated_vsize(cps),
            MIX_MINER_FEE_RESERVE_RATE_SAT_VB
        ),
    };
    let mut details = vec![
        "Maker fees are paid to JoinMarket liquidity providers who co-spend in the CoinJoin."
            .into(),
        "This project charges 0 operator / coordinator fees.".into(),
        miner_note,
        "The band above is illustrative only (typical relative offers); live maker offers set the real fee."
            .into(),
    ];
    if let (Some(per), Some(total)) = (worst_per, worst_total) {
        details.push(format!(
            "Worst case under the pinned taker caps (greater of {cap_abs} sats or {cap_rel} per maker): {per} sats per maker, {total} sats total for {cps} makers."
        ));
    }
    MixFeeDisclosure {
        project_fee_sats: 0,
        counterparties: cps,
        amount_sats,
        is_sweep,
        illustrative_maker_fee_low_sats: low,
        illustrative_maker_fee_high_sats: high,
        worst_case_maker_fee_per_maker_sats: worst_per,
        worst_case_maker_fee_total_sats: worst_total,
        miner_fee_bound_sats: Some(miner_reserve),
        sweep_estimate_sats: if is_sweep { effective } else { None },
        summary,
        details,
    }
}

/// Preview of a Mix the user can confirm (no daemon call, no address allocation).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MixPreview {
    pub source_mixdepth: u32,
    pub destination_mixdepth: Option<u32>,
    /// Human label when the concrete address is allocated only on start.
    pub destination_label: String,
    pub amount_sats: u64,
    pub sweep: bool,
    pub counterparties: u32,
    pub selected_utxo_count: usize,
    pub fees: MixFeeDisclosure,
    pub network: String,
    pub notes: Vec<String>,
    /// Live (or unavailable) localhost order-book summary for the Mix panel.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub orderbook: Option<crate::orderbook::MixOrderbookSummary>,
    /// Confirmation binding Start must present back unchanged. The amount
    /// in it is the amount after any sweep fitting shown to the user.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub binding: Option<MixPreviewBinding>,
    /// Minimum PoDLE tries remaining across selected coins, when checked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_tries_remaining: Option<u32>,
    /// Warnings the confirm panel must surface (bondless book, low tries,
    /// below-default maker count, unavailable book, ...).
    #[serde(default)]
    pub warnings: Vec<String>,
}

/// Describe a Mix without mutating wallet indices (safe for the confirm panel).
///
/// Runs the full selection validation and embeds the confirmation binding
/// for exactly this amount/coin set, so Start can execute only what was
/// previewed. Callers that fit a sweep to a partial amount must do so
/// before previewing and must not re-fit at Start.
pub fn preview_mix_selection(
    wallet: &UnlockedWallet,
    selection: &MixSelection,
    network_name: &str,
) -> Result<MixPreview> {
    preview_mix_selection_with_estimate(wallet, selection, network_name, None)
}

/// Like [`preview_mix_selection`], with a sweep size estimate (available
/// sats in the source mixdepth) so sweep fee disclosure is bounded.
pub fn preview_mix_selection_with_estimate(
    wallet: &UnlockedWallet,
    selection: &MixSelection,
    network_name: &str,
    sweep_estimate_sats: Option<u64>,
) -> Result<MixPreview> {
    let validated =
        validate_mix_selection(selection, wallet.network, wallet.mixdepth_count)?;
    let source = validated.source_mixdepth;
    let counterparties = validated.counterparties;
    let (destination_mixdepth, destination_label) = match &selection.destination {
        MixDestination::InternalNext => {
            let dest = source
                .next_internal(wallet.mixdepth_count)
                .ok_or(Error::MixdepthOutOfRange)?;
            (
                Some(dest.0),
                format!(
                    "Fresh receive address in Mixdepth {} (allocated when Mix starts)",
                    dest.0
                ),
            )
        }
        MixDestination::Address(addr) => {
            if addr.trim().is_empty() {
                return Err(Error::Mix("destination address is empty".into()));
            }
            check_destination(wallet, source, addr.trim())?;
            (None, addr.trim().to_string())
        }
    };
    let sweep = selection.amount_sats == 0;
    let estimate = sweep_estimate_sats.or(validated.input_total_sats);
    let mut notes = vec![
        "Inputs stay inside a single mixdepth (hygiene).".into(),
        "Mix runs as a JoinMarket taker against local jmwalletd.".into(),
    ];
    if sweep {
        notes.push("Amount 0 sweeps the selected mixdepth (daemon coin selection).".into());
    }
    let mut warnings = Vec::new();
    if let Some(warning) = counterparties_privacy_warning(counterparties, wallet.network) {
        warnings.push(warning);
    }
    if let Some(dest) = destination_mixdepth {
        if let Some(warning) = destination_pocket_warning(source.0, dest) {
            warnings.push(warning);
        }
    }
    let binding = mix_preview_binding(wallet, selection, network_name)?;
    Ok(MixPreview {
        source_mixdepth: source.0,
        destination_mixdepth,
        destination_label,
        amount_sats: selection.amount_sats,
        sweep,
        counterparties,
        selected_utxo_count: validated.selected_utxos.len(),
        fees: mix_fee_disclosure_with_estimate_for_policy(
            selection.amount_sats,
            counterparties,
            estimate,
            selection.txfee,
            &PinnedTakerPolicy::for_network(wallet.network),
        ),
        network: network_name.to_string(),
        notes,
        orderbook: None,
        binding: Some(binding),
        min_tries_remaining: None,
        warnings,
    })
}

/// Attach a localhost order-book summary to an existing Mix preview.
/// Book warnings (bondless majority, truncation, unavailable) are lifted
/// into the preview warnings so the confirm panel cannot miss them.
pub fn attach_orderbook_summary(
    mut preview: MixPreview,
    summary: crate::orderbook::MixOrderbookSummary,
) -> MixPreview {
    for warning in &summary.warnings {
        if !preview.warnings.contains(warning) {
            preview.warnings.push(warning.clone());
        }
    }
    preview.orderbook = Some(summary);
    preview
}

/// Attach the PoDLE preflight to a preview. Exhausted tries refuse the
/// preview outright; low tries become a confirm-panel warning. After a
/// failed round the user must preview again, which re-reads the count.
pub fn attach_podele_preflight(
    mut preview: MixPreview,
    preflight: &crate::jm_client::PodelePreflight,
) -> Result<MixPreview> {
    preview.min_tries_remaining = preflight.min_tries_remaining;
    if preflight.exhausted {
        return Err(Error::Mix(
            preflight
                .warning
                .clone()
                .unwrap_or_else(|| "selected coins have no PoDLE tries left".into()),
        ));
    }
    if let Some(warning) = &preflight.warning {
        if !preview.warnings.contains(warning) {
            preview.warnings.push(warning.clone());
        }
    }
    Ok(preview)
}

/// Miner-fee reserve rate cap disclosed at preview (sat/vB). Aligns with the
/// fastest static fee basis used elsewhere; a higher network rate means the
/// amount may need to be smaller, which the preview says out loud.
pub const MIX_MINER_FEE_RESERVE_RATE_SAT_VB: u64 = 5;
/// Highest pinned Mix txfee rate accepted (sat/vB, as sat/kvB above 1000).
pub const MAX_MIX_TXFEE_SAT_PER_VB: u64 = 200;

/// Estimated CoinJoin vsize: overhead + one P2WPKH input and two P2WPKH
/// outputs per participant (taker + makers). 4 makers = 661 vB.
pub fn mix_estimated_vsize(counterparties: u32) -> u64 {
    let participants = u64::from(counterparties.clamp(1, MAX_COUNTERPARTIES)) + 1;
    11 + participants * (68 + 2 * 31)
}

/// Miner-fee reserve that must fit inside the eligible inputs alongside the
/// amount and worst-case maker fees.
///
/// `txfee` units (JoinMarket semantics, ): `None` = daemon policy,
/// reserved at [`MIX_MINER_FEE_RESERVE_RATE_SAT_VB`]; `Some(1..=1000)` is a
/// confirmation *block target*, also reserved at the disclosed rate cap;
/// `Some(>1000)` is sat/kvB (5000 = 5 sat/vB). `Some(0)` and rates above
/// [`MAX_MIX_TXFEE_SAT_PER_VB`] are rejected as ambiguous/implausible rather
/// than silently read as sats.
pub fn mix_miner_fee_reserve_sats(counterparties: u32, txfee: Option<u64>) -> Result<u64> {
    let vsize = mix_estimated_vsize(counterparties);
    match txfee {
        None => Ok(vsize * MIX_MINER_FEE_RESERVE_RATE_SAT_VB),
        Some(0) => Err(Error::Mix(
            "miner fee override 0 is ambiguous; omit it for daemon policy or pin a block target (1-1000) or a rate above 1000 sat/kvB".into(),
        )),
        Some(1..=1000) => Ok(vsize * MIX_MINER_FEE_RESERVE_RATE_SAT_VB),
        Some(rate_kvb) => {
            if rate_kvb > MAX_MIX_TXFEE_SAT_PER_VB * 1000 {
                return Err(Error::Mix(format!(
                    "miner fee rate is above the maximum of {MAX_MIX_TXFEE_SAT_PER_VB} sat/vB"
                )));
            }
            Ok(vsize.saturating_mul(rate_kvb).div_ceil(1000))
        }
    }
}

/// A coin JoinMarket can actually mix: unfrozen, non-bond (locktime
/// preserved and honoured), at least [`TAKER_UTXO_AGE_CONFIRMATIONS`]
/// confirmations, sane value. This is the only eligibility definition
/// preview/start may use (/02).
pub fn coin_is_mix_eligible(coin: &CoinRef) -> bool {
    !coin.frozen
        && !coin.is_fidelity_bond()
        && coin.confirmations >= TAKER_UTXO_AGE_CONFIRMATIONS
        && coin.value_sats > 0
        && coin.value_sats <= MAX_MIX_AMOUNT_SATS
        && !coin.utxo.is_empty()
}

/// Eligible coins of one pocket, locktime preserved (bonds excluded, never
/// stripped into eligibility).
pub fn eligible_mix_coins(coins: &[CoinRef], mixdepth: Mixdepth) -> Vec<CoinRef> {
    coins
        .iter()
        .filter(|c| c.mixdepth == mixdepth.0 && coin_is_mix_eligible(c))
        .cloned()
        .collect()
}

/// Total sats JoinMarket can fill from: eligible coins only.
pub fn mix_available_sats(coins: &[CoinRef], mixdepth: Mixdepth) -> u64 {
    eligible_mix_coins(coins, mixdepth)
        .iter()
        .fold(0u64, |acc, c| acc.saturating_add(c.value_sats).min(MAX_MIX_AMOUNT_SATS))
}

/// Require `amount + worst maker fees + miner reserve <= available` where
/// available is the eligible total. Used for daemon-selected (no pinned
/// inputs) previews as well as pinned ones (/04).
pub fn require_mix_amount_fits(
    amount_sats: u64,
    counterparties: u32,
    txfee: Option<u64>,
    available_sats: u64,
    policy: &PinnedTakerPolicy,
) -> Result<()> {
    if amount_sats == 0 {
        return Ok(());
    }
    let worst = policy.worst_case_maker_fee_total(amount_sats, counterparties);
    let reserve = mix_miner_fee_reserve_sats(counterparties, txfee)?;
    let needed = amount_sats as u128 + worst as u128 + reserve as u128;
    if needed > available_sats as u128 {
        return Err(Error::Mix(
            "Mix amount plus worst-case maker fees and the disclosed miner-fee reserve exceeds the eligible coins (unfrozen, non-bond, at least 5 confirmations) in this pocket; lower the amount or wait for more confirmations".into(),
        ));
    }
    Ok(())
}

/// Which coin group a Mix should pin (). Groups are caller-classified
/// (e.g. receive/cleaner vs change/needs-care); eligibility and coverage
/// decide, never group label alone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MixGroupChoice {
    /// Index into the caller's group list.
    pub group_index: usize,
    pub eligible_sats: u64,
    pub coin_ids: Vec<String>,
    /// Plain-language disclosure when the chosen group is not the first
    /// (preferred) group, or when another group was left behind.
    pub disclosure: Option<String>,
}

/// Choose the group that can actually fill the Mix. Preference order is the
/// caller's group order, but a group that cannot fill (young/dust/bond-only)
/// never strands the user when a later group can: the first group whose
/// eligible total covers amount + worst fees + miner reserve wins, with a
/// disclosure. For a sweep (`amount_sats == 0`) the group with the largest
/// eligible total wins. `None` when no group has any eligible coin.
pub fn choose_mix_group(
    groups: &[Vec<CoinRef>],
    amount_sats: u64,
    counterparties: u32,
    txfee: Option<u64>,
    policy: &PinnedTakerPolicy,
) -> Option<MixGroupChoice> {
    let eligible: Vec<Vec<CoinRef>> = groups
        .iter()
        .map(|g| g.iter().filter(|c| coin_is_mix_eligible(c)).cloned().collect())
        .collect();
    let totals: Vec<u64> = eligible
        .iter()
        .map(|g| g.iter().fold(0u64, |a, c| a.saturating_add(c.value_sats).min(MAX_MIX_AMOUNT_SATS)))
        .collect();
    if totals.iter().all(|t| *t == 0) {
        return None;
    }
    let chosen = if amount_sats == 0 {
        totals
            .iter()
            .enumerate()
            .max_by_key(|(_, t)| *t)
            .map(|(i, _)| i)?
    } else {
        match totals.iter().position(|t| {
            require_mix_amount_fits(amount_sats, counterparties, txfee, *t, policy).is_ok()
        }) {
            Some(i) => i,
            // Nothing fills: pick the largest eligible group so the preview
            // error is about the real best case, not a dust group.
            None => totals.iter().enumerate().max_by_key(|(_, t)| *t).map(|(i, _)| i)?,
        }
    };
    let disclosure = if chosen != 0 {
        Some(
            "The first coin group in this pocket cannot fill this Mix (coins too young, too small, frozen, or timelocked), so the other group is used on its own. The groups are not combined."
                .to_string(),
        )
    } else if totals.iter().skip(1).any(|t| *t > 0) {
        Some(
            "Only one coin group in this pocket is used for this Mix; the other group stays separate and is not combined."
                .to_string(),
        )
    } else {
        None
    };
    Some(MixGroupChoice {
        group_index: chosen,
        eligible_sats: totals[chosen],
        coin_ids: eligible[chosen].iter().map(|c| c.utxo.clone()).collect(),
        disclosure,
    })
}

/// verify, at Start, that the daemon's current UTXO set still
/// matches the previewed selection exactly: every selected id present with
/// matching pocket/value, unfrozen, non-bond, at least 5 confirmations.
/// For daemon-selected sweeps/fixed amounts, the eligible total in the
/// pocket must still cover the previewed amount + fees + reserve.
pub fn verify_daemon_utxos_for_mix(
    daemon_coins: &[CoinRef],
    selection: &MixSelection,
    network: bitcoin::Network,
) -> Result<()> {
    let source = selection.source_mixdepth()?;
    let policy = PinnedTakerPolicy::for_network(network);
    let real: Vec<&CoinRef> = selection.coins.iter().filter(|c| !c.utxo.is_empty()).collect();
    if real.is_empty() {
        let available = mix_available_sats(daemon_coins, source);
        if available == 0 {
            return Err(Error::Mix(
                "the daemon reports no eligible coins (unfrozen, non-bond, at least 5 confirmations) in this pocket; Sync and preview again".into(),
            ));
        }
        return require_mix_amount_fits(
            selection.amount_sats,
            selection.counterparties,
            selection.txfee,
            available,
            &policy,
        );
    }
    for coin in &real {
        let Some(daemon) = daemon_coins.iter().find(|c| c.utxo == coin.utxo) else {
            return Err(Error::Mix(
                "a previewed coin is no longer in the daemon wallet; Sync and preview again before starting".into(),
            ));
        };
        if daemon.mixdepth != source.0 || daemon.value_sats != coin.value_sats {
            return Err(Error::Mix(
                "a previewed coin changed pocket or value on the daemon; preview again before starting".into(),
            ));
        }
        if !coin_is_mix_eligible(daemon) {
            return Err(Error::Mix(
                "a previewed coin is now frozen, timelocked, or too young on the daemon; preview again before starting".into(),
            ));
        }
    }
    let total = real.iter().fold(0u64, |a, c| a.saturating_add(c.value_sats));
    require_mix_amount_fits(
        selection.amount_sats,
        selection.counterparties,
        selection.txfee,
        total,
        &policy,
    )
}

/// Classification of a daemon taker-status report ().
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TakerStatusClass {
    Running,
    Idle,
    Complete,
    Failed,
    Cancelled,
    /// Not running, but the status string is not a known terminal state:
    /// outcome unknown until session idle is confirmed.
    UnknownTerminal,
}

pub fn classify_taker_status(running: bool, status: Option<&str>) -> TakerStatusClass {
    if running {
        return TakerStatusClass::Running;
    }
    match status.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
        None | Some("") | Some("idle") | Some("not_running") => TakerStatusClass::Idle,
        Some("complete") | Some("completed") | Some("success") => TakerStatusClass::Complete,
        Some("failed") | Some("error") => TakerStatusClass::Failed,
        Some("cancelled") | Some("canceled") | Some("stopped") => TakerStatusClass::Cancelled,
        Some(_) => TakerStatusClass::UnknownTerminal,
    }
}

/// warning when mixed coins would land in the deposit pocket or a
/// pocket at/below the source, merging with unmixed coins.
pub fn destination_pocket_warning(source_mixdepth: u32, destination_mixdepth: u32) -> Option<String> {
    if destination_mixdepth == 0 {
        Some(
            "Warning: mixed coins will land in Pocket 0, the deposit pocket, where they will sit alongside unmixed and future deposit coins. That can link them together."
                .to_string(),
        )
    } else if destination_mixdepth <= source_mixdepth {
        Some(format!(
            "Warning: mixed coins will land in Pocket {destination_mixdepth}, which is not ahead of the source Pocket {source_mixdepth}; they may merge with less-mixed coins there."
        ))
    } else {
        None
    }
}

/// pocket/maker ranges driven by the wallet and network, never
/// hard-coded in the UI. Signet's explicit 1-maker floor is included.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MixRanges {
    pub pocket_min: u32,
    pub pocket_max: u32,
    pub pocket_count: u32,
    pub default_target_pocket: u32,
    pub makers_min: u32,
    pub makers_max: u32,
    pub makers_default: u32,
}

pub fn mix_ranges(mixdepth_count: u32, network: bitcoin::Network) -> MixRanges {
    let count = mixdepth_count.clamp(1, crate::mixdepth::MAX_MIXDEPTH_COUNT);
    MixRanges {
        pocket_min: 0,
        pocket_max: count - 1,
        pocket_count: count,
        // Auto-Mix default target 4, clamped to the wallet's last pocket.
        default_target_pocket: 4.min(count - 1),
        makers_min: min_counterparties(network),
        makers_max: MAX_COUNTERPARTIES,
        makers_default: DEFAULT_COUNTERPARTIES,
    }
}

/// materiality of a refreshed Mix preview. Any change to amount
/// (including the sweep receive estimate), makers, fees, pocket or coin
/// count is material and requires a fresh explicit confirm; there is no
/// fee-tolerance auto-continue.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MixPreviewFingerprint {
    pub source_mixdepth: u32,
    pub destination_mixdepth: Option<u32>,
    pub amount_sats: u64,
    pub sweep: bool,
    /// Estimated amount the destination receives (sweep estimate / fixed
    /// amount). Never silently 0 for a sweep with an estimate.
    pub receive_estimate_sats: u64,
    pub counterparties: u32,
    pub selected_utxo_count: usize,
    pub worst_case_maker_fee_total_sats: Option<u64>,
    pub miner_fee_reserve_sats: Option<u64>,
}

pub fn mix_preview_fingerprint(preview: &MixPreview) -> MixPreviewFingerprint {
    MixPreviewFingerprint {
        source_mixdepth: preview.source_mixdepth,
        destination_mixdepth: preview.destination_mixdepth,
        amount_sats: preview.amount_sats,
        sweep: preview.sweep,
        receive_estimate_sats: if preview.sweep {
            preview.fees.sweep_estimate_sats.unwrap_or(0)
        } else {
            preview.amount_sats
        },
        counterparties: preview.counterparties,
        selected_utxo_count: preview.selected_utxo_count,
        worst_case_maker_fee_total_sats: preview.fees.worst_case_maker_fee_total_sats,
        miner_fee_reserve_sats: preview.fees.miner_fee_bound_sats,
    }
}

/// True when the refreshed preview differs materially from what the user
/// saw; the caller must show it and require a second explicit confirm.
pub fn mix_preview_materially_changed(
    before: &MixPreviewFingerprint,
    after: &MixPreviewFingerprint,
) -> bool {
    before != after
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jm_client::JmClientConfig;
    use crate::seed::MnemonicLength;
    use bitcoin::Network;
    use serde_json::json;
    use std::time::Duration;
    use tempfile::TempDir;
    use wiremock::matchers::{header_exists, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn test_wallet() -> (tempfile::TempDir, UnlockedWallet) {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("m.wallet");
        let w = UnlockedWallet::create(
            &path,
            "unit-test-password",
            MnemonicLength::Words12,
            Network::Bitcoin,
            5,
        )
        .unwrap();
        (dir, w)
    }

    #[test]
    fn fee_disclosure_is_zero_project_fee_and_bands_scale() {
        let d = mix_fee_disclosure(1_000_000, 4);
        assert_eq!(d.project_fee_sats, 0);
        assert!(!d.is_sweep);
        assert_eq!(d.counterparties, 4);
        let lo = d.illustrative_maker_fee_low_sats.unwrap();
        let hi = d.illustrative_maker_fee_high_sats.unwrap();
        assert!(lo > 0 && hi >= lo);
        assert!(d.summary.contains("not to this wallet"));
        assert!(d.details.iter().any(|x| x.contains("0 operator")));
        let sweep = mix_fee_disclosure(0, 4);
        assert!(sweep.is_sweep);
        assert!(sweep.illustrative_maker_fee_low_sats.is_none());
    }

    #[test]
    fn preview_does_not_allocate_receive_index() {
        let (_dir, wallet) = test_wallet();
        let before = wallet.next_receive_index.clone();
        let selection = MixSelection::sweep_mixdepth(Mixdepth(0), MixDestination::InternalNext);
        let preview = preview_mix_selection(&wallet, &selection, "signet").unwrap();
        assert_eq!(preview.source_mixdepth, 0);
        assert_eq!(preview.destination_mixdepth, Some(1));
        assert!(preview.sweep);
        assert_eq!(preview.fees.project_fee_sats, 0);
        assert_eq!(wallet.next_receive_index, before);
    }


    #[test]
    fn prepare_blocks_cross_mixdepth_coins() {
        let (_dir, mut wallet) = test_wallet();
        let selection = MixSelection {
            coins: vec![
                CoinRef {
                    utxo: "aa:0".into(),
                    mixdepth: 0,
                    value_sats: 10_000,
                    address: "bc1qa".into(),
                    confirmations: 3,
                    frozen: false,
                    locktime: None,
                },
                CoinRef {
                    utxo: "bb:1".into(),
                    mixdepth: 1,
                    value_sats: 10_000,
                    address: "bc1qb".into(),
                    confirmations: 3,
                    frozen: false,
                    locktime: None,
                },
            ],
            amount_sats: 15_000,
            destination: MixDestination::InternalNext,
            counterparties: 4,
            txfee: None,
        };
        let err = prepare_mix(&mut wallet, "wallet.jmdat", &selection).unwrap_err();
        assert!(matches!(err, Error::HygieneBlocked(_)));
    }

    #[test]
    fn prepare_internal_next_allocates_fresh_bc1q() {
        let (_dir, mut wallet) = test_wallet();
        let selection = MixSelection {
            coins: vec![CoinRef {
                utxo: "aa:0".into(),
                mixdepth: 0,
                value_sats: 50_000,
                address: "bc1qa".into(),
                confirmations: 6,
                frozen: false,
                locktime: None,
            }],
            amount_sats: 40_000,
            destination: MixDestination::InternalNext,
            counterparties: 5,
            txfee: Some(5000),
        };
        let prepared = prepare_mix(&mut wallet, "wallet.jmdat", &selection).unwrap();
        assert_eq!(prepared.source_mixdepth, 0);
        assert_eq!(prepared.destination_mixdepth, Some(1));
        assert!(prepared.destination_address.starts_with("bc1q"));
        assert_eq!(prepared.request.mixdepth, 0);
        assert_eq!(prepared.request.counterparties, 5);
        assert_eq!(
            prepared.request.input_utxos.as_ref().unwrap(),
            &vec!["aa:0".to_string()]
        );
        // Destination mixdepth index advanced.
        assert_eq!(wallet.next_receive_index[1], 1);
    }

    #[test]
    fn prepare_blocks_bad_explicit_destinations() {
        let (_dir, mut wallet) = test_wallet();
        let coin = CoinRef {
            utxo: "aa:0".into(),
            mixdepth: 0,
            value_sats: 50_000,
            address: "bc1qa".into(),
            confirmations: 6,
            frozen: false,
            locktime: None,
        };
        let sel = |dest: String| MixSelection {
            coins: vec![coin.clone()],
            amount_sats: 10_000,
            destination: MixDestination::Address(dest),
            counterparties: 4,
            txfee: None,
        };
        // Own address in the same mixdepth is blocked.
        let same = crate::hygiene::peek_receive_address(&wallet, Mixdepth(0)).unwrap();
        assert!(matches!(
            prepare_mix(&mut wallet, "w.jmdat", &sel(same)),
            Err(Error::HygieneBlocked(_))
        ));
        // Own change address is blocked.
        let chg = crate::hygiene::allocate_fresh_change(&mut wallet, Mixdepth(1)).unwrap();
        assert!(prepare_mix(&mut wallet, "w.jmdat", &sel(chg.address)).is_err());
        // Fresh receive in another mixdepth passes, external passes.
        let fresh = crate::hygiene::peek_receive_address(&wallet, Mixdepth(2)).unwrap();
        let p = prepare_mix(&mut wallet, "w.jmdat", &sel(fresh.clone())).unwrap();
        assert_eq!(p.change_mixdepth, 0);
        assert_eq!(p.destination_address, fresh);
        prepare_mix(&mut wallet, "w.jmdat", &sel("bc1qexternalpayee".into())).unwrap();
        // Empty destination is rejected.
        assert!(matches!(
            prepare_mix(&mut wallet, "w.jmdat", &sel("  ".into())),
            Err(Error::Mix(_))
        ));
    }

    #[test]
    fn prepare_rejects_frozen_and_out_of_range_source() {
        let (_dir, mut wallet) = test_wallet();
        let mut c = CoinRef {
            utxo: "aa:0".into(),
            mixdepth: 0,
            value_sats: 1,
            address: "x".into(),
            confirmations: 1,
            frozen: true,
            locktime: None,
        };
        let mk = |c: &CoinRef| MixSelection {
            coins: vec![c.clone()],
            amount_sats: 1,
            destination: MixDestination::InternalNext,
            counterparties: 4,
            txfee: None,
        };
        assert!(matches!(prepare_mix(&mut wallet, "w", &mk(&c)), Err(Error::Mix(_))));
        c.frozen = false;
        c.mixdepth = 9;
        assert!(matches!(
            prepare_mix(&mut wallet, "w", &mk(&c)),
            Err(Error::MixdepthOutOfRange)
        ));
    }

    #[test]
    fn counterparties_are_validated_not_silently_clamped() {
        let (_dir, mut wallet) = test_wallet();
        let coin = CoinRef {
            utxo: "aa:0".into(),
            mixdepth: 0,
            value_sats: 100_000,
            address: "x".into(),
            confirmations: 10,
            frozen: false,
            locktime: None,
        };
        let mk = |asked: u32| MixSelection {
            coins: vec![coin.clone()],
            amount_sats: 10_000,
            destination: MixDestination::Address("bc1qexternalpayee".into()),
            counterparties: asked,
            txfee: None,
        };
        // Mainnet test wallet: refuse below 2 / above 20; never bump 1 -> 2.
        assert!(prepare_mix(&mut wallet, "w", &mk(0)).is_err());
        assert!(prepare_mix(&mut wallet, "w", &mk(1)).is_err());
        assert!(prepare_mix(&mut wallet, "w", &mk(99)).is_err());
        assert_eq!(prepare_mix(&mut wallet, "w", &mk(7)).unwrap().request.counterparties, 7);

        let dir = TempDir::new().unwrap();
        let path = dir.path().join("s.wallet");
        let mut signet = UnlockedWallet::create(
            &path,
            "unit-test-password",
            MnemonicLength::Words12,
            bitcoin::Network::Signet,
            5,
        )
        .unwrap();
        let sel1 = MixSelection {
            coins: vec![CoinRef {
                utxo: "aa:0".into(),
                mixdepth: 0,
                value_sats: 100_000,
                address: "x".into(),
                confirmations: 10,
                frozen: false,
                locktime: None,
            }],
            amount_sats: 10_000,
            destination: MixDestination::Address("tb1qexternalpayee".into()),
            counterparties: 1,
            txfee: None,
        };
        assert_eq!(prepare_mix(&mut signet, "w", &sel1).unwrap().request.counterparties, 1);
    }

    #[test]
    fn select_coins_filters_frozen_and_other_md() {
        let coins = vec![
            CoinRef {
                utxo: "a:0".into(),
                mixdepth: 0,
                value_sats: 1,
                address: "x".into(),
                confirmations: 1,
                frozen: false,
                locktime: None,
            },
            CoinRef {
                utxo: "b:0".into(),
                mixdepth: 0,
                value_sats: 2,
                address: "y".into(),
                confirmations: 1,
                frozen: true,
                locktime: None,
            },
            CoinRef {
                utxo: "c:0".into(),
                mixdepth: 1,
                value_sats: 3,
                address: "z".into(),
                confirmations: 1,
                frozen: false,
                locktime: None,
            },
        ];
        let sel = select_coins_for_mixdepth(&coins, Mixdepth(0));
        assert_eq!(sel.len(), 1);
        assert_eq!(sel[0].utxo, "a:0");
    }

    #[tokio::test]
    async fn mix_flow_against_mock_daemon() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/api/v1/session"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "session": true,
                "maker_running": false,
                "coinjoin_in_process": false,
                "wallet_name": "w.jmdat"
            })))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/api/v1/wallet/w.jmdat/utxos"))
            .and(header_exists("authorization"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "utxos": [{
                    "utxo": "deadbeef:0",
                    "address": "bc1qabc",
                    "path": "m/84'/0'/0'/0/0",
                    "label": "",
                    "value": 100000,
                    "tries": 0,
                    "tries_remaining": 3,
                    "external": true,
                    "mixdepth": 0,
                    "confirmations": 10,
                    "frozen": false
                }]
            })))
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/api/v1/wallet/w.jmdat/taker/coinjoin"))
            .respond_with(ResponseTemplate::new(202).set_body_json(json!({
                "run_id": "run-1"
            })))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/api/v1/wallet/w.jmdat/taker/status"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "running": false,
                "status": "complete",
                "txid": "abc123",
                "error": null,
                "broadcast_method": "self",
                "run_id": "run-1"
            })))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/api/v1/wallet/w.jmdat/display"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "walletname": "w.jmdat",
                "walletinfo": {
                    "wallet_name": "w.jmdat",
                    "total_balance": "0.00100000",
                    "available_balance": "0.00100000",
                    "accounts": [
                        {
                            "account": "0",
                            "account_balance": "0.00000000",
                            "available_balance": "0.00000000"
                        },
                        {
                            "account": "1",
                            "account_balance": "0.00100000",
                            "available_balance": "0.00100000"
                        }
                    ]
                }
            })))
            .mount(&server)
            .await;

        let client = JmClient::new(JmClientConfig {
            base_url: server.uri(),
            accept_invalid_certs: true,
            timeout: Duration::from_secs(5),
        })
        .unwrap();
        let flow = MixFlow::new(client, "test-token");
        let coins = flow.list_coins("w.jmdat").await.unwrap();
        assert_eq!(coins.len(), 1);
        assert_eq!(coins[0].mixdepth, 0);

        let (_dir, mut wallet) = test_wallet();
        let selection = MixSelection {
            coins: coins.clone(),
            amount_sats: 0,
            destination: MixDestination::InternalNext,
            counterparties: 4,
            txfee: None,
        };
        let prepared = prepare_mix(&mut wallet, "w.jmdat", &selection).unwrap();
        let done = flow
            .run_and_refresh(&prepared, 3, Duration::from_millis(1), bitcoin::Network::Signet)
            .await
            .unwrap();
        assert_eq!(done.run_id, "run-1");
        assert_eq!(done.txid.as_deref(), Some("abc123"));
        // Funds shown in mixdepth 1 after mix.
        assert_eq!(done.balance.mixdepths[1].balance_sats, 100_000);
        assert_eq!(done.balance.mixdepths[0].balance_sats, 0);
    }

    #[test]
    fn validate_counterparties_signet_allows_one_explicitly() {
        assert_eq!(validate_counterparties(1, bitcoin::Network::Signet).unwrap(), 1);
        assert_eq!(validate_counterparties(4, bitcoin::Network::Signet).unwrap(), 4);
        assert!(validate_counterparties(0, bitcoin::Network::Signet).is_err());
        assert!(validate_counterparties(21, bitcoin::Network::Signet).is_err());
    }

    #[test]
    fn validate_counterparties_mainnet_refuses_below_two() {
        assert!(validate_counterparties(1, bitcoin::Network::Bitcoin).is_err());
        assert_eq!(validate_counterparties(2, bitcoin::Network::Bitcoin).unwrap(), 2);
        assert_eq!(validate_counterparties(4, bitcoin::Network::Bitcoin).unwrap(), 4);
    }

    #[test]
    fn preview_signet_keeps_explicit_one_maker() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("s.wallet");
        let wallet = UnlockedWallet::create(
            &path,
            "unit-test-password",
            MnemonicLength::Words12,
            bitcoin::Network::Signet,
            5,
        )
        .unwrap();
        let mut selection = MixSelection::sweep_mixdepth(Mixdepth(0), MixDestination::InternalNext);
        selection.counterparties = 1;
        let preview = preview_mix_selection(&wallet, &selection, "signet").unwrap();
        assert_eq!(preview.counterparties, 1);
        assert_eq!(preview.fees.counterparties, 1);
    }

    fn coin(id: &str, value_sats: u64, confirmations: u32) -> CoinRef {
        CoinRef {
            utxo: id.into(),
            mixdepth: 0,
            value_sats,
            address: "bc1qa".into(),
            confirmations,
            frozen: false,
            locktime: None,
        }
    }

    fn selection(coins: Vec<CoinRef>, amount_sats: u64) -> MixSelection {
        MixSelection {
            coins,
            amount_sats,
            destination: MixDestination::InternalNext,
            counterparties: 4,
            txfee: None,
        }
    }

    #[test]
    fn preview_binding_binds_amount_coins_and_makers() {
        let (_dir, wallet) = test_wallet();
        let sel = selection(vec![coin("aa:0", 100_000, 10)], 50_000);
        let preview = preview_mix_selection(&wallet, &sel, "mainnet").unwrap();
        let binding = preview.binding.clone().unwrap();
        assert!(binding.token_is_authentic());
        assert!(verify_mix_preview_binding(&binding, &wallet, &sel, "mainnet").is_ok());
        // A sweep re-fit or any amount drift at Start is refused.
        let mut refit = sel.clone();
        refit.amount_sats = 0;
        assert!(verify_mix_preview_binding(&binding, &wallet, &refit, "mainnet").is_err());
        let mut other_amount = sel.clone();
        other_amount.amount_sats = 60_000;
        assert!(
            verify_mix_preview_binding(&binding, &wallet, &other_amount, "mainnet").is_err()
        );
        let mut other_coins = sel.clone();
        other_coins.coins = vec![coin("bb:0", 100_000, 10)];
        assert!(
            verify_mix_preview_binding(&binding, &wallet, &other_coins, "mainnet").is_err()
        );
        let mut other_makers = sel.clone();
        other_makers.counterparties = 5;
        assert!(
            verify_mix_preview_binding(&binding, &wallet, &other_makers, "mainnet").is_err()
        );
        // Tampering with the binding itself is refused.
        let mut tampered = binding.clone();
        tampered.amount_sats = 1_000;
        assert!(verify_mix_preview_binding(&tampered, &wallet, &sel, "mainnet").is_err());
    }

    #[test]
    fn validation_refuses_duplicates_young_coins_and_uncovered_amounts() {
        let (_dir, mut wallet) = test_wallet();
        let dup = selection(
            vec![coin("aa:0", 100_000, 10), coin("aa:0", 100_000, 10)],
            50_000,
        );
        assert!(prepare_mix(&mut wallet, "w", &dup).is_err());
        assert!(preview_mix_selection(&wallet, &dup, "mainnet").is_err());
        // One old coin does not carry a young one.
        let young = selection(
            vec![coin("aa:0", 100_000, 10), coin("bb:0", 100_000, 2)],
            50_000,
        );
        let err = preview_mix_selection(&wallet, &young, "mainnet").unwrap_err();
        assert!(err.to_string().contains("confirmations"), "{err}");
        // Amount above inputs, and amount leaving no room for worst-case fees.
        let too_big = selection(vec![coin("aa:0", 50_000, 10)], 60_000);
        assert!(preview_mix_selection(&wallet, &too_big, "mainnet").is_err());
        let no_fee_room = selection(vec![coin("aa:0", 50_000, 10)], 49_900);
        assert!(preview_mix_selection(&wallet, &no_fee_room, "mainnet").is_err());
        // Dust amount refused at preview.
        let dust = selection(vec![coin("aa:0", 50_000, 10)], 1);
        assert!(preview_mix_selection(&wallet, &dust, "mainnet").is_err());
    }

    #[test]
    fn fee_disclosure_shows_worst_case_for_small_mixes() {
        let d = mix_fee_disclosure(10_000, 4);
        assert_eq!(d.worst_case_maker_fee_per_maker_sats, Some(500));
        assert_eq!(d.worst_case_maker_fee_total_sats, Some(2_000));
        assert!(d.summary.contains("2000"), "{}", d.summary);
        assert_eq!(
            d.miner_fee_bound_sats,
            Some(mix_miner_fee_reserve_sats(4, None).unwrap())
        );
        assert!(d.details.iter().any(|x| x.contains("reserves")));
        // txfee 1500 is 1.5 sat/vB (sat/kvB), not 1500 sats.
        let pinned = mix_fee_disclosure_with_estimate(10_000, 4, None, Some(1_500));
        assert_eq!(
            pinned.miner_fee_bound_sats,
            Some(mix_miner_fee_reserve_sats(4, Some(1_500)).unwrap())
        );
        // Sweep with an estimate is bounded too.
        let sweep = mix_fee_disclosure_with_estimate(0, 4, Some(100_000), None);
        assert!(sweep.is_sweep);
        assert_eq!(sweep.worst_case_maker_fee_total_sats, Some(2_000));
        assert!(sweep.illustrative_maker_fee_high_sats.is_some());
    }

    #[test]
    fn mix_start_gate_refuses_duplicates_and_never_wedges() {
        let gate = std::sync::Arc::new(MixStartGate::new());
        let guard = gate.try_begin().unwrap();
        assert!(gate.try_begin().is_err());
        drop(guard);
        assert_eq!(gate.phase(), MixGatePhase::Failed);
        let guard = gate.try_begin().unwrap();
        guard.confirm_unknown();
        assert_eq!(gate.phase(), MixGatePhase::Unknown);
        assert!(gate.try_begin().is_err());
        gate.mark_idle();
        let guard = gate.try_begin().unwrap();
        guard.confirm_running("run-1");
        assert_eq!(gate.phase(), MixGatePhase::Running);
        assert_eq!(gate.run_id().as_deref(), Some("run-1"));
        assert!(gate.try_begin().is_err());
    }

    #[test]
    fn reconcile_ambiguous_start_adopts_existing_run() {
        let running = TakerStatus {
            running: true,
            status: Some("running".into()),
            txid: None,
            error: None,
            broadcast_method: None,
            run_id: Some("run-9".into()),
        };
        assert_eq!(
            reconcile_ambiguous_start(Some(&running), None),
            AmbiguousStartOutcome::AdoptRun {
                run_id: "run-9".into()
            }
        );
        let idle_status = TakerStatus {
            running: false,
            status: None,
            txid: None,
            error: None,
            broadcast_method: None,
            run_id: None,
        };
        let idle_session = crate::jm_client::JmSession {
            session: true,
            maker_running: false,
            coinjoin_in_process: false,
            wallet_name: "w".into(),
            rescanning: false,
            block_height: None,
            network: None,
        };
        assert_eq!(
            reconcile_ambiguous_start(Some(&idle_status), Some(&idle_session)),
            AmbiguousStartOutcome::NotRunning
        );
        assert_eq!(
            reconcile_ambiguous_start(None, None),
            AmbiguousStartOutcome::StillUnknown
        );
    }

    #[test]
    fn pinned_policy_config_verification_and_network_names() {
        let mainnet = PinnedTakerPolicy::for_network_name("mainnet");
        let text = format!("[taker]\n{}", mainnet.config_lines().join("\n"));
        assert!(mainnet.verify_config_text(&text).is_ok());
        assert!(mainnet.verify_config_text("").is_err());
        let wrong_section = format!("[policy]\n{}", mainnet.config_lines().join("\n"));
        assert!(mainnet.verify_config_text(&wrong_section).is_err());
        let with_unknown = format!("{text}\nrequire_neutrino_compat = true\n");
        assert!(mainnet.verify_config_text(&with_unknown).is_err());
        let drifted = text.replace("max_cj_fee_abs = 500", "max_cj_fee_abs = 5000");
        assert!(mainnet.verify_config_text(&drifted).is_err());

        let signet = PinnedTakerPolicy::for_network_name("signet");
        assert_eq!(signet.max_cj_fee_abs_sats, 1_000);
        assert_eq!(signet.max_cj_fee_rel, "0.005");
        assert!(!signet.require_quantized_cj_fees);
        assert!(!signet.bondless_require_zero_fee);
        assert!(signet.require_neutrino_compat);
        let signet_text = format!("[taker]\n{}", signet.config_lines().join("\n"));
        assert!(signet.verify_config_text(&signet_text).is_ok());
        assert!(mainnet.verify_config_text(&signet_text).is_err());
        assert!(validate_daemon_network_name("signet").is_ok());
        assert!(validate_daemon_network_name("signet\"\n[tor]\nenabled = false").is_err());
        let dir = std::path::Path::new("/tmp/velum-signet");
        assert!(verify_daemon_network(bitcoin::Network::Signet, "signet", dir, dir).is_ok());
        assert!(
            verify_daemon_network(bitcoin::Network::Bitcoin, "signet", dir, dir).is_err()
        );
        assert!(verify_daemon_network(
            bitcoin::Network::Signet,
            "signet",
            dir,
            std::path::Path::new("/tmp/velum-mainnet")
        )
        .is_err());
    }

    #[test]
    fn below_default_makers_and_repeat_makers_warn() {
        assert!(counterparties_privacy_warning(2, bitcoin::Network::Bitcoin).is_some());
        assert!(counterparties_privacy_warning(4, bitcoin::Network::Bitcoin).is_none());
        assert!(counterparties_privacy_warning(1, bitcoin::Network::Signet).is_none());
        let prev = vec!["a".to_string(), "b".to_string(), "c".to_string(), "d".to_string()];
        let cur = vec!["a".to_string(), "b".to_string(), "x".to_string(), "y".to_string()];
        assert!(maker_overlap_warning(&prev, &cur).is_some());
        let fresh = vec!["x".to_string(), "y".to_string(), "z".to_string(), "w".to_string()];
        assert!(maker_overlap_warning(&prev, &fresh).is_none());
    }

    #[tokio::test]
    async fn start_refuses_when_daemon_already_busy_without_posting() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/api/v1/session"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "session": true,
                "maker_running": true,
                "coinjoin_in_process": false,
                "wallet_name": "w.jmdat"
            })))
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/api/v1/wallet/w.jmdat/taker/coinjoin"))
            .respond_with(ResponseTemplate::new(202).set_body_json(json!({"run_id": "x"})))
            .expect(0)
            .mount(&server)
            .await;
        let client = JmClient::new(JmClientConfig {
            base_url: server.uri(),
            accept_invalid_certs: false,
            timeout: Duration::from_secs(5),
        })
        .unwrap();
        let flow = MixFlow::new(client, "tok");
        let (_dir, mut wallet) = test_wallet();
        let prepared = prepare_mix(
            &mut wallet,
            "w.jmdat",
            &selection(vec![coin("aa:0", 100_000, 10)], 50_000),
        )
        .unwrap();
        assert!(flow.start(&prepared).await.is_err());
    }

    #[tokio::test]
    async fn status_for_run_ignores_other_runs() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/api/v1/wallet/w.jmdat/taker/status"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "running": false,
                "status": "complete",
                "txid": "oldtxid",
                "run_id": "old-run"
            })))
            .mount(&server)
            .await;
        let client = JmClient::new(JmClientConfig {
            base_url: server.uri(),
            accept_invalid_certs: false,
            timeout: Duration::from_secs(5),
        })
        .unwrap();
        let flow = MixFlow::new(client, "tok");
        assert!(flow.status_for_run("w.jmdat", "new-run").await.unwrap().is_none());
        assert!(flow.status_for_run("w.jmdat", "old-run").await.unwrap().is_some());
    }

}

#[cfg(test)]
mod tests_051 {
    use super::*;

    fn c(id: &str, value: u64, conf: u32, locktime: Option<&str>) -> CoinRef {
        CoinRef {
            utxo: id.into(),
            mixdepth: 0,
            value_sats: value,
            address: "bc1qa".into(),
            confirmations: conf,
            frozen: false,
            locktime: locktime.map(str::to_string),
        }
    }

    #[test]
    fn bond_and_young_coins_are_never_eligible() {
        let coins = vec![
            c("bond:0", 100_000, 100, Some("2027-06-01 00:00:00")),
            c("young:0", 100_000, 2, None),
            c("old:0", 1_000, 10, None),
        ];
        assert_eq!(mix_available_sats(&coins, Mixdepth(0)), 1_000);
        // Preview of 100k against that pocket must not pass (probe).
        assert!(require_mix_amount_fits(
            100_000,
            4,
            None,
            mix_available_sats(&coins, Mixdepth(0)),
            &PINNED_TAKER_POLICY
        )
        .is_err());
    }

    #[test]
    fn amount_equal_to_available_blocks_for_fees_and_reserve() {
        // probe: 98k amount, 4 makers, 100k inputs, worst fees 2k,
        // zero left for miner fee before the fix.
        assert!(require_mix_amount_fits(98_000, 4, None, 100_000, &PINNED_TAKER_POLICY).is_err());
        let reserve = mix_miner_fee_reserve_sats(4, None).unwrap();
        assert_eq!(mix_estimated_vsize(4), 661);
        assert_eq!(reserve, 661 * MIX_MINER_FEE_RESERVE_RATE_SAT_VB);
        let fits = 100_000 - 2_000 - reserve;
        assert!(require_mix_amount_fits(fits, 4, None, 100_000, &PINNED_TAKER_POLICY).is_ok());
        assert!(require_mix_amount_fits(fits + 1, 4, None, 100_000, &PINNED_TAKER_POLICY).is_err());
    }

    #[test]
    fn txfee_units_are_validated() {
        assert!(mix_miner_fee_reserve_sats(4, Some(0)).is_err());
        assert!(mix_miner_fee_reserve_sats(4, Some(3)).is_ok()); // block target
        assert_eq!(
            mix_miner_fee_reserve_sats(4, Some(5_000)).unwrap(),
            661 * 5
        ); // 5 sat/vB
        assert!(mix_miner_fee_reserve_sats(4, Some(201_000)).is_err());
    }

    #[test]
    fn group_choice_falls_through_to_group_that_can_fill() {
        // Small young receive group + larger needs-care group ().
        let receive = vec![c("r:0", 600, 1, None)];
        let change = vec![c("ch:0", 500_000, 10, None)];
        let choice = choose_mix_group(
            &[receive, change],
            100_000,
            4,
            None,
            &PINNED_TAKER_POLICY,
        )
        .unwrap();
        assert_eq!(choice.group_index, 1);
        assert!(choice.disclosure.is_some());
    }

    #[test]
    fn daemon_verification_rejects_drift_and_bonds() {
        let sel = MixSelection {
            coins: vec![c("aa:0", 100_000, 10, None)],
            amount_sats: 50_000,
            destination: MixDestination::InternalNext,
            counterparties: 4,
            txfee: None,
        };
        assert!(verify_daemon_utxos_for_mix(&sel.coins, &sel, bitcoin::Network::Bitcoin).is_ok());
        let bonded = vec![c("aa:0", 100_000, 10, Some("2027-06-01 00:00:00"))];
        assert!(verify_daemon_utxos_for_mix(&bonded, &sel, bitcoin::Network::Bitcoin).is_err());
        assert!(verify_daemon_utxos_for_mix(&[], &sel, bitcoin::Network::Bitcoin).is_err());
    }

    #[test]
    fn gate_resets_only_on_confirmed_idle_and_unknown_is_explicit() {
        let gate = MixStartGate::new();
        gate.mark_unknown();
        assert_eq!(gate.reconcile_confirmed_idle(false), MixGatePhase::Unknown);
        assert_eq!(gate.reconcile_confirmed_idle(true), MixGatePhase::Idle);
        assert_eq!(
            classify_taker_status(false, Some("weird_new_state")),
            TakerStatusClass::UnknownTerminal
        );
        gate.note_daemon_status(false, Some("weird_new_state"));
        assert_eq!(gate.phase(), MixGatePhase::Unknown);
    }

    #[test]
    fn ranges_and_destination_warning() {
        let r = mix_ranges(3, bitcoin::Network::Signet);
        assert_eq!((r.pocket_max, r.default_target_pocket, r.makers_min), (2, 2, 1));
        assert_eq!(mix_ranges(5, bitcoin::Network::Bitcoin).makers_min, 2);
        assert!(destination_pocket_warning(4, 0).is_some());
        assert!(destination_pocket_warning(0, 1).is_none());
    }
}

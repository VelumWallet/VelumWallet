//! Address and mixdepth hygiene rules.
//!
//! JoinMarket privacy depends on keeping mixdepths separate:
//!
//! - Spending coins from more than one mixdepth in one transaction is **blocked**.
//! - Change returns to the *internal chain of the source mixdepth* — never to
//!   another mixdepth and never to the external (receive) chain.
//! - Receive addresses are never reused: every allocation advances the BIP-84
//!   index, and funded addresses push the index forward (see [`crate::addresses`]).
//! - A mix may not target an address of this wallet that is in the same
//!   mixdepth, on the change chain, or already handed out.
//!
//! Violations are returned as structured [`HygieneWarning`] values (code,
//! severity, mixdepths, subjects) that the GUI can render directly.

use serde::{Deserialize, Serialize};

use crate::addresses::{
    find_reuse, locate_address_wide, locate_addresses_wide, AddressLocation,
    DEFAULT_GAP_LIMIT,
    DESTINATION_LOCATE_GAP, MAX_WINDOW_INDEX,
};
use crate::derivation::derive_address;
use crate::error::{Error, Result};
use crate::mixdepth::{
    capped_value_sum, CoinRef, Mixdepth, MixdepthBalance, WalletBalanceView, MAX_MONEY_SATS,
    MAX_MIXDEPTH_COUNT,
};
use crate::wallet_file::UnlockedWallet;
use crate::AddressType;

/// Whether a finding stops the action or only advises.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    /// The action must not proceed.
    #[default]
    Block,
    /// The action may proceed; the user should be told.
    Warning,
}

/// Structured reason a hygiene check failed (GUI can show this text).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HygieneWarning {
    pub code: HygieneCode,
    #[serde(default)]
    pub severity: Severity,
    pub message: String,
    pub mixdepths_involved: Vec<u32>,
    /// UTXO ids or addresses the finding refers to (never secrets).
    #[serde(default)]
    pub subjects: Vec<String>,
}

/// Machine-readable hygiene violation codes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HygieneCode {
    /// Attempt to spend / merge coins from more than one mixdepth.
    CrossMixdepthMerge,
    /// Selected coins empty or inconsistent.
    InvalidSelection,
    /// Mixdepth index outside wallet range.
    MixdepthOutOfRange,
    /// Receive address would be reused, or an address holds several coins.
    AddressReuse,
    /// A frozen coin was selected.
    FrozenCoin,
    /// A coin has no confirmations yet.
    UnconfirmedCoin,
    /// A coin's claimed mixdepth disagrees with its derived mixdepth.
    MixdepthMismatch,
    /// Change address is not on the source mixdepth's internal chain.
    ChangeWrongDestination,
    /// Mix destination is an own address that defeats mixdepth separation.
    DestinationNotSeparated,
    /// Many unused addresses in a row: a restore from seed may not find later funds.
    GapLimit,
    /// Easy mode: combining leftover / Needs care coins with cleaner coins.
    LeftoverWithClean,
}

impl HygieneWarning {
    fn new(
        code: HygieneCode,
        severity: Severity,
        message: String,
        mixdepths_involved: Vec<u32>,
        subjects: Vec<String>,
    ) -> Self {
        Self {
            code,
            severity,
            message,
            mixdepths_involved,
            subjects,
        }
    }

    pub fn block(code: HygieneCode, message: impl Into<String>, mixdepths: Vec<u32>) -> Self {
        Self::new(code, Severity::Block, message.into(), mixdepths, vec![])
    }

    pub fn warning(code: HygieneCode, message: impl Into<String>, mixdepths: Vec<u32>) -> Self {
        Self::new(code, Severity::Warning, message.into(), mixdepths, vec![])
    }

    pub fn with_subjects(mut self, subjects: Vec<String>) -> Self {
        self.subjects = subjects;
        self
    }

    pub fn cross_mixdepth(mixdepths: Vec<u32>) -> Self {
        let list = mixdepths
            .iter()
            .map(|m| format!("MD{m}"))
            .collect::<Vec<_>>()
            .join(", ");
        Self::block(
            HygieneCode::CrossMixdepthMerge,
            format!(
                "Blocked: coins from different mixdepths ({list}) must not be spent together. \
                 Keep mixdepths separate until a CoinJoin moves funds deliberately."
            ),
            mixdepths,
        )
    }

    /// Wrap as a structured error (keeps code/severity/subjects for the GUI).
    pub fn into_error(self) -> Error {
        Error::HygieneBlocked(Box::new(self))
    }

    pub fn is_block(&self) -> bool {
        self.severity == Severity::Block
    }
}

fn sorted_mixdepths(coins: &[CoinRef]) -> Vec<u32> {
    let mut v: Vec<u32> = coins.iter().map(|c| c.mixdepth).collect();
    v.sort_unstable();
    v.dedup();
    v
}

/// Require that every coin belongs to the same mixdepth. Empty selection errors.
pub fn require_single_mixdepth(coins: &[CoinRef]) -> Result<Mixdepth> {
    if coins.is_empty() {
        return Err(HygieneWarning::block(
            HygieneCode::InvalidSelection,
            "Blocked: select at least one coin from a single mixdepth.",
            vec![],
        )
        .into_error());
    }
    let mds = sorted_mixdepths(coins);
    if mds.len() > 1 {
        let subjects = coins.iter().map(|c| c.utxo.clone()).collect();
        return Err(HygieneWarning::cross_mixdepth(mds)
            .with_subjects(subjects)
            .into_error());
    }
    Ok(Mixdepth(coins[0].mixdepth))
}

/// Soft check used by the GUI before confirming a spend: returns the structured
/// warning instead of an [`Error`].
pub fn check_selection_hygiene(coins: &[CoinRef]) -> std::result::Result<Mixdepth, HygieneWarning> {
    match require_single_mixdepth(coins) {
        Ok(md) => Ok(md),
        Err(Error::HygieneBlocked(w)) => Err(*w),
        Err(_) => Err(HygieneWarning::block(
            HygieneCode::InvalidSelection,
            "Blocked: invalid coin selection.",
            vec![],
        )),
    }
}

/// Outcome of validating a prospective spend.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SpendCheck {
    /// `false` when any block is present.
    pub allowed: bool,
    /// Source mixdepth when the selection is coherent.
    pub mixdepth: Option<u32>,
    pub total_sats: u64,
    pub blocks: Vec<HygieneWarning>,
    pub warnings: Vec<HygieneWarning>,
}

/// Validate a coin selection. `all_coins` is the wallet's full coin set, used
/// to detect partial spends of a reused address.
pub fn check_spend(selected_in: &[CoinRef], all_coins: &[CoinRef]) -> SpendCheck {
    let mut blocks = Vec::new();
    let mut warnings = Vec::new();
    let mut mixdepth = None;
    // Duplicate outpoints must never double-count capacity (B16).
    let mut seen_ids = std::collections::BTreeSet::new();
    let mut deduped: Vec<CoinRef> = Vec::new();
    let mut duplicate_ids: Vec<String> = Vec::new();
    for c in selected_in {
        if seen_ids.insert(c.utxo.clone()) {
            deduped.push(c.clone());
        } else {
            duplicate_ids.push(c.utxo.clone());
        }
    }
    if !duplicate_ids.is_empty() {
        blocks.push(
            HygieneWarning::block(
                HygieneCode::InvalidSelection,
                "Blocked: the same coin was selected more than once.",
                sorted_mixdepths(&deduped),
            )
            .with_subjects(duplicate_ids),
        );
    }
    let insane: Vec<String> = deduped
        .iter()
        .filter(|c| {
            c.value_sats == 0
                || c.value_sats > MAX_MONEY_SATS
                || c.mixdepth >= MAX_MIXDEPTH_COUNT
        })
        .map(|c| c.utxo.clone())
        .collect();
    if !insane.is_empty() {
        blocks.push(
            HygieneWarning::block(
                HygieneCode::InvalidSelection,
                "Blocked: a selected coin has an invalid value or mixdepth. Sync again.",
                sorted_mixdepths(&deduped),
            )
            .with_subjects(insane),
        );
    }
    let selected: &[CoinRef] = &deduped;

    match require_single_mixdepth(selected) {
        Ok(md) => mixdepth = Some(md.0),
        Err(Error::HygieneBlocked(w)) => blocks.push(*w),
        Err(_) => {}
    }

    let bonds: Vec<String> = selected
        .iter()
        .filter(|c| c.is_fidelity_bond())
        .map(|c| c.utxo.clone())
        .collect();
    if !bonds.is_empty() {
        blocks.push(
            HygieneWarning::block(
                HygieneCode::InvalidSelection,
                "Blocked: fidelity bond coins are timelocked and cannot be spent in Send or Mix. Sweep an expired bond from the Maker tab.",
                sorted_mixdepths(selected),
            )
            .with_subjects(bonds),
        );
    }

    let frozen: Vec<String> = selected
        .iter()
        .filter(|c| c.frozen)
        .map(|c| c.utxo.clone())
        .collect();
    if !frozen.is_empty() {
        blocks.push(
            HygieneWarning::block(
                HygieneCode::FrozenCoin,
                "Blocked: frozen coins cannot be spent. Use Unfreeze on the coin in Coins, then try again.",
                sorted_mixdepths(selected),
            )
            .with_subjects(frozen),
        );
    }

    let unconfirmed: Vec<String> = selected
        .iter()
        .filter(|c| c.confirmations == 0)
        .map(|c| c.utxo.clone())
        .collect();
    if !unconfirmed.is_empty() {
        warnings.push(
            HygieneWarning::warning(
                HygieneCode::UnconfirmedCoin,
                "Warning: some selected coins are unconfirmed.",
                sorted_mixdepths(selected),
            )
            .with_subjects(unconfirmed),
        );
    }

    for finding in find_reuse(all_coins) {
        let picked: Vec<&String> = finding
            .utxos
            .iter()
            .filter(|u| selected.iter().any(|c| &c.utxo == *u))
            .collect();
        if !picked.is_empty() && picked.len() < finding.utxos.len() {
            warnings.push(
                HygieneWarning::warning(
                    HygieneCode::AddressReuse,
                    "Warning: this address holds several coins. Spending only some of them \
                     links the rest to this transaction — select all of them or none.",
                    vec![finding.mixdepth],
                )
                .with_subjects(vec![finding.address.clone()]),
            );
        }
    }

    SpendCheck {
        allowed: blocks.is_empty(),
        mixdepth,
        total_sats: capped_value_sum(selected.iter().map(|c| &c.value_sats)),
        blocks,
        warnings,
    }
}

/// Easy vs Expert spend rails for Send (and dry-run).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SpendUiMode {
    #[default]
    Easy,
    Expert,
}

impl SpendUiMode {
    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "expert" => Self::Expert,
            _ => Self::Easy,
        }
    }
}

/// Whether a classified coin is treated as leftover / Needs care for Easy rails.
///
/// Change-chain coins and coins on a reused address are Needs care. Unconfirmed
/// coins are also treated as caution leftovers when mixed with cleaner coins.
pub fn coin_needs_care(coin: &crate::addresses::ClassifiedCoin, address_reused: bool) -> bool {
    coin.change || address_reused || coin.coin.confirmations == 0
}

/// Apply Easy leftover rails (hard block) or Expert leftover warnings on top of
/// a base [`SpendCheck`]. Cross-mixdepth merges stay blocked in every mode.
pub fn apply_spend_mode_policy(
    check: &mut SpendCheck,
    selected: &[crate::addresses::ClassifiedCoin],
    all_coins: &[crate::addresses::ClassifiedCoin],
    mode: SpendUiMode,
) {
    // B10: in Easy mode an unconfirmed coin or a partial spend of a reused
    // address is a hard block, not a warning a beginner can click past.
    // Expert keeps warning + acknowledgement (requires_privacy_ack).
    if mode == SpendUiMode::Easy {
        let mut kept = Vec::new();
        for w in check.warnings.drain(..) {
            if matches!(w.code, HygieneCode::UnconfirmedCoin | HygieneCode::AddressReuse) {
                let mut b = w;
                b.severity = Severity::Block;
                b.message = b.message.replacen("Warning:", "Blocked (Easy mode):", 1);
                if !b.message.starts_with("Blocked") {
                    b.message = format!("Blocked (Easy mode): {}", b.message);
                }
                check.blocks.push(b);
                check.allowed = false;
            } else {
                kept.push(w);
            }
        }
        check.warnings = kept;
    }
    if selected.len() < 2 {
        return;
    }
    let flat_all: Vec<CoinRef> = all_coins.iter().map(|c| c.coin.clone()).collect();
    let reuse = find_reuse(&flat_all);
    let reused: std::collections::BTreeSet<&str> =
        reuse.iter().map(|r| r.address.as_str()).collect();

    let mut has_care = false;
    let mut has_cleaner = false;
    for c in selected {
        let reused_addr = reused.contains(c.coin.address.as_str());
        if coin_needs_care(c, reused_addr) {
            has_care = true;
        } else {
            has_cleaner = true;
        }
    }
    if !(has_care && has_cleaner) {
        return;
    }
    let mds = sorted_mixdepths(&selected.iter().map(|c| c.coin.clone()).collect::<Vec<_>>());
    let msg = "Needs care leftovers must stay separate from Cleaner coins in the same send. Spend a leftover alone, or Mix again before combining.";
    match mode {
        SpendUiMode::Easy => {
            check.blocks.push(HygieneWarning::block(
                HygieneCode::LeftoverWithClean,
                msg,
                mds,
            ));
            check.allowed = false;
        }
        SpendUiMode::Expert => {
            if !check
                .warnings
                .iter()
                .any(|w| w.code == HygieneCode::LeftoverWithClean)
            {
                check.warnings.push(HygieneWarning::warning(
                    HygieneCode::LeftoverWithClean,
                    format!(
                        "Warning: {msg} Expert mode can continue only after you acknowledge that this weakens privacy."
                    ),
                    mds,
                ));
            }
        }
    }
}

/// Warnings for every address that currently holds more than one coin.
pub fn reuse_warnings(coins: &[CoinRef]) -> Vec<HygieneWarning> {
    find_reuse(coins)
        .into_iter()
        .map(|f| {
            HygieneWarning::warning(
                HygieneCode::AddressReuse,
                format!(
                    "Address reuse: one address in Mixdepth {} holds {} coins. \
                     Reused addresses link your coins together.",
                    f.mixdepth,
                    f.utxos.len()
                ),
                vec![f.mixdepth],
            )
            .with_subjects(vec![f.address])
        })
        .collect()
}

/// Warn where a coin's claimed mixdepth (e.g. from a daemon) disagrees with the
/// mixdepth its address actually derives to in this wallet.
pub fn verify_coin_mixdepths(
    wallet: &UnlockedWallet,
    coins: &[CoinRef],
) -> Result<Vec<HygieneWarning>> {
    let mut out = Vec::new();
    let addrs: Vec<&str> = coins.iter().map(|c| c.address.as_str()).collect();
    let located = locate_addresses_wide(wallet, &addrs, DESTINATION_LOCATE_GAP)?;
    for c in coins {
        if c.mixdepth >= wallet.mixdepth_count || c.value_sats > MAX_MONEY_SATS {
            out.push(
                HygieneWarning::block(
                    HygieneCode::MixdepthMismatch,
                    "Blocked: coin has an out-of-range mixdepth or value.",
                    vec![c.mixdepth],
                )
                .with_subjects(vec![c.utxo.clone()]),
            );
            continue;
        }
        if let Some(loc) = located.get(&c.address) {
            if loc.mixdepth != c.mixdepth {
                out.push(
                    HygieneWarning::block(
                        HygieneCode::MixdepthMismatch,
                        format!(
                            "Blocked: coin is reported in Mixdepth {} but its address belongs to Mixdepth {}.",
                            c.mixdepth, loc.mixdepth
                        ),
                        vec![c.mixdepth, loc.mixdepth],
                    )
                    .with_subjects(vec![c.utxo.clone()]),
                );
            }
        }
    }
    Ok(out)
}

/// Strict B14 check for Send: every coin must locate in this wallet at its
/// claimed mixdepth. Unknown-address coins block (unlike the report helper).
pub fn verify_coins_belong_to_wallet(
    wallet: &UnlockedWallet,
    coins: &[CoinRef],
) -> Result<Vec<HygieneWarning>> {
    let mut out = verify_coin_mixdepths(wallet, coins)?;
    let addrs: Vec<&str> = coins.iter().map(|c| c.address.as_str()).collect();
    let located = locate_addresses_wide(wallet, &addrs, DESTINATION_LOCATE_GAP)?;
    for c in coins {
        if !located.contains_key(&c.address) {
            out.push(
                HygieneWarning::block(
                    HygieneCode::MixdepthMismatch,
                    "Blocked: a selected coin's address is not in this wallet. Sync again.",
                    vec![c.mixdepth],
                )
                .with_subjects(vec![c.utxo.clone()]),
            );
        }
    }
    Ok(out)
}

fn ensure_len(v: &mut Vec<u32>, n: u32) {
    while v.len() < n as usize {
        v.push(0);
    }
}

fn check_range(wallet: &UnlockedWallet, mixdepth: Mixdepth) -> Result<usize> {
    let idx = mixdepth.0 as usize;
    if idx >= wallet.mixdepth_count as usize {
        return Err(Error::MixdepthOutOfRange);
    }
    Ok(idx)
}

fn derive_checked(
    wallet: &UnlockedWallet,
    mixdepth: Mixdepth,
    change: bool,
    index: u32,
) -> Result<String> {
    let addr = derive_address(
        &wallet.seed(),
        wallet.network,
        AddressType::NativeSegwit,
        mixdepth,
        change,
        index,
    )?;
    // Prefer bc1q on mainnet; other networks use their native P2WPKH HRP.
    if wallet.network == bitcoin::Network::Bitcoin && !addr.starts_with("bc1q") {
        return Err(Error::Hygiene(
            "Blocked: expected a fresh bc1q native SegWit address.".into(),
        ));
    }
    Ok(addr)
}

/// Allocate a fresh native SegWit (`bc1q…` on mainnet) receive address for a
/// mixdepth and advance the stored index so the address is not reused.
pub fn allocate_fresh_receive(wallet: &mut UnlockedWallet, mixdepth: Mixdepth) -> Result<String> {
    let idx = check_range(wallet, mixdepth)?;
    ensure_len(&mut wallet.next_receive_index, wallet.mixdepth_count);
    let index = wallet.next_receive_index[idx];
    if index >= MAX_WINDOW_INDEX {
        return Err(Error::Hygiene(
            "Blocked: receive index beyond supported scan window.".into(),
        ));
    }
    let addr = derive_checked(wallet, mixdepth, false, index)?;
    wallet.next_receive_index[idx] = index
        .checked_add(1)
        .ok_or_else(|| Error::Hygiene("Blocked: receive index overflow.".into()))?;
    Ok(addr)
}

/// Peek the next receive address without advancing the index.
pub fn peek_receive_address(wallet: &UnlockedWallet, mixdepth: Mixdepth) -> Result<String> {
    let idx = check_range(wallet, mixdepth)?;
    let index = wallet.next_receive_index.get(idx).copied().unwrap_or(0);
    derive_checked(wallet, mixdepth, false, index)
}

/// A change address on a mixdepth's internal chain.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ChangeAddress {
    pub mixdepth: u32,
    pub index: u32,
    pub address: String,
}

/// Allocate the next fresh *change* address for `source`. Change always stays
/// in the source mixdepth, on the internal chain.
pub fn allocate_fresh_change(
    wallet: &mut UnlockedWallet,
    source: Mixdepth,
) -> Result<ChangeAddress> {
    let idx = check_range(wallet, source)?;
    ensure_len(&mut wallet.next_change_index, wallet.mixdepth_count);
    let index = wallet.next_change_index[idx];
    if index >= MAX_WINDOW_INDEX {
        return Err(Error::Hygiene(
            "Blocked: change index beyond supported scan window.".into(),
        ));
    }
    let address = derive_checked(wallet, source, true, index)?;
    wallet.next_change_index[idx] = index
        .checked_add(1)
        .ok_or_else(|| Error::Hygiene("Blocked: change index overflow.".into()))?;
    Ok(ChangeAddress {
        mixdepth: source.0,
        index,
        address,
    })
}

/// Verify a proposed change address belongs to `source`'s internal chain.
pub fn check_change_destination(
    wallet: &UnlockedWallet,
    source: Mixdepth,
    change_address: &str,
) -> Result<()> {
    let loc = locate_address_wide(wallet, change_address, DESTINATION_LOCATE_GAP)?;
    match loc {
        Some(l) if l.change && l.mixdepth == source.0 => Ok(()),
        Some(l) => Err(HygieneWarning::block(
            HygieneCode::ChangeWrongDestination,
            format!(
                "Blocked: change must return to Mixdepth {} (internal chain), \
                 but this address is on Mixdepth {} ({} chain).",
                source.0,
                l.mixdepth,
                if l.change { "change" } else { "receive" }
            ),
            vec![source.0, l.mixdepth],
        )
        .with_subjects(vec![change_address.to_string()])
        .into_error()),
        None => Err(HygieneWarning::block(
            HygieneCode::ChangeWrongDestination,
            format!(
                "Blocked: change must return to this wallet's Mixdepth {} internal chain.",
                source.0
            ),
            vec![source.0],
        )
        .with_subjects(vec![change_address.to_string()])
        .into_error()),
    }
}

/// Validate a mix/send destination. External addresses are allowed. Own
/// addresses are only allowed when they are a *fresh receive* address in a
/// *different* mixdepth.
pub fn check_destination(
    wallet: &UnlockedWallet,
    source: Mixdepth,
    destination: &str,
) -> Result<()> {
    check_destination_location(wallet, source, destination).map(|_| ())
}

/// Like [`check_destination`], returning the own-wallet location when the
/// destination is a fresh receive address in another pocket (for B11
/// allocation / preview disclosure). `None` = external.
pub fn check_destination_location(
    wallet: &UnlockedWallet,
    source: Mixdepth,
    destination: &str,
) -> Result<Option<AddressLocation>> {
    let Some(loc) = locate_address_wide(wallet, destination, DESTINATION_LOCATE_GAP)? else {
        return Ok(None);
    };
    check_own_destination_location(wallet, source, destination, loc)
}

/// Apply the same destination rules, falling back to the open wallet's known
/// coins when an address lies beyond the derivation range checked above.
pub fn check_destination_location_with_coins(
    wallet: &UnlockedWallet,
    source: Mixdepth,
    destination: &str,
    coins: &[crate::addresses::ClassifiedCoin],
) -> Result<Option<AddressLocation>> {
    if let Some(loc) = locate_address_wide(wallet, destination, DESTINATION_LOCATE_GAP)? {
        return check_own_destination_location(wallet, source, destination, loc);
    }
    if let Some(c) = coins.iter().find(|c| {
        c.coin.address == destination
            && c.coin.mixdepth < wallet.mixdepth_count
            && !c.coin.locktime.as_ref().is_some_and(|l| !l.is_empty())
    }) {
        return check_own_destination_location(
            wallet,
            source,
            destination,
            AddressLocation {
                mixdepth: c.coin.mixdepth,
                change: c.change,
                index: c.index,
            },
        );
    }
    Ok(None)
}

/// Narrow exception to the same-pocket block used exclusively by the
/// one-click "Refresh coins" flow (PoDLE commitment reset).
///
/// Requires `destination` to be a fresh receive (non-change) address in the
/// **exact same** privacy pocket `source`. Cross-pocket, change, reused, and
/// external destinations are all rejected.
pub fn check_refresh_destination_location(
    wallet: &UnlockedWallet,
    source: Mixdepth,
    destination: &str,
    coins: &[crate::addresses::ClassifiedCoin],
) -> Result<Option<AddressLocation>> {
    let subjects = vec![destination.to_string()];
    let loc = if let Some(l) = locate_address_wide(wallet, destination, DESTINATION_LOCATE_GAP)? {
        l
    } else if let Some(c) = coins.iter().find(|c| {
        c.coin.address == destination
            && c.coin.mixdepth < wallet.mixdepth_count
            && !c.coin.locktime.as_ref().is_some_and(|l| !l.is_empty())
    }) {
        AddressLocation {
            mixdepth: c.coin.mixdepth,
            change: c.change,
            index: c.index,
        }
    } else {
        return Err(HygieneWarning::block(
            HygieneCode::DestinationNotSeparated,
            "Blocked: Refresh coins can only send to a fresh receive address in the same pocket.",
            vec![source.0],
        )
        .with_subjects(subjects)
        .into_error());
    };
    if loc.change {
        return Err(HygieneWarning::block(
            HygieneCode::DestinationNotSeparated,
            "Blocked: Refresh coins destination cannot be a change address.",
            vec![loc.mixdepth],
        )
        .with_subjects(subjects)
        .into_error());
    }
    if loc.mixdepth != source.0 {
        return Err(HygieneWarning::block(
            HygieneCode::DestinationNotSeparated,
            format!(
                "Blocked: Refresh coins must stay inside Pocket {} (cannot send to Pocket {}).",
                source.0, loc.mixdepth
            ),
            vec![source.0, loc.mixdepth],
        )
        .with_subjects(subjects)
        .into_error());
    }
    let next = wallet
        .next_receive_index
        .get(loc.mixdepth as usize)
        .copied()
        .unwrap_or(0);
    if loc.index < next {
        return Err(HygieneWarning::block(
            HygieneCode::AddressReuse,
            format!(
                "Blocked: Refresh coins destination in Pocket {} was already used.",
                source.0
            ),
            vec![source.0],
        )
        .with_subjects(subjects)
        .into_error());
    }
    Ok(Some(loc))
}

fn check_own_destination_location(
    wallet: &UnlockedWallet,
    source: Mixdepth,
    destination: &str,
    loc: AddressLocation,
) -> Result<Option<AddressLocation>> {
    let subjects = vec![destination.to_string()];
    if loc.change {
        return Err(HygieneWarning::block(
            HygieneCode::DestinationNotSeparated,
            "Blocked: destination is one of this wallet's change addresses.",
            vec![loc.mixdepth],
        )
        .with_subjects(subjects)
        .into_error());
    }
    if loc.mixdepth == source.0 {
        return Err(HygieneWarning::block(
            HygieneCode::DestinationNotSeparated,
            format!(
                "Blocked: destination is in the same privacy pocket (pocket {}). \
                 Sending back into the same pocket defeats separation.",
                source.0
            ),
            vec![source.0],
        )
        .with_subjects(subjects)
        .into_error());
    }
    let next = wallet
        .next_receive_index
        .get(loc.mixdepth as usize)
        .copied()
        .unwrap_or(0);
    if loc.index < next {
        return Err(HygieneWarning::block(
            HygieneCode::AddressReuse,
            "Blocked: destination is a receive address that was already handed out. \
             Use a fresh address.",
            vec![loc.mixdepth],
        )
        .with_subjects(subjects)
        .into_error());
    }
    Ok(Some(loc))
}

/// If `destination` is this wallet's fresh receive address in another
/// pocket, advance that pocket's next index past it so the address is
/// never handed out again (B11). Caller must persist indices. External
/// destinations return `Ok(None)`; blocked own destinations error.
pub fn allocate_destination_if_own(
    wallet: &mut UnlockedWallet,
    source: Mixdepth,
    destination: &str,
) -> Result<Option<AddressLocation>> {
    let Some(loc) = check_destination_location(wallet, source, destination)? else {
        return Ok(None);
    };
    // check_destination guarantees: receive chain, other pocket, index >= next.
    ensure_len(&mut wallet.next_receive_index, wallet.mixdepth_count);
    let slot = &mut wallet.next_receive_index[loc.mixdepth as usize];
    let want = loc
        .index
        .checked_add(1)
        .filter(|w| *w <= MAX_WINDOW_INDEX)
        .ok_or_else(|| Error::Hygiene("Blocked: destination index overflow.".into()))?;
    if want > *slot {
        *slot = want;
    }
    Ok(Some(loc))
}

/// Gap-limit warnings using classified coins (knows receive vs change).
///
/// A restore from seed only looks ahead [`DEFAULT_GAP_LIMIT`] unused addresses
/// per chain. When the wallet's next index sits farther than that past the
/// highest funded index, later funds could be missed on restore.
pub fn gap_limit_warnings_classified(
    wallet: &UnlockedWallet,
    coins: &[crate::addresses::ClassifiedCoin],
) -> Vec<HygieneWarning> {
    let mut out = Vec::new();
    for i in 0..wallet.mixdepth_count {
        let next_recv = wallet.next_receive_index.get(i as usize).copied().unwrap_or(0);
        let next_chg = wallet.next_change_index.get(i as usize).copied().unwrap_or(0);
        let highest_recv = coins
            .iter()
            .filter(|c| c.coin.mixdepth == i && !c.change)
            .map(|c| c.index)
            .max();
        let highest_chg = coins
            .iter()
            .filter(|c| c.coin.mixdepth == i && c.change)
            .map(|c| c.index)
            .max();
        // Unused run = how many addresses after the last funded one have been
        // allocated (or the whole next index if none are funded).
        let unused_recv = match highest_recv {
            Some(h) => next_recv.saturating_sub(h.saturating_add(1)),
            None => next_recv,
        };
        let unused_chg = match highest_chg {
            Some(h) => next_chg.saturating_sub(h.saturating_add(1)),
            None => next_chg,
        };
        if unused_recv > DEFAULT_GAP_LIMIT {
            out.push(HygieneWarning::warning(
                HygieneCode::GapLimit,
                format!(
                    "{unused_recv} unused receive addresses in a row on Mixdepth {i}.                      A restore from your seed phrase looks ahead only {DEFAULT_GAP_LIMIT}                      addresses and could miss funds sent this far out."
                ),
                vec![i],
            ));
        }
        if unused_chg > DEFAULT_GAP_LIMIT {
            out.push(HygieneWarning::warning(
                HygieneCode::GapLimit,
                format!(
                    "{unused_chg} unused change addresses in a row on Mixdepth {i}.                      A restore looks ahead only {DEFAULT_GAP_LIMIT} change addresses."
                ),
                vec![i],
            ));
        }
    }
    out
}


/// Build a GUI-oriented balance view with explicit mixdepth separation metadata.
///
/// Uses the mainnet (bc1q) hygiene wording. Prefer
/// separated_balance_view_for_network when the wallet network is known.
pub fn separated_balance_view(
    balances: &[MixdepthBalance],
    total_sats: u64,
    available_sats: u64,
    sync_status: impl Into<String>,
) -> WalletBalanceView {
    separated_balance_view_for_network(
        balances,
        total_sats,
        available_sats,
        sync_status,
        bitcoin::Network::Bitcoin,
    )
}

/// Like separated_balance_view, with a receive-address hint that matches
/// the active network (bc1q / tb1q / bcrt1q).
pub fn separated_balance_view_for_network(
    balances: &[MixdepthBalance],
    total_sats: u64,
    available_sats: u64,
    sync_status: impl Into<String>,
    network: bitcoin::Network,
) -> WalletBalanceView {
    let mixdepths: Vec<MixdepthBalance> = balances
        .iter()
        .cloned()
        .map(|mut b| {
            b.hygiene_note = Some(format!(
                "Keep Mixdepth {} separate — do not merge with other mixdepths.",
                b.mixdepth
            ));
            b.separated = true;
            b
        })
        .collect();
    let incoming_sats = mixdepths
        .iter()
        .fold(0u64, |acc, b| acc.saturating_add(b.incoming_sats));
    WalletBalanceView {
        total_sats,
        available_sats,
        incoming_sats,
        mixdepths,
        sync_status: sync_status.into(),
        hygiene_policy: hygiene_policy_summary(network),
    }
}

/// Native SegWit bech32 HRP prefix shown in the home hygiene hint.
pub fn native_segwit_hint_prefix(network: bitcoin::Network) -> &'static str {
    match network {
        bitcoin::Network::Bitcoin => "bc1q",
        bitcoin::Network::Testnet | bitcoin::Network::Signet => "tb1q",
        bitcoin::Network::Regtest => "bcrt1q",
        _ => "bc1q",
    }
}

/// Short policy text for the active network (home screen / hygiene panel).
pub fn hygiene_policy_summary(network: bitcoin::Network) -> String {
    let prefix = native_segwit_hint_prefix(network);
    format!(
        "Each mixdepth is a separate privacy boundary. Never spend coins from different \
mixdepths in one transaction. Prefer a fresh {prefix} receive address every time."
    )
}

/// Short policy text the GUI can show near the balance list (Bitcoin mainnet wording).
pub const HYGIENE_POLICY_SUMMARY: &str = "\
Each mixdepth is a separate privacy boundary. Never spend coins from different \
mixdepths in one transaction. Prefer a fresh bc1q receive address every time.";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::addresses::address_window;
    use crate::seed::MnemonicLength;
    use bitcoin::Network;
    use tempfile::TempDir;

    fn coin(utxo: &str, md: u32, addr: &str, sats: u64, conf: u32, frozen: bool) -> CoinRef {
        CoinRef {
            utxo: utxo.into(),
            mixdepth: md,
            value_sats: sats,
            address: addr.into(),
            confirmations: conf,
            frozen,
            locktime: None,
        }
    }

    fn sample_coins(mds: &[u32]) -> Vec<CoinRef> {
        mds.iter()
            .enumerate()
            .map(|(i, md)| coin(&format!("aa:{i}"), *md, &format!("bc1q{md}"), 1000, 6, false))
            .collect()
    }

    fn wallet() -> (TempDir, UnlockedWallet) {
        let dir = TempDir::new().unwrap();
        let w = UnlockedWallet::create(
            &dir.path().join("h.wallet"),
            "unit-test-password",
            MnemonicLength::Words12,
            Network::Bitcoin,
            5,
        )
        .unwrap();
        (dir, w)
    }

    #[test]
    fn blocks_cross_mixdepth_merge() {
        let coins = sample_coins(&[0, 1]);
        match require_single_mixdepth(&coins).unwrap_err() {
            Error::HygieneBlocked(w) => {
                assert_eq!(w.code, HygieneCode::CrossMixdepthMerge);
                assert_eq!(w.severity, Severity::Block);
                assert!(w.message.contains("Blocked"));
                assert_eq!(w.subjects.len(), 2);
            }
            other => panic!("unexpected {other}"),
        }
        let warn = check_selection_hygiene(&coins).unwrap_err();
        assert_eq!(warn.code, HygieneCode::CrossMixdepthMerge);
        assert_eq!(warn.mixdepths_involved, vec![0, 1]);
    }

    #[test]
    fn three_mixdepths_listed_sorted_and_deduped() {
        let coins = sample_coins(&[3, 0, 3, 1]);
        let w = check_selection_hygiene(&coins).unwrap_err();
        assert_eq!(w.mixdepths_involved, vec![0, 1, 3]);
    }

    #[test]
    fn allows_same_mixdepth() {
        let coins = sample_coins(&[2, 2, 2]);
        assert_eq!(require_single_mixdepth(&coins).unwrap().0, 2);
    }

    #[test]
    fn empty_selection_blocked_with_code() {
        let w = check_selection_hygiene(&[]).unwrap_err();
        assert_eq!(w.code, HygieneCode::InvalidSelection);
    }

    #[test]
    fn warning_serializes_for_gui() {
        let w = HygieneWarning::cross_mixdepth(vec![0, 2]).with_subjects(vec!["aa:0".into()]);
        let v = serde_json::to_value(&w).unwrap();
        assert_eq!(v["code"], "cross_mixdepth_merge");
        assert_eq!(v["severity"], "block");
        assert_eq!(v["mixdepths_involved"], serde_json::json!([0, 2]));
        let back: HygieneWarning = serde_json::from_value(v).unwrap();
        assert_eq!(back, w);
    }

    #[test]
    fn check_spend_collects_blocks_and_warnings() {
        let all = vec![
            coin("a:0", 1, "bc1qx", 100, 3, false),
            coin("b:0", 1, "bc1qx", 200, 3, false),
            coin("c:0", 1, "bc1qy", 300, 0, false),
            coin("d:0", 2, "bc1qz", 400, 5, true),
        ];
        // Clean single-mixdepth, all coins from the reused address: no warnings.
        let ok = check_spend(&all[0..2], &all);
        assert!(ok.allowed && ok.blocks.is_empty() && ok.warnings.is_empty());
        assert_eq!(ok.mixdepth, Some(1));
        assert_eq!(ok.total_sats, 300);

        // Partial spend of a reused address warns; unconfirmed warns.
        let partial = check_spend(&[all[0].clone(), all[2].clone()], &all);
        assert!(partial.allowed);
        let codes: Vec<_> = partial.warnings.iter().map(|w| w.code).collect();
        assert!(codes.contains(&HygieneCode::AddressReuse));
        assert!(codes.contains(&HygieneCode::UnconfirmedCoin));
        assert!(partial.warnings.iter().all(|w| w.severity == Severity::Warning));

        // Cross-mixdepth + frozen both block.
        let bad = check_spend(&[all[0].clone(), all[3].clone()], &all);
        assert!(!bad.allowed);
        let codes: Vec<_> = bad.blocks.iter().map(|w| w.code).collect();
        assert!(codes.contains(&HygieneCode::CrossMixdepthMerge));
        assert!(codes.contains(&HygieneCode::FrozenCoin));
        assert_eq!(bad.mixdepth, None);

        // Empty selection blocks.
        assert!(!check_spend(&[], &all).allowed);
    }

    #[test]
    fn easy_mode_blocks_leftover_with_cleaner_merge() {
        use crate::addresses::ClassifiedCoin;
        use crate::mixdepth::CoinRef;
        let cleaner = ClassifiedCoin {
            coin: CoinRef {
                utxo: "aa:0".into(),
                mixdepth: 1,
                value_sats: 50_000,
                address: "tb1qcleaner".into(),
                confirmations: 3,
                frozen: false,
                locktime: None,
            },
            change: false,
            index: 0,
        };
        let leftover = ClassifiedCoin {
            coin: CoinRef {
                utxo: "bb:0".into(),
                mixdepth: 1,
                value_sats: 10_000,
                address: "tb1qchange".into(),
                confirmations: 3,
                frozen: false,
                locktime: None,
            },
            change: true,
            index: 0,
        };
        let all = vec![cleaner.clone(), leftover.clone()];
        let selected = vec![cleaner, leftover];
        let flat: Vec<_> = selected.iter().map(|c| c.coin.clone()).collect();
        let flat_all: Vec<_> = all.iter().map(|c| c.coin.clone()).collect();
        let mut easy = check_spend(&flat, &flat_all);
        apply_spend_mode_policy(&mut easy, &selected, &all, SpendUiMode::Easy);
        assert!(!easy.allowed);
        assert!(easy.blocks.iter().any(|b| b.code == HygieneCode::LeftoverWithClean));

        let mut expert = check_spend(&flat, &flat_all);
        apply_spend_mode_policy(&mut expert, &selected, &all, SpendUiMode::Expert);
        assert!(expert.allowed);
        assert!(expert
            .warnings
            .iter()
            .any(|w| w.code == HygieneCode::LeftoverWithClean));
    }

    #[test]
    fn reuse_warnings_are_structured() {
        let all = vec![
            coin("a:0", 1, "bc1qx", 1, 1, false),
            coin("b:0", 1, "bc1qx", 1, 1, false),
        ];
        let w = reuse_warnings(&all);
        assert_eq!(w.len(), 1);
        assert_eq!(w[0].code, HygieneCode::AddressReuse);
        assert_eq!(w[0].subjects, vec!["bc1qx".to_string()]);
        assert!(reuse_warnings(&all[..1]).is_empty());
    }

    #[test]
    fn fresh_receive_advances_index_and_is_bc1q() {
        let (_d, mut wallet) = wallet();
        let a0 = allocate_fresh_receive(&mut wallet, Mixdepth(0)).unwrap();
        let a1 = allocate_fresh_receive(&mut wallet, Mixdepth(0)).unwrap();
        assert!(a0.starts_with("bc1q") && a1.starts_with("bc1q"));
        assert_ne!(a0, a1);
        assert_eq!(wallet.next_receive_index[0], 2);
        let peek = peek_receive_address(&wallet, Mixdepth(0)).unwrap();
        assert_eq!(wallet.next_receive_index[0], 2, "peek must not advance");
        assert_ne!(peek, a1);
        // Other mixdepths are untouched.
        assert_eq!(wallet.next_receive_index[1], 0);
    }

    #[test]
    fn many_allocations_never_repeat() {
        let (_d, mut wallet) = wallet();
        let mut seen = std::collections::HashSet::new();
        for md in 0..3 {
            for _ in 0..15 {
                assert!(seen.insert(allocate_fresh_receive(&mut wallet, Mixdepth(md)).unwrap()));
            }
            for _ in 0..15 {
                assert!(seen.insert(allocate_fresh_change(&mut wallet, Mixdepth(md)).unwrap().address));
            }
        }
        assert_eq!(seen.len(), 90);
    }

    #[test]
    fn allocation_rejects_out_of_range_mixdepth() {
        let (_d, mut wallet) = wallet();
        assert!(matches!(
            allocate_fresh_receive(&mut wallet, Mixdepth(5)),
            Err(Error::MixdepthOutOfRange)
        ));
        assert!(matches!(
            allocate_fresh_change(&mut wallet, Mixdepth(9)),
            Err(Error::MixdepthOutOfRange)
        ));
        assert!(peek_receive_address(&wallet, Mixdepth(5)).is_err());
    }

    #[test]
    fn change_stays_in_source_mixdepth_internal_chain() {
        let (_d, mut wallet) = wallet();
        let ch = allocate_fresh_change(&mut wallet, Mixdepth(2)).unwrap();
        assert_eq!((ch.mixdepth, ch.index), (2, 0));
        assert_eq!(wallet.next_change_index[2], 1);
        assert_eq!(wallet.next_receive_index[2], 0, "change must not consume receive indices");
        check_change_destination(&wallet, Mixdepth(2), &ch.address).unwrap();
        // Wrong mixdepth.
        match check_change_destination(&wallet, Mixdepth(3), &ch.address).unwrap_err() {
            Error::HygieneBlocked(w) => assert_eq!(w.code, HygieneCode::ChangeWrongDestination),
            e => panic!("unexpected {e}"),
        }
        // Receive chain is not a valid change destination.
        let recv = peek_receive_address(&wallet, Mixdepth(2)).unwrap();
        assert!(check_change_destination(&wallet, Mixdepth(2), &recv).is_err());
        // Foreign address is not valid change.
        assert!(check_change_destination(&wallet, Mixdepth(2), "bc1qforeignaddress").is_err());
    }

    #[test]
    fn destination_rules() {
        let (_d, mut wallet) = wallet();
        let src = Mixdepth(0);
        // External address: fine.
        check_destination(&wallet, src, "bc1qexternaldestination").unwrap();
        // Fresh receive in another mixdepth: fine.
        let fresh = peek_receive_address(&wallet, Mixdepth(1)).unwrap();
        check_destination(&wallet, src, &fresh).unwrap();
        // Same mixdepth: blocked.
        let same = peek_receive_address(&wallet, Mixdepth(0)).unwrap();
        let err = check_destination(&wallet, src, &same).unwrap_err();
        assert!(matches!(err, Error::HygieneBlocked(ref w) if w.code == HygieneCode::DestinationNotSeparated));
        // Change chain: blocked.
        let ch = allocate_fresh_change(&mut wallet, Mixdepth(1)).unwrap();
        assert!(check_destination(&wallet, src, &ch.address).is_err());
        // Already handed-out receive address: blocked as reuse.
        let used = allocate_fresh_receive(&mut wallet, Mixdepth(1)).unwrap();
        let err = check_destination(&wallet, src, &used).unwrap_err();
        assert!(matches!(err, Error::HygieneBlocked(ref w) if w.code == HygieneCode::AddressReuse));
    }

    #[test]
    fn gap_limit_warnings_fire_per_chain() {
        use crate::addresses::ClassifiedCoin;
        let (_d, mut w) = wallet();
        w.next_receive_index[1] = 25;
        w.next_change_index[2] = 30;
        // Funded receive at 0 keeps unused run = 25-1 = 24 > 20.
        let funded = ClassifiedCoin {
            coin: coin("aa:0", 1, "bc1qx", 1000, 6, false),
            change: false,
            index: 0,
        };
        // Fix address to a real one so other tests aren't affected — gap logic
        // only looks at mixdepth/index/change, not the address string.
        let warns = gap_limit_warnings_classified(&w, &[funded]);
        assert!(
            warns.iter().any(|w| w.code == HygieneCode::GapLimit && w.mixdepths_involved == vec![1]),
            "{warns:?}"
        );
        assert!(
            warns.iter().any(|w| w.code == HygieneCode::GapLimit && w.mixdepths_involved == vec![2] && w.message.contains("change")),
            "{warns:?}"
        );
        // Below the limit: no warning.
        w.next_receive_index[0] = 5;
        let none = gap_limit_warnings_classified(&w, &[]);
        assert!(!none.iter().any(|w| w.mixdepths_involved == vec![0]));
    }

    #[test]
    fn change_allocation_is_monotonic_per_mixdepth() {
        let (_d, mut w) = wallet();
        let a = allocate_fresh_change(&mut w, Mixdepth(1)).unwrap();
        let b = allocate_fresh_change(&mut w, Mixdepth(1)).unwrap();
        assert_eq!((a.index, b.index), (0, 1));
        assert_ne!(a.address, b.address);
        assert_eq!(w.next_change_index[0], 0, "other mixdepths untouched");
        assert_eq!(w.next_change_index[1], 2);
        check_change_destination(&w, Mixdepth(1), &a.address).unwrap();
        check_change_destination(&w, Mixdepth(1), &b.address).unwrap();
        // Change for MD1 must not be accepted as change for MD0.
        assert!(check_change_destination(&w, Mixdepth(0), &a.address).is_err());
    }

    #[test]
    fn mixdepth_mismatch_is_detected() {
        let (_d, wallet) = wallet();
        let win = address_window(&wallet, 3).unwrap();
        let e = win.iter().find(|e| e.mixdepth == 2 && !e.change && e.index == 1).unwrap();
        let honest = coin("a:0", 2, &e.address, 5, 1, false);
        let lying = coin("b:0", 0, &e.address, 5, 1, false);
        let foreign = coin("c:0", 4, "bc1qnotinwallet", 5, 1, false);
        assert!(verify_coin_mixdepths(&wallet, &[honest, foreign]).unwrap().is_empty());
        let bad = verify_coin_mixdepths(&wallet, &[lying]).unwrap();
        assert_eq!(bad.len(), 1);
        assert_eq!(bad[0].code, HygieneCode::MixdepthMismatch);
        assert_eq!(bad[0].mixdepths_involved, vec![0, 2]);
    }

    #[test]
    fn b10_easy_blocks_unconfirmed_and_partial_reuse_expert_warns() {
        use crate::addresses::ClassifiedCoin;
        let mk = |utxo: &str, addr: &str, conf: u32| ClassifiedCoin {
            coin: coin(utxo, 0, addr, 10_000, conf, false),
            change: false,
            index: 0,
        };
        let all = vec![mk("a:0", "bc1qx", 0), mk("b:0", "bc1qx", 3)];
        let selected = vec![all[0].clone()];
        let flat: Vec<_> = selected.iter().map(|c| c.coin.clone()).collect();
        let flat_all: Vec<_> = all.iter().map(|c| c.coin.clone()).collect();
        let mut easy = check_spend(&flat, &flat_all);
        apply_spend_mode_policy(&mut easy, &selected, &all, SpendUiMode::Easy);
        assert!(!easy.allowed, "Easy must block unconfirmed/partial-reuse: {easy:?}");
        assert!(easy.blocks.iter().any(|b| b.code == HygieneCode::UnconfirmedCoin));
        let mut expert = check_spend(&flat, &flat_all);
        apply_spend_mode_policy(&mut expert, &selected, &all, SpendUiMode::Expert);
        assert!(expert.allowed && !expert.warnings.is_empty());
    }

    #[test]
    fn b11_own_destination_allocation_advances_pocket() {
        let (_d, mut wallet) = wallet();
        let dest = peek_receive_address(&wallet, Mixdepth(2)).unwrap();
        let loc = allocate_destination_if_own(&mut wallet, Mixdepth(0), &dest)
            .unwrap()
            .unwrap();
        assert_eq!(loc.mixdepth, 2);
        assert_eq!(wallet.next_receive_index[2], 1);
        assert_ne!(peek_receive_address(&wallet, Mixdepth(2)).unwrap(), dest);
        // External destination allocates nothing.
        assert!(allocate_destination_if_own(&mut wallet, Mixdepth(0), "bc1qexternaldestination")
            .unwrap()
            .is_none());
    }

    #[test]
    fn b15_far_own_change_destination_blocked() {
        let (_d, wallet) = wallet();
        let win = address_window(&wallet, 60).unwrap();
        let far = win
            .iter()
            .find(|e| e.mixdepth == 0 && e.change && e.index == 45)
            .unwrap();
        assert!(check_destination(&wallet, Mixdepth(0), &far.address).is_err());
    }

    #[test]
    fn duplicate_selection_blocked_not_double_counted() {
        let c = coin("a:0", 0, "bc1qx", 1_000, 3, false);
        let check = check_spend(&[c.clone(), c], &[]);
        assert!(!check.allowed);
        assert_eq!(check.total_sats, 1_000);
    }

    #[test]
    fn refresh_destination_allows_fresh_same_pocket_and_blocks_others() {
        let dir = tempfile::tempdir().unwrap();
        let w = UnlockedWallet::recover(
            &dir.path().join("w.enc"),
            "Correct-Horse-Test-Pass-99!",
            "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about",
            bitcoin::Network::Signet,
            5,
        )
        .unwrap();
        let same_fresh = crate::derivation::derive_address(
            &w.seed(),
            w.network,
            w.address_type,
            Mixdepth(0),
            false,
            0,
        )
        .unwrap();
        let other_pocket = crate::derivation::derive_address(
            &w.seed(),
            w.network,
            w.address_type,
            Mixdepth(1),
            false,
            0,
        )
        .unwrap();
        let change_addr = crate::derivation::derive_address(
            &w.seed(),
            w.network,
            w.address_type,
            Mixdepth(0),
            true,
            0,
        )
        .unwrap();

        assert!(check_destination_location_with_coins(&w, Mixdepth(0), &same_fresh, &[]).is_err());

        let loc = check_refresh_destination_location(&w, Mixdepth(0), &same_fresh, &[])
            .unwrap()
            .unwrap();
        assert_eq!(loc.mixdepth, 0);
        assert!(!loc.change);

        assert!(check_refresh_destination_location(&w, Mixdepth(0), &other_pocket, &[]).is_err());
        assert!(check_refresh_destination_location(&w, Mixdepth(0), &change_addr, &[]).is_err());
        assert!(check_refresh_destination_location(
            &w,
            Mixdepth(0),
            "tb1qw508d6qejxtdg4y5r3zarvary0c5xw7kxpjzsx",
            &[]
        )
        .is_err());
    }

}

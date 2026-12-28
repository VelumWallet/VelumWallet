//! Recent wallet activity from local Neutrino transaction history.
//!
//! Never invents rows. Conflicted replaced mempool transactions are excluded.
//! Send amounts use external outputs (payment out); receive amounts use our outputs.

use bitcoin::address::NetworkUnchecked;
use bitcoin::consensus::encode::deserialize_hex;
use bitcoin::{Address, Network, Transaction};
use serde::{Deserialize, Serialize};

use crate::mempool_conflict::{
    conflicted_unconfirmed_txids, input_outpoints_from_hex, MAX_HISTORY_RECORDS,
};
use crate::mixdepth::capped_value_sum;
use crate::neutrino_client::NeutrinoTxRecord;

/// One activity row for the dashboard / Activity screen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActivityItem {
    pub txid: String,
    /// `receive`, `send`, `mix`, or `unknown`. `mix` is a CoinJoin this wallet took part in.
    pub direction: String,
    pub amount_sats: u64,
    pub confirmed: bool,
    pub height: u64,
    /// Confirmations at the Neutrino tip the row was built against:
    /// `tip_height - height + 1` for a confirmed row, `0` while unconfirmed
    /// or when no trustworthy tip was available. Never estimated.
    #[serde(default)]
    pub confirmations: u32,
    pub status: String,
    pub addresses: Vec<String>,
    /// Mixdepths of this wallet's addresses seen in the transaction, if known.
    #[serde(default)]
    pub mixdepths: Vec<u32>,
    /// Network fee paid in sats, when known (e.g. locally broadcast sends).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fee_sats: Option<u64>,
    /// Unix timestamp in seconds: local broadcast, local Neutrino block header,
    /// or persisted first observation of a live transaction. Never guessed for old history.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timestamp: Option<u64>,
    /// Optional human-readable label (e.g. "Internal transfer (Pocket 1 → Pocket 0)").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

/// Locally broadcast transaction recorded immediately so History shows it as
/// Pending (0 confirmations) before Neutrino sees it mined into a block.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalPendingActivity {
    pub txid: String,
    /// `send`, `self_transfer`, `mix`, or `bond`.
    pub direction: String,
    pub amount_sats: u64,
    pub fee_sats: Option<u64>,
    pub source_mixdepth: Option<u32>,
    pub dest_mixdepth: Option<u32>,
    pub destination: Option<String>,
    pub timestamp: u64,
    pub label: Option<String>,
}

impl LocalPendingActivity {
    pub fn into_activity_item(&self) -> ActivityItem {
        let mut mixdepths = Vec::new();
        if let Some(s) = self.source_mixdepth {
            mixdepths.push(s);
        }
        if let Some(d) = self.dest_mixdepth {
            if !mixdepths.contains(&d) {
                mixdepths.push(d);
            }
        }
        if self.direction == "self_transfer" {
            mixdepths.sort_unstable();
            mixdepths.dedup();
        }
        let addresses = match &self.destination {
            Some(a) if !a.trim().is_empty() => vec![a.clone()],
            _ => Vec::new(),
        };
        ActivityItem {
            txid: self.txid.clone(),
            direction: self.direction.clone(),
            amount_sats: self.amount_sats,
            confirmed: false,
            height: 0,
            confirmations: 0,
            status: "Pending (0 confirmations)".into(),
            addresses,
            mixdepths,
            fee_sats: self.fee_sats,
            timestamp: Some(self.timestamp),
            label: self.label.clone(),
        }
    }
}

/// Merge locally broadcast pending transactions into a Neutrino `ActivityView`.
///
/// - Confirmed Neutrino rows supersede matching pending entries and prune them
///   from `pending` (preserving self-transfer direction/amount/label when
///   Neutrino saw 0 external outputs).
/// - Unconfirmed Neutrino rows are enriched with local metadata without duplication.
/// - Pending entries not yet in Neutrino are prepended (newest first) so they
///   appear immediately in History as Pending (0 confirmations).
pub fn merge_pending_local_activity(
    view: &mut ActivityView,
    pending: &mut Vec<LocalPendingActivity>,
) {
    if pending.is_empty() {
        return;
    }
    let mut still_pending: Vec<LocalPendingActivity> = Vec::with_capacity(pending.len());
    let mut to_prepend: Vec<ActivityItem> = Vec::new();

    for entry in pending.drain(..) {
        if let Some(existing) = view
            .items
            .iter_mut()
            .find(|item| item.txid.eq_ignore_ascii_case(&entry.txid))
        {
            if entry.direction == "self_transfer" && existing.direction != "mix" {
                let detected = existing.direction == "self_transfer" && existing.amount_sats > 0;
                existing.direction = "self_transfer".into();
                if !detected && entry.amount_sats > 0 {
                    existing.amount_sats = entry.amount_sats;
                }
                for md in [entry.source_mixdepth, entry.dest_mixdepth].into_iter().flatten() {
                    if !existing.mixdepths.contains(&md) {
                        existing.mixdepths.push(md);
                    }
                }
                existing.mixdepths.sort_unstable();
                existing.mixdepths.dedup();
                if let Some(dest) = entry.destination.as_ref().filter(|d| !d.trim().is_empty()) {
                    if !existing.addresses.contains(dest) {
                        existing.addresses.push(dest.clone());
                    }
                }
                if entry.label.is_some()
                    && (existing.label.is_none()
                        || existing.label.as_deref() == Some("Internal transfer"))
                {
                    existing.label = entry.label.clone();
                }
            }
            if existing.label.is_none() {
                existing.label = entry.label.clone();
            }
            if existing.fee_sats.is_none() {
                existing.fee_sats = entry.fee_sats;
            }
            if existing.timestamp.is_none() {
                existing.timestamp = Some(entry.timestamp);
            }
            if !existing.confirmed {
                still_pending.push(entry);
            }
        } else {
            to_prepend.push(entry.into_activity_item());
            still_pending.push(entry);
        }
    }

    // Sort newly prepended pending items newest first.
    to_prepend.sort_by(|a, b| b.timestamp.cmp(&a.timestamp));
    if !to_prepend.is_empty() {
        to_prepend.append(&mut view.items);
        view.items = to_prepend;
    }
    *pending = still_pending;
}

/// Label for a transfer between addresses of the same wallet.
pub fn internal_transfer_label(source: Option<u32>, dest: Option<u32>) -> String {
    match (source, dest) {
        (Some(s), Some(d)) if s != d => format!("Internal transfer (Pocket {s} → Pocket {d})"),
        (Some(s), Some(_)) => format!("Internal transfer (Pocket {s})"),
        _ => "Internal transfer".into(),
    }
}

/// Recognize a locally recorded send whose destination is now known to be
/// one of this wallet's receive addresses.
pub fn classify_pending_self_transfers(
    pending: &mut [LocalPendingActivity],
    window: &[crate::addresses::WindowEntry],
) {
    for entry in pending {
        if entry.direction != "send" {
            continue;
        }
        let Some(dest) = entry.destination.as_deref() else {
            continue;
        };
        if let Some(loc) = crate::addresses::locate_in_window(window, dest) {
            if !loc.change {
                entry.direction = "self_transfer".into();
                entry.dest_mixdepth = Some(loc.mixdepth);
                entry.label = Some(internal_transfer_label(entry.source_mixdepth, Some(loc.mixdepth)));
            }
        }
    }
}

/// Activity list built from local Neutrino history.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActivityView {
    pub items: Vec<ActivityItem>,
    pub notes: Vec<String>,
}

/// Confirmation count for one row against the current Neutrino tip.
///
/// `0` for an unconfirmed row, a row with no block height, or a tip that is
/// missing/stale (below the row height would otherwise invent a count
/// the light client has not actually seen). A row in the tip block itself
/// has exactly 1 confirmation.
pub fn confirmation_count(confirmed: bool, height: u64, tip_height: u64) -> u32 {
    if !confirmed || height == 0 || tip_height < height {
        return 0;
    }
    u32::try_from(tip_height - height + 1).unwrap_or(u32::MAX)
}

/// Fill in [`ActivityItem::confirmations`] for every row from the Neutrino
/// tip height (`NeutrinoStatus::block_height`).
pub fn apply_confirmations(view: &mut ActivityView, tip_height: u64) {
    for item in &mut view.items {
        item.confirmations = confirmation_count(item.confirmed, item.height, tip_height);
    }
}

fn scripts_for_addresses(
    addresses: &[String],
    network: Network,
) -> Vec<bitcoin::ScriptBuf> {
    let mut scripts = Vec::new();
    for a in addresses {
        let Ok(parsed) = a.parse::<Address<NetworkUnchecked>>() else {
            continue;
        };
        let Ok(addr) = parsed.require_network(network) else {
            // Try other common nets if wallet network mismatches address prefix.
            continue;
        };
        scripts.push(addr.script_pubkey());
    }
    if scripts.is_empty() {
        // Address network mismatch — try without forcing wallet network.
        for a in addresses {
            if let Ok(parsed) = a.parse::<Address<NetworkUnchecked>>() {
                let addr = parsed.assume_checked();
                scripts.push(addr.script_pubkey());
            }
        }
    }
    scripts
}

fn our_output_sats(hex: &str, addresses: &[String], network: Network) -> u64 {
    let Ok(tx) = deserialize_hex::<Transaction>(hex.trim()) else {
        return 0;
    };
    let scripts = scripts_for_addresses(addresses, network);
    if scripts.is_empty() {
        return 0;
    }
    capped_value_sum(
        tx.output
            .iter()
            .filter(|o| scripts.iter().any(|s| *s == o.script_pubkey))
            .map(|o| o.value.to_sat())
            .collect::<Vec<_>>()
            .iter(),
    )
}

/// Sum outputs that do **not** pay listed wallet addresses (payment leaving the wallet).
///
/// Used for `send` / outgoing activity so the row shows what left, not change that came back.
fn external_output_sats(hex: &str, addresses: &[String], network: Network) -> u64 {
    let Ok(tx) = deserialize_hex::<Transaction>(hex.trim()) else {
        return 0;
    };
    let scripts = scripts_for_addresses(addresses, network);
    if scripts.is_empty() {
        // Without wallet scripts we cannot tell change from payment — stay honest at 0.
        return 0;
    }
    capped_value_sum(
        tx.output
            .iter()
            .filter(|o| !scripts.iter().any(|s| *s == o.script_pubkey))
            .map(|o| o.value.to_sat())
            .collect::<Vec<_>>()
            .iter(),
    )
}

/// Sum outputs that pay this wallet's own receive-chain (external chain,
/// `change == false`) addresses in the derivation window.
///
/// Used for an internal pocket transfer: every output belongs to this wallet,
/// so the external sum is 0, but the amount moved is what was paid to the
/// destination pocket's receive address. Change-chain outputs are excluded.
fn own_receive_chain_output_sats(
    hex: &str,
    window: &[crate::addresses::WindowEntry],
    network: Network,
) -> u64 {
    let receive_addrs: Vec<String> = window
        .iter()
        .filter(|e| !e.change)
        .map(|e| e.address.clone())
        .collect();
    if receive_addrs.is_empty() {
        return 0;
    }
    our_output_sats(hex, &receive_addrs, network)
}

fn activity_amount_sats(
    direction: &str,
    hex: &str,
    addresses: &[String],
    network: Network,
    window: &[crate::addresses::WindowEntry],
) -> u64 {
    match direction {
        "send" | "outgoing" => {
            let outgoing = external_output_sats(hex, addresses, network);
            if outgoing > 0 {
                outgoing
            } else if !window.is_empty() && our_output_sats(hex, addresses, network) > 0 {
                // Every decoded output pays this wallet: an internal transfer
                // between pockets. Show what reached this wallet's own
                // receive-chain addresses, never the change coming back.
                // If no receive-chain output can be identified, stay at 0.
                own_receive_chain_output_sats(hex, window, network)
            } else {
                // No external outputs decoded (or all outputs look like ours) — do not invent.
                0
            }
        }
        _ => our_output_sats(hex, addresses, network),
    }
}


/// Equal-amount denomination of a CoinJoin, if at least three outputs share one value.
///
/// JoinMarket with the minimum of two makers produces three equal outputs
/// (the taker plus two makers). Two equal outputs are not enough, so an
/// ordinary payment that happens to match another output is not treated as a mix.
fn coinjoin_denomination(tx: &Transaction) -> Option<u64> {
    let mut counts: std::collections::HashMap<u64, usize> = std::collections::HashMap::new();
    for o in &tx.output {
        *counts.entry(o.value.to_sat()).or_insert(0) += 1;
    }
    counts
        .into_iter()
        .filter(|(_, n)| *n >= 3)
        .map(|(v, _)| v)
        .max()
}

/// If this spend is a CoinJoin that paid this wallet one of the equal outputs,
/// return the sats this wallet received at that equal amount.
///
/// Other participants' equal outputs and their change are not this wallet's amount.
fn wallet_coinjoin_received_sats(
    hex: &str,
    addresses: &[String],
    network: Network,
) -> Option<u64> {
    let tx = deserialize_hex::<Transaction>(hex.trim()).ok()?;
    let denom = coinjoin_denomination(&tx)?;
    let scripts = scripts_for_addresses(addresses, network);
    if scripts.is_empty() {
        return None;
    }
    // A real CoinJoin has several inputs; an ordinary multi-output payment
    // that happens to repeat a value must not be labelled a mix.
    if tx.input.len() < 3 {
        return None;
    }
    let ours: u64 = capped_value_sum(
        tx.output
            .iter()
            .filter(|o| {
                o.value.to_sat() == denom && scripts.iter().any(|s| *s == o.script_pubkey)
            })
            .map(|o| o.value.to_sat())
            .collect::<Vec<_>>()
            .iter(),
    );
    if ours == 0 {
        None
    } else {
        Some(ours)
    }
}

/// Label activity rows with the mixdepth of each wallet address they touch.
///
/// Addresses outside the derivation window stay unlabeled (shown as "—").
pub fn label_activity_mixdepths(view: &mut ActivityView, window: &[crate::addresses::WindowEntry]) {
    for item in &mut view.items {
        // Merge with labels the builder derived from decoded inputs/outputs;
        // also drop addresses outside this wallet's window (B18).
        let mut mds = item.mixdepths.clone();
        item.addresses.retain(|a| {
            crate::addresses::locate_in_window(window, a).is_some()
        });
        for addr in &item.addresses {
            if let Some(loc) = crate::addresses::locate_in_window(window, addr) {
                if !mds.contains(&loc.mixdepth) {
                    mds.push(loc.mixdepth);
                }
            }
        }
        mds.sort_unstable();
        mds.dedup();
        item.mixdepths = mds;
    }
}

/// Addresses belonging to the open wallet's derivation window.
fn window_address_set(window: &[crate::addresses::WindowEntry]) -> std::collections::HashSet<String> {
    window.iter().map(|e| e.address.clone()).collect()
}

/// Outpoints (`txid:vout`) created by outputs that pay the wallet's address window.
fn outpoints_paying_window(
    history: &[NeutrinoTxRecord],
    window_addrs: &std::collections::HashSet<String>,
    network: Network,
) -> std::collections::HashSet<String> {
    let addr_list: Vec<String> = window_addrs.iter().cloned().collect();
    let scripts = scripts_for_addresses(&addr_list, network);
    let mut ours = std::collections::HashSet::new();
    if scripts.is_empty() {
        return ours;
    }
    for rec in history {
        let Ok(tx) = deserialize_hex::<Transaction>(rec.hex.trim()) else {
            continue;
        };
        for (vout, out) in tx.output.iter().enumerate() {
            if scripts.iter().any(|s| *s == out.script_pubkey) {
                ours.insert(format!("{}:{}", rec.txid, vout));
            }
        }
    }
    ours
}

/// True when the record's inputs spend an outpoint paid to this wallet.
fn spends_wallet_outpoints(
    rec: &NeutrinoTxRecord,
    our_outpoints: &std::collections::HashSet<String>,
) -> bool {
    if our_outpoints.is_empty() {
        return false;
    }
    input_outpoints_from_hex(&rec.hex)
        .map(|inputs| inputs.iter().any(|o| our_outpoints.contains(o)))
        .unwrap_or(false)
}

/// True when a Neutrino history record touches the open wallet.
///
/// Matches listed watched addresses, decoded outputs paying the window, or
/// inputs that spend outpoints previously paid to the window (or known coins).
/// Pure sends with no change back must still appear via the input match.
pub fn record_touches_wallet(
    rec: &NeutrinoTxRecord,
    window_addrs: &std::collections::HashSet<String>,
    our_outpoints: &std::collections::HashSet<String>,
    network: Network,
) -> bool {
    if rec.addresses.iter().any(|a| window_addrs.contains(a)) {
        return true;
    }
    let addr_list: Vec<String> = window_addrs.iter().cloned().collect();
    let scripts = scripts_for_addresses(&addr_list, network);
    if let Ok(tx) = deserialize_hex::<Transaction>(rec.hex.trim()) {
        if !scripts.is_empty()
            && tx
                .output
                .iter()
                .any(|o| scripts.iter().any(|s| *s == o.script_pubkey))
        {
            return true;
        }
        if let Some(inputs) = input_outpoints_from_hex(&rec.hex) {
            if inputs.iter().any(|o| our_outpoints.contains(o)) {
                return true;
            }
        }
    }
    false
}

/// Build activity from Neutrino `/v1/transactions`, dropping conflicted mempool txs.
///
/// When `window` is non-empty, only rows that touch the open wallet are kept.
/// `known_outpoints` are current-coin `txid:vout` ids (optional extra input match).
pub fn activity_from_neutrino_history(
    history: &[NeutrinoTxRecord],
    network: Network,
    limit: usize,
) -> ActivityView {
    activity_from_neutrino_history_for_wallet(history, network, limit, &[], &[], &[])
}

/// Like [`activity_from_neutrino_history`], with confirmation counts computed
/// against `tip_height` (the current Neutrino tip; `0` when unknown, which
/// leaves every count at 0 rather than inventing one).
pub fn activity_from_neutrino_history_with_tip(
    history: &[NeutrinoTxRecord],
    network: Network,
    limit: usize,
    tip_height: u64,
) -> ActivityView {
    let mut view = activity_from_neutrino_history(history, network, limit);
    apply_confirmations(&mut view, tip_height);
    view
}

/// Like [`activity_from_neutrino_history_for_wallet`], with confirmation
/// counts computed against `tip_height`.
#[allow(clippy::too_many_arguments)]
pub fn activity_from_neutrino_history_for_wallet_with_tip(
    history: &[NeutrinoTxRecord],
    network: Network,
    limit: usize,
    window: &[crate::addresses::WindowEntry],
    known_outpoints: &[String],
    known_addresses: &[String],
    tip_height: u64,
) -> ActivityView {
    let mut view = activity_from_neutrino_history_for_wallet(
        history,
        network,
        limit,
        window,
        known_outpoints,
        known_addresses,
    );
    apply_confirmations(&mut view, tip_height);
    view
}

/// Like [`activity_from_neutrino_history`], scoped to the open wallet's address window.
pub fn activity_from_neutrino_history_for_wallet(
    history: &[NeutrinoTxRecord],
    network: Network,
    limit: usize,
    window: &[crate::addresses::WindowEntry],
    known_outpoints: &[String],
    known_addresses: &[String],
) -> ActivityView {
    activity_for_wallet_inner(
        history,
        network,
        limit,
        window,
        known_outpoints,
        known_addresses,
        &[],
    )
}

/// Build activity using the open wallet's classified coins as well as its
/// derivation window. Coins retain their pocket and chain even when their
/// address lies outside the default gap window.
pub fn activity_from_neutrino_history_with_coins(
    history: &[NeutrinoTxRecord],
    network: Network,
    limit: usize,
    window: &[crate::addresses::WindowEntry],
    coins: &[crate::addresses::ClassifiedCoin],
    tip_height: u64,
) -> ActivityView {
    let mut extended = window.to_vec();
    let mut seen: std::collections::HashSet<String> =
        window.iter().map(|e| e.address.clone()).collect();
    for c in coins {
        if c.coin.locktime.as_ref().is_some_and(|l| !l.is_empty()) {
            continue;
        }
        let valid = c
            .coin
            .address
            .parse::<Address<NetworkUnchecked>>()
            .ok()
            .and_then(|a| a.require_network(network).ok())
            .is_some();
        if valid && seen.insert(c.coin.address.clone()) {
            extended.push(crate::addresses::WindowEntry {
                mixdepth: c.coin.mixdepth,
                change: c.change,
                index: c.index,
                address: c.coin.address.clone(),
            });
        }
    }
    let known_outpoints: Vec<String> = coins.iter().map(|c| c.coin.utxo.clone()).collect();
    let known_addresses: Vec<String> = coins.iter().map(|c| c.coin.address.clone()).collect();
    let mut view = activity_for_wallet_inner(
        history,
        network,
        limit,
        &extended,
        &known_outpoints,
        &known_addresses,
        coins,
    );
    apply_confirmations(&mut view, tip_height);
    view
}

fn activity_for_wallet_inner(
    history: &[NeutrinoTxRecord],
    network: Network,
    limit: usize,
    window: &[crate::addresses::WindowEntry],
    known_outpoints: &[String],
    known_addresses: &[String],
    coins: &[crate::addresses::ClassifiedCoin],
) -> ActivityView {
    let bad = conflicted_unconfirmed_txids(history);
    let mut notes = Vec::new();
    if !bad.is_empty() {
        notes.push(format!(
            "hidden {} replaced mempool transaction(s) that conflict with confirmed spends",
            bad.len()
        ));
    }

    let filter = !window.is_empty();
    let window_addrs = window_address_set(window);
    let mut our_outpoints = if filter {
        outpoints_paying_window(history, &window_addrs, network)
    } else {
        std::collections::HashSet::new()
    };
    for o in known_outpoints {
        our_outpoints.insert(o.clone());
    }

    // Dedupe by txid (prefer confirmed) and bound work on daemon data.
    let mut deduped: Vec<&NeutrinoTxRecord> = Vec::new();
    {
        let mut pos: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
        for rec in history.iter().take(MAX_HISTORY_RECORDS) {
            match pos.get(rec.txid.as_str()) {
                Some(&i) => {
                    if rec.is_confirmed() && !deduped[i].is_confirmed() {
                        deduped[i] = rec;
                    }
                }
                None => {
                    pos.insert(rec.txid.as_str(), deduped.len());
                    deduped.push(rec);
                }
            }
        }
    }
    // Outpoint -> mixdepth for outputs paying this wallet (input-side labels).
    let mut outpoint_md: std::collections::HashMap<String, u32> =
        std::collections::HashMap::new();
    if filter {
        let addr_md: std::collections::HashMap<&str, u32> =
            window.iter().map(|e| (e.address.as_str(), e.mixdepth)).collect();
        for rec in &deduped {
            if let Ok(tx) = deserialize_hex::<Transaction>(rec.hex.trim()) {
                for (vout, out) in tx.output.iter().enumerate() {
                    if let Ok(addr) = Address::from_script(&out.script_pubkey, network) {
                        if let Some(md) = addr_md.get(addr.to_string().as_str()) {
                            outpoint_md.insert(format!("{}:{}", rec.txid, vout), *md);
                        }
                    }
                }
            }
        }
    }
    for c in coins {
        if !c.coin.locktime.as_ref().is_some_and(|l| !l.is_empty()) {
            outpoint_md
                .entry(c.coin.utxo.clone())
                .or_insert(c.coin.mixdepth);
        }
    }
    let known_addr_set: std::collections::HashSet<&str> =
        known_addresses.iter().map(|a| a.as_str()).collect();
    let mut items = Vec::new();
    for rec in deduped {
        if bad.contains(&rec.txid) {
            continue;
        }
        if filter && !record_touches_wallet(rec, &window_addrs, &our_outpoints, network) {
            continue;
        }
        let mut direction = if rec.direction.trim().is_empty() {
            "unknown".to_string()
        } else {
            rec.direction.trim().to_ascii_lowercase()
        };
        // Neutrino marks a confirmed tx as a spend only when it spends an
        // outpoint that was in its live UTXO set at scan time, and a later
        // rescan overwrites the stored record. A backfilled spend whose inputs
        // were already removed as spent, and which pays change back to the
        // wallet, is therefore stored as "receive". Decide from this wallet's
        // own outpoints instead: a tx that spends one of them is a send.
        // Neutrino's labels are global to its shared watched set, so they are
        // not trusted to decide direction for the open wallet. When this
        // wallet's outpoints cannot be matched, only a plain "spend" (no
        // watched output created, so it cannot be a payment to us) is shown
        // as send.
        let spends_ours = spends_wallet_outpoints(rec, &our_outpoints);
        if spends_ours || direction == "spend" {
            direction = "send".to_string();
        }
        // Prefer wallet window addresses for amount decoding so send/change split is correct.
        let amount_addrs: Vec<String> = {
            let mut mixed = rec.addresses.clone();
            if filter {
                for a in &window_addrs {
                    if !mixed.iter().any(|x| x == a) {
                        mixed.push(a.clone());
                    }
                }
            }
            for a in known_addresses {
                if !mixed.iter().any(|x| x == a) {
                    mixed.push(a.clone());
                }
            }
            mixed
        };
        let mut amount = activity_amount_sats(&direction, &rec.hex, &amount_addrs, network, window);
        // A CoinJoin spends this wallet's coin and pays an equal output back.
        // Treating it as a send sums the other participants' outputs, which is
        // not what this wallet mixed. Label it mix and show our equal output.
        if spends_ours {
            if let Some(mixed) = wallet_coinjoin_received_sats(&rec.hex, &amount_addrs, network) {
                direction = "mix".to_string();
                amount = mixed;
            }
        }
        let confirmed = rec.is_confirmed();
        // B18: never leak another local wallet's addresses from shared
        // Neutrino history into this wallet's activity.
        let shown_addresses: Vec<String> = if filter {
            let mut v: Vec<String> = rec
                .addresses
                .iter()
                .filter(|a| window_addrs.contains(*a) || known_addr_set.contains(a.as_str()))
                .cloned()
                .collect();
            v.sort();
            v.dedup();
            v
        } else {
            rec.addresses.clone()
        };
        // Mixdepth labels from listed addresses, decoded outputs paying the
        // window, and spent wallet outpoints.
        let mut mds: Vec<u32> = Vec::new();
        if filter {
            for a in &shown_addresses {
                if let Some(loc) = crate::addresses::locate_in_window(window, a) {
                    if !mds.contains(&loc.mixdepth) {
                        mds.push(loc.mixdepth);
                    }
                }
            }
            if let Ok(tx) = deserialize_hex::<Transaction>(rec.hex.trim()) {
                for out in &tx.output {
                    if let Ok(addr) = Address::from_script(&out.script_pubkey, network) {
                        if let Some(loc) =
                            crate::addresses::locate_in_window(window, &addr.to_string())
                        {
                            if !mds.contains(&loc.mixdepth) {
                                mds.push(loc.mixdepth);
                            }
                        }
                    }
                }
            }
            if let Some(inputs) = input_outpoints_from_hex(&rec.hex) {
                for o in &inputs {
                    if let Some(md) = outpoint_md.get(o) {
                        if !mds.contains(md) {
                            mds.push(*md);
                        }
                    }
                }
            }
            mds.sort_unstable();
        }
        // Detect internal self-transfers directly from the outputs. The
        // displayed amount of a send is already the received amount when all
        // outputs are ours, so it must not be used as the external-output sum.
        let mut label: Option<String> = None;
        if spends_ours && direction == "send" && filter {
            if let Ok(tx) = deserialize_hex::<Transaction>(rec.hex.trim()) {
                let src_md = input_outpoints_from_hex(&rec.hex)
                    .and_then(|ins| ins.iter().find_map(|o| outpoint_md.get(o).copied()));
                let mut dest_md: Option<u32> = None;
                let mut receive_sum: u64 = 0;
                let mut all_ours = !tx.output.is_empty();
                for out in &tx.output {
                    let value = out.value.to_sat();
                    let addr = Address::from_script(&out.script_pubkey, network)
                        .ok()
                        .map(|a| a.to_string());
                    let loc = addr
                        .as_deref()
                        .and_then(|a| crate::addresses::locate_in_window(window, a));
                    match loc {
                        Some(loc) => {
                            if !loc.change {
                                receive_sum = receive_sum.saturating_add(value);
                                if dest_md.is_none()
                                    || (dest_md == src_md && Some(loc.mixdepth) != src_md)
                                {
                                    dest_md = Some(loc.mixdepth);
                                }
                            }
                        }
                        None => {
                            let known = addr
                                .as_deref()
                                .is_some_and(|a| known_addr_set.contains(a));
                            if !known && value > 0 {
                                all_ours = false;
                            }
                        }
                    }
                }
                if all_ours && receive_sum > 0 {
                    direction = "self_transfer".into();
                    amount = receive_sum;
                    label = Some(internal_transfer_label(src_md, dest_md));
                    for md in [src_md, dest_md].into_iter().flatten() {
                        if !mds.contains(&md) {
                            mds.push(md);
                        }
                    }
                    mds.sort_unstable();
                }
            }
        }
        items.push(ActivityItem {
            txid: rec.txid.clone(),
            direction,
            amount_sats: amount,
            confirmed,
            height: rec.height,
            // Filled by apply_confirmations when the caller supplies a tip.
            confirmations: 0,
            status: if confirmed {
                "Confirmed".into()
            } else {
                "Unconfirmed".into()
            },
            addresses: shown_addresses,
            mixdepths: mds,
            fee_sats: None,
            timestamp: None,
            label,
        });
    }
    // Pending first (never buried/truncated away), then confirmed newest first.
    items.sort_by(|a, b| {
        a.confirmed
            .cmp(&b.confirmed)
            .then_with(|| b.height.cmp(&a.height))
            .then_with(|| b.txid.cmp(&a.txid))
    });
    let limit = limit.min(10_000);
    if limit > 0 && items.len() > limit {
        items.truncate(limit);
    }
    ActivityView { items, notes }
}


/// (c): amount for a queued notification, rechecked at drain time
/// against the *current* hide-amounts setting — never baked in when the
/// notification was queued. `None` means omit the amount entirely.
pub fn notification_amount_at_drain(amount_sats: u64, hide_amounts_now: bool) -> Option<u64> {
    if hide_amounts_now {
        None
    } else {
        Some(amount_sats)
    }
}

/// Privacy-safe notification body built at drain time: no addresses,
/// txids, wallet names, pocket numbers or paths; amount only when
/// amounts are currently visible.
pub fn notification_body_at_drain(
    direction: &str,
    amount_sats: u64,
    hide_amounts_now: bool,
) -> String {
    let label = match direction {
        "receive" => "Payment received",
        "send" => "Payment sent",
        "mix" => "Mix update",
        _ => "Wallet activity",
    };
    match notification_amount_at_drain(amount_sats, hide_amounts_now) {
        Some(amount) => format!("{label}: {amount} sats"),
        None => label.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mempool_conflict::test_tx_hex;
    use crate::neutrino_client::NeutrinoTxRecord;

    fn rec(txid: &str, hex: &str, confirmed: bool, height: u64, addr: &str) -> NeutrinoTxRecord {
        NeutrinoTxRecord {
            txid: txid.into(),
            hex: hex.into(),
            height,
            confirmed,
            addresses: vec![addr.into()],
            direction: "receive".into(),
        }
    }

    #[test]
    fn activity_labels_known_address_mixdepth() {
        let shared = "9de92f1ff148b7d947bb087c299205c48516faa9221638a9b9902785df146a8c";
        let (conf_txid, conf_hex) = test_tx_hex(shared, 0, 10_000);
        let history = vec![rec(
            &conf_txid,
            &conf_hex,
            true,
            334410,
            "tb1qtmkv4scjyypfl0pyxgjcke2u8hl65r64svq6vf",
        )];
        let mut view = activity_from_neutrino_history(&history, Network::Signet, 20);
        let window = vec![crate::addresses::WindowEntry {
            mixdepth: 0,
            change: false,
            index: 4,
            address: "tb1qtmkv4scjyypfl0pyxgjcke2u8hl65r64svq6vf".into(),
        }];
        label_activity_mixdepths(&mut view, &window);
        assert_eq!(view.items.len(), 1);
        assert_eq!(view.items[0].mixdepths, vec![0]);
    }

    #[test]
    fn activity_hides_conflicted_ghosts_keeps_confirmed_receive() {
        let shared = "9de92f1ff148b7d947bb087c299205c48516faa9221638a9b9902785df146a8c";
        let (conf_txid, conf_hex) = test_tx_hex(shared, 0, 754_564);
        let (ghost_txid, ghost_hex) = test_tx_hex(shared, 0, 900_000);
        // Address field is present; amount may be 0 if script does not match empty script_pubkey.
        let history = vec![
            rec(&conf_txid, &conf_hex, true, 334410, "tb1qtest"),
            rec(&ghost_txid, &ghost_hex, false, 0, "tb1qtest"),
        ];
        let view = activity_from_neutrino_history(&history, Network::Signet, 20);
        assert_eq!(view.items.len(), 1);
        assert_eq!(view.items[0].txid, conf_txid);
        assert!(view.items[0].confirmed);
        assert!(view.notes.iter().any(|n| n.contains("hidden")));
    }

    #[test]
    fn activity_send_shows_outgoing_not_change() {
        use bitcoin::{Amount, OutPoint, ScriptBuf, Sequence, TxIn, TxOut, Witness};
        use std::str::FromStr;

        let prev = "9de92f1ff148b7d947bb087c299205c48516faa9221638a9b9902785df146a8c";
        let prev_txid = bitcoin::Txid::from_str(prev).unwrap();
        let change_addr = "tb1qtmkv4scjyypfl0pyxgjcke2u8hl65r64svq6vf";
        let pay_addr = "tb1qw508d6qejxtdg4y5r3zarvary0c5xw7kxpjzsx";
        let change_script = change_addr
            .parse::<Address<NetworkUnchecked>>()
            .unwrap()
            .require_network(Network::Signet)
            .unwrap()
            .script_pubkey();
        let pay_script = pay_addr
            .parse::<Address<NetworkUnchecked>>()
            .unwrap()
            .require_network(Network::Signet)
            .unwrap()
            .script_pubkey();
        let tx = Transaction {
            version: bitcoin::transaction::Version::TWO,
            lock_time: bitcoin::absolute::LockTime::ZERO,
            input: vec![TxIn {
                previous_output: OutPoint {
                    txid: prev_txid,
                    vout: 0,
                },
                script_sig: ScriptBuf::new(),
                sequence: Sequence::MAX,
                witness: Witness::new(),
            }],
            output: vec![
                TxOut {
                    value: Amount::from_sat(12_000),
                    script_pubkey: pay_script,
                },
                TxOut {
                    value: Amount::from_sat(37_000),
                    script_pubkey: change_script,
                },
            ],
        };
        let txid = tx.compute_txid().to_string();
        let hex = bitcoin::consensus::encode::serialize_hex(&tx);
        let history = vec![NeutrinoTxRecord {
            txid: txid.clone(),
            hex,
            height: 334500,
            confirmed: true,
            addresses: vec![change_addr.into()],
            direction: "send".into(),
        }];
        let view = activity_from_neutrino_history(&history, Network::Signet, 20);
        assert_eq!(view.items.len(), 1);
        assert_eq!(view.items[0].direction, "send");
        assert_eq!(
            view.items[0].amount_sats, 12_000,
            "send amount must be the external payment, not the change"
        );
        let mut as_recv = history;
        as_recv[0].direction = "receive".into();
        let recv_view = activity_from_neutrino_history(&as_recv, Network::Signet, 20);
        assert_eq!(recv_view.items[0].amount_sats, 37_000);
    }

    fn win(addr: &str, md: u32) -> crate::addresses::WindowEntry {
        crate::addresses::WindowEntry {
            mixdepth: md,
            change: false,
            index: 0,
            address: addr.into(),
        }
    }

    fn pay_to_addr_hex(addr: &str, value: u64) -> (String, String) {
        use bitcoin::{Amount, OutPoint, ScriptBuf, Sequence, TxIn, TxOut, Witness};
        use std::str::FromStr;
        let prev = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        let prev_txid = bitcoin::Txid::from_str(prev).unwrap();
        let script = addr
            .parse::<Address<NetworkUnchecked>>()
            .unwrap()
            .require_network(Network::Signet)
            .unwrap()
            .script_pubkey();
        let tx = Transaction {
            version: bitcoin::transaction::Version::TWO,
            lock_time: bitcoin::absolute::LockTime::ZERO,
            input: vec![TxIn {
                previous_output: OutPoint {
                    txid: prev_txid,
                    vout: 0,
                },
                script_sig: ScriptBuf::new(),
                sequence: Sequence::MAX,
                witness: Witness::new(),
            }],
            output: vec![TxOut {
                value: Amount::from_sat(value),
                script_pubkey: script,
            }],
        };
        (
            tx.compute_txid().to_string(),
            bitcoin::consensus::encode::serialize_hex(&tx),
        )
    }

    fn send_from_outpoint_hex(
        prev_txid: &str,
        prev_vout: u32,
        pay_addr: &str,
        pay_sats: u64,
        change_addr: Option<&str>,
        change_sats: u64,
    ) -> (String, String) {
        use bitcoin::{Amount, OutPoint, ScriptBuf, Sequence, TxIn, TxOut, Witness};
        use std::str::FromStr;
        let prev = bitcoin::Txid::from_str(prev_txid).unwrap();
        let pay_script = pay_addr
            .parse::<Address<NetworkUnchecked>>()
            .unwrap()
            .require_network(Network::Signet)
            .unwrap()
            .script_pubkey();
        let mut outputs = vec![TxOut {
            value: Amount::from_sat(pay_sats),
            script_pubkey: pay_script,
        }];
        if let Some(c) = change_addr {
            let change_script = c
                .parse::<Address<NetworkUnchecked>>()
                .unwrap()
                .require_network(Network::Signet)
                .unwrap()
                .script_pubkey();
            outputs.push(TxOut {
                value: Amount::from_sat(change_sats),
                script_pubkey: change_script,
            });
        }
        let tx = Transaction {
            version: bitcoin::transaction::Version::TWO,
            lock_time: bitcoin::absolute::LockTime::ZERO,
            input: vec![TxIn {
                previous_output: OutPoint {
                    txid: prev,
                    vout: prev_vout,
                },
                script_sig: ScriptBuf::new(),
                sequence: Sequence::MAX,
                witness: Witness::new(),
            }],
            output: outputs,
        };
        (
            tx.compute_txid().to_string(),
            bitcoin::consensus::encode::serialize_hex(&tx),
        )
    }

    #[test]
    fn activity_two_wallets_new_wallet_empty_old_unchanged() {
        let a = "tb1qtmkv4scjyypfl0pyxgjcke2u8hl65r64svq6vf";
        let b = "tb1qw508d6qejxtdg4y5r3zarvary0c5xw7kxpjzsx";
        let (txid_a, hex_a) = pay_to_addr_hex(a, 50_000);
        let (txid_b, hex_b) = pay_to_addr_hex(b, 60_000);
        let history = vec![
            NeutrinoTxRecord {
                txid: txid_a.clone(),
                hex: hex_a,
                height: 100,
                confirmed: true,
                addresses: vec![a.into()],
                direction: "receive".into(),
            },
            NeutrinoTxRecord {
                txid: txid_b.clone(),
                hex: hex_b,
                height: 101,
                confirmed: true,
                addresses: vec![b.into()],
                direction: "receive".into(),
            },
        ];

        // Unfiltered still shows both (legacy helper).
        let all = activity_from_neutrino_history(&history, Network::Signet, 20);
        assert_eq!(all.items.len(), 2);

        let win_a = vec![win(a, 0)];
        let win_b = vec![win(b, 0)];
        let empty_win = vec![win("tb1qrp33g0q5c5txsp9arysrx4k6zdkfs4nce4xj0gdcccefvpysxf3q0sl5k7", 0)];

        let view_a = activity_from_neutrino_history_for_wallet(
            &history,
            Network::Signet,
            20,
            &win_a,
            &[], &[],
        );
        assert_eq!(view_a.items.len(), 1);
        assert_eq!(view_a.items[0].txid, txid_a);

        let view_b = activity_from_neutrino_history_for_wallet(
            &history,
            Network::Signet,
            20,
            &win_b,
            &[], &[],
        );
        assert_eq!(view_b.items.len(), 1);
        assert_eq!(view_b.items[0].txid, txid_b);

        let view_new = activity_from_neutrino_history_for_wallet(
            &history,
            Network::Signet,
            20,
            &empty_win,
            &[], &[],
        );
        assert!(
            view_new.items.is_empty(),
            "new wallet must not show other wallets' history"
        );
    }

    #[test]
    fn activity_own_send_still_listed_without_change() {
        let ours = "tb1qtmkv4scjyypfl0pyxgjcke2u8hl65r64svq6vf";
        let external = "tb1qw508d6qejxtdg4y5r3zarvary0c5xw7kxpjzsx";
        let (recv_txid, recv_hex) = pay_to_addr_hex(ours, 80_000);
        // Pure send: spend our receive outpoint, pay external only (no change).
        let (send_txid, send_hex) =
            send_from_outpoint_hex(&recv_txid, 0, external, 79_000, None, 0);
        let history = vec![
            NeutrinoTxRecord {
                txid: recv_txid.clone(),
                hex: recv_hex,
                height: 200,
                confirmed: true,
                addresses: vec![ours.into()],
                direction: "receive".into(),
            },
            NeutrinoTxRecord {
                txid: send_txid.clone(),
                hex: send_hex,
                height: 201,
                confirmed: true,
                // Confirmed send with no watched receive can have empty addresses.
                addresses: vec![],
                direction: "send".into(),
            },
        ];
        let window = vec![win(ours, 0)];
        let view = activity_from_neutrino_history_for_wallet(
            &history,
            Network::Signet,
            20,
            &window,
            &[], &[],
        );
        assert_eq!(view.items.len(), 2, "receive and own send must both list");
        assert!(view.items.iter().any(|i| i.txid == send_txid));
        assert!(view.items.iter().any(|i| i.txid == recv_txid));
        let send = view.items.iter().find(|i| i.txid == send_txid).unwrap();
        assert_eq!(send.direction, "send");
        assert_eq!(send.amount_sats, 79_000);
    }

    #[test]
    fn activity_restored_same_seed_window_still_shows_history() {
        // Same addresses in window → same history (restore from seed).
        let ours = "tb1qtmkv4scjyypfl0pyxgjcke2u8hl65r64svq6vf";
        let (txid, hex) = pay_to_addr_hex(ours, 42_000);
        let history = vec![NeutrinoTxRecord {
            txid: txid.clone(),
            hex,
            height: 300,
            confirmed: true,
            addresses: vec![ours.into()],
            direction: "receive".into(),
        }];
        let window_original = vec![win(ours, 1)];
        let window_restored = vec![win(ours, 1)]; // same seed → same address
        let a = activity_from_neutrino_history_for_wallet(
            &history,
            Network::Signet,
            20,
            &window_original,
            &[], &[],
        );
        let b = activity_from_neutrino_history_for_wallet(
            &history,
            Network::Signet,
            20,
            &window_restored,
            &[], &[],
        );
        assert_eq!(a.items.len(), 1);
        assert_eq!(b.items.len(), 1);
        assert_eq!(a.items[0].txid, b.items[0].txid);
    }

    /// Multi-input tx: spends `inputs` (txid, vout), pays `outputs` (addr, sats).
    fn multi_input_tx_hex(
        inputs: &[(&str, u32)],
        outputs: &[(&str, u64)],
    ) -> (String, String) {
        use bitcoin::{Amount, OutPoint, ScriptBuf, Sequence, TxIn, TxOut, Witness};
        use std::str::FromStr;
        let input = inputs
            .iter()
            .map(|(t, v)| TxIn {
                previous_output: OutPoint {
                    txid: bitcoin::Txid::from_str(t).unwrap(),
                    vout: *v,
                },
                script_sig: ScriptBuf::new(),
                sequence: Sequence::MAX,
                witness: Witness::new(),
            })
            .collect();
        let output = outputs
            .iter()
            .map(|(a, v)| TxOut {
                value: Amount::from_sat(*v),
                script_pubkey: a
                    .parse::<Address<NetworkUnchecked>>()
                    .unwrap()
                    .require_network(Network::Signet)
                    .unwrap()
                    .script_pubkey(),
            })
            .collect();
        let tx = Transaction {
            version: bitcoin::transaction::Version::TWO,
            lock_time: bitcoin::absolute::LockTime::ZERO,
            input,
            output,
        };
        (
            tx.compute_txid().to_string(),
            bitcoin::consensus::encode::serialize_hex(&tx),
        )
    }

    /// Observed signet case: four faucet receives, then one wallet spend that
    /// pays 10,000 sats out and 778,663 sats back to a change address. The
    /// forced backfill stored the spend with Neutrino direction "receive".
    #[test]
    fn activity_backfilled_spend_recorded_as_receive_shows_send() {
        let ours = "tb1qtmkv4scjyypfl0pyxgjcke2u8hl65r64svq6vf";
        let change = "tb1qvc73ma58pzu0v65qh24t47ght3tzq84pv4rha3";
        let external = "tb1qw508d6qejxtdg4y5r3zarvary0c5xw7kxpjzsx";
        let funds = [10_000u64, 754_564, 10_001, 14_461];
        let mut history = Vec::new();
        let mut inputs = Vec::new();
        for (i, v) in funds.iter().enumerate() {
            let (txid, hex) = pay_to_addr_hex(ours, *v);
            inputs.push((txid.clone(), 0u32));
            history.push(NeutrinoTxRecord {
                txid,
                hex,
                height: 334_407 + i as u64,
                confirmed: true,
                addresses: vec![ours.into()],
                direction: "receive".into(),
            });
        }
        let input_refs: Vec<(&str, u32)> =
            inputs.iter().map(|(t, v)| (t.as_str(), *v)).collect();
        let (spend_txid, spend_hex) =
            multi_input_tx_hex(&input_refs, &[(external, 10_000), (change, 778_663)]);
        history.push(NeutrinoTxRecord {
            txid: spend_txid.clone(),
            hex: spend_hex,
            height: 334_438,
            confirmed: true,
            addresses: vec![change.into()],
            direction: "receive".into(),
        });
        let mut window = vec![win(ours, 0)];
        window.push(crate::addresses::WindowEntry {
            mixdepth: 0,
            change: true,
            index: 0,
            address: change.into(),
        });
        let view = activity_from_neutrino_history_for_wallet(
            &history,
            Network::Signet,
            20,
            &window,
            &[], &[],
        );
        assert_eq!(view.items.len(), 5);
        let spend = view.items.iter().find(|i| i.txid == spend_txid).unwrap();
        assert_eq!(spend.direction, "send", "wallet spend must show as send");
        assert_eq!(
            spend.amount_sats, 10_000,
            "send amount must be the external payment, not the change"
        );
        for item in view.items.iter().filter(|i| i.txid != spend_txid) {
            assert_eq!(item.direction, "receive", "faucet receives stay receives");
        }

        // A new wallet (different window) still sees none of this history.
        let new_win = vec![win(
            "tb1qrp33g0q5c5txsp9arysrx4k6zdkfs4nce4xj0gdcccefvpysxf3q0sl5k7",
            0,
        )];
        let new_view = activity_from_neutrino_history_for_wallet(
            &history,
            Network::Signet,
            20,
            &new_win,
            &[], &[],
        );
        assert!(new_view.items.is_empty());
    }

    /// Shared Neutrino data: another wallet spends and pays this wallet.
    /// Neutrino labels it "receive,spend", but for this wallet it is a receive.
    #[test]
    fn activity_incoming_payment_from_other_watched_wallet_stays_receive() {
        let ours = "tb1qtmkv4scjyypfl0pyxgjcke2u8hl65r64svq6vf";
        let other = "tb1qw508d6qejxtdg4y5r3zarvary0c5xw7kxpjzsx";
        let (other_fund_txid, other_fund_hex) = pay_to_addr_hex(other, 90_000);
        let (pay_txid, pay_hex) =
            send_from_outpoint_hex(&other_fund_txid, 0, ours, 50_000, Some(other), 39_000);
        let history = vec![
            NeutrinoTxRecord {
                txid: other_fund_txid,
                hex: other_fund_hex,
                height: 300,
                confirmed: true,
                addresses: vec![other.into()],
                direction: "receive".into(),
            },
            NeutrinoTxRecord {
                txid: pay_txid.clone(),
                hex: pay_hex,
                height: 301,
                confirmed: true,
                addresses: vec![ours.into()],
                direction: "receive,spend".into(),
            },
        ];
        let view = activity_from_neutrino_history_for_wallet(
            &history,
            Network::Signet,
            20,
            &[win(ours, 0)],
            &[], &[],
        );
        assert_eq!(view.items.len(), 1);
        assert_eq!(view.items[0].txid, pay_txid);
        assert_ne!(view.items[0].direction, "send", "not a send for this wallet");
        assert_eq!(view.items[0].amount_sats, 50_000);
    }

    /// A pure send recorded by Neutrino as "spend" is displayed as send.
    #[test]
    fn activity_neutrino_spend_label_displays_as_send() {
        let ours = "tb1qtmkv4scjyypfl0pyxgjcke2u8hl65r64svq6vf";
        let external = "tb1qw508d6qejxtdg4y5r3zarvary0c5xw7kxpjzsx";
        let (recv_txid, recv_hex) = pay_to_addr_hex(ours, 80_000);
        let (send_txid, send_hex) =
            send_from_outpoint_hex(&recv_txid, 0, external, 79_000, None, 0);
        let history = vec![
            NeutrinoTxRecord {
                txid: recv_txid.clone(),
                hex: recv_hex,
                height: 200,
                confirmed: true,
                addresses: vec![ours.into()],
                direction: "receive".into(),
            },
            NeutrinoTxRecord {
                txid: send_txid.clone(),
                hex: send_hex,
                height: 201,
                confirmed: true,
                addresses: vec![],
                direction: "spend".into(),
            },
        ];
        let view = activity_from_neutrino_history_for_wallet(
            &history,
            Network::Signet,
            20,
            &[win(ours, 0)],
            &[], &[],
        );
        let send = view.items.iter().find(|i| i.txid == send_txid).unwrap();
        assert_eq!(send.direction, "send");
        assert_eq!(send.amount_sats, 79_000);
    }
    /// Observed signet case: confirmed internal transfer b65f701e… at height
    /// 334792 spent 778,663 sats, paid 10,000 sats to this wallet's pocket 1
    /// receive address, and returned 768,517 sats change to pocket 0. Both
    /// outputs are ours, so the external sum is 0; show the 10,000 paid to
    /// the own receive-chain address.
    #[test]
    fn activity_internal_pocket_transfer_shows_own_receive_chain_amount() {
        let pocket0_recv = "tb1qtmkv4scjyypfl0pyxgjcke2u8hl65r64svq6vf";
        let pocket1_recv = "tb1qhm0xyzn6w7wp5057ftj2wcrgcd5kcq4ts6qld3";
        let pocket0_change = "tb1q5l7ymfzu6f722x3kqt7xjwvfc5jus68xkwkxcm";
        let (fund_txid, fund_hex) = pay_to_addr_hex(pocket0_recv, 778_663);
        let (send_txid, send_hex) = multi_input_tx_hex(
            &[(fund_txid.as_str(), 0)],
            &[(pocket1_recv, 10_000), (pocket0_change, 768_517)],
        );
        let history = vec![
            NeutrinoTxRecord {
                txid: fund_txid.clone(),
                hex: fund_hex,
                height: 334_790,
                confirmed: true,
                addresses: vec![pocket0_recv.into()],
                direction: "receive".into(),
            },
            NeutrinoTxRecord {
                txid: send_txid.clone(),
                hex: send_hex,
                height: 334_792,
                confirmed: true,
                addresses: vec![pocket1_recv.into(), pocket0_change.into()],
                direction: "receive,spend".into(),
            },
        ];
        let window = vec![
            win(pocket0_recv, 0),
            crate::addresses::WindowEntry {
                mixdepth: 1,
                change: false,
                index: 0,
                address: pocket1_recv.into(),
            },
            crate::addresses::WindowEntry {
                mixdepth: 0,
                change: true,
                index: 0,
                address: pocket0_change.into(),
            },
        ];
        let view = activity_from_neutrino_history_for_wallet(
            &history,
            Network::Signet,
            20,
            &window,
            &[], &[],
        );
        let send = view.items.iter().find(|i| i.txid == send_txid).unwrap();
        assert_eq!(send.direction, "self_transfer");
        assert_eq!(
            send.label.as_deref(),
            Some("Internal transfer (Pocket 0 → Pocket 1)")
        );
        assert_eq!(
            send.amount_sats, 10_000,
            "internal pocket transfer must show the amount paid to the own receive address"
        );
        let fund = view.items.iter().find(|i| i.txid == fund_txid).unwrap();
        assert_eq!(fund.direction, "receive");
        assert_eq!(fund.amount_sats, 778_663);

        // Without the window the receive/change chains cannot be told apart:
        // do not invent an amount.
        let unscoped = activity_from_neutrino_history(&history, Network::Signet, 20);
        let send = unscoped.items.iter().find(|i| i.txid == send_txid).unwrap();
        if send.direction == "send" {
            assert_eq!(send.amount_sats, 0);
        }

        // A send whose only wallet output is change (no own receive-chain
        // output, no identifiable external output) stays at 0.
        let (change_only_txid, change_only_hex) = multi_input_tx_hex(
            &[(fund_txid.as_str(), 0)],
            &[(pocket0_change, 778_517)],
        );
        let history2 = vec![
            history[0].clone(),
            NeutrinoTxRecord {
                txid: change_only_txid.clone(),
                hex: change_only_hex,
                height: 334_793,
                confirmed: true,
                addresses: vec![pocket0_change.into()],
                direction: "spend".into(),
            },
        ];
        let view2 = activity_from_neutrino_history_for_wallet(
            &history2,
            Network::Signet,
            20,
            &window,
            &[], &[],
        );
        let co = view2
            .items
            .iter()
            .find(|i| i.txid == change_only_txid)
            .unwrap();
        assert_eq!(co.direction, "send");
        assert_eq!(co.amount_sats, 0, "change coming back is not a send amount");
    }

    /// The earlier external send (47d79b6e…: 10,000 out, 778,663 change) keeps
    /// showing the external payment even though the change is large.
    #[test]
    fn activity_external_send_with_window_still_shows_external_payment() {
        let ours = "tb1qtmkv4scjyypfl0pyxgjcke2u8hl65r64svq6vf";
        let change = "tb1q5l7ymfzu6f722x3kqt7xjwvfc5jus68xkwkxcm";
        let external = "tb1qw508d6qejxtdg4y5r3zarvary0c5xw7kxpjzsx";
        let (fund_txid, fund_hex) = pay_to_addr_hex(ours, 778_663 + 10_000 + 146);
        let (send_txid, send_hex) =
            send_from_outpoint_hex(&fund_txid, 0, external, 10_000, Some(change), 778_663);
        let history = vec![
            NeutrinoTxRecord {
                txid: fund_txid,
                hex: fund_hex,
                height: 334_700,
                confirmed: true,
                addresses: vec![ours.into()],
                direction: "receive".into(),
            },
            NeutrinoTxRecord {
                txid: send_txid.clone(),
                hex: send_hex,
                height: 334_710,
                confirmed: true,
                addresses: vec![change.into()],
                direction: "receive".into(),
            },
        ];
        let window = vec![
            win(ours, 0),
            crate::addresses::WindowEntry {
                mixdepth: 0,
                change: true,
                index: 0,
                address: change.into(),
            },
        ];
        let view = activity_from_neutrino_history_for_wallet(
            &history,
            Network::Signet,
            20,
            &window,
            &[], &[],
        );
        let send = view.items.iter().find(|i| i.txid == send_txid).unwrap();
        assert_eq!(send.direction, "send");
        assert_eq!(send.amount_sats, 10_000);
    }

    /// Signet CoinJoin a10513ff… confirmed at height 334861. It spent this
    /// wallet's 768,517 sat coin and paid 767,798 sats back as one of three
    /// equal outputs. The activity row must say mix and 767,798, not send and
    /// the 2,100,097 sats paid to the other participants.
    #[test]
    fn activity_coinjoin_shows_mix_and_own_equal_output() {
        let spent = "tb1q5l7ymfzu6f722x3kqt7xjwvfc5jus68xkwkxcm";
        let mixed = "tb1qdly73x5tzz08q7znrvpnh485zx4rclvkcjxjjk";
        let pocket1 = "tb1qhm0xyzn6w7wp5057ftj2wcrgcd5kcq4ts6qld3";
        let fund_hex = "020000000001015a942073e877a5ce3df902346a817cddaabf312b98e23b791df3eb6d6e9bd7470000000000fdffffff021027000000000000160014bede620a7a779c1a3e9e4ae4a76068c3696c02ab05ba0b0000000000160014a7fc4da45cd27ca51a3602fc693989c525c868e602473044022066ba332edc780530b048e2864476038b6f7a9f8b16cc5927b5a686c52e4749510220109ce6d7dcd40dff067e1f7040a9efa933501602f70e96056f29d9d6e9aa3aa101210356eb9fbf6bc99890d12b55a969a5aac0f5bc28ba6a53d89ebb9c1897d2836e1ec71b0500";
        let mix_hex = "020000000001058f91ce9b7cec4a9aed36fb5c7c943588876e6d7532b62b50ed533da01e705fb60100000000feffffff05bd02073b69b3a11564988a84dfab1065f10e049fd4c47f3f189be5a90a01d90100000000feffffff2f6e72dc01a7540a3a53a8601145b9b7941605c7dedc7474a0338d88afaab40f0000000000feffffffd12fa139a8e9185e63e8a785689139878007eed2da496ad4c05e7d8d634610340500000000feffffffcf521dc49ee0cf0cc819cb108669ffe7ad90b812a0c1b05f544b5e1502f861cd0500000000feffffff0536b70b0000000000160014b719bfb85f9b860b2262ed804c2c11da3124399f0b1205000000000016001447456e6ef2683acd19650a3595ff81b51349da210a8b030000000000160014f218cb64c871973945b22e97a05e44e34639b08c36b70b00000000001600146fc9e89a8b109e7078531b033bd4f411aa3c7d9636b70b00000000001600142025d38aba1219270ae5b2906d2eb4a69b0b0b7002483045022100cea6775cc372f0e9b1c0f8f17abe6463eb676906a6f70c714409f16cd728212d02201ce3a44ffeb21b02ad126b33cde03e28b631ea20452c15a00199ccbffa5d1f5e012103490c243ada5fcd978e4284b9e5d2ad527d8791d64d6a5571153bab4232a374e802483045022100c3896e39db18f51d876ec55da5005428e23151ab5e69a9c506a2e7f4fec4e0fe02204db054fea238996b332f7b14ce469e69b136745dfdf782faa135926d41e5e11b012102dbce8500dd7a34114c94cbc187c59ce3a41e8b2b502b2661644066509af6643c02483045022100ae0bd6dee75047e21d1492bee6594c8b75a1b7a84d38ee127f91f9ca2c6be20d02201f580adff62208217a26974c3b0fee29787098a2bb8a64edae15e41ce148d7ef0121034d9331278caadfc6dae9c1101435c50f2001a946b68ba00f11bc1e372fa4b19002473044022033684036cb8bd7372122f439ce9761eadc3cb03da1f8c70a3cd272685d92fe5802203a4a06abcad1591c351714fb40b4057926257e0dcc07d6460031300cf6137853012103a5155514a4b372867f45d1d34c153eeae05fd44e16905969996a21ed9900880702483045022100b49db273fd7a1fa675c9eb9dbbfc8d349f924391bcdd4dc2d29064127795e04a02207b1b0ce6370b3b62bfc81f4e89a3cd7f58b9d876770a348714f0d251e479b9ca012102b2fe10c07abc3c0477bc79a9118d6c3f851da05391c751fed980f2808cfa42370c1c0500";
        let send_hex = "020000000001018f91ce9b7cec4a9aed36fb5c7c943588876e6d7532b62b50ed533da01e705fb60000000000fdffffff02881300000000000016001450a1252693ae1e548b12c85d120875919bc860c0e21200000000000016001469c173c012d5528386009b45c35d2cbb1a3120d0024730440220688fd51993a39337a4bfce15c896e62cda284c262dda0c42b7f6fda4919ea18602205e1b0eeef980a0e7117d023b36365c49bd070d545a648f04f5c77851b0289ac3012103b0dcbcff5dc1d6a7832ef59cc2dfb56d9891b76e88f1c8bd7c2dd645020caa810c1c0500";
        let history = vec![
            NeutrinoTxRecord {
                txid: "b65f701ea03d53ed502bb632756d6e878835947c5cfb36ed9a4aec7c9bce918f".into(),
                hex: fund_hex.into(),
                height: 334_792,
                confirmed: true,
                addresses: vec![spent.into(), pocket1.into()],
                direction: "receive".into(),
            },
            NeutrinoTxRecord {
                txid: "a10513ff4e49b8331360ee221bf5b63f72459e435e2a9a77bdd0cddc1bd351ac".into(),
                hex: mix_hex.into(),
                height: 334_861,
                confirmed: true,
                addresses: vec![mixed.into()],
                direction: "receive".into(),
            },
            NeutrinoTxRecord {
                txid: "a6fc7dbc17bf25b64640f84b052d042986bddac2c6815ba6218e899a5f4cc086".into(),
                hex: send_hex.into(),
                height: 334_861,
                confirmed: true,
                addresses: vec![pocket1.into()],
                direction: "spend".into(),
            },
        ];
        let window = vec![
            win(spent, 0),
            win(pocket1, 1),
            crate::addresses::WindowEntry {
                mixdepth: 1,
                change: false,
                index: 1,
                address: mixed.into(),
            },
            win("tb1q2zsj2f5n4c09fzcjepw3yzr4jxduscxqqn5xdh", 0),
            crate::addresses::WindowEntry {
                mixdepth: 1,
                change: true,
                index: 0,
                address: "tb1qd8qh8sqj64fg8psqndzuxhfvhvdrzgxsp3kec6".into(),
            },
        ];
        let view = activity_from_neutrino_history_for_wallet(
            &history,
            Network::Signet,
            20,
            &window,
            &[], &[],
        );
        let mix = view
            .items
            .iter()
            .find(|i| i.txid.starts_with("a10513ff"))
            .expect("coinjoin row");
        assert_eq!(mix.direction, "mix", "CoinJoin must not be labeled send");
        assert_eq!(
            mix.amount_sats, 767_798,
            "CoinJoin amount must be this wallet's equal output, not other participants' outputs"
        );
        let send = view
            .items
            .iter()
            .find(|i| i.txid.starts_with("a6fc7dbc"))
            .expect("send row");
        // This ordinary transaction pays only this wallet's own addresses.
        assert_eq!(send.direction, "self_transfer");
        assert_eq!(send.amount_sats, 5_000);
    }

    /// CoinJoin equal output can sit outside the gap window while the wallet
    /// still knows the coin address (JoinMarket UTXO list). Recognition must
    /// not depend only on the derivation window.
    #[test]
    fn activity_coinjoin_recognizes_equal_output_via_known_address() {
        let spent = "tb1q5l7ymfzu6f722x3kqt7xjwvfc5jus68xkwkxcm";
        let mixed = "tb1qdly73x5tzz08q7znrvpnh485zx4rclvkcjxjjk";
        let fund_hex = "020000000001015a942073e877a5ce3df902346a817cddaabf312b98e23b791df3eb6d6e9bd7470000000000fdffffff021027000000000000160014bede620a7a779c1a3e9e4ae4a76068c3696c02ab05ba0b0000000000160014a7fc4da45cd27ca51a3602fc693989c525c868e602473044022066ba332edc780530b048e2864476038b6f7a9f8b16cc5927b5a686c52e4749510220109ce6d7dcd40dff067e1f7040a9efa933501602f70e96056f29d9d6e9aa3aa101210356eb9fbf6bc99890d12b55a969a5aac0f5bc28ba6a53d89ebb9c1897d2836e1ec71b0500";
        let mix_hex = "020000000001058f91ce9b7cec4a9aed36fb5c7c943588876e6d7532b62b50ed533da01e705fb60100000000feffffff05bd02073b69b3a11564988a84dfab1065f10e049fd4c47f3f189be5a90a01d90100000000feffffff2f6e72dc01a7540a3a53a8601145b9b7941605c7dedc7474a0338d88afaab40f0000000000feffffffd12fa139a8e9185e63e8a785689139878007eed2da496ad4c05e7d8d634610340500000000feffffffcf521dc49ee0cf0cc819cb108669ffe7ad90b812a0c1b05f544b5e1502f861cd0500000000feffffff0536b70b0000000000160014b719bfb85f9b860b2262ed804c2c11da3124399f0b1205000000000016001447456e6ef2683acd19650a3595ff81b51349da210a8b030000000000160014f218cb64c871973945b22e97a05e44e34639b08c36b70b00000000001600146fc9e89a8b109e7078531b033bd4f411aa3c7d9636b70b00000000001600142025d38aba1219270ae5b2906d2eb4a69b0b0b7002483045022100cea6775cc372f0e9b1c0f8f17abe6463eb676906a6f70c714409f16cd728212d02201ce3a44ffeb21b02ad126b33cde03e28b631ea20452c15a00199ccbffa5d1f5e012103490c243ada5fcd978e4284b9e5d2ad527d8791d64d6a5571153bab4232a374e802483045022100c3896e39db18f51d876ec55da5005428e23151ab5e69a9c506a2e7f4fec4e0fe02204db054fea238996b332f7b14ce469e69b136745dfdf782faa135926d41e5e11b012102dbce8500dd7a34114c94cbc187c59ce3a41e8b2b502b2661644066509af6643c02483045022100ae0bd6dee75047e21d1492bee6594c8b75a1b7a84d38ee127f91f9ca2c6be20d02201f580adff62208217a26974c3b0fee29787098a2bb8a64edae15e41ce148d7ef0121034d9331278caadfc6dae9c1101435c50f2001a946b68ba00f11bc1e372fa4b19002473044022033684036cb8bd7372122f439ce9761eadc3cb03da1f8c70a3cd272685d92fe5802203a4a06abcad1591c351714fb40b4057926257e0dcc07d6460031300cf6137853012103a5155514a4b372867f45d1d34c153eeae05fd44e16905969996a21ed9900880702483045022100b49db273fd7a1fa675c9eb9dbbfc8d349f924391bcdd4dc2d29064127795e04a02207b1b0ce6370b3b62bfc81f4e89a3cd7f58b9d876770a348714f0d251e479b9ca012102b2fe10c07abc3c0477bc79a9118d6c3f851da05391c751fed980f2808cfa42370c1c0500";
        let history = vec![
            NeutrinoTxRecord {
                txid: "b65f701ea03d53ed502bb632756d6e878835947c5cfb36ed9a4aec7c9bce918f".into(),
                hex: fund_hex.into(),
                height: 334_792,
                confirmed: true,
                addresses: vec![spent.into()],
                direction: "receive".into(),
            },
            NeutrinoTxRecord {
                txid: "a10513ff4e49b8331360ee221bf5b63f72459e435e2a9a77bdd0cddc1bd351ac".into(),
                hex: mix_hex.into(),
                height: 334_861,
                confirmed: true,
                // Neutrino omitted the equal-output address from the record.
                addresses: vec![],
                direction: "receive".into(),
            },
        ];
        // Window knows the spent coin but not the mixed equal output.
        let window = vec![win(spent, 0)];
        let known_addresses = vec![mixed.to_string()];
        let view = activity_from_neutrino_history_for_wallet(
            &history,
            Network::Signet,
            20,
            &window,
            &[],
            &known_addresses,
        );
        let mix = view
            .items
            .iter()
            .find(|i| i.txid.starts_with("a10513ff"))
            .expect("coinjoin row");
        assert_eq!(mix.direction, "mix");
        assert_eq!(mix.amount_sats, 767_798);
    }

    #[test]
    fn b18_unconfirmed_first_deduped_and_addresses_filtered() {
        let ours = "tb1qtmkv4scjyypfl0pyxgjcke2u8hl65r64svq6vf";
        let other = "tb1qw508d6qejxtdg4y5r3zarvary0c5xw7kxpjzsx";
        let (conf_txid, conf_hex) = pay_to_addr_hex(ours, 10_000);
        let (pend_txid, pend_hex) = send_from_outpoint_hex(
            "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
            0, ours, 20_000, None, 0,
        );
        let mk = |txid: &str, hex: &str, confirmed: bool, height: u64| NeutrinoTxRecord {
            txid: txid.into(),
            hex: hex.into(),
            height,
            confirmed,
            addresses: vec![ours.into(), other.into()],
            direction: "receive".into(),
        };
        let history = vec![
            mk(&conf_txid, &conf_hex, true, 500),
            mk(&pend_txid, &pend_hex, false, 0),
            mk(&pend_txid, &pend_hex, false, 0), // duplicate record
        ];
        let view = activity_from_neutrino_history_for_wallet(
            &history, Network::Signet, 1, &[win(ours, 3)], &[], &[],
        );
        assert_eq!(view.items.len(), 1, "limit keeps the pending row");
        assert_eq!(view.items[0].txid, pend_txid);
        assert_eq!(view.items[0].addresses, vec![ours.to_string()]);
        assert_eq!(view.items[0].mixdepths, vec![3]);
    }

    #[test]
    fn confirmation_count_is_tip_relative_and_never_invented() {
        // Unconfirmed / heightless rows are always 0, whatever the tip says.
        assert_eq!(confirmation_count(false, 0, 900_000), 0);
        assert_eq!(confirmation_count(false, 800_000, 900_000), 0);
        assert_eq!(confirmation_count(true, 0, 900_000), 0);
        // No tip known yet: 0, not a guess.
        assert_eq!(confirmation_count(true, 800_000, 0), 0);
        // Stale tip below the row height: 0 rather than a wrapped count.
        assert_eq!(confirmation_count(true, 800_001, 800_000), 0);
        // In the tip block: 1. Each block after that adds one.
        assert_eq!(confirmation_count(true, 800_000, 800_000), 1);
        assert_eq!(confirmation_count(true, 800_000, 800_002), 3);
        assert_eq!(confirmation_count(true, 1, 900_000), 900_000);
    }

    #[test]
    fn activity_rows_carry_confirmations_from_tip() {
        let addr = "tb1qtmkv4scjyypfl0pyxgjcke2u8hl65r64svq6vf";
        let (txid_a, hex_a) = pay_to_addr_hex(addr, 10_000);
        // Different input outpoint: an unconfirmed spend of the same
        // outpoint as the confirmed row would be hidden as a conflict.
        let (txid_b, hex_b) = multi_input_tx_hex(
            &[("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb", 1)],
            &[(addr, 20_000)],
        );
        let history = vec![
            NeutrinoTxRecord {
                txid: txid_a.clone(),
                hex: hex_a,
                height: 100,
                confirmed: true,
                addresses: vec![addr.into()],
                direction: "receive".into(),
            },
            NeutrinoTxRecord {
                txid: txid_b.clone(),
                hex: hex_b,
                height: 0,
                confirmed: false,
                addresses: vec![addr.into()],
                direction: "receive".into(),
            },
        ];
        let view = activity_from_neutrino_history_with_tip(&history, Network::Signet, 20, 102);
        let a = view.items.iter().find(|i| i.txid == txid_a).unwrap();
        let b = view.items.iter().find(|i| i.txid == txid_b).unwrap();
        assert_eq!(a.confirmations, 3);
        assert_eq!(b.confirmations, 0, "unconfirmed row stays at 0");
        // Without a tip the legacy builder leaves counts at 0.
        let no_tip = activity_from_neutrino_history(&history, Network::Signet, 20);
        assert!(no_tip.items.iter().all(|i| i.confirmations == 0));
        // Serde: older payloads without the field still deserialize.
        let old: ActivityItem = serde_json::from_value(serde_json::json!({
            "txid": txid_a, "direction": "receive", "amount_sats": 1,
            "confirmed": true, "height": 100, "status": "Confirmed",
            "addresses": [], "mixdepths": []
        }))
        .unwrap();
        assert_eq!(old.confirmations, 0);
    }
    fn transfer_test_address(
        w: &crate::wallet_file::UnlockedWallet,
        md: u32,
        change: bool,
        index: u32,
    ) -> crate::addresses::WindowEntry {
        crate::addresses::WindowEntry {
            mixdepth: md,
            change,
            index,
            address: crate::derivation::derive_address(
                &w.seed(),
                w.network,
                w.address_type,
                crate::mixdepth::Mixdepth(md),
                change,
                index,
            )
            .unwrap(),
        }
    }

    fn transfer_test_coin(
        e: &crate::addresses::WindowEntry,
        txid: &str,
        vout: u32,
        value: u64,
    ) -> crate::addresses::ClassifiedCoin {
        crate::addresses::ClassifiedCoin {
            coin: crate::mixdepth::CoinRef {
                utxo: format!("{txid}:{vout}"),
                mixdepth: e.mixdepth,
                value_sats: value,
                address: e.address.clone(),
                confirmations: 0,
                frozen: false,
                locktime: None,
            },
            change: e.change,
            index: e.index,
        }
    }

    fn assert_pocket3_to_pocket0(item: &ActivityItem) {
        assert_eq!(item.direction, "self_transfer");
        assert_eq!(item.amount_sats, 20_000);
        assert_eq!(item.mixdepths, vec![0, 3]);
        assert_eq!(
            item.label.as_deref(),
            Some("Internal transfer (Pocket 3 → Pocket 0)")
        );
    }

    #[test]
    fn activity_new_receive_address_self_transfer_pending_and_confirmed() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("transfer.wallet");
        let mut w = crate::wallet_file::UnlockedWallet::create(
            &path,
            "unit-test-password",
            crate::seed::MnemonicLength::Words12,
            Network::Signet,
            4,
        )
        .unwrap();
        let source = transfer_test_address(&w, 3, false, 0);
        let change = transfer_test_address(&w, 3, true, 0);
        let mut cache = crate::addresses::ActivityAddressCache::default();
        // Prime the cache before generating addresses to ensure it is invalidated.
        let _ = cache.window(&w, &[], &[]);
        let mut generated = None;
        for _ in 0..22 {
            generated = Some(crate::gui_api::new_receive_address(&mut w, &path, 0, &[]).unwrap());
        }
        let generated = generated.unwrap();
        assert!(generated.index >= 20);
        let dest = transfer_test_address(&w, 0, false, generated.index);
        assert_eq!(dest.address, generated.address);

        let (fund_id, fund_hex) = pay_to_addr_hex(&source.address, 50_300);
        let fund = rec(&fund_id, &fund_hex, true, 100, &source.address);

        for with_change in [true, false] {
            let (txid, hex) = if with_change {
                send_from_outpoint_hex(&fund_id, 0, &dest.address, 20_000, Some(&change.address), 30_000)
            } else {
                // Sweep: the transaction has no change output.
                send_from_outpoint_hex(&fund_id, 0, &dest.address, 20_000, None, 0)
            };
            let local = LocalPendingActivity {
                txid: txid.clone(),
                direction: "self_transfer".into(),
                amount_sats: 20_000,
                fee_sats: Some(300),
                source_mixdepth: Some(3),
                dest_mixdepth: Some(0),
                destination: Some(dest.address.clone()),
                timestamp: 1_700_000_000,
                label: Some("Internal transfer (Pocket 3 → Pocket 0)".into()),
            };
            let coins = vec![transfer_test_coin(&dest, &txid, 0, 20_000)];

            // Immediately after broadcast, before Neutrino has the transaction.
            let mut before = ActivityView::default();
            let mut pending = vec![local.clone()];
            merge_pending_local_activity(&mut before, &mut pending);
            assert_eq!(before.items.len(), 1);
            assert_pocket3_to_pocket0(&before.items[0]);

            for confirmed in [false, true] {
                let transfer = rec(
                    &txid,
                    &hex,
                    confirmed,
                    if confirmed { 101 } else { 0 },
                    &dest.address,
                );
                let history = vec![fund.clone(), transfer];
                let window = cache.window(&w, &coins, &history);
                assert!(crate::addresses::locate_in_window(&window, &dest.address).is_some());

                let mut view = activity_from_neutrino_history_with_coins(
                    &history, Network::Signet, 50, &window, &coins, 101,
                );
                let mut pending = vec![local.clone()];
                merge_pending_local_activity(&mut view, &mut pending);
                let rows: Vec<_> = view.items.iter().filter(|i| i.txid == txid).collect();
                assert_eq!(rows.len(), 1);
                assert_pocket3_to_pocket0(rows[0]);
                assert_eq!(rows[0].confirmed, confirmed);
                assert_eq!(pending.is_empty(), confirmed);

                // Restart: no local pending record remains.
                let mut fresh_cache = crate::addresses::ActivityAddressCache::default();
                let fresh_window = fresh_cache.window(&w, &[], &history);
                let mut restarted = activity_from_neutrino_history_with_coins(
                    &history, Network::Signet, 50, &fresh_window, &[], 101,
                );
                label_activity_mixdepths(&mut restarted, &fresh_window);
                let row = restarted.items.iter().find(|i| i.txid == txid).unwrap();
                assert_pocket3_to_pocket0(row);
            }

            // Even if Neutrino has not yet classified the row, local metadata
            // must restore direction, amount, pockets, and label.
            let history = vec![rec(&txid, &hex, false, 0, &dest.address)];
            let mut partial = activity_from_neutrino_history_for_wallet(
                &history,
                Network::Signet,
                50,
                std::slice::from_ref(&dest),
                &[],
                &[],
            );
            assert_eq!(partial.items[0].direction, "receive");
            merge_pending_local_activity(&mut partial, &mut vec![local]);
            assert_pocket3_to_pocket0(&partial.items[0]);
        }
    }

    #[test]
    fn activity_self_transfer_discovers_coins_and_history_beyond_default_window() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("wide.wallet");
        let w = crate::wallet_file::UnlockedWallet::create(
            &path,
            "unit-test-password",
            crate::seed::MnemonicLength::Words12,
            Network::Signet,
            4,
        )
        .unwrap();
        let source = transfer_test_address(&w, 3, false, 0);
        let change = transfer_test_address(&w, 3, true, 80);
        let (fund_id, fund_hex) = pay_to_addr_hex(&source.address, 50_300);
        let fund = rec(&fund_id, &fund_hex, true, 100, &source.address);

        // Index 60 is beyond the default gap but within the wider destination gap.
        // Index 300 is beyond both and is recognized through the live coin list.
        for index in [60, 300] {
            let dest = transfer_test_address(&w, 0, false, index);
            let (txid, hex) = send_from_outpoint_hex(
                &fund_id, 0, &dest.address, 20_000, Some(&change.address), 30_000,
            );
            let history = vec![
                fund.clone(),
                rec(&txid, &hex, true, 101, &dest.address),
            ];
            let narrow = crate::addresses::address_window(&w, crate::addresses::DEFAULT_GAP_LIMIT).unwrap();
            assert!(crate::addresses::locate_in_window(&narrow, &dest.address).is_none());

            let coins = vec![
                transfer_test_coin(&dest, &txid, 0, 20_000),
                transfer_test_coin(&change, &txid, 1, 30_000),
            ];
            let known: Vec<String> = coins
                .iter()
                .map(|c| c.coin.address.clone())
                .chain(std::iter::once(source.address.clone()))
                .collect();
            assert_eq!(external_output_sats(&hex, &known, Network::Signet), 0);

            let view = activity_from_neutrino_history_with_coins(
                &history, Network::Signet, 50, &narrow, &coins, 101,
            );
            assert_pocket3_to_pocket0(view.items.iter().find(|i| i.txid == txid).unwrap());

            let mut cache = crate::addresses::ActivityAddressCache::default();
            let cache_coins: &[crate::addresses::ClassifiedCoin] =
                if index == 60 { &[] } else { &coins };
            let expanded = cache.window(&w, cache_coins, &history);
            let view = activity_from_neutrino_history_with_coins(
                &history, Network::Signet, 50, &expanded, cache_coins, 101,
            );
            assert_pocket3_to_pocket0(view.items.iter().find(|i| i.txid == txid).unwrap());

            // The source transaction may be absent while the source coin is cached.
            let source_coins = vec![
                transfer_test_coin(&source, &fund_id, 0, 50_300),
                coins[0].clone(),
                coins[1].clone(),
            ];
            let view = activity_from_neutrino_history_with_coins(
                &history[1..], Network::Signet, 50, &narrow, &source_coins, 101,
            );
            assert_pocket3_to_pocket0(&view.items[0]);
        }

        // A payment containing an external output remains outgoing.
        let dest = transfer_test_address(&w, 0, false, 0);
        let external = "tb1qw508d6qejxtdg4y5r3zarvary0c5xw7kxpjzsx";
        let (mixed_id, mixed_hex) = multi_input_tx_hex(
            &[(fund_id.as_str(), 0)],
            &[(&dest.address, 20_000), (external, 10_000), (&change.address, 20_000)],
        );
        let (same_id, same_hex) = send_from_outpoint_hex(
            &fund_id, 0, &transfer_test_address(&w, 3, false, 1).address, 20_000, None, 0,
        );
        let same_dest = transfer_test_address(&w, 3, false, 1);
        let window = vec![source.clone(), change.clone(), dest.clone(), same_dest];
        let history = vec![
            fund.clone(),
            rec(&mixed_id, &mixed_hex, true, 101, &dest.address),
        ];
        let view = activity_from_neutrino_history_for_wallet(
            &history, Network::Signet, 50, &window, &[], &[],
        );
        let mixed = view.items.iter().find(|i| i.txid == mixed_id).unwrap();
        assert_eq!(mixed.direction, "send");
        assert_eq!(mixed.amount_sats, 10_000);
        assert!(mixed.label.is_none());

        let history = vec![
            fund,
            rec(&same_id, &same_hex, true, 102, &window[3].address),
        ];
        let view = activity_from_neutrino_history_for_wallet(
            &history, Network::Signet, 50, &window, &[], &[],
        );
        let same = view.items.iter().find(|i| i.txid == same_id).unwrap();
        assert_eq!(same.direction, "self_transfer");
        assert_eq!(same.amount_sats, 20_000);
        assert_eq!(same.mixdepths, vec![3]);
        assert_eq!(same.label.as_deref(), Some("Internal transfer (Pocket 3)"));
    }
}

#[cfg(test)]
mod tests_051 {
    use super::*;

    #[test]
    fn notification_amount_rechecked_at_drain() {
        assert_eq!(notification_amount_at_drain(12_345, true), None);
        assert_eq!(notification_amount_at_drain(12_345, false), Some(12_345));
        assert!(!notification_body_at_drain("receive", 12_345, true).contains("12345"));
        assert!(notification_body_at_drain("receive", 12_345, false).contains("12345"));
    }

    #[test]
    fn merge_pending_local_activity_prepends_enriches_and_prunes_confirmed() {
        let tx_send = "a".repeat(64);
        let tx_self = "b".repeat(64);
        let mut pending = vec![
            LocalPendingActivity {
                txid: tx_send.clone(),
                direction: "send".into(),
                amount_sats: 50_000,
                fee_sats: Some(300),
                source_mixdepth: Some(0),
                dest_mixdepth: None,
                destination: Some("tb1qext".into()),
                timestamp: 1000,
                label: None,
            },
            LocalPendingActivity {
                txid: tx_self.clone(),
                direction: "self_transfer".into(),
                amount_sats: 25_000,
                fee_sats: Some(200),
                source_mixdepth: Some(1),
                dest_mixdepth: Some(0),
                destination: Some("tb1qown".into()),
                timestamp: 2000,
                label: Some("Internal transfer (Pocket 1 → Pocket 0)".into()),
            },
        ];

        // Before Neutrino sees either tx, both appear immediately as Pending (0 confirmations).
        let mut view = ActivityView::default();
        merge_pending_local_activity(&mut view, &mut pending);
        assert_eq!(view.items.len(), 2);
        assert_eq!(view.items[0].txid, tx_self);
        assert_eq!(view.items[0].direction, "self_transfer");
        assert_eq!(view.items[0].amount_sats, 25_000);
        assert_eq!(view.items[0].confirmations, 0);
        assert_eq!(view.items[0].status, "Pending (0 confirmations)");
        assert_eq!(view.items[1].txid, tx_send);
        assert_eq!(pending.len(), 2);

        // Once Neutrino confirms tx_self (even with 0 external outputs), it supersedes & prunes tx_self
        // while preserving self_transfer direction, amount, and label.
        let mut confirmed_view = ActivityView {
            items: vec![ActivityItem {
                txid: tx_self.clone(),
                direction: "send".into(),
                amount_sats: 0,
                confirmed: true,
                height: 500,
                confirmations: 1,
                status: "Confirmed".into(),
                addresses: vec![],
                mixdepths: vec![0, 1],
                fee_sats: None,
                timestamp: None,
                label: None,
            }],
            notes: vec![],
        };
        merge_pending_local_activity(&mut confirmed_view, &mut pending);
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].txid, tx_send);
        assert_eq!(confirmed_view.items.len(), 2);
        assert_eq!(confirmed_view.items[0].txid, tx_send);
        assert_eq!(confirmed_view.items[1].txid, tx_self);
        assert_eq!(confirmed_view.items[1].direction, "self_transfer");
        assert_eq!(confirmed_view.items[1].amount_sats, 25_000);
        assert_eq!(
            confirmed_view.items[1].label.as_deref(),
            Some("Internal transfer (Pocket 1 → Pocket 0)")
        );
    }
}

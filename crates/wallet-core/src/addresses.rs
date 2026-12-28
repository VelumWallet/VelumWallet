//! Address window, gap-limit scanning, coin classification and index
//! reconciliation.
//!
//! Neutrino only reports coins on addresses we ask about, so we watch a window
//! of `next_index + gap_limit` addresses on both the external (receive) and
//! internal (change) chain of every mixdepth. Coins are then classified by
//! *derivation*, not by trust: the mixdepth and chain of a coin come from which
//! derived address it sits on. Any funded address pushes the wallet's next
//! unused index past it, so a used address is never handed out again.

use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize};

use crate::derivation::derive_address_range;
use crate::error::{Error, Result};
use crate::mixdepth::{capped_value_sum, CoinRef, Mixdepth, MAX_MONEY_SATS, MAX_MIXDEPTH_COUNT};
use crate::neutrino_client::NeutrinoUtxo;
use crate::wallet_file::UnlockedWallet;

/// Standard BIP-44 style look-ahead beyond the last used index.
pub const DEFAULT_GAP_LIMIT: u32 = 20;
/// Upper bound to keep scans bounded.
pub const MAX_GAP_LIMIT: u32 = 200;

/// One derived address inside the watch window.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WindowEntry {
    pub mixdepth: u32,
    /// `true` = internal (change) chain, `false` = external (receive) chain.
    pub change: bool,
    pub index: u32,
    pub address: String,
}

/// Where an address sits in this wallet's derivation tree.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct AddressLocation {
    pub mixdepth: u32,
    pub change: bool,
    pub index: u32,
}

impl From<&WindowEntry> for AddressLocation {
    fn from(e: &WindowEntry) -> Self {
        Self {
            mixdepth: e.mixdepth,
            change: e.change,
            index: e.index,
        }
    }
}

fn idx_of(v: &[u32], md: u32) -> u32 {
    v.get(md as usize).copied().unwrap_or(0)
}

/// Cap on indices derived per chain in one window (restore safety bound).
pub const MAX_WINDOW_INDEX: u32 = 100_000;
/// How far beyond `next` destination/change checks look for own addresses.
/// Wider than the watch gap so a far own address is not treated as external.
pub const DESTINATION_LOCATE_GAP: u32 = 200;

/// Build the full watch window: indices `0 .. next + gap` on every chain.
pub fn address_window(wallet: &UnlockedWallet, gap_limit: u32) -> Result<Vec<WindowEntry>> {
    if gap_limit == 0 || gap_limit > MAX_GAP_LIMIT {
        return Err(Error::Config("gap limit out of range".into()));
    }
    if wallet.mixdepth_count == 0 || wallet.mixdepth_count > MAX_MIXDEPTH_COUNT {
        return Err(Error::MixdepthOutOfRange);
    }
    let seed = wallet.seed();
    let mut out = Vec::new();
    for md in 0..wallet.mixdepth_count {
        for change in [false, true] {
            let next = if change {
                idx_of(&wallet.next_change_index, md)
            } else {
                idx_of(&wallet.next_receive_index, md)
            };
            let count = next.checked_add(gap_limit).ok_or(Error::Derivation)?;
            if count > MAX_WINDOW_INDEX {
                return Err(Error::Config(
                    "address index beyond supported scan window; sync is incomplete".into(),
                ));
            }
            let addrs = derive_address_range(
                &seed,
                wallet.network,
                wallet.address_type,
                Mixdepth(md),
                change,
                0,
                count,
            )?;
            for (i, address) in addrs.into_iter().enumerate() {
                out.push(WindowEntry {
                    mixdepth: md,
                    change,
                    index: i as u32,
                    address,
                });
            }
        }
    }
    Ok(out)
}

/// In-memory address cache for activity, held only by the unlocked session.
#[derive(Default)]
pub(crate) struct ActivityAddressCache {
    indices: Option<(Vec<u32>, Vec<u32>)>,
    base: Vec<WindowEntry>,
    wide: Option<Vec<WindowEntry>>,
}

impl ActivityAddressCache {
    /// Build the activity window from the current wallet indices, known coins,
    /// and (when history contains unmatched outputs) the wider destination gap.
    /// Only derived or known wallet addresses are added; nothing here changes
    /// the addresses registered with the chain backend.
    pub(crate) fn window(
        &mut self,
        wallet: &UnlockedWallet,
        coins: &[ClassifiedCoin],
        history: &[crate::neutrino_client::NeutrinoTxRecord],
    ) -> Vec<WindowEntry> {
        let same = self.indices.as_ref().is_some_and(|(r, c)| {
            r == &wallet.next_receive_index && c == &wallet.next_change_index
        });
        if !same || self.base.is_empty() {
            self.base = address_window(wallet, DEFAULT_GAP_LIMIT).unwrap_or_default();
            self.wide = None;
            self.indices = Some((
                wallet.next_receive_index.clone(),
                wallet.next_change_index.clone(),
            ));
        }
        let mut window = self.base.clone();
        let mut seen: std::collections::HashSet<String> =
            window.iter().map(|e| e.address.clone()).collect();
        for c in coins {
            if c.coin.mixdepth >= wallet.mixdepth_count
                || c.coin.locktime.as_ref().is_some_and(|l| !l.is_empty())
            {
                continue;
            }
            let valid = c
                .coin
                .address
                .parse::<bitcoin::Address<bitcoin::address::NetworkUnchecked>>()
                .ok()
                .and_then(|a| a.require_network(wallet.network).ok())
                .is_some();
            if valid && seen.insert(c.coin.address.clone()) {
                window.push(WindowEntry {
                    mixdepth: c.coin.mixdepth,
                    change: c.change,
                    index: c.index,
                    address: c.coin.address.clone(),
                });
            }
        }

        let mut unmatched: std::collections::HashSet<String> = std::collections::HashSet::new();
        for rec in history.iter().take(crate::mempool_conflict::MAX_HISTORY_RECORDS) {
            if rec.hex.len() > crate::mempool_conflict::MAX_TX_HEX_CHARS {
                continue;
            }
            if let Ok(tx) = bitcoin::consensus::encode::deserialize_hex::<bitcoin::Transaction>(
                rec.hex.trim(),
            ) {
                for out in &tx.output {
                    if let Ok(addr) = bitcoin::Address::from_script(&out.script_pubkey, wallet.network) {
                        let addr = addr.to_string();
                        if !seen.contains(&addr) {
                            unmatched.insert(addr);
                        }
                    }
                }
            }
        }
        if unmatched.is_empty()
            || self.base.is_empty()
            || wallet.mixdepth_count == 0
            || wallet.mixdepth_count > MAX_MIXDEPTH_COUNT
        {
            return window;
        }
        if self.wide.is_none() {
            let seed = wallet.seed();
            let mut wide = Vec::new();
            let mut ok = true;
            'chains: for md in 0..wallet.mixdepth_count {
                for change in [false, true] {
                    let next = if change {
                        idx_of(&wallet.next_change_index, md)
                    } else {
                        idx_of(&wallet.next_receive_index, md)
                    };
                    let start = next.saturating_add(DEFAULT_GAP_LIMIT).min(MAX_WINDOW_INDEX);
                    let end = next.saturating_add(DESTINATION_LOCATE_GAP).min(MAX_WINDOW_INDEX);
                    if start >= end {
                        continue;
                    }
                    match derive_address_range(
                        &seed,
                        wallet.network,
                        wallet.address_type,
                        Mixdepth(md),
                        change,
                        start,
                        end - start,
                    ) {
                        Ok(addrs) => {
                            for (i, address) in addrs.into_iter().enumerate() {
                                wide.push(WindowEntry {
                                    mixdepth: md,
                                    change,
                                    index: start + i as u32,
                                    address,
                                });
                            }
                        }
                        Err(_) => {
                            ok = false;
                            break 'chains;
                        }
                    }
                }
            }
            if ok {
                self.wide = Some(wide);
            }
        }
        if let Some(wide) = &self.wide {
            for e in wide {
                if unmatched.contains(&e.address) && seen.insert(e.address.clone()) {
                    window.push(e.clone());
                }
            }
        }
        window
    }
}

/// Addresses to register with the chain backend.
pub fn watch_list(window: &[WindowEntry]) -> Vec<String> {
    window.iter().map(|e| e.address.clone()).collect()
}

/// Find an address in the window.
pub fn locate_in_window(window: &[WindowEntry], address: &str) -> Option<AddressLocation> {
    window
        .iter()
        .find(|e| e.address == address)
        .map(AddressLocation::from)
}

/// Locate an address in this wallet (within `gap_limit` of the used range).
pub fn locate_address(
    wallet: &UnlockedWallet,
    address: &str,
    gap_limit: u32,
) -> Result<Option<AddressLocation>> {
    Ok(locate_in_window(&address_window(wallet, gap_limit)?, address))
}

/// Locate an address deriving up to `gap` indices past `next` on each chain.
///
/// `address_window` caps its gap at [`MAX_GAP_LIMIT`] (watch-list size);
/// destination/change safety checks must look farther (B15), deriving in
/// bounded chunks and stopping at the first match. Derivation failures on a
/// chunk are propagated, never treated as "external".
pub fn locate_address_wide(
    wallet: &UnlockedWallet,
    address: &str,
    gap: u32,
) -> Result<Option<AddressLocation>> {
    if wallet.mixdepth_count == 0 || wallet.mixdepth_count > MAX_MIXDEPTH_COUNT {
        return Err(Error::MixdepthOutOfRange);
    }
    let seed = wallet.seed();
    let gap = gap.min(MAX_WINDOW_INDEX);
    for md in 0..wallet.mixdepth_count {
        for change in [false, true] {
            let next = if change {
                idx_of(&wallet.next_change_index, md)
            } else {
                idx_of(&wallet.next_receive_index, md)
            };
            let end = next.saturating_add(gap).min(MAX_WINDOW_INDEX);
            let mut start = 0u32;
            while start < end {
                let count = (end - start).min(500);
                let addrs = derive_address_range(
                    &seed,
                    wallet.network,
                    wallet.address_type,
                    Mixdepth(md),
                    change,
                    start,
                    count,
                )?;
                for (i, a) in addrs.iter().enumerate() {
                    if a == address {
                        return Ok(Some(AddressLocation {
                            mixdepth: md,
                            change,
                            index: start + i as u32,
                        }));
                    }
                }
                start += count;
            }
        }
    }
    Ok(None)
}

/// Batch form of [`locate_address_wide`]: one derivation pass for many
/// addresses, so verifying a coin set does not re-derive per coin.
pub fn locate_addresses_wide(
    wallet: &UnlockedWallet,
    addresses: &[&str],
    gap: u32,
) -> Result<std::collections::HashMap<String, AddressLocation>> {
    let mut want: std::collections::HashSet<&str> = addresses.iter().copied().collect();
    let mut found = std::collections::HashMap::new();
    if want.is_empty() {
        return Ok(found);
    }
    if wallet.mixdepth_count == 0 || wallet.mixdepth_count > MAX_MIXDEPTH_COUNT {
        return Err(Error::MixdepthOutOfRange);
    }
    let seed = wallet.seed();
    let gap = gap.min(MAX_WINDOW_INDEX);
    for md in 0..wallet.mixdepth_count {
        for change in [false, true] {
            let next = if change {
                idx_of(&wallet.next_change_index, md)
            } else {
                idx_of(&wallet.next_receive_index, md)
            };
            let end = next.saturating_add(gap).min(MAX_WINDOW_INDEX);
            let mut start = 0u32;
            while start < end && !want.is_empty() {
                let count = (end - start).min(500);
                let addrs = derive_address_range(
                    &seed, wallet.network, wallet.address_type,
                    Mixdepth(md), change, start, count,
                )?;
                for (i, a) in addrs.iter().enumerate() {
                    if want.remove(a.as_str()) {
                        found.insert(a.clone(), AddressLocation {
                            mixdepth: md, change, index: start + i as u32,
                        });
                    }
                }
                start += count;
            }
        }
    }
    Ok(found)
}

/// A coin together with the chain/index it was found on.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ClassifiedCoin {
    pub coin: CoinRef,
    /// `true` when the coin sits on the internal (change) chain.
    pub change: bool,
    pub index: u32,
}

/// Result of classifying chain-backend UTXOs against the window.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Classification {
    pub coins: Vec<ClassifiedCoin>,
    /// `txid:vout` of UTXOs whose address is not in our window (ignored).
    pub unknown: Vec<String>,
    /// UTXOs rejected as insane/conflicting (bad txid, value, height, or a
    /// duplicate outpoint claiming a different value/address). Non-empty
    /// means the coin set must not be presented as complete.
    #[serde(default)]
    pub invalid: Vec<String>,
    /// Duplicate outpoint rows collapsed into one coin.
    #[serde(default)]
    pub duplicates_collapsed: usize,
}

impl Classification {
    /// True when nothing was rejected and no unknown-address UTXO was seen.
    pub fn is_clean(&self) -> bool {
        self.invalid.is_empty() && self.unknown.is_empty()
    }
}

/// A txid must be 64 hex chars; anything else is daemon garbage, not a coin.
pub fn is_valid_txid(txid: &str) -> bool {
    txid.len() == 64 && txid.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Classify backend UTXOs by derivation. `tip_height` is used for confirmations.
///
/// Duplicate outpoints collapse to one coin (highest confirmations kept);
/// a duplicate claiming a different value/address, a malformed txid, a
/// zero/over-21M value, or a height above the tip is rejected into
/// [`Classification::invalid`] instead of inflating balances (B16/B17/C11).
pub fn classify_utxos(
    window: &[WindowEntry],
    utxos: &[NeutrinoUtxo],
    tip_height: u64,
) -> Classification {
    let index: HashMap<&str, &WindowEntry> =
        window.iter().map(|e| (e.address.as_str(), e)).collect();
    let mut out = Classification::default();
    let mut seen: HashMap<String, usize> = HashMap::new();
    for u in utxos {
        let id = format!("{}:{}", u.txid, u.vout);
        if !is_valid_txid(&u.txid)
            || u.value == 0
            || u.value > MAX_MONEY_SATS
            || (tip_height > 0 && u.height > tip_height)
        {
            if !out.invalid.contains(&id) {
                out.invalid.push(id);
            }
            continue;
        }
        let Some(e) = index.get(u.address.as_str()) else {
            if !out.unknown.contains(&id) {
                out.unknown.push(id);
            }
            continue;
        };
        if e.mixdepth >= MAX_MIXDEPTH_COUNT {
            if !out.invalid.contains(&id) {
                out.invalid.push(id);
            }
            continue;
        }
        let confirmations = if u.height == 0 || tip_height < u.height {
            0
        } else {
            (tip_height - u.height + 1).min(u32::MAX as u64) as u32
        };
        if let Some(&i) = seen.get(&id) {
            out.duplicates_collapsed += 1;
            let prev = &out.coins[i];
            if prev.coin.value_sats != u.value || prev.coin.address != u.address {
                if !out.invalid.contains(&id) {
                    out.invalid.push(id);
                }
            } else if confirmations > prev.coin.confirmations {
                out.coins[i].coin.confirmations = confirmations;
            }
            continue;
        }
        seen.insert(id.clone(), out.coins.len());
        out.coins.push(ClassifiedCoin {
            coin: CoinRef {
                utxo: id,
                mixdepth: e.mixdepth,
                value_sats: u.value,
                address: u.address.clone(),
                confirmations,
                frozen: false,
                locktime: None,
            },
            change: e.change,
            index: e.index,
        });
    }
    out
}

/// One index that moved forward.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct IndexAdvance {
    pub mixdepth: u32,
    pub from: u32,
    pub to: u32,
}

/// What [`reconcile_indices`] changed.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ReconcileReport {
    pub receive: Vec<IndexAdvance>,
    pub change: Vec<IndexAdvance>,
}

impl ReconcileReport {
    pub fn changed(&self) -> bool {
        !self.receive.is_empty() || !self.change.is_empty()
    }
}

/// Move `next_*_index` past every funded address (never backwards).
///
/// Callers re-scan with the new, larger window while this reports a change, so
/// funds beyond the first gap are found.
pub fn reconcile_indices(wallet: &mut UnlockedWallet, coins: &[ClassifiedCoin]) -> ReconcileReport {
    reconcile_indices_with_used(wallet, coins, &[])
}

/// Addresses from local transaction history that belong to this wallet window.
///
/// A restored seed starts with next indexes at 0. Spent addresses are no longer
/// coins, so a gap scan that only looks at unspent coins can stop before later
/// funds that sit past the first gap. History still names those spent addresses.
pub fn used_locations_from_history(
    window: &[WindowEntry],
    history: &[crate::neutrino_client::NeutrinoTxRecord],
    network: bitcoin::Network,
) -> Vec<(bool, u32, u32)> {
    use bitcoin::consensus::encode::deserialize_hex;
    use bitcoin::{Address, Transaction};

    let index: HashMap<&str, &WindowEntry> = window.iter().map(|e| (e.address.as_str(), e)).collect();
    let mut used = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut consider = |addr: &str| {
        if let Some(entry) = index.get(addr) {
            let key = (entry.change, entry.mixdepth, entry.index);
            if seen.insert(key) {
                used.push(key);
            }
        }
    };
    for rec in history {
        for addr in &rec.addresses {
            consider(addr);
        }
        if rec.hex.trim().is_empty() {
            continue;
        }
        let Ok(tx) = deserialize_hex::<Transaction>(rec.hex.trim()) else {
            continue;
        };
        for out in &tx.output {
            if let Ok(addr) = Address::from_script(&out.script_pubkey, network) {
                consider(&addr.to_string());
            }
        }
    }
    used
}

/// Like [`reconcile_indices`], and also advance past addresses that history
/// shows were used even if those coins are already spent.
pub fn reconcile_indices_with_used(
    wallet: &mut UnlockedWallet,
    coins: &[ClassifiedCoin],
    history_used: &[(bool, u32, u32)],
) -> ReconcileReport {
    let n = wallet.mixdepth_count as usize;
    wallet.next_receive_index.resize(n, 0);
    wallet.next_change_index.resize(n, 0);
    let mut report = ReconcileReport::default();
    // BTreeMap keeps the report ordering deterministic.
    let mut max_used: BTreeMap<(bool, u32), u32> = BTreeMap::new();
    for c in coins {
        if c.coin.mixdepth as usize >= n || c.index >= MAX_WINDOW_INDEX {
            continue;
        }
        let e = max_used.entry((c.change, c.coin.mixdepth)).or_insert(0);
        *e = (*e).max(c.index.saturating_add(1));
    }
    for (change, md, index) in history_used {
        if *md as usize >= n || *index >= MAX_WINDOW_INDEX {
            continue;
        }
        let e = max_used.entry((*change, *md)).or_insert(0);
        *e = (*e).max(index.saturating_add(1));
    }
    for ((change, md), want) in max_used {
        let slot = if change {
            wallet.next_change_index.get_mut(md as usize)
        } else {
            wallet.next_receive_index.get_mut(md as usize)
        };
        if let Some(cur) = slot {
            if want > *cur {
                let adv = IndexAdvance {
                    mixdepth: md,
                    from: *cur,
                    to: want,
                };
                *cur = want;
                if change {
                    report.change.push(adv);
                } else {
                    report.receive.push(adv);
                }
            }
        }
    }
    report
}

/// One address holding more than one live UTXO.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ReuseFinding {
    pub address: String,
    pub mixdepth: u32,
    pub utxos: Vec<String>,
    pub total_sats: u64,
}

/// Addresses that currently hold two or more UTXOs (address reuse).
pub fn find_reuse(coins: &[CoinRef]) -> Vec<ReuseFinding> {
    let mut by_addr: BTreeMap<&str, Vec<&CoinRef>> = BTreeMap::new();
    let mut seen = std::collections::BTreeSet::new();
    for c in coins {
        if !seen.insert(c.utxo.as_str()) {
            continue; // duplicate row is not address reuse
        }
        by_addr.entry(c.address.as_str()).or_default().push(c);
    }
    by_addr
        .into_iter()
        .filter(|(_, v)| v.len() >= 2)
        .map(|(addr, v)| ReuseFinding {
            address: addr.to_string(),
            mixdepth: v[0].mixdepth,
            utxos: v.iter().map(|c| c.utxo.clone()).collect(),
            total_sats: capped_value_sum(v.iter().map(|c| &c.value_sats)),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::seed::MnemonicLength;
    use bitcoin::Network;
    use tempfile::TempDir;

    fn wallet(mixdepths: u32) -> (TempDir, UnlockedWallet) {
        let dir = TempDir::new().unwrap();
        let w = UnlockedWallet::create(
            &dir.path().join("a.wallet"),
            "unit-test-password",
            MnemonicLength::Words12,
            Network::Bitcoin,
            mixdepths,
        )
        .unwrap();
        (dir, w)
    }

    fn utxo(txid: &str, vout: u32, value: u64, address: &str, height: u64) -> NeutrinoUtxo {
        NeutrinoUtxo {
            // Pad fixture ids to valid 64-hex txids (classify rejects garbage).
            txid: format!("{:0<64}", txid.replace('t', "a").replace('z', "b")),
            vout,
            value,
            address: address.into(),
            height,
        }
    }

    #[test]
    fn window_covers_both_chains_with_gap() {
        let (_d, w) = wallet(3);
        let win = address_window(&w, 5).unwrap();
        // 3 mixdepths * 2 chains * (0 + 5) addresses
        assert_eq!(win.len(), 3 * 2 * 5);
        assert!(win.iter().all(|e| e.address.starts_with("bc1q")));
        let unique: std::collections::HashSet<_> = win.iter().map(|e| &e.address).collect();
        assert_eq!(unique.len(), win.len(), "no address collisions across chains/mixdepths");
        assert!(win.iter().any(|e| e.change));
        assert!(win.iter().any(|e| !e.change));
    }

    #[test]
    fn window_grows_with_next_index() {
        let (_d, mut w) = wallet(2);
        w.next_receive_index[1] = 4;
        let win = address_window(&w, 3).unwrap();
        let md1_recv = win.iter().filter(|e| e.mixdepth == 1 && !e.change).count();
        let md1_chg = win.iter().filter(|e| e.mixdepth == 1 && e.change).count();
        assert_eq!(md1_recv, 7);
        assert_eq!(md1_chg, 3);
    }

    #[test]
    fn gap_limit_bounds_are_enforced() {
        let (_d, w) = wallet(1);
        assert!(address_window(&w, 0).is_err());
        assert!(address_window(&w, MAX_GAP_LIMIT + 1).is_err());
    }

    #[test]
    fn locate_finds_chain_and_mixdepth() {
        let (_d, w) = wallet(3);
        let win = address_window(&w, 4).unwrap();
        let e = win.iter().find(|e| e.mixdepth == 2 && e.change && e.index == 3).unwrap();
        let loc = locate_address(&w, &e.address, 4).unwrap().unwrap();
        assert_eq!(loc, AddressLocation { mixdepth: 2, change: true, index: 3 });
        assert!(locate_address(&w, "bc1qnotours", 4).unwrap().is_none());
    }

    #[test]
    fn classify_uses_derivation_and_confirmations() {
        let (_d, w) = wallet(3);
        let win = address_window(&w, 3).unwrap();
        let a = win.iter().find(|e| e.mixdepth == 1 && !e.change && e.index == 2).unwrap();
        let c = win.iter().find(|e| e.mixdepth == 2 && e.change && e.index == 0).unwrap();
        let utxos = vec![
            utxo("aa", 0, 1_000, &a.address, 100),
            utxo("bb", 1, 2_000, &c.address, 0),
            utxo("cc", 0, 3_000, "bc1qforeign", 50),
        ];
        let cls = classify_utxos(&win, &utxos, 105);
        assert_eq!(cls.coins.len(), 2);
        assert_eq!(cls.unknown, vec![format!("{:0<64}:0", "cc")]);
        let first = &cls.coins[0];
        assert_eq!((first.coin.mixdepth, first.change, first.index), (1, false, 2));
        assert_eq!(first.coin.confirmations, 6);
        let second = &cls.coins[1];
        assert_eq!((second.coin.mixdepth, second.change), (2, true));
        assert_eq!(second.coin.confirmations, 0, "mempool coin is unconfirmed");
    }

    #[test]
    fn reconcile_advances_past_funded_and_never_backwards() {
        let (_d, mut w) = wallet(3);
        w.next_receive_index[0] = 10;
        let win = address_window(&w, 20).unwrap();
        let funded_recv = win.iter().find(|e| e.mixdepth == 1 && !e.change && e.index == 6).unwrap();
        let funded_old = win.iter().find(|e| e.mixdepth == 0 && !e.change && e.index == 2).unwrap();
        let funded_chg = win.iter().find(|e| e.mixdepth == 2 && e.change && e.index == 1).unwrap();
        let utxos = vec![
            utxo("a1", 0, 5, &funded_recv.address, 1),
            utxo("a2", 0, 5, &funded_old.address, 1),
            utxo("a3", 0, 5, &funded_chg.address, 1),
        ];
        let cls = classify_utxos(&win, &utxos, 10);
        let rep = reconcile_indices(&mut w, &cls.coins);
        assert!(rep.changed());
        assert_eq!(w.next_receive_index, vec![10, 7, 0], "md0 already ahead, md1 jumps past funded 6");
        assert_eq!(w.next_change_index, vec![0, 0, 2]);
        assert_eq!(rep.receive, vec![IndexAdvance { mixdepth: 1, from: 0, to: 7 }]);
        // Idempotent.
        assert!(!reconcile_indices(&mut w, &cls.coins).changed());
    }

    #[test]
    fn history_advances_past_spent_addresses_so_later_funds_are_reachable() {
        let (_d, mut w) = wallet(1);
        let win = address_window(&w, DEFAULT_GAP_LIMIT).unwrap();
        let spent = win
            .iter()
            .find(|e| e.mixdepth == 0 && !e.change && e.index == 4)
            .unwrap();
        let history = vec![crate::neutrino_client::NeutrinoTxRecord {
            txid: "spent".into(),
            hex: String::new(),
            height: 10,
            confirmed: true,
            addresses: vec![spent.address.clone()],
            direction: "received".into(),
        }];
        let used = used_locations_from_history(&win, &history, w.network);
        assert_eq!(used, vec![(false, 0, 4)]);
        let rep = reconcile_indices_with_used(&mut w, &[], &used);
        assert!(rep.changed());
        assert_eq!(w.next_receive_index, vec![5]);
        let grown = address_window(&w, DEFAULT_GAP_LIMIT).unwrap();
        assert!(
            grown.iter().any(|e| e.mixdepth == 0 && !e.change && e.index == 21),
            "spent history must extend the window past the first gap"
        );
    }

    #[test]
    fn gap_expansion_finds_funds_beyond_first_window() {
        // Funds at index 25 are outside a 20-gap window from 0 but are found
        // after a funded index 15 pulls the window forward.
        let (_d, mut w) = wallet(1);
        let big = address_window(&w, 60).unwrap();
        let at = |i: u32| big.iter().find(|e| !e.change && e.index == i).unwrap().address.clone();
        let all = vec![utxo("t1", 0, 1, &at(15), 1), utxo("t2", 0, 1, &at(25), 1)];
        let mut rounds = 0;
        loop {
            let win = address_window(&w, 20).unwrap();
            let cls = classify_utxos(&win, &all, 5);
            let rep = reconcile_indices(&mut w, &cls.coins);
            rounds += 1;
            if !rep.changed() || rounds > 10 {
                break;
            }
        }
        assert_eq!(w.next_receive_index[0], 26);
        assert!(rounds >= 3);
    }

    #[test]
    fn reuse_is_detected_per_address() {
        let mk = |u: &str, a: &str, v: u64| CoinRef {
            utxo: u.into(),
            mixdepth: 1,
            value_sats: v,
            address: a.into(),
            confirmations: 3,
            frozen: false,
            locktime: None,
        };
        let coins = vec![mk("a:0", "bc1qx", 10), mk("b:0", "bc1qx", 20), mk("c:0", "bc1qy", 5)];
        let r = find_reuse(&coins);
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].address, "bc1qx");
        assert_eq!(r[0].total_sats, 30);
        assert_eq!(r[0].utxos.len(), 2);
        assert!(find_reuse(&coins[2..]).is_empty());
    }

    #[test]
    fn classify_dedupes_and_rejects_insane_utxos() {
        let (_d, w) = wallet(1);
        let win = address_window(&w, 3).unwrap();
        let a = win[0].address.clone();
        let good = "aa".repeat(32);
        let utxos = vec![
            NeutrinoUtxo { txid: good.clone(), vout: 0, value: 1_000, address: a.clone(), height: 90 },
            NeutrinoUtxo { txid: good.clone(), vout: 0, value: 1_000, address: a.clone(), height: 90 },
            NeutrinoUtxo { txid: "bb".repeat(32), vout: 0, value: MAX_MONEY_SATS + 1, address: a.clone(), height: 90 },
            NeutrinoUtxo { txid: "not-hex".into(), vout: 0, value: 5, address: a.clone(), height: 90 },
            NeutrinoUtxo { txid: "cc".repeat(32), vout: 0, value: 5, address: a, height: 999 },
        ];
        let cls = classify_utxos(&win, &utxos, 100);
        assert_eq!(cls.coins.len(), 1, "duplicate counted once");
        assert_eq!(cls.duplicates_collapsed, 1);
        assert_eq!(cls.invalid.len(), 3);
        assert!(!cls.is_clean());
    }

    #[test]
    fn locate_wide_finds_own_address_beyond_watch_gap() {
        let (_d, w) = wallet(1);
        let big = address_window(&w, 60).unwrap();
        let far = big.iter().find(|e| e.change && e.index == 45).unwrap();
        assert!(locate_address(&w, &far.address, DEFAULT_GAP_LIMIT).unwrap().is_none());
        let loc = locate_address_wide(&w, &far.address, DESTINATION_LOCATE_GAP)
            .unwrap()
            .unwrap();
        assert_eq!((loc.change, loc.index), (true, 45));
    }
}

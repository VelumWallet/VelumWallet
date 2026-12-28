//! JoinMarket mixdepth model.
//!
//! Mixdepths are BIP-84 account indices. Coins that arrive together stay in the
//! same mixdepth until a CoinJoin deliberately moves them. The GUI labels each
//! mixdepth clearly so beginners can see hygiene boundaries — never merge
//! coins across mixdepths in a single spend.

use serde::{Deserialize, Serialize};

/// Default number of mixdepths shown in a JoinMarket-style wallet.
pub const DEFAULT_MIXDEPTH_COUNT: u32 = 5;
/// Hard cap on mixdepths a wallet may claim (matches wallet-file validation).
/// Daemon-supplied mixdepths at or above a wallet's count are invalid, and
/// no allocation may be sized by an unvalidated mixdepth value.
pub const MAX_MIXDEPTH_COUNT: u32 = 20;
/// 21M BTC in satoshis: no single coin / amount may exceed this.
pub const MAX_MONEY_SATS: u64 = 2_100_000_000_000_000;

/// Saturating sum of coin values, capped at [`MAX_MONEY_SATS`].
pub fn capped_value_sum<'a>(values: impl Iterator<Item = &'a u64>) -> u64 {
    values.fold(0u64, |acc, v| acc.saturating_add(*v).min(MAX_MONEY_SATS))
}

/// Zero-based mixdepth index (BIP-84 account).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Mixdepth(pub u32);

impl Mixdepth {
    /// Create a mixdepth if it is within `count`.
    pub fn new(index: u32, count: u32) -> Option<Self> {
        if index < count {
            Some(Self(index))
        } else {
            None
        }
    }

    /// Stable UI label, e.g. `Mixdepth 0`.
    pub fn label(self) -> String {
        format!("Mixdepth {}", self.0)
    }

    /// Short badge text for compact UI chips.
    pub fn badge(self) -> String {
        format!("MD{}", self.0)
    }

    /// Next mixdepth for an internal CoinJoin hop (wraps within `count`).
    pub fn next_internal(self, count: u32) -> Option<Self> {
        if count == 0 || count > MAX_MIXDEPTH_COUNT || self.0 >= count {
            return None;
        }
        // self.0 < count <= MAX, so this cannot overflow; checked anyway.
        Some(Self(self.0.checked_add(1)? % count))
    }

    /// True when this index is inside a wallet with `count` mixdepths.
    pub fn is_valid_for(self, count: u32) -> bool {
        count > 0 && count <= MAX_MIXDEPTH_COUNT && self.0 < count
    }
}

/// A selectable UTXO with its mixdepth boundary (from jmwalletd `/utxos`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CoinRef {
    /// `txid:vout` as returned by jmwalletd.
    pub utxo: String,
    pub mixdepth: u32,
    pub value_sats: u64,
    pub address: String,
    #[serde(default)]
    pub confirmations: u32,
    #[serde(default)]
    pub frozen: bool,
    /// Present only for timelocked fidelity bond UTXOs (e.g. "2027-06-01 00:00:00").
    #[serde(default)]
    pub locktime: Option<String>,
}

impl CoinRef {
    pub fn mixdepth(self: &Self) -> Mixdepth {
        Mixdepth(self.mixdepth)
    }

    /// True when this UTXO is a timelocked fidelity bond (non-empty `locktime`).
    pub fn is_fidelity_bond(&self) -> bool {
        self.locktime
            .as_deref()
            .map(|s| !s.trim().is_empty())
            .unwrap_or(false)
    }

    /// Parsed UTC unix timestamp of this UTXO's fidelity bond locktime, if any.
    pub fn locktime_unix(&self) -> Option<i64> {
        self.locktime
            .as_deref()
            .and_then(crate::fidelity_bond::parse_jm_locktime)
    }

    /// Sanity-check daemon-supplied fields before trusting value/mixdepth.
    pub fn is_sane(&self, mixdepth_count: u32) -> bool {
        self.value_sats > 0
            && self.value_sats <= MAX_MONEY_SATS
            && Mixdepth(self.mixdepth).is_valid_for(mixdepth_count)
            && !self.utxo.is_empty()
            && self.utxo.len() <= 80
    }
}

/// Per-mixdepth balance snapshot for the receive / balance screen.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MixdepthBalance {
    pub mixdepth: u32,
    pub label: String,
    pub badge: String,
    /// Confirmed balance in satoshis.
    pub balance_sats: u64,
    /// Spendable (unfrozen) balance in satoshis when known.
    pub available_sats: u64,
    /// Unconfirmed incoming sats (0 confirmations, not frozen): on its
    /// way, but not spendable or mixable until it confirms.
    #[serde(default)]
    pub incoming_sats: u64,
    /// Number of unconfirmed incoming coins in this pocket.
    #[serde(default)]
    pub incoming_coin_count: u32,
    /// Optional receive address currently shown for this mixdepth.
    pub receive_address: Option<String>,
    /// True when this row is a distinct privacy boundary (always true for JM).
    #[serde(default = "default_separated")]
    pub separated: bool,
    /// Short hygiene note for the GUI (never includes secrets).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hygiene_note: Option<String>,
}

fn default_separated() -> bool {
    true
}

impl MixdepthBalance {
    pub fn new(
        mixdepth: Mixdepth,
        balance_sats: u64,
        available_sats: u64,
        receive_address: Option<String>,
    ) -> Self {
        Self {
            mixdepth: mixdepth.0,
            label: mixdepth.label(),
            badge: mixdepth.badge(),
            balance_sats,
            available_sats,
            incoming_sats: 0,
            incoming_coin_count: 0,
            receive_address,
            separated: true,
            hygiene_note: Some(format!(
                "Keep {} separate from other mixdepths.",
                mixdepth.label()
            )),
        }
    }
}

/// Wallet-wide balance view with clear mixdepth labeling.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WalletBalanceView {
    pub total_sats: u64,
    pub available_sats: u64,
    /// Wallet-wide unconfirmed incoming sats (sum of pocket incoming).
    #[serde(default)]
    pub incoming_sats: u64,
    pub mixdepths: Vec<MixdepthBalance>,
    /// Sync / backend status text for the UI (never includes secrets).
    pub sync_status: String,
    /// Wallet-level hygiene policy summary for the GUI.
    #[serde(default)]
    pub hygiene_policy: String,
}

impl WalletBalanceView {
    /// Empty view used before the first sync.
    ///
    /// `network` selects the receive-address hint (bc1q on Mainnet, tb1q on
    /// Signet/Testnet, bcrt1q on Regtest).
    pub fn empty(
        mixdepth_count: u32,
        sync_status: impl Into<String>,
        network: bitcoin::Network,
    ) -> Self {
        let mixdepths = (0..mixdepth_count.min(MAX_MIXDEPTH_COUNT))
            .map(|i| MixdepthBalance::new(Mixdepth(i), 0, 0, None))
            .collect();
        Self {
            total_sats: 0,
            available_sats: 0,
            incoming_sats: 0,
            mixdepths,
            sync_status: sync_status.into(),
            hygiene_policy: crate::hygiene::hygiene_policy_summary(network),
        }
    }

    /// Look up one mixdepth row.
    pub fn mixdepth_row(&self, md: Mixdepth) -> Option<&MixdepthBalance> {
        self.mixdepths.iter().find(|m| m.mixdepth == md.0)
    }
}

/// Group coins by mixdepth for GUI lists (logical separation).
///
/// Allocation is bounded by the number of coins present, never by a
/// daemon-supplied mixdepth value. Duplicate outpoints are counted once
/// (highest confirmations wins) and insane values are dropped.
pub fn group_coins_by_mixdepth(coins: &[CoinRef]) -> Vec<(Mixdepth, Vec<CoinRef>)> {
    let mut seen: std::collections::BTreeMap<&str, usize> = std::collections::BTreeMap::new();
    let mut deduped: Vec<CoinRef> = Vec::new();
    for c in coins {
        if c.value_sats == 0 || c.value_sats > MAX_MONEY_SATS {
            continue;
        }
        match seen.get(c.utxo.as_str()) {
            Some(&i) => {
                if c.confirmations > deduped[i].confirmations {
                    deduped[i] = c.clone();
                }
            }
            None => {
                seen.insert(c.utxo.as_str(), deduped.len());
                deduped.push(c.clone());
            }
        }
    }
    let mut groups: std::collections::BTreeMap<u32, Vec<CoinRef>> =
        std::collections::BTreeMap::new();
    for c in deduped {
        groups.entry(c.mixdepth).or_default().push(c);
    }
    groups
        .into_iter()
        .map(|(md, v)| (Mixdepth(md), v))
        .collect()
}


/// Pocket range for a wallet (): UI pocket selectors must be driven
/// by this, never hard-coded 0-4. Default Auto-Mix target 4 clamps to the
/// last pocket on smaller wallets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PocketRange {
    pub min: u32,
    pub max: u32,
    pub count: u32,
    pub default_target: u32,
}

pub fn pocket_range(mixdepth_count: u32) -> PocketRange {
    let count = mixdepth_count.clamp(1, MAX_MIXDEPTH_COUNT);
    PocketRange {
        min: 0,
        max: count - 1,
        count,
        default_target: 4.min(count - 1),
    }
}

/// Saturating total of coin values (): daemon-supplied values can
/// never overflow a balance sum.
pub fn coin_value_total(coins: &[CoinRef]) -> u64 {
    capped_value_sum(coins.iter().map(|c| &c.value_sats))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_are_stable() {
        let md = Mixdepth(2);
        assert_eq!(md.label(), "Mixdepth 2");
        assert_eq!(md.badge(), "MD2");
        assert_eq!(md.next_internal(5).unwrap().0, 3);
        assert_eq!(Mixdepth(4).next_internal(5).unwrap().0, 0);
    }

    #[test]
    fn group_coins_keeps_boundaries() {
        let coins = vec![
            CoinRef {
                utxo: "a:0".into(),
                mixdepth: 0,
                value_sats: 1,
                address: "bc1qa".into(),
                confirmations: 1,
                frozen: false,
                locktime: None,
            },
            CoinRef {
                utxo: "b:0".into(),
                mixdepth: 2,
                value_sats: 2,
                address: "bc1qb".into(),
                confirmations: 1,
                frozen: false,
                locktime: None,
            },
            CoinRef {
                utxo: "c:0".into(),
                mixdepth: 0,
                value_sats: 3,
                address: "bc1qc".into(),
                confirmations: 1,
                frozen: false,
                locktime: None,
            },
        ];
        let groups = group_coins_by_mixdepth(&coins);
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].0 .0, 0);
        assert_eq!(groups[0].1.len(), 2);
        assert_eq!(groups[1].0 .0, 2);
    }

    #[test]
    fn f5_huge_mixdepth_does_not_allocate_by_value() {
        let coin = |utxo: &str, md: u32, v: u64| CoinRef {
            utxo: utxo.into(), mixdepth: md, value_sats: v,
            address: "bc1qa".into(), confirmations: 1, frozen: false, locktime: None
        };
        let groups = group_coins_by_mixdepth(&[
            coin("a:0", 1_000_000, 5),
            coin("a:0", 1_000_000, 5), // duplicate outpoint: once
            coin("b:0", u32::MAX, MAX_MONEY_SATS + 1), // insane value: dropped
            coin("c:0", 0, 7),
        ]);
        assert_eq!(groups.len(), 2);
        assert_eq!(groups.iter().map(|(_, v)| v.len()).sum::<usize>(), 2);
        assert_eq!(Mixdepth(u32::MAX).next_internal(5), None);
        assert_eq!(Mixdepth(4).next_internal(0), None);
        assert!(!Mixdepth(5).is_valid_for(5));
        assert_eq!(capped_value_sum([u64::MAX, u64::MAX].iter()), MAX_MONEY_SATS);
    }
}

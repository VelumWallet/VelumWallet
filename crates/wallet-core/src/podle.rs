//! JoinMarket PoDLE (Proof of Discrete Log Equivalence) eligibility and
//! remaining-attempts inspection.
//!
//! JoinMarket NG tracks used PoDLE commitments in `cmtdata/commitments.json`
//! as a list of lowercase SHA-256 hex digests (`C = SHA256(k * J_i)`).
//! Because `commitments.json` stores only commitment hashes (never outpoints),
//! knowing how many CoinJoin attempts a UTXO has left requires computing
//! `C_i = SHA256(k * J_i)` for `i in 0..max_retries` from the unlocked
//! wallet's derived key `k`.
//!
//! This module is strictly read-only: it never modifies `commitments.json`
//! and never generates or persists new commitments.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use bitcoin::hashes::{sha256, Hash};
use bitcoin::secp256k1::{PublicKey, Scalar, Secp256k1, SecretKey};
use serde::{Deserialize, Serialize};

use crate::addresses::ClassifiedCoin;
use crate::commitment_history::{commitments_path, MAX_COMMITMENTS_BYTES};
use crate::derivation::derive_private_key_bytes;
use crate::error::{Error, Result};
use crate::mixdepth::Mixdepth;
use crate::wallet_file::UnlockedWallet;

/// Default maximum PoDLE commitment indices per UTXO in JoinMarket NG (`taker_utxo_retries`).
pub const DEFAULT_PODLE_MAX_RETRIES: u32 = 3;
/// Default minimum confirmations required for a PoDLE UTXO (`taker_utxo_age`).
pub const DEFAULT_PODLE_MIN_CONFIRMATIONS: u32 = 5;
/// Default minimum UTXO size as a percentage of CoinJoin amount (`taker_utxo_amtpercent`).
pub const DEFAULT_PODLE_MIN_PERCENT: u64 = 20;

/// Standard secp256k1 generator point G (compressed, 33 bytes).
const G_COMPRESSED: [u8; 33] = [
    0x02, 0x79, 0xbe, 0x66, 0x7e, 0xf9, 0xdc, 0xbb, 0xac, 0x55, 0xa0, 0x62, 0x95, 0xce, 0x87, 0x0b,
    0x07, 0x02, 0x9b, 0xfc, 0xdb, 0x2d, 0xce, 0x28, 0xd9, 0x59, 0xf2, 0x81, 0x5b, 0x16, 0xf8, 0x17,
    0x98,
];

/// Standard secp256k1 generator point G (uncompressed, 65 bytes).
const G_UNCOMPRESSED: [u8; 65] = [
    0x04, 0x79, 0xbe, 0x66, 0x7e, 0xf9, 0xdc, 0xbb, 0xac, 0x55, 0xa0, 0x62, 0x95, 0xce, 0x87, 0x0b,
    0x07, 0x02, 0x9b, 0xfc, 0xdb, 0x2d, 0xce, 0x28, 0xd9, 0x59, 0xf2, 0x81, 0x5b, 0x16, 0xf8, 0x17,
    0x98, 0x48, 0x3a, 0xda, 0x77, 0x26, 0xa3, 0xc4, 0x65, 0x5d, 0xa4, 0xfb, 0xfc, 0x0e, 0x11, 0x08,
    0xa8, 0xfd, 0x17, 0xb4, 0x48, 0xa6, 0x85, 0x54, 0x19, 0x9c, 0x47, 0xd0, 0x8f, 0xfb, 0x10, 0xd4,
    0xb8,
];

/// Deterministically generate JoinMarket's Nothing-Up-My-Sleeve (NUMS) point `J_index`.
///
/// Matches `jmcore.podle.generate_nums_point(index)` byte-for-byte.
pub fn generate_nums_point(index: u8) -> Result<PublicKey> {
    let seeds: [&[u8]; 2] = [&G_COMPRESSED, &G_UNCOMPRESSED];
    for g_bytes in seeds {
        let mut buf = Vec::with_capacity(g_bytes.len() + 2);
        buf.extend_from_slice(g_bytes);
        buf.push(index);
        buf.push(0);
        let counter_pos = buf.len() - 1;
        for counter in 0u8..=255 {
            buf[counter_pos] = counter;
            let digest = sha256::Hash::hash(&buf);
            let mut claimed = [0u8; 33];
            claimed[0] = 0x02;
            claimed[1..].copy_from_slice(digest.as_byte_array());
            if let Ok(pk) = PublicKey::from_slice(&claimed) {
                return Ok(pk);
            }
        }
    }
    Err(Error::Config(format!(
        "failed to generate NUMS point for index {index}"
    )))
}

/// Compute the lowercase hex PoDLE commitment `SHA256(k * J_index)` for a 32-byte
/// secret key `k` and NUMS index `index`.
pub fn podle_commitment_hex(secret_key_bytes: &[u8; 32], index: u8) -> Result<String> {
    let secp = Secp256k1::new();
    let sk = SecretKey::from_slice(secret_key_bytes)
        .map_err(|_| Error::Config("invalid secret key for PoDLE".into()))?;
    let j = generate_nums_point(index)?;
    let scalar = Scalar::from(sk);
    let p2 = j
        .mul_tweak(&secp, &scalar)
        .map_err(|_| Error::Config("PoDLE point multiplication failed".into()))?;
    let commitment = sha256::Hash::hash(&p2.serialize());
    Ok(format!("{commitment:x}"))
}

/// Load the set of used lowercase commitment hex strings from `<data_dir>/cmtdata/commitments.json`.
///
/// Returns `Ok(None)` when the file does not exist yet (e.g., before first Mix),
/// and `Ok(Some(set))` when present and valid. Corrupt/unreadable files return
/// `Ok(None)` so callers treat history as unknown rather than crashing read-only views.
pub fn load_used_commitments(jm_data_dir: &Path) -> Option<HashSet<String>> {
    let path = commitments_path(jm_data_dir);
    let meta = path.symlink_metadata().ok()?;
    if meta.file_type().is_symlink() || !meta.is_file() || meta.len() == 0 || meta.len() > MAX_COMMITMENTS_BYTES {
        return None;
    }
    let body = std::fs::read_to_string(&path).ok()?;
    let value: serde_json::Value = serde_json::from_str(&body).ok()?;
    let arr = value.get("used")?.as_array()?;
    let mut set = HashSet::with_capacity(arr.len());
    for item in arr {
        if let Some(s) = item.as_str() {
            set.insert(s.to_ascii_lowercase());
        }
    }
    Some(set)
}

/// Count how many PoDLE commitment indices have been used for a single private key,
/// matching `PoDLEManager.get_utxo_retry_count` (highest `index + 1` found in `used`).
pub fn used_commitment_count(
    secret_key_bytes: &[u8; 32],
    used: &HashSet<String>,
    max_retries: u32,
) -> u32 {
    let limit = max_retries.min(255) as u8;
    for i in (0..limit).rev() {
        if let Ok(hex) = podle_commitment_hex(secret_key_bytes, i) {
            if used.contains(&hex) {
                return u32::from(i) + 1;
            }
        }
    }
    0
}

/// Compute remaining PoDLE mix attempts per UTXO id (`txid:vout`) for all
/// non-bond coins in `coins`.
///
/// Fidelity bonds (P2WSH) are omitted (they cannot generate P2WPKH PoDLE proofs).
pub fn remaining_attempts_by_utxo(
    wallet: &UnlockedWallet,
    coins: &[ClassifiedCoin],
    used: &HashSet<String>,
    max_retries: u32,
) -> HashMap<String, u32> {
    let mut map = HashMap::new();
    let seed = wallet.seed();
    for c in coins {
        if c.coin.is_fidelity_bond() {
            continue;
        }
        if let Ok(sk) = derive_private_key_bytes(
            &seed,
            wallet.network,
            wallet.address_type,
            Mixdepth(c.coin.mixdepth),
            c.change,
            c.index,
        ) {
            let used_count = used_commitment_count(&sk, used, max_retries);
            map.insert(c.coin.utxo.clone(), max_retries.saturating_sub(used_count));
        }
    }
    map
}

/// Why a pocket cannot currently produce a fresh PoDLE commitment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PodleBlockReason {
    /// Confirmed, non-bond coins exist in the pocket, but all eligible-size coins
    /// have used up all PoDLE commitment attempts.
    AttemptsExhausted,
    /// Spendable coins exist, but none have reached the required 5 confirmations yet.
    NeedsConfirmations,
    /// Confirmed coins with unused attempts exist, but none are >= 20% of the mix amount.
    TooSmall,
    /// Pocket has no spendable (unfrozen, non-bond) coins.
    NoSpendableCoins,
}

/// Structured PoDLE preflight result for a pocket before Mix or Auto-Mix.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PodlePocketPreflight {
    pub mixdepth: u32,
    pub eligible: bool,
    pub reason: Option<PodleBlockReason>,
    /// Number of confirmed, unfrozen, non-bond coins meeting size & remaining-attempt rules.
    pub fresh_coin_count: usize,
    /// Number of confirmed, unfrozen, non-bond coins with 0 attempts remaining.
    pub exhausted_coin_count: usize,
    /// UTXO ids (`txid:vout`) of exhausted coins in this pocket.
    pub exhausted_coin_ids: Vec<String>,
    /// Number of unfrozen, non-bond coins with fewer than `min_confirmations`.
    pub unconfirmed_coin_count: usize,
    /// Highest confirmation count among unconfirmed/low-conf coins in this pocket (for "X of 5").
    pub max_confirmations: u32,
    pub required_confirmations: u32,
    /// Minimum single-coin size in sats required for the requested mix amount (20%).
    pub min_coin_sats: u64,
    /// Largest confirmed non-bond coin in this pocket, in sats.
    pub largest_coin_sats: u64,
    /// True when one-click "Refresh coins" can fix the block.
    pub can_refresh: bool,
    /// Calm, plain-language summary when not eligible.
    pub summary: Option<String>,
}

/// Check whether `mixdepth` can produce a fresh PoDLE commitment for `amount_sats`
/// (`0` means sweep / full pocket balance).
pub fn check_pocket_podle_eligibility(
    wallet: &UnlockedWallet,
    coins: &[ClassifiedCoin],
    used: Option<&HashSet<String>>,
    mixdepth: u32,
    amount_sats: u64,
) -> PodlePocketPreflight {
    let min_confs = DEFAULT_PODLE_MIN_CONFIRMATIONS;
    let max_retries = DEFAULT_PODLE_MAX_RETRIES;

    let pocket_coins: Vec<&ClassifiedCoin> = coins
        .iter()
        .filter(|c| c.coin.mixdepth == mixdepth && !c.coin.frozen && !c.coin.is_fidelity_bond())
        .collect();

    if pocket_coins.is_empty() {
        return PodlePocketPreflight {
            mixdepth,
            eligible: false,
            reason: Some(PodleBlockReason::NoSpendableCoins),
            fresh_coin_count: 0,
            exhausted_coin_count: 0,
            exhausted_coin_ids: Vec::new(),
            unconfirmed_coin_count: 0,
            max_confirmations: 0,
            required_confirmations: min_confs,
            min_coin_sats: 0,
            largest_coin_sats: 0,
            can_refresh: false,
            summary: Some(format!(
                "Pocket {mixdepth} has no spendable coins to mix yet."
            )),
        };
    }

    let total_spendable: u64 = pocket_coins.iter().map(|c| c.coin.value_sats).sum();
    let effective_amount = if amount_sats == 0 {
        total_spendable
    } else {
        amount_sats
    };
    let min_coin_sats = effective_amount.saturating_mul(DEFAULT_PODLE_MIN_PERCENT) / 100;

    let attempts_map = used
        .map(|u| remaining_attempts_by_utxo(wallet, coins, u, max_retries))
        .unwrap_or_default();

    let mut fresh_coin_count = 0usize;
    let mut exhausted_coin_ids = Vec::new();
    let mut unconfirmed_coin_count = 0usize;
    let mut max_confirmations = 0u32;
    let mut largest_confirmed_sats = 0u64;
    let mut confirmed_count = 0usize;
    let mut confirmed_with_attempts_too_small = 0usize;

    for c in &pocket_coins {
        if c.coin.confirmations > max_confirmations {
            max_confirmations = c.coin.confirmations;
        }
        if c.coin.confirmations < min_confs {
            unconfirmed_coin_count += 1;
            continue;
        }
        confirmed_count += 1;
        if c.coin.value_sats > largest_confirmed_sats {
            largest_confirmed_sats = c.coin.value_sats;
        }
        let rem = attempts_map
            .get(&c.coin.utxo)
            .copied()
            .unwrap_or(max_retries);
        if rem == 0 {
            exhausted_coin_ids.push(c.coin.utxo.clone());
            continue;
        }
        if c.coin.value_sats < min_coin_sats {
            confirmed_with_attempts_too_small += 1;
            continue;
        }
        fresh_coin_count += 1;
    }

    if fresh_coin_count > 0 {
        return PodlePocketPreflight {
            mixdepth,
            eligible: true,
            reason: None,
            fresh_coin_count,
            exhausted_coin_count: exhausted_coin_ids.len(),
            exhausted_coin_ids,
            unconfirmed_coin_count,
            max_confirmations,
            required_confirmations: min_confs,
            min_coin_sats,
            largest_coin_sats: largest_confirmed_sats,
            can_refresh: false,
            summary: None,
        };
    }

    // Not eligible — pick the most actionable reason.
    if confirmed_count == 0 {
        return PodlePocketPreflight {
            mixdepth,
            eligible: false,
            reason: Some(PodleBlockReason::NeedsConfirmations),
            fresh_coin_count: 0,
            exhausted_coin_count: 0,
            exhausted_coin_ids: Vec::new(),
            unconfirmed_coin_count,
            max_confirmations,
            required_confirmations: min_confs,
            min_coin_sats,
            largest_coin_sats: 0,
            can_refresh: false,
            summary: Some(format!(
                "Waiting for confirmations ({max_confirmations} of {min_confs}) before these coins can mix."
            )),
        };
    }

    if !exhausted_coin_ids.is_empty() && confirmed_with_attempts_too_small == 0 {
        return PodlePocketPreflight {
            mixdepth,
            eligible: false,
            reason: Some(PodleBlockReason::AttemptsExhausted),
            fresh_coin_count: 0,
            exhausted_coin_count: exhausted_coin_ids.len(),
            exhausted_coin_ids,
            unconfirmed_coin_count,
            max_confirmations,
            required_confirmations: min_confs,
            min_coin_sats,
            largest_coin_sats: largest_confirmed_sats,
            can_refresh: true,
            summary: Some(
                "These coins need a quick refresh before they can mix again.".to_string(),
            ),
        };
    }

    if confirmed_with_attempts_too_small > 0 {
        return PodlePocketPreflight {
            mixdepth,
            eligible: false,
            reason: Some(PodleBlockReason::TooSmall),
            fresh_coin_count: 0,
            exhausted_coin_count: exhausted_coin_ids.len(),
            exhausted_coin_ids,
            unconfirmed_coin_count,
            max_confirmations,
            required_confirmations: min_confs,
            min_coin_sats,
            largest_coin_sats: largest_confirmed_sats,
            can_refresh: confirmed_count >= 2 && total_spendable >= min_coin_sats,
            summary: Some(format!(
                "Each coin needs to be at least {min_coin_sats} sats (20% of the mix amount). Try a smaller amount or refresh coins to combine them."
            )),
        };
    }

    PodlePocketPreflight {
        mixdepth,
        eligible: false,
        reason: Some(PodleBlockReason::AttemptsExhausted),
        fresh_coin_count: 0,
        exhausted_coin_count: exhausted_coin_ids.len(),
        exhausted_coin_ids,
        unconfirmed_coin_count,
        max_confirmations,
        required_confirmations: min_confs,
        min_coin_sats,
        largest_coin_sats: largest_confirmed_sats,
        can_refresh: confirmed_count > 0,
        summary: Some(
            "These coins need a quick refresh before they can mix again.".to_string(),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mixdepth::CoinRef;
    use bitcoin::Network;
    use tempfile::tempdir;

    #[test]
    fn nums_points_match_joinmarket_test_vectors() {
        let vectors: &[(u8, &str)] = &[
            (0, "0296f47ec8e6d6a9c3379c2ce983a6752bcfa88d46f2a6ffe0dd12c9ae76d01a1f"),
            (1, "023f9976b86d3f1426638da600348d96dc1f1eb0bd5614cc50db9e9a067c0464a2"),
            (5, "02bbc5c4393395a38446e2bd4d638b7bfd864afb5ffaf4bed4caf797df0e657434"),
            (9, "021b739f21b981c2dcbaf9af4d89223a282939a92aee079e94a46c273759e5b42e"),
            (100, "02aacc3145d04972d0527c4458629d328219feda92bef6ef6025878e3a252e105a"),
            (255, "02a0a8694820c794852110e5939a2c03f8482f81ed57396042c6b34557f6eb430a"),
        ];
        for (idx, expected_hex) in vectors {
            let pk = generate_nums_point(*idx).expect("NUMS point");
            let actual: String = pk.serialize().iter().map(|b| format!("{b:02x}")).collect();
            assert_eq!(actual, *expected_hex, "NUMS mismatch for index {idx}");
        }
    }

    #[test]
    fn commitment_retry_count_and_preflight_detect_exhausted_coins() {
        let td = tempdir().unwrap();
        let wallet = UnlockedWallet::recover(
            &td.path().join("w.enc"),
            "Correct-Horse-Test-Pass-99!",
            "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about",
            Network::Signet,
            5,
        )
        .unwrap();
        let seed = wallet.seed();
        let sk = derive_private_key_bytes(
            &seed,
            wallet.network,
            wallet.address_type,
            Mixdepth(0),
            false,
            0,
        )
        .unwrap();

        let c0 = podle_commitment_hex(&sk, 0).unwrap();
        let c1 = podle_commitment_hex(&sk, 1).unwrap();
        let c2 = podle_commitment_hex(&sk, 2).unwrap();

        let coin = ClassifiedCoin {
            coin: CoinRef {
                utxo: "1111111111111111111111111111111111111111111111111111111111111111:0".into(),
                address: "tb1qtest0".into(),
                value_sats: 100_000,
                confirmations: 10,
                mixdepth: 0,
                frozen: false,
                locktime: None,
            },
            change: false,
            index: 0,
        };

        // Empty history -> 3 remaining, eligible
        let empty = HashSet::new();
        let p0 = check_pocket_podle_eligibility(&wallet, &[coin.clone()], Some(&empty), 0, 100_000);
        assert!(p0.eligible);
        assert_eq!(p0.fresh_coin_count, 1);

        // 2 used -> 1 remaining, still eligible
        let used2: HashSet<String> = [c0.clone(), c1.clone()].into_iter().collect();
        let rem2 = remaining_attempts_by_utxo(&wallet, &[coin.clone()], &used2, 3);
        assert_eq!(rem2.get(&coin.coin.utxo), Some(&1));

        // 3 used -> 0 remaining, exhausted & refreshable
        let used3: HashSet<String> = [c0, c1, c2].into_iter().collect();
        let p3 = check_pocket_podle_eligibility(&wallet, &[coin.clone()], Some(&used3), 0, 100_000);
        assert!(!p3.eligible);
        assert_eq!(p3.reason, Some(PodleBlockReason::AttemptsExhausted));
        assert!(p3.can_refresh);
        assert_eq!(p3.exhausted_coin_count, 1);
    }

    #[test]
    fn preflight_detects_low_confirmations_and_too_small() {
        let td = tempdir().unwrap();
        let wallet = UnlockedWallet::recover(
            &td.path().join("w.enc"),
            "Correct-Horse-Test-Pass-99!",
            "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about",
            Network::Signet,
            5,
        )
        .unwrap();

        let low_conf = ClassifiedCoin {
            coin: CoinRef {
                utxo: "2222222222222222222222222222222222222222222222222222222222222222:0".into(),
                address: "tb1qtest1".into(),
                value_sats: 100_000,
                confirmations: 2,
                mixdepth: 0,
                frozen: false,
                locktime: None,
            },
            change: false,
            index: 0,
        };
        let p_conf = check_pocket_podle_eligibility(&wallet, &[low_conf], None, 0, 100_000);
        assert!(!p_conf.eligible);
        assert_eq!(p_conf.reason, Some(PodleBlockReason::NeedsConfirmations));
        assert_eq!(p_conf.max_confirmations, 2);

        let small_coin = ClassifiedCoin {
            coin: CoinRef {
                utxo: "3333333333333333333333333333333333333333333333333333333333333333:0".into(),
                address: "tb1qtest2".into(),
                value_sats: 15_000,
                confirmations: 10,
                mixdepth: 0,
                frozen: false,
                locktime: None,
            },
            change: false,
            index: 1,
        };
        let p_small = check_pocket_podle_eligibility(&wallet, &[small_coin], None, 0, 100_000);
        assert!(!p_small.eligible);
        assert_eq!(p_small.reason, Some(PodleBlockReason::TooSmall));
        assert_eq!(p_small.min_coin_sats, 20_000);
    }
}

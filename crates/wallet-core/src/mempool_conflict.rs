//! Drop replaced / conflicted mempool outputs that Neutrino still lists as UTXOs.
//!
//! Neutrino can retain unconfirmed transactions that spent an input later
//! confirmed in a different transaction (RBF / faucet replacements). Those
//! ghost outputs must not appear as coins, inflate totals, or trigger reuse
//! warnings. Detection uses local Neutrino transaction history only.

use std::collections::HashSet;

use bitcoin::consensus::encode::deserialize_hex;
use bitcoin::Transaction;

use crate::addresses::ClassifiedCoin;
use crate::neutrino_client::{NeutrinoTxRecord, NeutrinoUtxo};

/// Result of filtering conflicted mempool coins / UTXOs.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ConflictFilterReport {
    /// How many unconfirmed outputs were dropped as conflicts.
    pub dropped: usize,
    /// Txids of creating transactions that conflicted with a confirmed spend.
    pub dropped_txids: Vec<String>,
    /// Unconfirmed outputs kept because their inputs are not spent by any
    /// confirmed transaction in the local history (or hex was unavailable).
    pub kept_unconfirmed: usize,
}

/// Parse `txid:vout` outpoints spent by a raw transaction hex.
///
/// Returns `None` when the hex cannot be decoded as a bitcoin transaction.
/// Bounds on daemon-supplied history so a hostile/buggy daemon cannot make
/// filtering allocate without limit.
pub const MAX_HISTORY_RECORDS: usize = 50_000;
pub const MAX_TX_HEX_CHARS: usize = 2_000_000;
pub const MAX_TX_INPUTS: usize = 10_000;

pub fn input_outpoints_from_hex(hex: &str) -> Option<Vec<String>> {
    let hex = hex.trim();
    if hex.is_empty() || hex.len() > MAX_TX_HEX_CHARS {
        return None;
    }
    let tx: Transaction = deserialize_hex(hex).ok()?;
    if tx.input.len() > MAX_TX_INPUTS {
        return None;
    }
    Some(
        tx.input
            .iter()
            .map(|tin| {
                format!(
                    "{}:{}",
                    tin.previous_output.txid, tin.previous_output.vout
                )
            })
            .collect(),
    )
}

/// Txid of a classified coin / Neutrino UTXO id (`txid:vout`).
fn txid_of_utxo_id(utxo: &str) -> &str {
    utxo.split_once(':').map(|(t, _)| t).unwrap_or(utxo)
}

/// Dedupe history by txid, preferring a confirmed record over unconfirmed.
fn deduped_history(history: &[NeutrinoTxRecord]) -> Vec<&NeutrinoTxRecord> {
    let mut by_txid: std::collections::BTreeMap<&str, &NeutrinoTxRecord> =
        std::collections::BTreeMap::new();
    for rec in history.iter().take(MAX_HISTORY_RECORDS) {
        match by_txid.get(rec.txid.as_str()) {
            Some(prev) if prev.is_confirmed() || !rec.is_confirmed() => {}
            _ => {
                by_txid.insert(rec.txid.as_str(), rec);
            }
        }
    }
    by_txid.into_values().collect()
}

/// Unconfirmed txids that cannot be trusted as live (B12):
/// - spends an outpoint a confirmed tx spent, or
/// - is one of two+ unconfirmed txs spending the same outpoint (RBF pair:
///   neither is provably the live one, so hide both output sets; the shared
///   input coin itself stays visible), or
/// - spends an output of such a tx (descendant of a dead tx), transitively.
pub fn conflicted_unconfirmed_txids(history: &[NeutrinoTxRecord]) -> HashSet<String> {
    let records = deduped_history(history);
    let confirmed_spent: HashSet<String> = records
        .iter()
        .filter(|r| r.is_confirmed())
        .filter_map(|r| input_outpoints_from_hex(&r.hex))
        .flatten()
        .collect();
    // txid -> inputs, for unconfirmed records with parseable hex.
    let mut unconfirmed: Vec<(&str, Vec<String>)> = Vec::new();
    for rec in &records {
        if rec.is_confirmed() {
            continue;
        }
        if let Some(inputs) = input_outpoints_from_hex(&rec.hex) {
            unconfirmed.push((rec.txid.as_str(), inputs));
        }
    }
    let mut bad: HashSet<String> = HashSet::new();
    // Seed: conflict with a confirmed spend.
    for (txid, inputs) in &unconfirmed {
        if inputs.iter().any(|o| confirmed_spent.contains(o)) {
            bad.insert((*txid).to_string());
        }
    }
    // Seed: RBF pairs among unconfirmed txs.
    let mut spenders: std::collections::HashMap<&str, Vec<&str>> =
        std::collections::HashMap::new();
    for (txid, inputs) in &unconfirmed {
        for o in inputs {
            spenders.entry(o.as_str()).or_default().push(txid);
        }
    }
    for txids in spenders.values() {
        let mut uniq: Vec<&str> = txids.clone();
        uniq.sort_unstable();
        uniq.dedup();
        if uniq.len() > 1 {
            for t in uniq {
                bad.insert(t.to_string());
            }
        }
    }
    // Propagate to descendants until stable (bounded by record count).
    loop {
        let mut grew = false;
        for (txid, inputs) in &unconfirmed {
            if bad.contains(*txid) {
                continue;
            }
            let dead_parent = inputs.iter().any(|o| {
                o.split_once(':')
                    .map(|(parent, _)| bad.contains(parent))
                    .unwrap_or(false)
            });
            if dead_parent {
                bad.insert((*txid).to_string());
                grew = true;
            }
        }
        if !grew {
            break;
        }
    }
    bad
}

/// Outpoints spent by a confirmed transaction, or by an unconfirmed
/// transaction that is not itself a replaced mempool conflict.
///
/// Neutrino can keep listing a confirmed coin after this wallet spends it
/// in a transaction that is still unconfirmed. Those coins are already gone
/// and must not inflate the balance or stay selectable.
fn spent_outpoints_still_listed(history: &[NeutrinoTxRecord]) -> HashSet<String> {
    spent_outpoint_hiders(history, &HashSet::new())
        .into_keys()
        .collect()
}

/// Outpoint -> (hiding txid, hiding tx is confirmed).
///
/// A live unconfirmed spend hides its input (the coin is committed), but
/// the hiding txid is surfaced so the UI can show *why* a coin is hidden
/// and offer a recheck/release for a stale pending tx (B13). Txids in
/// `released_pending` (user/rescan confirmed they are dead) do not hide.
pub fn spent_outpoint_hiders(
    history: &[NeutrinoTxRecord],
    released_pending: &HashSet<String>,
) -> std::collections::BTreeMap<String, (String, bool)> {
    let conflicted = conflicted_unconfirmed_txids(history);
    let mut spent = std::collections::BTreeMap::new();
    for rec in deduped_history(history) {
        let confirmed = rec.is_confirmed();
        if !confirmed
            && (conflicted.contains(&rec.txid) || released_pending.contains(&rec.txid))
        {
            continue;
        }
        if let Some(inputs) = input_outpoints_from_hex(&rec.hex) {
            for o in inputs {
                // A confirmed hider wins over an unconfirmed one.
                match spent.get(&o) {
                    Some((_, true)) if !confirmed => {}
                    _ => {
                        spent.insert(o, (rec.txid.clone(), confirmed));
                    }
                }
            }
        }
    }
    spent
}

/// A coin hidden because history shows it spent, with the reason.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HiddenSpentCoin {
    pub utxo: String,
    pub hiding_txid: String,
    /// False = hidden only by an unconfirmed (possibly stale) tx.
    pub hiding_confirmed: bool,
}

/// List coins that [`drop_coins_spent_by_history`] would hide, with reasons.
pub fn hidden_spent_coins(
    coins: &[ClassifiedCoin],
    history: &[NeutrinoTxRecord],
) -> Vec<HiddenSpentCoin> {
    let hiders = spent_outpoint_hiders(history, &HashSet::new());
    coins
        .iter()
        .filter_map(|c| {
            hiders.get(&c.coin.utxo).map(|(txid, confirmed)| HiddenSpentCoin {
                utxo: c.coin.utxo.clone(),
                hiding_txid: txid.clone(),
                hiding_confirmed: *confirmed,
            })
        })
        .collect()
}

/// Like [`drop_coins_spent_by_history`], but pending txids the caller has
/// verified dead (mempool recheck / rescan) no longer hide their inputs.
pub fn drop_coins_spent_by_history_releasing(
    coins: Vec<ClassifiedCoin>,
    history: &[NeutrinoTxRecord],
    released_pending: &HashSet<String>,
) -> (Vec<ClassifiedCoin>, usize) {
    let spent: HashSet<String> = spent_outpoint_hiders(history, released_pending)
        .into_keys()
        .collect();
    let mut dropped = 0usize;
    let mut seen = HashSet::new();
    let kept = coins
        .into_iter()
        .filter(|c| {
            if !seen.insert(c.coin.utxo.clone()) {
                return false; // duplicate row
            }
            if spent.contains(&c.coin.utxo) {
                dropped += 1;
                false
            } else {
                true
            }
        })
        .collect();
    (kept, dropped)
}

/// Drop Neutrino UTXOs that local history shows as already spent.
pub fn drop_utxos_spent_by_history(
    utxos: Vec<NeutrinoUtxo>,
    history: &[NeutrinoTxRecord],
) -> (Vec<NeutrinoUtxo>, usize) {
    let spent = spent_outpoints_still_listed(history);
    if spent.is_empty() {
        return (utxos, 0);
    }
    let mut dropped = 0usize;
    let kept = utxos
        .into_iter()
        .filter(|u| {
            let id = format!("{}:{}", u.txid, u.vout);
            if spent.contains(&id) {
                dropped += 1;
                false
            } else {
                true
            }
        })
        .collect();
    (kept, dropped)
}

/// Drop classified coins that local history shows as already spent.
pub fn drop_coins_spent_by_history(
    coins: Vec<ClassifiedCoin>,
    history: &[NeutrinoTxRecord],
) -> (Vec<ClassifiedCoin>, usize) {
    let spent = spent_outpoints_still_listed(history);
    if spent.is_empty() {
        return (coins, 0);
    }
    let mut dropped = 0usize;
    let kept = coins
        .into_iter()
        .filter(|c| {
            if spent.contains(&c.coin.utxo) {
                dropped += 1;
                false
            } else {
                true
            }
        })
        .collect();
    (kept, dropped)
}

/// Drop Neutrino UTXOs whose creating tx is an unconfirmed conflict.
pub fn filter_conflicted_mempool_utxos(
    utxos: Vec<NeutrinoUtxo>,
    history: &[NeutrinoTxRecord],
) -> (Vec<NeutrinoUtxo>, ConflictFilterReport) {
    let bad = conflicted_unconfirmed_txids(history);
    let mut report = ConflictFilterReport::default();
    let mut kept = Vec::with_capacity(utxos.len());
    for u in utxos {
        let unconfirmed = u.height == 0;
        if unconfirmed && bad.contains(&u.txid) {
            report.dropped += 1;
            if !report.dropped_txids.iter().any(|t| t == &u.txid) {
                report.dropped_txids.push(u.txid.clone());
            }
            continue;
        }
        if unconfirmed {
            report.kept_unconfirmed += 1;
        }
        kept.push(u);
    }
    (kept, report)
}

/// Drop classified coins whose creating tx is an unconfirmed conflict.
///
/// Confirmed coins are always kept. Genuine unconfirmed receives whose inputs
/// are not spent by any confirmed local tx stay listed (caller excludes them
/// from Available / spendable).
pub fn filter_conflicted_mempool_coins(
    coins: Vec<ClassifiedCoin>,
    history: &[NeutrinoTxRecord],
) -> (Vec<ClassifiedCoin>, ConflictFilterReport) {
    let bad = conflicted_unconfirmed_txids(history);
    let mut report = ConflictFilterReport::default();
    let mut kept = Vec::with_capacity(coins.len());
    for c in coins {
        let txid = txid_of_utxo_id(&c.coin.utxo);
        let unconfirmed = c.coin.confirmations == 0;
        if unconfirmed && bad.contains(txid) {
            report.dropped += 1;
            if !report.dropped_txids.iter().any(|t| t == txid) {
                report.dropped_txids.push(txid.to_string());
            }
            continue;
        }
        if unconfirmed {
            report.kept_unconfirmed += 1;
        }
        kept.push(c);
    }
    (kept, report)
}

/// Outcome of merging JoinMarket frozen state onto classified coins.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FrozenMergeReport {
    pub frozen: usize,
    pub unfrozen: usize,
    /// Confirmed coins JoinMarket does not list at all (authoritative mode:
    /// frozen, because direct-send cannot spend what JM does not know).
    pub unknown_frozen: usize,
}

/// Merge JoinMarket `frozen` flags onto coins that survived conflict filtering.
///
/// JM may still list ghost UTXOs; those are ignored because they are not in
/// `coins`. Matching is by `txid:vout`. A coin JM lists as unfrozen is
/// unfrozen here too (JM is the source of truth for freeze state, B6).
pub fn apply_jm_frozen_flags(coins: &mut [ClassifiedCoin], jm_utxos: &[crate::jm_client::JmUtxo]) {
    let _ = merge_jm_frozen_flags(coins, jm_utxos, false);
}

/// Authoritative B6 merge for the sync path: after JM unlock, call with the
/// JM UTXO list. Confirmed coins JM does not list are frozen (unknown freeze
/// state must fail closed, never look spendable). Unconfirmed coins are
/// already excluded from Available and are left as-is.
pub fn apply_jm_frozen_flags_authoritative(
    coins: &mut [ClassifiedCoin],
    jm_utxos: &[crate::jm_client::JmUtxo],
) -> FrozenMergeReport {
    merge_jm_frozen_flags(coins, jm_utxos, true)
}

fn merge_jm_frozen_flags(
    coins: &mut [ClassifiedCoin],
    jm_utxos: &[crate::jm_client::JmUtxo],
    authoritative: bool,
) -> FrozenMergeReport {
    // Duplicate JM rows: frozen wins.
    let mut jm_frozen: std::collections::HashMap<&str, bool> =
        std::collections::HashMap::new();
    let mut jm_locktime: std::collections::HashMap<&str, Option<String>> =
        std::collections::HashMap::new();
    for u in jm_utxos {
        let e = jm_frozen.entry(u.utxo.as_str()).or_insert(u.frozen);
        *e = *e || u.frozen;
        if u.is_fidelity_bond() {
            jm_locktime.insert(u.utxo.as_str(), u.locktime.clone());
        }
    }
    let mut report = FrozenMergeReport::default();
    for c in coins.iter_mut() {
        if let Some(lt) = jm_locktime.get(c.coin.utxo.as_str()) {
            c.coin.locktime = lt.clone();
        }
        match jm_frozen.get(c.coin.utxo.as_str()) {
            Some(&frozen) => {
                c.coin.frozen = frozen;
                if frozen {
                    report.frozen += 1;
                } else {
                    report.unfrozen += 1;
                }
            }
            None if authoritative && c.coin.confirmations > 0 => {
                c.coin.frozen = true;
                report.unknown_frozen += 1;
            }
            None => {}
        }
    }
    report
}

/// Helper used by unit tests to build a minimal raw tx hex.
#[cfg(test)]
pub fn test_tx_hex(prev_txid: &str, prev_vout: u32, value_sats: u64) -> (String, String) {
    use bitcoin::absolute::LockTime;
    use bitcoin::consensus::encode::serialize_hex;
    use bitcoin::transaction::{OutPoint, TxIn, TxOut, Version};
    use bitcoin::{Amount, ScriptBuf, Sequence, Txid, Witness};

    let prev: Txid = prev_txid.parse().expect("txid");
    let tx = Transaction {
        version: Version::TWO,
        lock_time: LockTime::ZERO,
        input: vec![TxIn {
            previous_output: OutPoint {
                txid: prev,
                vout: prev_vout,
            },
            script_sig: ScriptBuf::new(),
            sequence: Sequence::ENABLE_RBF_NO_LOCKTIME,
            witness: Witness::new(),
        }],
        output: vec![TxOut {
            value: Amount::from_sat(value_sats),
            script_pubkey: ScriptBuf::new(),
        }],
    };
    let txid = tx.compute_txid().to_string();
    let hex = serialize_hex(&tx);
    (txid, hex)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mixdepth::CoinRef;
    use crate::neutrino_client::NeutrinoTxRecord;

    fn coin(utxo: &str, value: u64, conf: u32) -> ClassifiedCoin {
        ClassifiedCoin {
            coin: CoinRef {
                utxo: utxo.into(),
                mixdepth: 0,
                value_sats: value,
                address: "tb1qtest".into(),
                confirmations: conf,
                frozen: false,
                locktime: None,
            },
            change: false,
            index: 0,
        }
    }

    fn rec(txid: &str, hex: &str, confirmed: bool, height: u64) -> NeutrinoTxRecord {
        NeutrinoTxRecord {
            txid: txid.into(),
            hex: hex.into(),
            height,
            confirmed,
            addresses: vec!["tb1qtest".into()],
            direction: "receive".into(),
        }
    }

    /// 16 conflicting unconfirmed replacements + 4 confirmed outputs → 789_025.
    #[test]
    fn drops_sixteen_rbf_ghosts_keeps_four_confirmed() {
        // Shared input spent by the confirmed faucet batch and every ghost.
        let shared_prev =
            "9de92f1ff148b7d947bb087c299205c48516faa9221638a9b9902785df146a8c";
        let (conf_big_txid, conf_big_hex) = test_tx_hex(shared_prev, 0, 754_564);
        // Three other confirmed receives spend unrelated inputs.
        let (c1, h1) = test_tx_hex(
            "7863b2cf49df5c33517a61ae0cb55bbab358ab3e8f08e39b774c0df756605a46",
            1,
            10_000,
        );
        let (c2, h2) = test_tx_hex(
            "94e90c3f913e83659c454e84406068e442b40d3386e5e83a503fc81ac2f3f38c",
            0,
            14_461,
        );
        let (c3, h3) = test_tx_hex(
            "bd998ce0e5127cfef716981bbc77aec05960b17a549e5b4232e28faa83b38d17",
            0,
            10_000,
        );

        let mut history = vec![
            rec(&c1, &h1, true, 334407),
            rec(&c2, &h2, true, 334408),
            rec(&conf_big_txid, &conf_big_hex, true, 334410),
            rec(&c3, &h3, true, 334410),
        ];
        let mut coins = vec![
            coin(&format!("{c1}:0"), 10_000, 6),
            coin(&format!("{c2}:0"), 14_461, 5),
            coin(&format!("{conf_big_txid}:0"), 754_564, 3),
            coin(&format!("{c3}:0"), 10_000, 3),
        ];
        // 16 unconfirmed replacements of the same shared input.
        for i in 0..16u64 {
            let (txid, hex) = test_tx_hex(shared_prev, 0, 900_000 + i);
            history.push(rec(&txid, &hex, false, 0));
            coins.push(coin(&format!("{txid}:0"), 900_000 + i, 0));
        }

        assert_eq!(coins.len(), 20);
        let (filtered, report) = filter_conflicted_mempool_coins(coins, &history);
        assert_eq!(report.dropped, 16);
        assert_eq!(filtered.len(), 4);
        let total: u64 = filtered.iter().map(|c| c.coin.value_sats).sum();
        assert_eq!(total, 789_025);
        let spendable: u64 = filtered
            .iter()
            .filter(|c| !c.coin.frozen && c.coin.confirmations > 0)
            .map(|c| c.coin.value_sats)
            .sum();
        assert_eq!(spendable, 789_025);
        // Hygiene reuse must not count ghosts — only the 4 confirmed on one address.
        let flat: Vec<_> = filtered.iter().map(|c| c.coin.clone()).collect();
        let reuse = crate::addresses::find_reuse(&flat);
        assert_eq!(reuse.len(), 1);
        assert_eq!(reuse[0].utxos.len(), 4);
        assert_eq!(reuse[0].total_sats, 789_025);
    }

    #[test]
    fn keeps_non_conflicting_unconfirmed_receive() {
        let (conf_txid, conf_hex) = test_tx_hex(
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            0,
            50_000,
        );
        let (unc_txid, unc_hex) = test_tx_hex(
            "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
            1,
            12_345,
        );
        let history = vec![
            rec(&conf_txid, &conf_hex, true, 100),
            rec(&unc_txid, &unc_hex, false, 0),
        ];
        let coins = vec![
            coin(&format!("{conf_txid}:0"), 50_000, 3),
            coin(&format!("{unc_txid}:0"), 12_345, 0),
        ];
        let (filtered, report) = filter_conflicted_mempool_coins(coins, &history);
        assert_eq!(report.dropped, 0);
        assert_eq!(report.kept_unconfirmed, 1);
        assert_eq!(filtered.len(), 2);
        assert_eq!(filtered[1].coin.confirmations, 0);
        assert_eq!(filtered[1].coin.value_sats, 12_345);
    }

    #[test]
    fn utxo_filter_matches_coin_filter() {
        let shared = "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc";
        let (conf_txid, conf_hex) = test_tx_hex(shared, 0, 1_000);
        let (ghost_txid, ghost_hex) = test_tx_hex(shared, 0, 2_000);
        let history = vec![
            rec(&conf_txid, &conf_hex, true, 10),
            rec(&ghost_txid, &ghost_hex, false, 0),
        ];
        let utxos = vec![
            NeutrinoUtxo {
                txid: conf_txid.clone(),
                vout: 0,
                value: 1_000,
                address: "tb1qa".into(),
                height: 10,
            },
            NeutrinoUtxo {
                txid: ghost_txid.clone(),
                vout: 0,
                value: 2_000,
                address: "tb1qa".into(),
                height: 0,
            },
        ];
        let (kept, report) = filter_conflicted_mempool_utxos(utxos, &history);
        assert_eq!(report.dropped, 1);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].txid, conf_txid);
    }

    #[test]
    fn apply_jm_frozen_only_touches_surviving_coins() {
        let mut coins = vec![coin("aa:0", 100, 3), coin("bb:0", 50, 3)];
        let jm = vec![
            crate::jm_client::JmUtxo {
                utxo: "aa:0".into(),
                address: "tb1q".into(),
                path: String::new(),
                label: String::new(),
                value: 100,
                tries: 0,
                tries_remaining: 0,
                external: true,
                mixdepth: 0,
                confirmations: 3,
                frozen: true,
                locktime: None,
            },
            // Ghost JM still lists — ignored because not in coins.
            crate::jm_client::JmUtxo {
                utxo: "ghost:0".into(),
                address: "tb1q".into(),
                path: String::new(),
                label: String::new(),
                value: 9_999_999,
                tries: 0,
                tries_remaining: 0,
                external: true,
                mixdepth: 0,
                confirmations: 0,
                frozen: false,
                locktime: None,
            },
        ];
        apply_jm_frozen_flags(&mut coins, &jm);
        assert!(coins[0].coin.frozen);
        assert!(!coins[1].coin.frozen);
        assert_eq!(coins.len(), 2);
    }

    #[test]
    fn drops_confirmed_coin_spent_by_unconfirmed_coinjoin() {
        let prev = "a10513ff4e49b8331360ee221bf5b63f72459e435e2a9a77bdd0cddc1bd351ac";
        let (spend_txid, spend_hex) = test_tx_hex(prev, 3, 500_000);
        let history = vec![rec(&spend_txid, &spend_hex, false, 0)];
        let coins = vec![
            coin(&format!("{prev}:3"), 767_798, 59),
            coin("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb:0", 2_666, 40),
            coin(&format!("{spend_txid}:0"), 500_000, 0),
        ];
        let (filtered, dropped) = drop_coins_spent_by_history(coins, &history);
        assert_eq!(dropped, 1);
        assert_eq!(filtered.len(), 2);
        assert!(filtered.iter().all(|c| c.coin.utxo != format!("{prev}:3")));
        let total: u64 = filtered.iter().map(|c| c.coin.value_sats).sum();
        assert_eq!(total, 502_666);
    }

    #[test]
    fn keeps_coin_when_only_a_conflicted_unconfirmed_tx_spends_it() {
        // A confirmed spend already removed the shared input from the chain.
        // If a stale list still showed that input, a replaced unconfirmed tx
        // must not be the reason we hide a different live coin. Here the
        // confirmed spend itself is what marks the input spent.
        let shared = "9de92f1ff148b7d947bb087c299205c48516faa9221638a9b9902785df146a8c";
        let (conf_txid, conf_hex) = test_tx_hex(shared, 0, 754_564);
        let (ghost_txid, ghost_hex) = test_tx_hex(shared, 0, 900_000);
        let history = vec![
            rec(&conf_txid, &conf_hex, true, 334410),
            rec(&ghost_txid, &ghost_hex, false, 0),
        ];
        let coins = vec![
            coin(&format!("{shared}:0"), 800_000, 4),
            coin(&format!("{conf_txid}:0"), 754_564, 3),
        ];
        let (filtered, dropped) = drop_coins_spent_by_history(coins, &history);
        assert_eq!(dropped, 1);
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].coin.value_sats, 754_564);
    }

    #[test]
    fn b12_rbf_pair_both_hidden_input_coin_visible() {
        let prev = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        let (t1, h1) = test_tx_hex(prev, 0, 10_000);
        let (t2, h2) = test_tx_hex(prev, 0, 9_000);
        let history = vec![rec(&t1, &h1, false, 0), rec(&t2, &h2, false, 0)];
        let coins = vec![
            coin(&format!("{prev}:0"), 20_000, 5),
            coin(&format!("{t1}:0"), 10_000, 0),
            coin(&format!("{t2}:0"), 9_000, 0),
        ];
        let (kept, report) = filter_conflicted_mempool_coins(coins, &history);
        assert_eq!(report.dropped, 2, "both RBF outputs hidden");
        assert_eq!(kept.len(), 1);
        // Neither dead tx hides the shared input coin.
        let (kept, dropped) = drop_coins_spent_by_history(kept, &history);
        assert_eq!(dropped, 0);
        assert_eq!(kept.len(), 1);
    }

    #[test]
    fn b12_descendant_of_conflicted_parent_hidden() {
        let shared = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
        let (conf_txid, conf_hex) = test_tx_hex(shared, 0, 5_000);
        let (ghost_txid, ghost_hex) = test_tx_hex(shared, 0, 6_000);
        let (child_txid, child_hex) = test_tx_hex(&ghost_txid, 0, 5_500);
        let history = vec![
            rec(&conf_txid, &conf_hex, true, 100),
            rec(&ghost_txid, &ghost_hex, false, 0),
            rec(&child_txid, &child_hex, false, 0),
        ];
        let coins = vec![
            coin(&format!("{conf_txid}:0"), 5_000, 3),
            coin(&format!("{child_txid}:0"), 5_500, 0),
        ];
        let (kept, report) = filter_conflicted_mempool_coins(coins, &history);
        assert_eq!(report.dropped, 1);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].coin.value_sats, 5_000);
    }

    #[test]
    fn b13_hidden_coin_reason_and_release() {
        let prev = "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc";
        let (spend_txid, spend_hex) = test_tx_hex(prev, 1, 7_000);
        let history = vec![rec(&spend_txid, &spend_hex, false, 0)];
        let coins = vec![coin(&format!("{prev}:1"), 8_000, 9)];
        let hidden = hidden_spent_coins(&coins, &history);
        assert_eq!(hidden.len(), 1);
        assert_eq!(hidden[0].hiding_txid, spend_txid);
        assert!(!hidden[0].hiding_confirmed);
        // Once verified dead, releasing the pending tx makes the coin visible.
        let released: HashSet<String> = [spend_txid].into_iter().collect();
        let (kept, dropped) =
            drop_coins_spent_by_history_releasing(coins, &history, &released);
        assert_eq!((kept.len(), dropped), (1, 0));
    }

    #[test]
    fn b6_authoritative_frozen_merge_fails_closed() {
        let mut coins = vec![coin("aa:0", 100, 3), coin("bb:0", 50, 3), coin("cc:0", 10, 0)];
        coins[0].coin.frozen = false;
        let jm = vec![crate::jm_client::JmUtxo {
            utxo: "aa:0".into(), address: "tb1q".into(), path: String::new(),
            label: String::new(), value: 100, tries: 0, tries_remaining: 0,
            external: true, mixdepth: 0, confirmations: 3, frozen: true, locktime: None
        }];
        let report = apply_jm_frozen_flags_authoritative(&mut coins, &jm);
        assert!(coins[0].coin.frozen, "JM frozen");
        assert!(coins[1].coin.frozen, "unknown confirmed coin fails closed");
        assert!(!coins[2].coin.frozen, "unconfirmed left (already not Available)");
        assert_eq!(report.unknown_frozen, 1);
    }
}

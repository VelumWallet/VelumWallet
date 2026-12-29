//! Direct Send (non-CoinJoin) against JoinMarket NG `jmwalletd`.
//!
//! Speaks `POST /api/v1/wallet/{name}/taker/direct-send` after local hygiene
//! checks. Change returns to the source mixdepth on the daemon side. This
//! module does not invent a broadcast path — it only prepares and posts the
//! JAM-compatible request.
//!
//! Safety invariants:
//! - A preview is bound to {destination, amount/sweep, mixdepth, input ids,
//! mode, network} by `preview_binding`; confirm must match it exactly.
//! - Amount 0 is never an amount: sweep requires the explicit sweep flag
//! (`preview_send_selection_explicit`); the legacy entry point keeps the
//! 0=sweep daemon convention only for existing callers and marks it.
//! - Inputs are always pinned locally (confirmed, unfrozen, one pocket);
//! the daemon is never left to choose coins.
//! - Dust amounts, amount==balance (no fee room), and over-cap amounts block
//! in preview; fee/change estimates and the fee cap are disclosed fields.

use bitcoin::address::NetworkUnchecked;
use bitcoin::{Address, Network};
use serde::{Deserialize, Serialize};
use std::str::FromStr;

use crate::addresses::{AddressLocation, ClassifiedCoin};
use crate::error::{Error, Result};
use crate::gui_api::check_spend_ids;
use crate::hygiene::{
    apply_spend_mode_policy, HygieneCode, HygieneWarning, SpendCheck,
    SpendUiMode,
};
use crate::jm_client::{DirectSendRequest, DirectSendResult, JmClient};
use crate::mixdepth::{capped_value_sum, Mixdepth, MAX_MONEY_SATS};
use crate::wallet_file::UnlockedWallet;

/// Outputs below this are dust for P2WPKH and must not be created.
pub const DUST_SATS: u64 = 546;
/// Fee-rate ceiling used for the disclosed fee cap (sat/vB). A broadcast
/// fee above the cap is reported loudly, never as a clean success.
pub const MAX_FEE_RATE_SAT_VB: u64 = 200;
/// Absolute fee ceiling regardless of input count.
pub const MAX_FEE_SATS: u64 = 2_000_000;
/// Cap on pinned inputs in one send.
pub const MAX_SEND_INPUTS: usize = 500;
/// Disclosed fee-headroom multiple: broadcast fees above this multiple of
/// the preview estimate are flagged .
pub const FEE_HEADROOM_MULTIPLE: u64 = 4;

/// Network-fee choice from the Send form. Serialized with a `kind`
/// tag: `{"kind":"economy"}`, `{"kind":"normal"}`, `{"kind":"fast"}`,
/// or `{"kind":"custom","sat_per_vb":1.5}`.
///
/// Presets map to JoinMarket `txfee` confirmation targets (blocks):
/// Economy 12, Normal 3, Fast 1. A custom rate maps to sat/kvB
/// (`txfee = round(sat_per_vb * 1000)`), which must stay above 1000
/// or the daemon would read it as a block target — hence the minimum
/// custom rate of 1.001 sat/vB. Absent choice keeps the legacy
/// behaviour (`txfee` omitted, daemon fee policy applies).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SendFeeChoice {
    Economy,
    Normal,
    Fast,
    Custom { sat_per_vb: f64 },
}

impl SendFeeChoice {
    pub fn label(&self) -> &'static str {
        match self {
            SendFeeChoice::Economy => "economy",
            SendFeeChoice::Normal => "normal",
            SendFeeChoice::Fast => "fast",
            SendFeeChoice::Custom { .. } => "custom",
        }
    }
}

/// A fee choice resolved to daemon units plus the honest estimate
/// basis. Preset rates are the Neutrino backend's static defaults for
/// the block target (no live fee estimate exists); the final fee is
/// set by the daemon when sending and verified against the cap.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolvedSendFee {
    /// `default`, `economy`, `normal`, `fast`, or `custom`.
    pub option: String,
    /// JoinMarket `txfee` value, or `None` to omit it (legacy default).
    pub txfee: Option<u64>,
    /// Confirmation target in blocks for presets.
    pub block_target: Option<u32>,
    /// Rate basis for the preview estimate, milli-sat/vB
    /// (custom: the exact chosen rate; preset: static default).
    pub rate_milli_sat_vb: Option<u64>,
    /// Plain-language warning for unusually low/high custom rates.
    pub warning: Option<String>,
}

impl ResolvedSendFee {
    /// Stable descriptor bound into the preview fingerprint.
    pub fn descriptor(&self) -> String {
        match self.txfee {
            Some(txfee) => format!("{}:{txfee}", self.option),
            None => self.option.clone(),
        }
    }

    /// Estimated fee for a vsize at the basis rate (rounded up).
    pub fn estimated_fee_sats(&self, vsize: u64) -> u64 {
        match self.rate_milli_sat_vb {
            Some(milli) => vsize
                .saturating_mul(milli)
                .saturating_add(999)
                / 1000,
            None => vsize,
        }
    }
}

/// Resolve and validate a fee choice. Rejects non-finite, zero,
/// negative, below-minimum, and above-cap custom rates.
pub fn resolve_send_fee(choice: Option<&SendFeeChoice>) -> Result<ResolvedSendFee> {
    let preset = |option: &str, target: u32, basis_milli: u64| ResolvedSendFee {
        option: option.into(),
        txfee: Some(target as u64),
        block_target: Some(target),
        rate_milli_sat_vb: Some(basis_milli),
        warning: None,
    };
    match choice {
        None => Ok(ResolvedSendFee {
            option: "default".into(),
            txfee: None,
            block_target: None,
            rate_milli_sat_vb: None,
            warning: None,
        }),
        // Static Neutrino-backend defaults: target <=1 -> 5 sat/vB,
        // <=3 -> 2 sat/vB, <=6 -> 1 sat/vB, otherwise 1 sat/vB.
        Some(SendFeeChoice::Economy) => Ok(preset("economy", 12, 1_000)),
        Some(SendFeeChoice::Normal) => Ok(preset("normal", 3, 2_000)),
        Some(SendFeeChoice::Fast) => Ok(preset("fast", 1, 5_000)),
        Some(SendFeeChoice::Custom { sat_per_vb }) => {
            let rate = *sat_per_vb;
            if !rate.is_finite() || rate <= 0.0 {
                return Err(Error::Mix(
                    "custom fee rate must be a number above zero (sat/vB)".into(),
                ));
            }
            if rate > MAX_FEE_RATE_SAT_VB as f64 {
                return Err(Error::Mix(format!(
                    "custom fee rate is above the maximum of {MAX_FEE_RATE_SAT_VB} sat/vB"
                )));
            }
            let txfee = (rate * 1000.0).round() as u64;
            if txfee <= 1000 {
                return Err(Error::Mix(
                    "custom fee rate must be at least 1.001 sat/vB — lower values would be read as a confirmation target, not a rate. Use Economy for the cheapest send.".into(),
                ));
            }
            if txfee > MAX_FEE_RATE_SAT_VB * 1000 {
                return Err(Error::Mix(format!(
                    "custom fee rate is above the maximum of {MAX_FEE_RATE_SAT_VB} sat/vB"
                )));
            }
            let warning = if txfee < 2_000 {
                Some(
                    "Very low fee — the transaction may stay unconfirmed for a long time."
                        .to_string(),
                )
            } else if txfee > 50_000 {
                Some(
                    "Very high fee — you may pay much more than needed.".to_string(),
                )
            } else {
                None
            };
            Ok(ResolvedSendFee {
                option: "custom".into(),
                txfee: Some(txfee),
                block_target: None,
                rate_milli_sat_vb: Some(txfee),
                warning,
            })
        }
    }
}

/// One pinned input in a preview (secret-free).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SelectedUtxo {
    pub utxo: String,
    pub value_sats: u64,
}

/// Preview / confirm payload for the Send panel (secret-free).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SendPreview {
    pub mixdepth: u32,
    /// 0 only when `sweep` is true (daemon convention); never a real amount.
    pub amount_sats: u64,
    pub sweep: bool,
    pub destination: String,
    pub selected_utxo_count: usize,
    pub selected_total_sats: u64,
    pub check: SpendCheck,
    pub mode: SpendUiMode,
    /// Expert warnings that require an explicit privacy acknowledgement.
    pub requires_privacy_ack: bool,
    pub network: String,
    /// Exact inputs that will be pinned at broadcast ( binding data).
    #[serde(default)]
    pub selected_utxo_ids: Vec<String>,
    #[serde(default)]
    pub selected_utxos: Vec<SelectedUtxo>,
    /// Fingerprint of destination/amount/sweep/mixdepth/inputs/mode/network.
    /// Confirm must present the same binding; any edit invalidates it.
    #[serde(default)]
    pub preview_binding: String,
    /// Estimated transaction vsize (P2WPKH inputs/outputs).
    #[serde(default)]
    pub estimated_vsize: u64,
    /// Minimum fee reserve (1 sat/vB) the preview required room for.
    #[serde(default)]
    pub fee_reserve_sats: u64,
    /// Fee cap disclosed at preview; broadcast fee above it is flagged.
    #[serde(default)]
    pub max_fee_sats: u64,
    /// Estimated change back to the source pocket (None = sweep / dust-fold).
    #[serde(default)]
    pub estimated_change_sats: Option<u64>,
    /// Estimated recipient amount for a sweep (selected - fee reserve).
    #[serde(default)]
    pub estimated_recipient_sats: Option<u64>,
    /// True when sub-dust change would be folded into the fee.
    #[serde(default)]
    pub dust_change_folded_to_fee: bool,
    /// Human fee disclosure for the confirm panel.
    #[serde(default)]
    pub fee_disclosure: String,
    /// Chosen fee option: `default`, `economy`, `normal`, `fast`, `custom`.
    #[serde(default)]
    pub fee_option: String,
    /// JoinMarket `txfee` that will be sent (`None` = omitted, legacy).
    #[serde(default)]
    pub fee_txfee: Option<u64>,
    /// Confirmation target in blocks for preset choices.
    #[serde(default)]
    pub fee_block_target: Option<u32>,
    /// Estimate basis in milli-sat/vB (custom: exact rate).
    #[serde(default)]
    pub fee_rate_milli_sat_vb: Option<u64>,
    /// Estimated network fee at the chosen rate/basis, in sats.
    #[serde(default)]
    pub estimated_fee_sats: u64,
    /// Warning for unusually low/high custom rates (not a block).
    #[serde(default)]
    pub fee_warning: Option<String>,
    /// Set when the destination is this wallet's fresh receive address in
    /// another pocket: caller must allocate/persist past it at broadcast.
    #[serde(default)]
    pub own_destination: Option<AddressLocation>,
    /// True only for the narrow one-click "Refresh coins" same-pocket sweep.
    #[serde(default)]
    pub allow_same_pocket_refresh: bool,
}

impl SendPreview {
    /// confirm values must equal the previewed payment exactly.
    pub fn matches_confirm(
        &self,
        destination: &str,
        amount_sats: u64,
        sweep: bool,
        mixdepth: u32,
        utxo_ids: Option<&[String]>,
        mode: SpendUiMode,
    ) -> bool {
        if destination.trim() != self.destination
            || amount_sats != self.amount_sats
            || sweep != self.sweep
            || mixdepth != self.mixdepth
            || mode != self.mode
        {
            return false;
        }
        match utxo_ids {
            None => true, // auto selection is bound by selected_utxo_ids
            Some(ids) => {
                let mut a: Vec<&str> = ids.iter().map(|s| s.as_str()).collect();
                let mut b: Vec<&str> =
                    self.selected_utxo_ids.iter().map(|s| s.as_str()).collect();
                a.sort_unstable();
                a.dedup();
                b.sort_unstable();
                b.dedup();
                a == b
            }
        }
    }

    pub fn require_matches_confirm(
        &self,
        destination: &str,
        amount_sats: u64,
        sweep: bool,
        mixdepth: u32,
        utxo_ids: Option<&[String]>,
        mode: SpendUiMode,
    ) -> Result<()> {
        if self.matches_confirm(destination, amount_sats, sweep, mixdepth, utxo_ids, mode) {
            Ok(())
        } else {
            Err(Error::Mix(
                "Send details changed after preview — preview again before confirming".into(),
            ))
        }
    }

    /// Fee descriptor bound into the fingerprint, rebuilt from the
    /// preview's own fee fields so tampering with any of them breaks
    /// the binding.
    pub fn fee_descriptor(&self) -> String {
        let option = if self.fee_option.is_empty() {
            "default"
        } else {
            self.fee_option.as_str()
        };
        match self.fee_txfee {
            Some(txfee) => format!("{option}:{txfee}"),
            None => option.to_string(),
        }
    }

    /// True when `choice` resolves to exactly this preview's fee.
    pub fn fee_matches(&self, choice: Option<&SendFeeChoice>) -> bool {
        resolve_send_fee(choice)
            .map(|resolved| resolved.descriptor() == self.fee_descriptor())
            .unwrap_or(false)
    }

    /// Recompute the binding and check it against the stored one.
    pub fn binding_is_intact(&self) -> bool {
        !self.preview_binding.is_empty()
            && self.preview_binding
                == preview_binding_with_fee(
                    &self.destination,
                    self.amount_sats,
                    self.sweep,
                    self.mixdepth,
                    &self.selected_utxo_ids,
                    self.mode,
                    &self.network,
                    self.selected_total_sats,
                    &self.fee_descriptor(),
                )
    }
}

/// Deterministic preview fingerprint (not a secret; tamper-evidence for UI
/// round-trips and stale-preview detection).
pub fn preview_binding(
    destination: &str,
    amount_sats: u64,
    sweep: bool,
    mixdepth: u32,
    utxo_ids: &[String],
    mode: SpendUiMode,
    network: &str,
    selected_total_sats: u64,
) -> String {
    preview_binding_with_fee(
        destination,
        amount_sats,
        sweep,
        mixdepth,
        utxo_ids,
        mode,
        network,
        selected_total_sats,
        "default",
    )
}

/// Like [`preview_binding`], additionally binding the fee choice:
/// changing Economy/Normal/Fast/Custom after preview invalidates it.
#[allow(clippy::too_many_arguments)]
pub fn preview_binding_with_fee(
    destination: &str,
    amount_sats: u64,
    sweep: bool,
    mixdepth: u32,
    utxo_ids: &[String],
    mode: SpendUiMode,
    network: &str,
    selected_total_sats: u64,
    fee_descriptor: &str,
) -> String {
    use bitcoin::hashes::{sha256, Hash};
    let mut ids: Vec<&str> = utxo_ids.iter().map(|s| s.as_str()).collect();
    ids.sort_unstable();
    let mode_s = match mode {
        SpendUiMode::Easy => "easy",
        SpendUiMode::Expert => "expert",
    };
    let material = format!(
        "velum-send-preview-v2|{network}|{mixdepth}|{destination}|{amount_sats}|{}|{mode_s}|{selected_total_sats}|{fee_descriptor}|{}",
        if sweep { "sweep" } else { "fixed" },
        ids.join(",")
    );
    sha256::Hash::hash(material.as_bytes()).to_string()
}

/// Outcome after jmwalletd accepts and broadcasts a direct send.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SendBroadcastResult {
    pub txid: String,
    pub mixdepth: u32,
    pub amount_sats: u64,
    pub destination: String,
    pub fee_sats: Option<u64>,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub balance: Option<crate::mixdepth::WalletBalanceView>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coins: Option<crate::gui_api::CoinListView>,
    #[serde(default)]
    pub refresh_note: String,
    #[serde(default)]
    pub coins_refreshed: bool,
    /// Inputs that were pinned for this broadcast (mark spent locally,).
    #[serde(default)]
    pub input_utxo_ids: Vec<String>,
    #[serde(default)]
    pub preview_binding: String,
    /// False when the daemon fee is missing/over cap or the tx could not be
    /// verified against the preview. Never claim verified success then.
    #[serde(default)]
    pub verified: bool,
    #[serde(default)]
    pub verification_note: String,
    /// Fee option the broadcast used (`default`/`economy`/…/`custom`).
    #[serde(default)]
    pub fee_option: String,
    /// JoinMarket `txfee` sent with the broadcast, if any.
    #[serde(default)]
    pub fee_txfee: Option<u64>,
}

/// Witness version of a witness-program scriptPubKey, if it is one:
/// `OP_0 <len> <program>` is v0, `OP_1..OP_16 <len> <program>` is v1..v16.
pub fn witness_program_version(script: &[u8]) -> Option<u8> {
    if script.len() < 4 {
        return None;
    }
    let version = match script[0] {
        0x00 => 0,
        0x51..=0x60 => script[0] - 0x50,
        _ => return None,
    };
    let program_len = script[1] as usize;
    if !(2..=40).contains(&program_len) || script.len() != 2 + program_len {
        return None;
    }
    Some(version)
}

/// Validate destination string for the wallet's network (bech32 / base58).
pub fn parse_send_destination(destination: &str, network: Network) -> Result<String> {
    let trimmed = destination.trim();
    if trimmed.is_empty() || trimmed.len() > 128 {
        return Err(Error::Mix("destination address is required".into()));
    }
    let unchecked = Address::<NetworkUnchecked>::from_str(trimmed).map_err(|_| {
        Error::Mix("destination address is not a valid Bitcoin address".into())
    })?;
    let checked = unchecked.require_network(network).map_err(|_| {
        Error::Mix(
            "destination address does not match this wallet's network (for example Signet uses tb1…)"
                .into(),
        )
    })?;
    // unknown witness versions are rejected, never estimated as
    // P2WPKH. Only v0 (P2WPKH/P2WSH) and v1 (P2TR) are understood.
    let script = checked.script_pubkey();
    if let Some(version) = witness_program_version(script.as_bytes()) {
        if version > 1 {
            return Err(Error::Mix(
                "destination address uses an unknown witness version this wallet does not support; use a bc1q/tb1q or bc1p/tb1p address".into(),
            ));
        }
    }
    Ok(checked.to_string())
}

fn network_label(n: Network) -> &'static str {
    match n {
        Network::Bitcoin => "bitcoin",
        Network::Testnet => "testnet",
        Network::Signet => "signet",
        Network::Regtest => "regtest",
        _ => "unknown",
    }
}

/// an amount is either a positive fixed amount or an explicit sweep.
/// Ambiguous zero is rejected, never silently a sweep.
pub fn validate_send_amount(amount_sats: Option<u64>, explicit_sweep: bool) -> Result<u64> {
    match (amount_sats, explicit_sweep) {
        (Some(amount), false) if amount > 0 && amount <= MAX_MONEY_SATS => Ok(amount),
        (None, true) | (Some(0), true) => Ok(0),
        (Some(_), true) => Err(Error::Mix(
            "choose either a fixed amount or Sweep/Max, not both".into(),
        )),
        _ => Err(Error::Mix(
            "enter an amount greater than zero, or use Sweep/Max explicitly".into(),
        )),
    }
}

/// Strict amount parser for UI integration: plain decimal only.
/// Rejects empty, signs, commas, hex, exponents, fractional sats, more than
/// 8 BTC decimal places, zero, and amounts over 21M BTC. Sweep is separate.
pub fn parse_amount_strict(input: &str, unit_is_btc: bool) -> Result<u64> {
    let s = input.trim();
    if s.is_empty() || s.len() > 32 {
        return Err(Error::Mix("enter an amount".into()));
    }
    if s.contains(',') {
        return Err(Error::Mix(
            "amount must use a dot for decimals, not a comma (for example 0.5, not 0,5)".into(),
        ));
    }
    if !s.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        return Err(Error::Mix(
            "amount must be a plain number (no commas, signs, or exponents)".into(),
        ));
    }
    let sats: u64 = if unit_is_btc {
        let (whole, frac) = match s.split_once('.') {
            Some((w, f)) => (w, f),
            None => (s, ""),
        };
        if whole.is_empty() && frac.is_empty() || frac.len() > 8 || frac.contains('.') {
            return Err(Error::Mix("BTC amount has too many decimal places".into()));
        }
        let whole_sats: u64 = if whole.is_empty() {
            0
        } else {
            whole
                .parse::<u64>()
                .map_err(|_| Error::Mix("amount is too large".into()))?
                .checked_mul(100_000_000)
                .ok_or_else(|| Error::Mix("amount is too large".into()))?
        };
        let mut frac_padded = frac.to_string();
        while frac_padded.len() < 8 {
            frac_padded.push('0');
        }
        let frac_sats: u64 = if frac_padded.is_empty() {
            0
        } else {
            frac_padded
                .parse()
                .map_err(|_| Error::Mix("invalid amount".into()))?
        };
        whole_sats
            .checked_add(frac_sats)
            .ok_or_else(|| Error::Mix("amount is too large".into()))?
    } else {
        if s.contains('.') {
            return Err(Error::Mix("sats amount must be a whole number".into()));
        }
        s.parse::<u64>()
            .map_err(|_| Error::Mix("amount is too large".into()))?
    };
    if sats == 0 {
        return Err(Error::Mix(
            "amount must be greater than zero; use Sweep/Max for a sweep".into(),
        ));
    }
    if sats > MAX_MONEY_SATS {
        return Err(Error::Mix("amount exceeds 21M BTC".into()));
    }
    Ok(sats)
}

/// Estimated vsize for P2WPKH inputs and 1-2 P2WPKH outputs.
pub fn estimate_send_vsize(input_count: usize, has_change: bool) -> u64 {
    estimate_send_vsize_with_output(input_count, has_change, 31)
}

/// Vsize with an explicit destination-output size .
pub fn estimate_send_vsize_with_output(
    input_count: usize,
    has_change: bool,
    destination_output_vsize: u64,
) -> u64 {
    let inputs = (input_count.max(1) as u64).saturating_mul(68);
    let outputs = destination_output_vsize.saturating_add(if has_change { 31 } else { 0 });
    11u64.saturating_add(inputs).saturating_add(outputs)
}

/// Output vsize for a destination address from its script type:
/// P2WPKH 31, P2WSH/P2TR 43, P2PKH 34, P2SH 32 vB. Unknown witness
/// versions are rejected by [`parse_send_destination`] before this.
pub fn destination_output_vsize(destination: &str, network: Network) -> Result<u64> {
    let parsed = parse_send_destination(destination, network)?;
    let addr = Address::<NetworkUnchecked>::from_str(&parsed)
        .map_err(|_| Error::Mix("destination address is not a valid Bitcoin address".into()))?
        .assume_checked();
    let script_len = addr.script_pubkey().len() as u64;
    // 8-byte value + 1-byte script length varint (scripts here are < 253).
    Ok(9 + script_len)
}

/// Estimated vsize using the destination's real output size.
pub fn estimate_send_vsize_for_destination(
    input_count: usize,
    has_change: bool,
    destination: &str,
    network: Network,
) -> Result<u64> {
    Ok(estimate_send_vsize_with_output(
        input_count,
        has_change,
        destination_output_vsize(destination, network)?,
    ))
}

/// Auto-select inputs for Send: always pin explicit ids .
///
/// Confirmed + unfrozen only, one pocket, cleaner and Needs-care coins are
/// never mixed by auto-selection. For a fixed amount a largest-first subset
/// (whole reused-address groups) covering amount + fee reserve is pinned;
/// for a sweep the whole chosen group is pinned. `None` only when the
/// pocket has no confirmed spendable coins at all.
pub fn auto_send_utxo_ids(
    coins: &[ClassifiedCoin],
    mixdepth: u32,
    amount_sats: u64,
) -> Option<Vec<String>> {
    auto_send_utxo_ids_with_fee_rate(coins, mixdepth, amount_sats, 1_000)
}

/// Result of automatic Send coin selection, with disclosure data the
/// preview must surface .
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutoSendSelection {
    pub utxo_ids: Vec<String>,
    /// Total of the chosen group (Max/sweep display must use this, not the
    /// whole pocket).
    pub group_total_sats: u64,
    pub selected_total_sats: u64,
    /// True when the input cap truncated the selection.
    pub truncated: bool,
    /// Plain-language disclosure (partial sweep, group fall-through, cap).
    pub disclosure: Option<String>,
    /// True when cleaner and needs-care coins had to be combined.
    pub combined_groups: bool,
}

/// Like [`auto_send_utxo_ids`], covering the fee at the chosen rate
/// (milli-sat/vB) instead of the 1 sat/vB floor, so a Fast/Custom
/// preview pins enough inputs for amount + estimated fee.
pub fn auto_send_utxo_ids_with_fee_rate(
    coins: &[ClassifiedCoin],
    mixdepth: u32,
    amount_sats: u64,
    rate_milli_sat_vb: u64,
) -> Option<Vec<String>> {
    auto_send_selection_with_fee_rate(coins, mixdepth, amount_sats, rate_milli_sat_vb)
        .map(|s| s.utxo_ids)
}

/// Automatic selection with disclosure. Group choice is by amount + fee
/// coverage: a group that cannot cover amount + estimated fee
/// never dead-ends the send when the other group can. Sweep/Max chooses a
/// viable group (cleaner preferred, needs-care when cleaner is dust) and
/// its total is the Max. The input cap is respected by whole
/// reused-address groups and truncation is disclosed .
pub fn auto_send_selection_with_fee_rate(
    coins: &[ClassifiedCoin],
    mixdepth: u32,
    amount_sats: u64,
    rate_milli_sat_vb: u64,
) -> Option<AutoSendSelection> {
    let mut seen = std::collections::BTreeSet::new();
    let deduped: Vec<&ClassifiedCoin> = coins
        .iter()
        .filter(|c| seen.insert(c.coin.utxo.as_str()))
        .collect();
    let flat: Vec<crate::mixdepth::CoinRef> =
        deduped.iter().map(|c| (*c).coin.clone()).collect();
    let reuse = crate::addresses::find_reuse(&flat);
    let reused: std::collections::BTreeSet<&str> =
        reuse.iter().map(|r| r.address.as_str()).collect();
    let spendable: Vec<&ClassifiedCoin> = deduped
        .into_iter()
        .filter(|c| {
            c.coin.mixdepth == mixdepth
                && !c.coin.frozen
                && !c.coin.is_fidelity_bond()
                && c.coin.confirmations > 0
                && c.coin.value_sats > 0
                && c.coin.value_sats <= MAX_MONEY_SATS
        })
        .collect();
    if spendable.is_empty() {
        return None;
    }
    let mut cleaner = Vec::new();
    let mut care = Vec::new();
    for c in spendable {
        if crate::hygiene::coin_needs_care(c, reused.contains(c.coin.address.as_str())) {
            care.push(c);
        } else {
            cleaner.push(c);
        }
    }
    let sum = |group: &[&ClassifiedCoin]| -> u64 {
        capped_value_sum(group.iter().map(|c| &c.coin.value_sats))
    };
    let fee_for = |inputs: usize, has_change: bool| -> u64 {
        estimate_send_vsize(inputs, has_change)
            .saturating_mul(rate_milli_sat_vb.max(1_000))
            .saturating_add(999)
            / 1000
    };
    /// Address-groups (whole reused-address sets), largest first.
    fn address_groups<'a>(group: &[&'a ClassifiedCoin]) -> Vec<(u64, Vec<&'a ClassifiedCoin>)> {
        let mut groups: Vec<(u64, Vec<&ClassifiedCoin>)> = Vec::new();
        for c in group {
            match groups.iter_mut().find(|(_, g)| g[0].coin.address == c.coin.address) {
                Some((total, g)) => {
                    *total = total.saturating_add(c.coin.value_sats).min(MAX_MONEY_SATS);
                    g.push(c);
                }
                None => groups.push((c.coin.value_sats, vec![c])),
            }
        }
        groups.sort_by(|a, b| b.0.cmp(&a.0));
        groups
    }
    // Can this group alone cover amount + fee, within the input cap?
    let group_fills = |group: &[&ClassifiedCoin]| -> bool {
        if group.is_empty() {
            return false;
        }
        let mut picked = 0usize;
        let mut total: u64 = 0;
        for (group_total, g) in address_groups(group) {
            if picked + g.len() > MAX_SEND_INPUTS {
                continue;
            }
            picked += g.len();
            total = total.saturating_add(group_total).min(MAX_MONEY_SATS);
            if total >= amount_sats.saturating_add(fee_for(picked, true)) {
                return true;
            }
        }
        false
    };

    let (chosen, combined, mut disclosure): (Vec<&ClassifiedCoin>, bool, Option<String>) =
        if amount_sats == 0 {
            // Sweep/Max: cleaner when viable (above fee + dust), else the
            // needs-care group alone with disclosure. Never combine.
            let cleaner_viable = !cleaner.is_empty()
                && sum(&cleaner) > fee_for(cleaner.len().min(MAX_SEND_INPUTS), false) + DUST_SATS;
            if cleaner_viable || care.is_empty() {
                let note = if !care.is_empty() {
                    Some("Sweep/Max uses the cleaner group only; needs-care coins in this pocket stay separate and are not included in the Max amount.".to_string())
                } else {
                    None
                };
                (cleaner, false, note)
            } else {
                (
                    care,
                    false,
                    Some("Sweep/Max uses the needs-care group on its own because the cleaner group is too small to sweep; the groups are not combined.".to_string()),
                )
            }
        } else if group_fills(&cleaner) {
            (cleaner, false, None)
        } else if group_fills(&care) {
            (
                care,
                false,
                Some("The cleaner coins cannot cover this amount plus the network fee, so the needs-care group is used on its own. The groups are not combined.".to_string()),
            )
        } else if cleaner.is_empty() {
            (care, false, None)
        } else if care.is_empty() {
            (cleaner, false, None)
        } else {
            // Neither group alone covers it: pin both so Easy blocks /
            // Expert acknowledgement sees the real combination.
            let mut all = cleaner;
            all.extend(care);
            (all, true, None)
        };
    let group_total = sum(&chosen);

    if amount_sats == 0 {
        // Sweep: whole address-groups, largest first, cap-respecting.
        let mut picked: Vec<&ClassifiedCoin> = Vec::new();
        let mut truncated = false;
        for (_, g) in address_groups(&chosen) {
            if picked.len() + g.len() > MAX_SEND_INPUTS {
                truncated = true;
                continue;
            }
            picked.extend(g);
        }
        if picked.is_empty() {
            // One reused-address group alone exceeds the cap: refuse to
            // split it silently; preview will block on the cap.
            truncated = true;
            picked = chosen.iter().take(MAX_SEND_INPUTS + 1).copied().collect();
        }
        if truncated {
            disclosure = Some(format!(
                "Partial sweep: only {} coins (the {MAX_SEND_INPUTS}-input limit, whole reused-address groups) are included; the rest stays in this pocket.",
                picked.len().min(MAX_SEND_INPUTS)
            ));
        }
        let selected_total = sum(&picked);
        return Some(AutoSendSelection {
            utxo_ids: picked.into_iter().map(|c| c.coin.utxo.clone()).collect(),
            group_total_sats: group_total,
            selected_total_sats: selected_total,
            truncated,
            disclosure,
            combined_groups: combined,
        });
    }

    // Fixed amount: largest address-groups first until amount + fee is
    // covered, never exceeding the cap (recheck is in preview).
    let mut picked: Vec<&ClassifiedCoin> = Vec::new();
    let mut total: u64 = 0;
    let mut truncated = false;
    for (group_total_addr, group) in address_groups(&chosen) {
        if total >= amount_sats.saturating_add(fee_for(picked.len().max(1), true))
            && !picked.is_empty()
        {
            break;
        }
        if picked.len() + group.len() > MAX_SEND_INPUTS {
            truncated = true;
            continue;
        }
        total = total.saturating_add(group_total_addr).min(MAX_MONEY_SATS);
        picked.extend(group);
    }
    if truncated && disclosure.is_none() {
        disclosure = Some(format!(
            "Coin selection hit the {MAX_SEND_INPUTS}-input limit (whole reused-address groups are kept together); fewer coins than the full group are included."
        ));
    }
    let selected_total = sum(&picked);
    Some(AutoSendSelection {
        utxo_ids: picked.into_iter().map(|c| c.coin.utxo.clone()).collect(),
        group_total_sats: group_total,
        selected_total_sats: selected_total,
        truncated,
        disclosure,
        combined_groups: combined,
    })
}

/// Max/sweep amount for display: the selected group's total, never the
/// whole pocket when groups stay separate .
pub fn send_max_group_total_sats(coins: &[ClassifiedCoin], mixdepth: u32) -> Option<u64> {
    auto_send_selection_with_fee_rate(coins, mixdepth, 0, 1_000).map(|s| s.group_total_sats)
}

/// Build a Send preview: hygiene + destination checks, no broadcast.
///
/// Legacy amount convention: `amount_sats == 0` means sweep. New callers
/// must use [`preview_send_selection_explicit`] so zero cannot be a typo.
pub fn preview_send_selection(
    wallet: &UnlockedWallet,
    coins: &[ClassifiedCoin],
    destination: &str,
    amount_sats: u64,
    mixdepth: u32,
    utxo_ids: Option<&[String]>,
    mode: SpendUiMode,
) -> Result<SendPreview> {
    let sweep = amount_sats == 0;
    preview_send_inner(
        wallet,
        coins,
        destination,
        amount_sats,
        sweep,
        mixdepth,
        utxo_ids,
        mode,
        None,
        false,
    )
}

/// Preview with explicit sweep semantics: fixed amount XOR sweep.
pub fn preview_send_selection_explicit(
    wallet: &UnlockedWallet,
    coins: &[ClassifiedCoin],
    destination: &str,
    amount_sats: Option<u64>,
    explicit_sweep: bool,
    mixdepth: u32,
    utxo_ids: Option<&[String]>,
    mode: SpendUiMode,
) -> Result<SendPreview> {
    let amount = validate_send_amount(amount_sats, explicit_sweep)?;
    preview_send_inner(
        wallet,
        coins,
        destination,
        amount,
        explicit_sweep,
        mixdepth,
        utxo_ids,
        mode,
        None,
        false,
    )
}

/// Like [`preview_send_selection_explicit`], with an optional network
/// fee choice bound into the preview.
#[allow(clippy::too_many_arguments)]
pub fn preview_send_selection_explicit_with_fee(
    wallet: &UnlockedWallet,
    coins: &[ClassifiedCoin],
    destination: &str,
    amount_sats: Option<u64>,
    explicit_sweep: bool,
    mixdepth: u32,
    utxo_ids: Option<&[String]>,
    mode: SpendUiMode,
    fee_choice: Option<&SendFeeChoice>,
) -> Result<SendPreview> {
    let amount = validate_send_amount(amount_sats, explicit_sweep)?;
    // Validate the fee before any selection work.
    resolve_send_fee(fee_choice)?;
    preview_send_inner(
        wallet,
        coins,
        destination,
        amount,
        explicit_sweep,
        mixdepth,
        utxo_ids,
        mode,
        fee_choice,
        false,
    )
}

#[allow(clippy::too_many_arguments)]
/// Preview a one-click "Refresh coins" same-pocket sweep for `mixdepth`.
///
/// Sweeps all confirmed, unfrozen, non-bond coins in `mixdepth` to a fresh
/// receive address in the **same** pocket so they receive fresh PoDLE
/// commitments after 5 confirmations. Cross-pocket merges remain blocked.
#[allow(clippy::too_many_arguments)]
pub fn preview_refresh_coins_selection(
    wallet: &UnlockedWallet,
    coins: &[ClassifiedCoin],
    destination: &str,
    mixdepth: u32,
    fee_choice: Option<&SendFeeChoice>,
) -> Result<SendPreview> {
    resolve_send_fee(fee_choice)?;
    let confirmed_ids: Vec<String> = coins
        .iter()
        .filter(|c| {
            c.coin.mixdepth == mixdepth
                && !c.coin.frozen
                && !c.coin.is_fidelity_bond()
                && c.coin.confirmations > 0
        })
        .map(|c| c.coin.utxo.clone())
        .collect();
    let preview = preview_send_inner(
        wallet,
        coins,
        destination,
        0,
        true,
        mixdepth,
        if confirmed_ids.is_empty() {
            None
        } else {
            Some(confirmed_ids.as_slice())
        },
        SpendUiMode::Expert,
        fee_choice,
        true,
    )?;
    Ok(preview)
}

fn preview_send_inner(
    wallet: &UnlockedWallet,
    coins: &[ClassifiedCoin],
    destination: &str,
    amount_sats: u64,
    sweep: bool,
    mixdepth: u32,
    utxo_ids: Option<&[String]>,
    mode: SpendUiMode,
    fee_choice: Option<&SendFeeChoice>,
    allow_same_pocket_refresh: bool,
) -> Result<SendPreview> {
    let fee = resolve_send_fee(fee_choice)?;
    let dest = parse_send_destination(destination, wallet.network)?;
    let md = Mixdepth::new(mixdepth, wallet.mixdepth_count).ok_or(Error::MixdepthOutOfRange)?;
    if amount_sats > MAX_MONEY_SATS {
        return Err(Error::Mix("amount exceeds 21M BTC".into()));
    }

    // Dedupe coin rows and requested ids .
    let mut seen_coins = std::collections::BTreeSet::new();
    let coins_deduped: Vec<ClassifiedCoin> = coins
        .iter()
        .filter(|c| seen_coins.insert(c.coin.utxo.clone()))
        .cloned()
        .collect();
    let coins: &[ClassifiedCoin] = &coins_deduped;

    let mut ids: Vec<String> = Vec::new();
    if let Some(requested) = utxo_ids {
        let mut seen = std::collections::BTreeSet::new();
        for id in requested {
            if seen.insert(id.clone()) {
                ids.push(id.clone());
            }
        }
    }
    if ids.len() > MAX_SEND_INPUTS {
        return Err(Error::Mix("too many coins selected for one send".into()));
    }
    let mut auto_disclosure: Option<String> = None;
    let mut auto_truncated = false;
    if ids.is_empty() {
        let rate = fee.rate_milli_sat_vb.unwrap_or(1_000);
        if let Some(auto) =
            auto_send_selection_with_fee_rate(coins, md.0, amount_sats, rate)
        {
            ids = auto.utxo_ids;
            auto_disclosure = auto.disclosure;
            auto_truncated = auto.truncated;
        }
    }
    // cap rechecked after auto-fill, not only for explicit ids.
    let over_input_cap = ids.len() > MAX_SEND_INPUTS;

    let mut check = if ids.is_empty() {
        SpendCheck {
            allowed: true,
            mixdepth: Some(md.0),
            total_sats: 0,
            blocks: vec![],
            warnings: vec![],
        }
    } else {
        let mut c = check_spend_ids(coins, &ids);
        let selected: Vec<ClassifiedCoin> = coins
            .iter()
            .filter(|c| ids.iter().any(|id| id == &c.coin.utxo))
            .cloned()
            .collect();
        apply_spend_mode_policy(&mut c, &selected, coins, mode);
        if let Some(sel_md) = c.mixdepth {
            if sel_md != md.0 {
                c.blocks.push(HygieneWarning::block(
                    HygieneCode::InvalidSelection,
                    format!(
                        "Blocked: selected coins are in Mixdepth {sel_md}, but Send asked for Mixdepth {}.",
                        md.0
                    ),
                    vec![sel_md, md.0],
                ));
                c.allowed = false;
            }
        }
        c
    };

    let block = |check: &mut SpendCheck, message: String| {
        check.blocks.push(HygieneWarning::block(
            HygieneCode::InvalidSelection,
            message,
            vec![md.0],
        ));
        check.allowed = false;
    };

    if ids.is_empty() {
        block(
            &mut check,
            format!(
                "Blocked: Mixdepth {} has no confirmed spendable coins yet. Wait for confirmations, or Sync.",
                md.0
            ),
        );
    }
    if !ids.is_empty() && check.total_sats == 0 && check.allowed {
        block(&mut check, "Blocked: no spendable coins in this selection.".into());
    }

    if over_input_cap {
        block(
            &mut check,
            format!(
                "Blocked: this send would need more than {MAX_SEND_INPUTS} coins (whole reused-address groups are kept together). Consolidate coins first or send a smaller amount."
            ),
        );
    }
    if let Some(note) = &auto_disclosure {
        check.warnings.push(HygieneWarning::warning(
            HygieneCode::InvalidSelection,
            format!("Warning: {note}"),
            vec![md.0],
        ));
    }
    let _ = auto_truncated;

    // Fee / dust bounds . With an explicit fee choice the reserve
    // is the estimated fee at that rate/basis; the legacy default
    // keeps the 1 sat/vB floor exactly as before.
    // destination output size from its script type.
    let vsize = estimate_send_vsize_for_destination(ids.len(), !sweep, &dest, wallet.network)
        .unwrap_or_else(|_| estimate_send_vsize(ids.len(), !sweep));
    let estimated_fee = fee.estimated_fee_sats(vsize);
    let fee_reserve = estimated_fee;
    // headroom pinned to a disclosed multiple of the estimate
    // (4x basis, still under the absolute rate/fee ceilings). A broadcast
    // fee above this is flagged, never silently accepted; preset/default
    // fees are set by the daemon, so this is a flag bound, not a promise
    // the daemon cannot exceed it.
    let max_fee = estimated_fee
        .saturating_mul(FEE_HEADROOM_MULTIPLE)
        .min(vsize.saturating_mul(MAX_FEE_RATE_SAT_VB))
        .min(MAX_FEE_SATS)
        .max(estimated_fee);
    if fee.txfee.is_some() && estimated_fee > max_fee {
        block(
            &mut check,
            "Blocked: the estimated network fee is above the fee cap for this preview. Lower the fee rate or select fewer coins.".to_string(),
        );
    }
    let mut estimated_change: Option<u64> = None;
    let estimated_recipient: Option<u64>;
    let mut dust_folded = false;
    if sweep {
        estimated_recipient = check.total_sats.checked_sub(fee_reserve);
        if check.total_sats <= fee_reserve.saturating_add(DUST_SATS)
        {
            block(
                &mut check,
                "Blocked: sweep amount after the network fee would be dust or less.".into(),
            );
        }
    } else {
        if amount_sats < DUST_SATS {
            block(
                &mut check,
                format!(
                    "Blocked: amount is below the dust limit ({DUST_SATS} sats)."
                ),
            );
        }
        if amount_sats > check.total_sats {
            block(
                &mut check,
                "Blocked: amount exceeds spendable in this Send (selected group only). Lower the amount or use Sweep/Max.".to_string(),
            );
        } else if check.allowed
            && amount_sats.saturating_add(fee_reserve) > check.total_sats
        {
            block(
                &mut check,
                "Blocked: amount leaves no room for the network fee. Lower the amount or use Sweep/Max."
                    .into(),
            );
        } else if check.allowed {
            let change = check
                .total_sats
                .saturating_sub(amount_sats)
                .saturating_sub(fee_reserve);
            if change > 0 && change < DUST_SATS {
                dust_folded = true;
                if estimated_fee.saturating_add(change) > max_fee {
                    block(
                        &mut check,
                        "Blocked: dust change folded into the fee would exceed the fee cap. Lower the amount slightly or lower the fee rate.".into(),
                    );
                }
                check.warnings.push(HygieneWarning::warning(
                    HygieneCode::InvalidSelection,
                    format!(
                        "Warning: change of about {change} sats is dust and will be folded into the network fee."
                    ),
                    vec![md.0],
                ));
            } else if change >= DUST_SATS {
            // preset/default fees are set by the daemon; if
                // change is smaller than the fee-variance buffer (pinned
                // headroom above the estimate), a higher daemon fee could
                // eat the change or fail the send. Block instead.
                let buffer = max_fee.saturating_sub(estimated_fee);
                if fee.option != "custom" && change < buffer {
                    block(
                        &mut check,
                        "Blocked: change left after the estimated fee is smaller than the fee-variance buffer for this preview, so a higher network fee could fail this send. Lower the amount a little, use Sweep/Max, or pin a custom fee rate.".into(),
                    );
                } else {
                    estimated_change = Some(change);
                }
            }
        }
        estimated_recipient = Some(amount_sats);
    }

    // Own-wallet destination rules; keep the location for allocation.
    let mut own_destination = None;
    let dest_check = if allow_same_pocket_refresh {
        crate::hygiene::check_refresh_destination_location(wallet, md, &dest, coins)
    } else {
        crate::hygiene::check_destination_location_with_coins(wallet, md, &dest, coins)
    };
    match dest_check {
        Ok(loc) => own_destination = loc,
        Err(Error::HygieneBlocked(w)) => {
            check.blocks.push(*w);
            check.allowed = false;
        }
        Err(e) => return Err(e),
    }

    let selected_utxos: Vec<SelectedUtxo> = ids
        .iter()
        .filter_map(|id| {
            coins.iter().find(|c| &c.coin.utxo == id).map(|c| SelectedUtxo {
                utxo: id.clone(),
                value_sats: c.coin.value_sats,
            })
        })
        .collect();
    // Privacy warning: sending from a Mixed pocket (1-4) back into Pocket 0
    // (Deposit / Unmixed) can link mixed coins with unmixed deposits later.
    // Require explicit acknowledgement in BOTH Easy and Expert modes.
    let mixed_to_deposit_warning = md.0 > 0
        && own_destination
            .as_ref()
            .is_some_and(|loc| loc.mixdepth == 0);
    if mixed_to_deposit_warning {
        check.warnings.push(HygieneWarning::warning(
            HygieneCode::DestinationNotSeparated,
            "You are sending from a Mixed pocket back into Pocket 0 (Deposit / Unmixed). Combining this coin with unmixed deposits later can undo your privacy.".to_string(),
            vec![md.0, 0],
        ));
    }
    let requires_privacy_ack =
        (mode == SpendUiMode::Expert && !check.warnings.is_empty()) || mixed_to_deposit_warning;
    let network = network_label(wallet.network).to_string();
    let binding = preview_binding_with_fee(
        &dest,
        amount_sats,
        sweep,
        md.0,
        &ids,
        mode,
        &network,
        check.total_sats,
        &fee.descriptor(),
    );
    let fee_basis_note = match (fee.block_target, fee.rate_milli_sat_vb) {
        (Some(target), Some(milli)) => format!(
            " Fee option: {} (about {target} blocks; estimated at {} sat/vB — the final fee is set when sending).",
            fee.option,
            format_milli_rate(milli)
        ),
        (None, Some(milli)) if fee.option == "custom" => format!(
            " Fee option: custom {} sat/vB (estimated fee {estimated_fee} sats).",
            format_milli_rate(milli)
        ),
        _ => String::new(),
    };
    let fee_disclosure = format!(
        "Network fee is set by JoinMarket when the transaction is built. \
         This preview reserves at least {fee_reserve} sats for the fee \
         (about {vsize} vB). For preset/default fees the daemon sets the \
         final fee, so it is not capped before broadcast; any fee above \
         {max_fee} sats (the pinned {FEE_HEADROOM_MULTIPLE}x-estimate flag \
         bound, under the {MAX_FEE_RATE_SAT_VB} sat/vB ceiling) is flagged \
         loudly after broadcast, never shown as a clean success. A custom \
         rate is pinned exactly.{fee_basis_note}{}{}",
        fee.warning
            .as_deref()
            .map(|w| format!(" {w}"))
            .unwrap_or_default(),
        if dust_folded {
            " Sub-dust change will be folded into the fee."
        } else {
            ""
        }
    );

    Ok(SendPreview {
        mixdepth: md.0,
        amount_sats,
        sweep,
        destination: dest,
        selected_utxo_count: ids.len(),
        selected_total_sats: check.total_sats,
        check,
        mode,
        requires_privacy_ack,
        network,
        selected_utxo_ids: ids,
        selected_utxos,
        preview_binding: binding,
        estimated_vsize: vsize,
        fee_reserve_sats: fee_reserve,
        max_fee_sats: max_fee,
        estimated_change_sats: estimated_change,
        estimated_recipient_sats: estimated_recipient,
        dust_change_folded_to_fee: dust_folded,
        fee_disclosure,
        fee_option: fee.option.clone(),
        fee_txfee: fee.txfee,
        fee_block_target: fee.block_target,
        fee_rate_milli_sat_vb: fee.rate_milli_sat_vb,
        estimated_fee_sats: estimated_fee,
        fee_warning: fee.warning.clone(),
        own_destination,
        allow_same_pocket_refresh,
    })
}

/// Rebuild the fee choice a preview was made with, from its bound
/// fee fields. `None` is the legacy default.
pub fn preview_fee_choice(preview: &SendPreview) -> Option<SendFeeChoice> {
    match preview.fee_option.as_str() {
        "economy" => Some(SendFeeChoice::Economy),
        "normal" => Some(SendFeeChoice::Normal),
        "fast" => Some(SendFeeChoice::Fast),
        "custom" => preview
            .fee_txfee
            .map(|txfee| SendFeeChoice::Custom {
                sat_per_vb: txfee as f64 / 1000.0,
            }),
        _ => None,
    }
}

fn format_milli_rate(milli: u64) -> String {
    let whole = milli / 1000;
    let frac = milli % 1000;
    if frac == 0 {
        format!("{whole}")
    } else {
        let frac_text = format!("{frac:03}");
        format!("{whole}.{}", frac_text.trim_end_matches('0'))
    }
}

/// recompute the preview from the current coin set immediately before
/// broadcast; abort if anything the user approved has changed.
pub fn revalidate_preview(
    wallet: &UnlockedWallet,
    coins: &[ClassifiedCoin],
    preview: &SendPreview,
) -> Result<SendPreview> {
    if !preview.binding_is_intact() {
        return Err(Error::Mix(
            "Send preview is stale or was altered — preview again".into(),
        ));
    }
    let fee_choice = preview_fee_choice(preview);
    let fresh = preview_send_inner(
        wallet,
        coins,
        &preview.destination,
        preview.amount_sats,
        preview.sweep,
        preview.mixdepth,
        Some(&preview.selected_utxo_ids),
        preview.mode,
        fee_choice.as_ref(),
        preview.allow_same_pocket_refresh,
    )?;
    if fresh.preview_binding != preview.preview_binding
        || (fresh.requires_privacy_ack && !preview.requires_privacy_ack)
        || !fresh.check.allowed
    {
        return Err(Error::Mix(
            "Coins changed since preview — preview again before sending".into(),
        ));
    }
    // Auto-selection disclosure warnings are only emitted when utxo_ids is None;
    // revalidation pins Some(&preview.selected_utxo_ids) so it will not re-emit
    // them. Preserve the stricter requires_privacy_ack so confirm still requires
    // the user's explicit acknowledgement and matches the stored snapshot.
    let mut fresh = fresh;
    if preview.requires_privacy_ack && !fresh.requires_privacy_ack {
        fresh.requires_privacy_ack = true;
    }
    Ok(fresh)
}

/// Result of checking a broadcast transaction against its preview .
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BroadcastVerification {
    pub verified: bool,
    pub fee_sats: Option<u64>,
    pub destination_sats: Option<u64>,
    pub change_sats: u64,
    pub problems: Vec<String>,
}

/// Verify a broadcast tx (hex from Neutrino history / JM) against the
/// preview: inputs are exactly the pinned set, the destination output
/// matches (fixed amount, or sweep total minus fee), every other output
/// is change on the source pocket's internal chain, and the fee is in cap.
pub fn verify_broadcast_tx(
    wallet: &UnlockedWallet,
    preview: &SendPreview,
    tx_hex: &str,
) -> Result<BroadcastVerification> {
    use bitcoin::consensus::encode::deserialize_hex;
    let mut problems = Vec::new();
    let tx: bitcoin::Transaction = deserialize_hex(tx_hex.trim())
        .map_err(|_| Error::Mix("broadcast transaction could not be decoded".into()))?;
    let mut inputs: Vec<String> = tx
        .input
        .iter()
        .map(|i| format!("{}:{}", i.previous_output.txid, i.previous_output.vout))
        .collect();
    inputs.sort();
    let mut pinned = preview.selected_utxo_ids.clone();
    pinned.sort();
    if inputs != pinned {
        problems.push("broadcast inputs differ from the previewed selection".into());
    }
    let input_total: u64 = capped_value_sum(
        preview.selected_utxos.iter().map(|u| &u.value_sats),
    );
    let output_total: u64 = capped_value_sum(
        tx.output
            .iter()
            .map(|o| o.value.to_sat())
            .collect::<Vec<_>>()
            .iter(),
    );
    let fee = input_total.checked_sub(output_total);
    match fee {
        None => problems.push("broadcast outputs exceed previewed inputs".into()),
        Some(f) if f > preview.max_fee_sats && preview.max_fee_sats > 0 => {
            problems.push(format!(
                "broadcast fee {f} sats exceeds the previewed cap {} sats",
                preview.max_fee_sats
            ));
        }
        _ => {}
    }
    // Classify outputs: destination vs own change vs foreign.
    let dest_script = parse_send_destination(&preview.destination, wallet.network)
        .ok()
        .and_then(|d| {
            Address::<NetworkUnchecked>::from_str(&d)
                .ok()
                .map(|a| a.assume_checked().script_pubkey())
        });
    let mut destination_sats: Option<u64> = None;
    let mut change_sats: u64 = 0;
    let out_addrs: Vec<String> = tx
        .output
        .iter()
        .map(|o| {
            Address::from_script(&o.script_pubkey, wallet.network)
                .map(|a| a.to_string())
                .unwrap_or_default()
        })
        .collect();
    let addr_refs: Vec<&str> = out_addrs.iter().map(|a| a.as_str()).collect();
    let located = crate::addresses::locate_addresses_wide(
        wallet,
        &addr_refs,
        crate::addresses::DESTINATION_LOCATE_GAP,
    )?;
    for (out, addr) in tx.output.iter().zip(out_addrs.iter()) {
        let value = out.value.to_sat();
        if dest_script.as_ref() == Some(&out.script_pubkey) && destination_sats.is_none() {
            destination_sats = Some(value);
            continue;
        }
        match located.get(addr) {
            Some(loc) if loc.change && loc.mixdepth == preview.mixdepth => {
                change_sats = change_sats.saturating_add(value);
                if value < DUST_SATS {
                    problems.push("broadcast created dust change".into());
                }
            }
            Some(loc) => problems.push(format!(
                "change output is in Mixdepth {} ({} chain), not the source pocket's change chain",
                loc.mixdepth,
                if loc.change { "change" } else { "receive" }
            )),
            None => problems
                .push("broadcast has an output that is neither the destination nor own change".into()),
        }
    }
    match destination_sats {
        None => problems.push("broadcast has no output to the previewed destination".into()),
        Some(v) if !preview.sweep && v != preview.amount_sats => {
            problems.push(format!(
                "destination received {v} sats, preview was {} sats",
                preview.amount_sats
            ));
        }
        Some(v) if preview.sweep => {
            if let Some(f) = fee {
                let expected = input_total.saturating_sub(f).saturating_sub(change_sats);
                if v != expected {
                    problems.push("sweep destination amount does not match inputs minus fee".into());
                }
            }
        }
        _ => {}
    }
    Ok(BroadcastVerification {
        verified: problems.is_empty(),
        fee_sats: fee,
        destination_sats,
        change_sats,
        problems,
    })
}

/// Explicit Send broadcast outcome . `Unknown` must be surfaced
/// as "outcome unknown — do not resend", the preview disarmed, and the
/// pinned inputs marked pending-unknown until reconciled.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SendBroadcastOutcome {
    Broadcast(SendBroadcastResult),
    Unknown {
        reason: String,
        pending: PendingUnknownSend,
    },
    RejectedBeforeBroadcast {
        reason: String,
    },
}

impl SendBroadcastOutcome {
    pub fn is_unknown(&self) -> bool {
        matches!(self, SendBroadcastOutcome::Unknown { .. })
    }
}

/// Inputs pinned by a send whose broadcast outcome is unknown. They must
/// be excluded from every later preview/selection until reconciliation
/// proves the payment did or did not happen (never retry double-pay).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingUnknownSend {
    pub input_utxo_ids: Vec<String>,
    pub destination: String,
    pub amount_sats: u64,
    pub sweep: bool,
    pub mixdepth: u32,
    pub preview_binding: String,
    pub reason: String,
    /// When the unknown outcome was recorded (unix seconds; 0 = legacy
    /// in-memory entry, stamped when stored). Reconciliation requires a
    /// minimum age before absence of evidence can release the inputs, so
    /// a just-broadcast transaction that has not propagated to the
    /// daemon/Neutrino view yet can never free its coins for a re-send.
    #[serde(default)]
    pub created_unix_seconds: u64,
    /// Chain tip when recorded, when known. When both this and the
    /// reconciliation tip are known, a minimum block advance is also
    /// required before release.
    #[serde(default)]
    pub created_tip_height: Option<u64>,
    /// True for the fail-closed sentinel restored when the persisted
    /// pending-unknown file was corrupt and quarantined: the locked
    /// inputs are unknown, so every spend operation for the wallet is
    /// blocked until a human resolves it. Never reconciles away.
    #[serde(default)]
    pub quarantined_corrupt: bool,
}

impl PendingUnknownSend {
    pub fn from_preview(preview: &SendPreview, reason: impl Into<String>) -> Self {
        Self {
            input_utxo_ids: preview.selected_utxo_ids.clone(),
            destination: preview.destination.clone(),
            amount_sats: preview.amount_sats,
            sweep: preview.sweep,
            mixdepth: preview.mixdepth,
            preview_binding: preview.preview_binding.clone(),
            reason: reason.into(),
            created_unix_seconds: crate::scan_window::now_unix_seconds(),
            created_tip_height: None,
            quarantined_corrupt: false,
        }
    }

    /// Fail-closed sentinel for a quarantined corrupt persistence file.
    pub fn quarantined_corrupt_sentinel() -> Self {
        Self {
            input_utxo_ids: Vec::new(),
            destination: String::new(),
            amount_sats: 0,
            sweep: false,
            mixdepth: 0,
            preview_binding: "quarantined-corrupt-pending-unknown".into(),
            reason: "pending-unknown record was corrupt and quarantined".into(),
            created_unix_seconds: crate::scan_window::now_unix_seconds(),
            created_tip_height: None,
            quarantined_corrupt: true,
        }
    }

    /// True when `utxo_id` is locked by this pending-unknown send.
    pub fn locks(&self, utxo_id: &str) -> bool {
        self.input_utxo_ids.iter().any(|id| id == utxo_id)
    }
}

/// Remove pending-unknown inputs from a coin list before preview/selection.
pub fn exclude_pending_unknown<'a>(
    coins: &'a [ClassifiedCoin],
    pending: &[PendingUnknownSend],
) -> Vec<&'a ClassifiedCoin> {
    coins
        .iter()
        .filter(|c| !pending.iter().any(|p| p.locks(&c.coin.utxo)))
        .collect()
}

/// Refuse a selection that touches pending-unknown inputs.
pub fn require_no_pending_unknown(
    selected_ids: &[String],
    pending: &[PendingUnknownSend],
) -> Result<()> {
    if pending.iter().any(|p| p.quarantined_corrupt)
        || selected_ids
            .iter()
            .any(|id| pending.iter().any(|p| p.locks(id)))
    {
        return Err(Error::Mix(
            "some selected coins belong to a send whose outcome is still unknown; do not resend — Sync/reconcile first so the same coins cannot be paid twice".into(),
        ));
    }
    Ok(())
}

/// Reconciliation verdict for a pending-unknown send.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PendingReconcile {
    /// A history transaction spends the pinned inputs: it broadcast.
    Broadcast { txid: String },
    /// Every pinned input is still present unspent on the daemon and no
    /// history spend exists after a completed sync: safe to release.
    NotBroadcastSafeToRelease,
    /// Cannot tell yet: keep inputs locked.
    StillUnknown,
}

/// Minimum age of an unknown outcome before absence of evidence may
/// release its inputs. A broadcast transaction needs time to propagate
/// to the daemon/Neutrino view; releasing sooner could free coins a
/// live payment already spent and invite a double-pay.
pub const PENDING_UNKNOWN_MIN_AGE_SECS: u64 = 30 * 60;
/// Minimum chain advance (blocks) before release, when both the
/// creation tip and the reconciliation tip are known.
pub const PENDING_UNKNOWN_MIN_BLOCKS: u64 = 2;

/// Evidence reconciliation may use. Every field is required for a
/// release verdict; missing evidence is `StillUnknown`, never a guess.
/// In particular `daemon_utxo_ids` must come from the JoinMarket daemon
/// UTXO list for this wallet — inputs merely appearing in a Neutrino
/// sync report prove nothing about the daemon's view and must be passed
/// as `None` here.
#[derive(Debug, Clone, Copy)]
pub struct PendingReconcileEvidence<'a> {
    /// UTXO ids from the daemon (`GET /wallet/{name}/utxos`) for the
    /// exact wallet, or `None` when that list could not be read.
    pub daemon_utxo_ids: Option<&'a [String]>,
    /// History spends `(txid, spent_outpoints)` from Neutrino history.
    pub history_spends: &'a [(String, Vec<String>)],
    /// True only when the history read itself succeeded and covered the
    /// wallet; a failed/empty-by-error history read is not evidence.
    pub history_complete: bool,
    /// True only after a completed (not partial/stale) Sync.
    pub sync_complete: bool,
    pub now_unix_seconds: u64,
    pub current_tip_height: Option<u64>,
}

/// Reconcile one pending-unknown send against daemon + history evidence.
///
/// Broadcast is proven by a history transaction spending every pinned
/// input. Release (not broadcast) requires ALL of: completed sync,
/// complete history with no spend of any pinned input, every pinned
/// input present in the daemon UTXO list, minimum age, and — when tip
/// data is available on both sides — minimum block advance. Anything
/// else stays unknown and the inputs stay locked.
pub fn reconcile_pending_unknown(
    pending: &PendingUnknownSend,
    evidence: &PendingReconcileEvidence<'_>,
) -> PendingReconcile {
    if pending.quarantined_corrupt || pending.input_utxo_ids.is_empty() {
        return PendingReconcile::StillUnknown;
    }
    for (txid, spent) in evidence.history_spends {
        if pending
            .input_utxo_ids
            .iter()
            .all(|id| spent.iter().any(|s| s == id))
            && crate::addresses::is_valid_txid(txid)
        {
            return PendingReconcile::Broadcast { txid: txid.clone() };
        }
    }
    if !evidence.sync_complete || !evidence.history_complete {
        return PendingReconcile::StillUnknown;
    }
    // Any history spend touching a pinned input (even a subset) means
    // the inputs are being spent by something: never release.
    if evidence
        .history_spends
        .iter()
        .any(|(_, spent)| pending.input_utxo_ids.iter().any(|id| spent.contains(id)))
    {
        return PendingReconcile::StillUnknown;
    }
    let Some(daemon_utxo_ids) = evidence.daemon_utxo_ids else {
        return PendingReconcile::StillUnknown;
    };
    if !pending
        .input_utxo_ids
        .iter()
        .all(|id| daemon_utxo_ids.iter().any(|d| d == id))
    {
        // Inputs gone from the daemon but no matching history spend:
        // still unknown.
        return PendingReconcile::StillUnknown;
    }
    // Propagation safeguard: minimum age, and minimum block advance
    // when tip data is available. No timestamp = no release.
    if pending.created_unix_seconds == 0
        || evidence
            .now_unix_seconds
            .saturating_sub(pending.created_unix_seconds)
            < PENDING_UNKNOWN_MIN_AGE_SECS
    {
        return PendingReconcile::StillUnknown;
    }
    if let Some(created_tip) = pending.created_tip_height {
        match evidence.current_tip_height {
            Some(tip)
                if tip.saturating_sub(created_tip) >= PENDING_UNKNOWN_MIN_BLOCKS => {}
            _ => return PendingReconcile::StillUnknown,
        }
    }
    PendingReconcile::NotBroadcastSafeToRelease
}

// ---------------------------------------------------------------------------
// Persistence: wallet-scoped, atomic, private, fail-closed on corruption.
// ---------------------------------------------------------------------------

/// On-disk shape. Destination, amount and the free-text reason are
/// deliberately NOT persisted (privacy): reconciliation needs only the
/// pinned inputs, pocket, binding identity and timestamps. The binding
/// is stored hashed because some bindings embed the destination.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct PendingUnknownFile {
    version: u32,
    wallet_name: String,
    entries: Vec<PendingUnknownSend>,
}

/// File holding one wallet's pending-unknown sends, beside its wallet
/// file (`<name>.pending-unknown-send.json` next to `<name>.wallet`).
pub fn pending_unknown_path(wallet_path: &std::path::Path) -> std::path::PathBuf {
    let stem = wallet_path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "wallet".to_string());
    wallet_path.with_file_name(format!("{stem}.pending-unknown-send.json"))
}

fn pending_binding_hash(binding: &str) -> String {
    use bitcoin::hashes::{sha256, Hash};
    format!("sha256:{}", sha256::Hash::hash(binding.as_bytes()))
}

fn pending_for_disk(entry: &PendingUnknownSend) -> PendingUnknownSend {
    PendingUnknownSend {
        input_utxo_ids: entry.input_utxo_ids.clone(),
        destination: String::new(),
        amount_sats: 0,
        sweep: entry.sweep,
        mixdepth: entry.mixdepth,
        preview_binding: if entry.preview_binding.starts_with("sha256:")
            || entry.quarantined_corrupt
        {
            entry.preview_binding.clone()
        } else {
            pending_binding_hash(&entry.preview_binding)
        },
        reason: "broadcast outcome unknown (restored after restart)".into(),
        created_unix_seconds: entry.created_unix_seconds,
        created_tip_height: entry.created_tip_height,
        quarantined_corrupt: entry.quarantined_corrupt,
    }
}

/// Persist `entries` for one wallet atomically: unique temp file created
/// owner-only (0600 on Unix) beside the target, fsync, rename over the
/// target, fsync the directory (Unix). An empty entry list removes the
/// file. Refuses a symlinked target/temp path.
pub fn save_pending_unknown(
    wallet_path: &std::path::Path,
    wallet_name: &str,
    entries: &[PendingUnknownSend],
) -> Result<()> {
    let path = pending_unknown_path(wallet_path);
    if entries.is_empty() {
        match std::fs::remove_file(&path) {
            Ok(()) => return Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(Error::Io(e)),
        }
    }
    if std::fs::symlink_metadata(&path)
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(false)
    {
        return Err(Error::Config(
            "refusing to write pending-unknown state through a symlink".into(),
        ));
    }
    let file = PendingUnknownFile {
        version: 1,
        wallet_name: wallet_name.to_string(),
        entries: entries.iter().map(pending_for_disk).collect(),
    };
    let body = serde_json::to_string_pretty(&file)
        .map_err(|e| Error::Config(format!("pending-unknown state: {e}")))?;
    let dir = path
        .parent()
        .filter(|d| !d.as_os_str().is_empty())
        .map(|d| d.to_path_buf())
        .unwrap_or_else(|| std::path::PathBuf::from("."));
    std::fs::create_dir_all(&dir).map_err(Error::Io)?;
    /// Unique temp name without a randomness dependency: pid + time +
    /// a process-local counter, created with create_new so a collision
    /// or planted symlink fails instead of being followed.
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let mut tmp_path = None;
    for _ in 0..16 {
        let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let candidate = dir.join(format!(
            ".pending-unknown-{}-{}-{}.tmp",
            std::process::id(),
            crate::scan_window::now_unix_seconds(),
            n
        ));
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        match opts.open(&candidate) {
            Ok(mut tmp) => {
                use std::io::Write;
                let write = tmp
                    .write_all(body.as_bytes())
                    .and_then(|()| tmp.sync_all());
                drop(tmp);
                if let Err(e) = write {
                    let _ = std::fs::remove_file(&candidate);
                    return Err(Error::Io(e));
                }
                tmp_path = Some(candidate);
                break;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(Error::Io(e)),
        }
    }
    let tmp_path = tmp_path.ok_or_else(|| {
        Error::Config("could not create pending-unknown temp file".into())
    })?;
    if let Err(e) = std::fs::rename(&tmp_path, &path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(Error::Io(e));
    }
    #[cfg(unix)]
    {
        if let Ok(d) = std::fs::File::open(&dir) {
            let _ = d.sync_all();
        }
    }
    Ok(())
}

/// Load one wallet's persisted pending-unknown sends.
///
/// Missing file = none. A corrupt, oversized, wrong-wallet or
/// wrong-version file is quarantined (renamed aside, never deleted) and
/// reported as the fail-closed sentinel, so its unknown inputs can
/// never be freed by simply restarting the app. Entries with no
/// timestamp are stamped at load, restarting the minimum-age clock.
pub fn load_pending_unknown(
    wallet_path: &std::path::Path,
    wallet_name: &str,
) -> Vec<PendingUnknownSend> {
    let path = pending_unknown_path(wallet_path);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Vec::new(),
        Err(_) => {
            quarantine_pending_unknown(&path);
            return vec![PendingUnknownSend::quarantined_corrupt_sentinel()];
        }
    };
    let parsed: std::result::Result<PendingUnknownFile, _> = serde_json::from_str(&text);
    match parsed {
        Ok(file)
            if text.len() <= 1_048_576
                && file.version == 1
                && file.wallet_name == wallet_name
                && file.entries.iter().all(|e| {
                    e.quarantined_corrupt
                        || (!e.input_utxo_ids.is_empty()
                            && e.input_utxo_ids.iter().all(|id| {
                                id.rsplit_once(':').is_some_and(|(txid, vout)| {
                                    crate::addresses::is_valid_txid(txid)
                                        && vout.parse::<u32>().is_ok()
                                })
                            }))
                }) =>
        {
            let now = crate::scan_window::now_unix_seconds();
            file.entries
                .into_iter()
                .map(|mut e| {
                    if e.created_unix_seconds == 0 {
                        e.created_unix_seconds = now;
                    }
                    e
                })
                .collect()
        }
        _ => {
            quarantine_pending_unknown(&path);
            // Persist the sentinel so the block survives the next
            // restart too (the quarantined original is kept aside).
            let sentinel = PendingUnknownSend::quarantined_corrupt_sentinel();
            let _ = save_pending_unknown(wallet_path, wallet_name, &[sentinel.clone()]);
            vec![sentinel]
        }
    }
}

fn quarantine_pending_unknown(path: &std::path::Path) {
    let stamp = crate::scan_window::now_unix_seconds();
    for n in 0..16 {
        let target = path.with_extension(format!("json.corrupt-{stamp}-{n}"));
        if !target.exists() && std::fs::rename(path, &target).is_ok() {
            return;
        }
    }
}

/// daemon-session idle check before direct-send, including
/// Auto-Mix. Identity-checked; fails closed on any doubt.
pub async fn ensure_idle_before_direct_send(
    client: &JmClient,
    walletname: &str,
    token: &str,
) -> Result<()> {
    let session = client.session().await?;
    session.ensure_idle_for_direct_send(walletname)?;
    match client.tumbler_status(walletname, token).await {
        Ok(Some(plan)) if plan.is_running() => Err(Error::Mix(
            "Auto-Mix is running on the daemon; stop it or wait for it to finish before sending".into(),
        )),
        Ok(_) => Ok(()),
        Err(e) => Err(Error::Mix(format!(
            "could not confirm Auto-Mix is idle before sending ({}); refusing to send until daemon status is known",
            crate::logutil::scrub_daemon_error_text(&e.to_string())
        ))),
    }
}

/// Parsed BIP21 `bitcoin:` URI .
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bip21Payment {
    pub address: String,
    /// Amount from the URI in sats, when present.
    pub amount_sats: Option<u64>,
}

/// Parse a BIP21 URI or bare address. Amount cross-check: when the caller
/// also has a typed amount, use [`require_bip21_amount_match`].
pub fn parse_bip21(input: &str, network: Network) -> Result<Bip21Payment> {
    let trimmed = input.trim();
    let rest = match trimmed
        .get(..8)
        .filter(|p| p.eq_ignore_ascii_case("bitcoin:"))
    {
        Some(_) => &trimmed[8..],
        None => {
            return Ok(Bip21Payment {
                address: parse_send_destination(trimmed, network)?,
                amount_sats: None,
            })
        }
    };
    let (addr_part, query) = match rest.split_once('?') {
        Some((a, q)) => (a, Some(q)),
        None => (rest, None),
    };
    if addr_part.trim().is_empty() {
        return Err(Error::Mix(
            "payment link has no address; paste a Bitcoin address or a complete bitcoin: link".into(),
        ));
    }
    let address = parse_send_destination(addr_part.trim(), network)?;
    let mut amount_sats = None;
    if let Some(query) = query {
        for pair in query.split('&') {
            let Some((key, value)) = pair.split_once('=') else {
                continue;
            };
            if key.eq_ignore_ascii_case("amount") {
                let decoded = percent_decode(value);
                amount_sats = Some(parse_amount_strict(&decoded, true).map_err(|_| {
                    Error::Mix(
                        "payment link amount is invalid (use a dot for decimals, not a comma)".into(),
                    )
                })?);
            } else if key.to_ascii_lowercase().starts_with("req-") {
                return Err(Error::Mix(
                    "payment link requires a feature this wallet does not support; ask the payee for a plain address and amount".into(),
                ));
            }
        }
    }
    Ok(Bip21Payment {
        address,
        amount_sats,
    })
}

fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = |b: u8| -> Option<u8> {
                match b {
                    b'0'..=b'9' => Some(b - b'0'),
                    b'a'..=b'f' => Some(b - b'a' + 10),
                    b'A'..=b'F' => Some(b - b'A' + 10),
                    _ => None,
                }
            };
            if let (Some(h), Some(l)) = (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                out.push(h * 16 + l);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Cross-check a BIP21 amount against the typed amount: a
/// mismatch blocks instead of silently paying either figure.
pub fn require_bip21_amount_match(
    bip21: &Bip21Payment,
    typed_amount_sats: Option<u64>,
) -> Result<Option<u64>> {
    match (bip21.amount_sats, typed_amount_sats) {
        (Some(link), Some(typed)) if link != typed => Err(Error::Mix(
            "the amount in the payment link does not match the amount you typed; check both and preview again".into(),
        )),
        (Some(link), _) => Ok(Some(link)),
        (None, typed) => Ok(typed),
    }
}

/// POST direct-send to jmwalletd. Caller must already have run hygiene and
/// obtained a fresh auth token. Inputs must be pinned exactly as previewed;
/// `None`/mismatched inputs are refused before anything is broadcast .
pub async fn broadcast_direct_send(
    client: &JmClient,
    walletname: &str,
    token: &str,
    preview: &SendPreview,
    input_utxos: Option<Vec<String>>,
) -> Result<SendBroadcastResult> {
    match broadcast_direct_send_outcome(client, walletname, token, preview, input_utxos).await {
        SendBroadcastOutcome::Broadcast(result) => Ok(result),
        SendBroadcastOutcome::Unknown { reason, .. } => Err(Error::JmApi(format!(
            "{} outcome unknown — do not resend ({reason})",
            crate::jm_client::SEND_OUTCOME_UNKNOWN_PREFIX
        ))),
        SendBroadcastOutcome::RejectedBeforeBroadcast { reason } => Err(Error::Mix(reason)),
    }
}

/// Broadcast with explicit Unknown outcome . Validation and the
/// daemon idle check happen before the POST; anything ambiguous
/// after the POST is `Unknown` with pending-unknown inputs to lock.
pub async fn broadcast_direct_send_outcome(
    client: &JmClient,
    walletname: &str,
    token: &str,
    preview: &SendPreview,
    input_utxos: Option<Vec<String>>,
) -> SendBroadcastOutcome {
    match broadcast_direct_send_inner(client, walletname, token, preview, input_utxos).await {
        Ok(result) => SendBroadcastOutcome::Broadcast(result),
        Err(outcome) => outcome,
    }
}

async fn broadcast_direct_send_inner(
    client: &JmClient,
    walletname: &str,
    token: &str,
    preview: &SendPreview,
    input_utxos: Option<Vec<String>>,
) -> std::result::Result<SendBroadcastResult, SendBroadcastOutcome> {
    let reject = |reason: String| SendBroadcastOutcome::RejectedBeforeBroadcast { reason };
    if !preview.check.allowed {
        let msg = preview
            .check
            .blocks
            .first()
            .map(|b| b.message.clone())
            .unwrap_or_else(|| "Send selection is blocked by hygiene rules".into());
        return Err(reject(msg));
    }
    if !preview.binding_is_intact() {
        return Err(reject(
            "Send preview is stale or was altered — preview again".into(),
        ));
    }
    let input_utxos = match input_utxos {
        Some(ids) if !ids.is_empty() => ids,
        _ => {
            return Err(reject(
                "Send inputs must be pinned from the preview; refusing daemon-chosen coins"
                    .into(),
            ))
        }
    };
    let mut a = input_utxos.clone();
    a.sort();
    a.dedup();
    let mut b = preview.selected_utxo_ids.clone();
    b.sort();
    b.dedup();
    if a != b || input_utxos.len() != preview.selected_utxo_ids.len() {
        return Err(reject(
            "Send inputs changed since preview — preview again before sending".into(),
        ));
    }
    // The bound fee choice goes to the daemon exactly as previewed:
    // presets as a block target, custom as sat/kvB, legacy omitted.
    if let Some(txfee) = preview.fee_txfee {
        let valid = (1..=MAX_FEE_RATE_SAT_VB * 1000).contains(&txfee)
            && preview.fee_matches(preview_fee_choice(preview).as_ref());
        if !valid {
            return Err(reject(
                "Send fee choice is invalid — preview again before sending".into(),
            ));
        }
    }
    let request = DirectSendRequest {
        mixdepth: preview.mixdepth,
        amount_sats: preview.amount_sats,
        destination: preview.destination.clone(),
        txfee: preview.fee_txfee,
        input_utxos: Some(input_utxos.clone()),
        rbf: Some(true),
    };
    // daemon idle (CoinJoin/Maker/Auto-Mix) verified before POST.
    if let Err(e) = ensure_idle_before_direct_send(client, walletname, token).await {
        return Err(reject(crate::logutil::scrub_daemon_error_text(
            &e.to_string(),
        )));
    }
    let result: DirectSendResult =
        match client.direct_send_outcome(walletname, token, &request).await {
            crate::jm_client::DirectSendOutcome::Broadcast(r) => r,
            crate::jm_client::DirectSendOutcome::Unknown { reason } => {
                return Err(SendBroadcastOutcome::Unknown {
                    pending: PendingUnknownSend::from_preview(preview, reason.clone()),
                    reason,
                });
            }
            crate::jm_client::DirectSendOutcome::RejectedBeforeBroadcast { reason } => {
                return Err(reject(reason));
            }
        };
    // The tx is broadcast: fee problems are reported, never raised as an
    // error that could invite a retry/double-send.
    let (verified, verification_note, message) = match result.fee_sats {
        Some(fee) if preview.max_fee_sats > 0 && fee > preview.max_fee_sats => (
            false,
            format!(
                "WARNING: broadcast fee {fee} sats exceeds the previewed cap {} sats. \
                 Verify the transaction before sending again.",
                preview.max_fee_sats
            ),
            "Payment broadcast, but the fee exceeded the previewed cap — verify before sending again."
                .to_string(),
        ),
        Some(fee) => (
            false,
            format!(
                "Fee {fee} sats is within the previewed cap. Change/destination \
                 verification needs the broadcast transaction hex."
            ),
            "Payment broadcast.".to_string(),
        ),
        None => (
            false,
            "Daemon did not report the fee; verify the transaction in Activity/Sync.".into(),
            "Payment broadcast.".to_string(),
        ),
    };
    Ok(SendBroadcastResult {
        txid: result.txid,
        mixdepth: preview.mixdepth,
        amount_sats: preview.amount_sats,
        destination: preview.destination.clone(),
        fee_sats: result.fee_sats,
        message,
        balance: None,
        coins: None,
        refresh_note: String::new(),
        coins_refreshed: false,
        input_utxo_ids: input_utxos,
        preview_binding: preview.preview_binding.clone(),
        verified,
        verification_note,
        fee_option: if preview.fee_option.is_empty() {
            "default".into()
        } else {
            preview.fee_option.clone()
        },
        fee_txfee: preview.fee_txfee,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hygiene::HygieneCode;
    use crate::mixdepth::CoinRef;
    use crate::seed::MnemonicLength;
    use crate::wallet_file::UnlockedWallet;
    use tempfile::TempDir;

    const PW: &str = "unit-test-password";

    fn wallet(net: Network) -> (TempDir, UnlockedWallet) {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("t.wallet");
        let w = UnlockedWallet::create(&path, PW, MnemonicLength::Words12, net, 5).unwrap();
        (dir, w)
    }

    #[test]
    fn mixed_pocket_to_deposit_pocket_0_warns_and_requires_ack_in_easy_mode() {
        let (_d, w) = wallet(Network::Signet);
        let dest_p0 = crate::hygiene::peek_receive_address(&w, Mixdepth(0)).unwrap();
        let dest_p2 = crate::hygiene::peek_receive_address(&w, Mixdepth(2)).unwrap();
        let src_addr = crate::hygiene::peek_receive_address(&w, Mixdepth(1)).unwrap();
        let coins = vec![ClassifiedCoin {
            coin: CoinRef {
                utxo: "cc:0".into(),
                mixdepth: 1,
                value_sats: 200_000,
                address: src_addr,
                confirmations: 6,
                frozen: false,
                locktime: None,
            },
            change: false,
            index: 0,
        }];

        let p0_preview = preview_send_selection_explicit(
            &w,
            &coins,
            &dest_p0,
            Some(50_000),
            false,
            1,
            None,
            SpendUiMode::Easy,
        )
        .unwrap();
        assert!(p0_preview.check.allowed);
        assert!(
            p0_preview.requires_privacy_ack,
            "Mixed -> Pocket 0 must require explicit acknowledgement even in Easy mode"
        );
        assert!(
            p0_preview
                .check
                .warnings
                .iter()
                .any(|w| w.message.contains("Pocket 0 (Deposit / Unmixed)")),
            "expected Pocket 0 privacy warning, got: {:?}",
            p0_preview.check.warnings
        );

        let p2_preview = preview_send_selection_explicit(
            &w,
            &coins,
            &dest_p2,
            Some(50_000),
            false,
            1,
            None,
            SpendUiMode::Easy,
        )
        .unwrap();
        assert!(p2_preview.check.allowed);
        assert!(
            !p2_preview.requires_privacy_ack,
            "Mixed -> Mixed (Pocket 1 -> Pocket 2) should not require Pocket 0 ack in Easy mode"
        );
    }


    #[test]
    fn parse_destination_requires_matching_network() {
        let (_d, w) = wallet(Network::Signet);
        let addr = crate::hygiene::peek_receive_address(&w, Mixdepth(0)).unwrap();
        // Own address string is valid for Signet parse (network check only here).
        assert!(parse_send_destination(&addr, Network::Signet).is_ok());
        assert!(parse_send_destination(&addr, Network::Bitcoin).is_err());
        assert!(parse_send_destination("not-an-address", Network::Signet).is_err());
        assert!(parse_send_destination("  ", Network::Signet).is_err());
    }

    #[test]
    fn preview_blocks_cross_mixdepth_selection() {
        let (_d, w) = wallet(Network::Signet);
        let a = ClassifiedCoin {
            coin: CoinRef {
                utxo: "aa:0".into(),
                mixdepth: 0,
                value_sats: 20_000,
                address: "tb1qa".into(),
                confirmations: 2,
                frozen: false,
                locktime: None,
            },
            change: false,
            index: 0,
        };
        let b = ClassifiedCoin {
            coin: CoinRef {
                utxo: "bb:0".into(),
                mixdepth: 1,
                value_sats: 30_000,
                address: "tb1qb".into(),
                confirmations: 2,
                frozen: false,
                locktime: None,
            },
            change: false,
            index: 0,
        };
        // External-looking dest — may fail parse if invalid bech32; use a real derived addr on MD2.
        let dest = crate::hygiene::peek_receive_address(&w, Mixdepth(2)).unwrap();
        let preview = preview_send_selection(
            &w,
            &[a, b],
            &dest,
            10_000,
            0,
            Some(&["aa:0".into(), "bb:0".into()]),
            SpendUiMode::Easy,
        )
        .unwrap();
        assert!(!preview.check.allowed);
        assert!(preview
            .check
            .blocks
            .iter()
            .any(|x| x.code == HygieneCode::CrossMixdepthMerge));
    }

    fn coin(utxo: &str, md: u32, value: u64, conf: u32, frozen: bool) -> ClassifiedCoin {
        ClassifiedCoin {
            coin: CoinRef {
                utxo: utxo.into(),
                mixdepth: md,
                value_sats: value,
                address: "tb1qcoin".into(),
                confirmations: conf,
                frozen,
                locktime: None,
            },
            change: false,
            index: 0,
        }
    }

    /// Well-known testnet/signet P2WPKH — external, not derived from the wallet.
    const EXT_DEST: &str = "tb1qw508d6qejxtdg4y5r3zarvary0c5xw7kxpjzsx";

    #[test]
    fn preview_auto_select_ignores_unconfirmed_and_blocks_empty_confirmed() {
        let (_d, w) = wallet(Network::Signet);
        let coins = vec![
            coin("pend:0", 0, 50_000, 0, false),
            coin("froz:0", 0, 80_000, 6, true),
        ];
        let preview = preview_send_selection(
            &w,
            &coins,
            EXT_DEST,
            10_000,
            0,
            None,
            SpendUiMode::Easy,
        )
        .unwrap();
        assert_eq!(preview.selected_total_sats, 0);
        assert!(!preview.check.allowed);
        assert!(preview
            .check
            .blocks
            .iter()
            .any(|x| x.code == HygieneCode::InvalidSelection));
    }

    #[test]
    fn preview_auto_select_blocks_amount_over_confirmed_spendable() {
        let (_d, w) = wallet(Network::Signet);
        let coins = vec![
            coin("ok:0", 0, 20_000, 3, false),
            coin("pend:0", 0, 900_000, 0, false), // must not inflate capacity
        ];
        let preview = preview_send_selection(
            &w,
            &coins,
            EXT_DEST,
            25_000,
            0,
            None,
            SpendUiMode::Easy,
        )
        .unwrap();
        assert_eq!(preview.selected_total_sats, 20_000);
        assert!(!preview.check.allowed);
        assert!(preview
            .check
            .blocks
            .iter()
            .any(|b| b.message.contains("exceeds spendable")));
    }

    #[test]
    fn preview_auto_select_allows_amount_within_confirmed() {
        let (_d, w) = wallet(Network::Signet);
        let coins = vec![coin("ok:0", 0, 50_000, 3, false)];
        let preview = preview_send_selection(
            &w,
            &coins,
            EXT_DEST,
            10_000,
            0,
            None,
            SpendUiMode::Easy,
        )
        .unwrap();
        assert!(preview.check.allowed);
        assert_eq!(preview.selected_total_sats, 50_000);
        assert!(!preview.sweep);
    }

    #[test]
    fn auto_send_keeps_leftover_change_apart_from_cleaner_coins() {
        let (_d, w) = wallet(Network::Signet);
        let mut cleaner = coin("clean:0", 1, 767_798, 6, false);
        cleaner.change = false;
        cleaner.coin.address = "tb1qcleaner".into();
        let mut leftover = coin("left:0", 1, 2_666, 6, false);
        leftover.change = true;
        leftover.coin.address = "tb1qleftover".into();
        let coins = vec![cleaner, leftover];

        let small = preview_send_selection(
            &w,
            &coins,
            EXT_DEST,
            2_000,
            1,
            None,
            SpendUiMode::Easy,
        )
        .unwrap();
        assert!(small.check.allowed);
        assert_eq!(small.selected_utxo_count, 1);
        assert_eq!(small.selected_total_sats, 767_798);

        let sweep = preview_send_selection(
            &w,
            &coins,
            EXT_DEST,
            0,
            1,
            None,
            SpendUiMode::Easy,
        )
        .unwrap();
        assert!(sweep.check.allowed);
        assert_eq!(sweep.selected_utxo_count, 1);
        assert_eq!(sweep.selected_total_sats, 767_798);

        let still_cleaner = preview_send_selection(
            &w,
            &coins,
            EXT_DEST,
            2_500,
            1,
            None,
            SpendUiMode::Easy,
        )
        .unwrap();
        assert_eq!(still_cleaner.selected_total_sats, 767_798);

        let ids = auto_send_utxo_ids(&coins, 1, 2_000).unwrap();
        assert_eq!(ids, vec!["clean:0".to_string()]);
    }

    #[test]
    fn auto_send_blocks_easy_amount_that_needs_leftover_and_cleaner() {
        let (_d, w) = wallet(Network::Signet);
        let mut cleaner = coin("clean:0", 1, 5_000, 6, false);
        cleaner.coin.address = "tb1qcleaner".into();
        let mut leftover = coin("left:0", 1, 2_000, 6, false);
        leftover.change = true;
        leftover.coin.address = "tb1qleftover".into();
        let coins = vec![cleaner, leftover];
        let preview = preview_send_selection(
            &w,
            &coins,
            EXT_DEST,
            6_000,
            1,
            None,
            SpendUiMode::Easy,
        )
        .unwrap();
        assert!(!preview.check.allowed);
        assert!(preview
            .check
            .blocks
            .iter()
            .any(|b| b.code == HygieneCode::LeftoverWithClean));
    }


    #[test]
    fn auto_send_uses_leftover_alone_when_cleaner_cannot_cover_amount() {
        let (_d, w) = wallet(Network::Signet);
        let mut cleaner = coin("clean:0", 1, 1_000, 6, false);
        cleaner.coin.address = "tb1qcleaner".into();
        let mut leftover = coin("left:0", 1, 8_000, 6, false);
        leftover.change = true;
        leftover.coin.address = "tb1qleftover".into();
        let coins = vec![cleaner, leftover];
        let preview = preview_send_selection(
            &w,
            &coins,
            EXT_DEST,
            3_000,
            1,
            None,
            SpendUiMode::Easy,
        )
        .unwrap();
        assert!(preview.check.allowed);
        assert_eq!(preview.selected_utxo_count, 1);
        assert_eq!(preview.selected_total_sats, 8_000);
        assert_eq!(
            auto_send_utxo_ids(&coins, 1, 3_000).unwrap(),
            vec!["left:0".to_string()]
        );
    }

    #[test]
    fn b2_strict_amount_parser_and_explicit_sweep() {
        assert_eq!(parse_amount_strict("0.5", true).unwrap(), 50_000_000);
        assert_eq!(parse_amount_strict("10000", false).unwrap(), 10_000);
        for bad in ["", "abc", "-5", "0,5", "1,000", "0x10", "1e-3", "0", "0.000000001"] {
            assert!(parse_amount_strict(bad, true).is_err(), "{bad} must not parse as BTC");
        }
        assert!(parse_amount_strict("1.5", false).is_err());
        assert!(validate_send_amount(Some(0), false).is_err());
        assert!(validate_send_amount(None, false).is_err());
        assert_eq!(validate_send_amount(None, true).unwrap(), 0);
        let (_d, w) = wallet(Network::Signet);
        let coins = vec![coin("ok:0", 0, 50_000, 3, false)];
        assert!(preview_send_selection_explicit(
            &w, &coins, EXT_DEST, Some(0), false, 0, None, SpendUiMode::Easy
        )
        .is_err());
        let sweep = preview_send_selection_explicit(
            &w, &coins, EXT_DEST, None, true, 0, None, SpendUiMode::Easy,
        )
        .unwrap();
        assert!(sweep.sweep && sweep.check.allowed);
        assert_eq!(sweep.selected_utxo_ids, vec!["ok:0".to_string()]);
    }

    #[test]
    fn revalidate_preview_preserves_auto_disclosure_privacy_ack() {
        // Regression (0.5.2 Bug #8): Expert mode auto-send from Mixdepth 0
        // with a small cleaner coin + a needs-care change coin triggers an
        // auto_disclosure warning (requires_privacy_ack = true). Revalidation
        // passes Some(&preview.selected_utxo_ids), which does not re-emit
        // auto_disclosure; it must still succeed and keep requires_privacy_ack.
        let (_d, w) = wallet(Network::Signet);
        let mut small_clean = coin("clean:0", 0, 10_000, 10, false);
        small_clean.coin.address = "tb1qclean0".into();
        let mut care_change = coin("care:0", 0, 200_000, 10, false);
        care_change.coin.address = "tb1qcare0".into();
        care_change.change = true;
        let coins = vec![small_clean, care_change];
        let preview = preview_send_selection_explicit_with_fee(
            &w,
            &coins,
            EXT_DEST,
            Some(50_000),
            false,
            0,
            None,
            SpendUiMode::Expert,
            Some(&SendFeeChoice::Normal),
        )
        .unwrap();
        assert!(preview.check.allowed, "preview should be allowed: {:?}", preview.check.blocks);
        assert!(preview.requires_privacy_ack, "auto_disclosure should require privacy ack in Expert mode");
        let fresh = revalidate_preview(&w, &coins, &preview)
            .expect("revalidate_preview must succeed for auto-selected coins with auto_disclosure");
        assert_eq!(fresh.preview_binding, preview.preview_binding);
        assert!(fresh.requires_privacy_ack, "preserved privacy ack requirement must remain enforced");
    }

    #[test]
    fn b1_preview_binding_rejects_changed_confirm() {
        let (_d, w) = wallet(Network::Signet);
        let coins = vec![coin("ok:0", 0, 50_000, 3, false)];
        let preview = preview_send_selection(
            &w, &coins, EXT_DEST, 10_000, 0, None, SpendUiMode::Easy,
        )
        .unwrap();
        assert!(preview.binding_is_intact());
        assert!(preview.matches_confirm(EXT_DEST, 10_000, false, 0, None, SpendUiMode::Easy));
        // Max/sweep after preview, different amount, different pocket: all reject.
        assert!(!preview.matches_confirm(EXT_DEST, 0, true, 0, None, SpendUiMode::Easy));
        assert!(!preview.matches_confirm(EXT_DEST, 9_999, false, 0, None, SpendUiMode::Easy));
        assert!(!preview.matches_confirm(EXT_DEST, 10_000, false, 1, None, SpendUiMode::Easy));
        let mut tampered = preview.clone();
        tampered.amount_sats = 49_000;
        assert!(!tampered.binding_is_intact());
    }

    #[test]
    fn b7_auto_always_pins_and_excludes_unconfirmed_frozen() {
        let coins = vec![
            coin("clean:0", 0, 50_000, 3, false),
            coin("pend:0", 0, 90_000, 0, false),
            coin("froz:0", 0, 90_000, 3, true),
        ];
        // Single-kind pocket previously returned None (daemon chooses).
        assert_eq!(
            auto_send_utxo_ids(&coins, 0, 10_000).unwrap(),
            vec!["clean:0".to_string()]
        );
        assert_eq!(
            auto_send_utxo_ids(&coins, 0, 0).unwrap(),
            vec!["clean:0".to_string()],
            "sweep must not pin unconfirmed/frozen coins"
        );
    }

    #[test]
    fn b8_dust_and_amount_equals_balance_block_fee_disclosed() {
        let (_d, w) = wallet(Network::Signet);
        let coins = vec![coin("ok:0", 0, 50_000, 3, false)];
        let dust = preview_send_selection(
            &w, &coins, EXT_DEST, 100, 0, None, SpendUiMode::Easy,
        )
        .unwrap();
        assert!(!dust.check.allowed);
        let all = preview_send_selection(
            &w, &coins, EXT_DEST, 50_000, 0, None, SpendUiMode::Easy,
        )
        .unwrap();
        assert!(!all.check.allowed, "amount==balance leaves no fee room");
        let ok = preview_send_selection(
            &w, &coins, EXT_DEST, 10_000, 0, None, SpendUiMode::Easy,
        )
        .unwrap();
        assert!(ok.check.allowed);
        assert!(ok.max_fee_sats > ok.fee_reserve_sats && ok.fee_reserve_sats > 0);
        assert!(ok.estimated_change_sats.unwrap() > 0);
        assert!(ok.fee_disclosure.contains("cap"));
    }

    #[test]
    fn b14_verify_broadcast_tx_change_pocket() {
        use bitcoin::{Amount, OutPoint, ScriptBuf, Sequence, TxIn, TxOut, Witness};
        use std::str::FromStr;
        let (_d, w) = wallet(Network::Signet);
        // Coin on a real MD0 address so input ids/values are coherent.
        let own = crate::hygiene::peek_receive_address(&w, Mixdepth(0)).unwrap();
        let prev = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        let mut c = coin(&format!("{prev}:0"), 0, 50_000, 3, false);
        c.coin.address = own;
        let preview = preview_send_selection(
            &w, &[c], EXT_DEST, 10_000, 0, None, SpendUiMode::Easy,
        )
        .unwrap();
        assert!(preview.check.allowed, "{:?}", preview.check.blocks);
        // Build tx: pay EXT_DEST 10_000, change to MD1 receive (wrong pocket).
        let wrong_change = crate::hygiene::peek_receive_address(&w, Mixdepth(1)).unwrap();
        let script = |a: &str| {
            a.parse::<Address<NetworkUnchecked>>()
                .unwrap()
                .require_network(Network::Signet)
                .unwrap()
                .script_pubkey()
        };
        let tx = bitcoin::Transaction {
            version: bitcoin::transaction::Version::TWO,
            lock_time: bitcoin::absolute::LockTime::ZERO,
            input: vec![TxIn {
                previous_output: OutPoint {
                    txid: bitcoin::Txid::from_str(prev).unwrap(),
                    vout: 0,
                },
                script_sig: ScriptBuf::new(),
                sequence: Sequence::MAX,
                witness: Witness::new(),
            }],
            output: vec![
                TxOut { value: Amount::from_sat(10_000), script_pubkey: script(EXT_DEST) },
                TxOut { value: Amount::from_sat(39_800), script_pubkey: script(&wrong_change) },
            ],
        };
        let hex = bitcoin::consensus::encode::serialize_hex(&tx);
        let v = verify_broadcast_tx(&w, &preview, &hex).unwrap();
        assert!(!v.verified);
        assert!(v.problems.iter().any(|p| p.contains("change")), "{:?}", v.problems);
        assert_eq!(v.destination_sats, Some(10_000));
    }

    #[test]
    fn fee_presets_map_to_block_targets_with_static_basis() {
        let economy = resolve_send_fee(Some(&SendFeeChoice::Economy)).unwrap();
        assert_eq!(economy.txfee, Some(12));
        assert_eq!(economy.block_target, Some(12));
        assert_eq!(economy.rate_milli_sat_vb, Some(1_000));
        let normal = resolve_send_fee(Some(&SendFeeChoice::Normal)).unwrap();
        assert_eq!(normal.txfee, Some(3));
        assert_eq!(normal.rate_milli_sat_vb, Some(2_000));
        let fast = resolve_send_fee(Some(&SendFeeChoice::Fast)).unwrap();
        assert_eq!(fast.txfee, Some(1));
        assert_eq!(fast.rate_milli_sat_vb, Some(5_000));
        let default = resolve_send_fee(None).unwrap();
        assert_eq!(default.txfee, None, "absent choice omits txfee (legacy)");
        assert_eq!(default.option, "default");
    }

    #[test]
    fn fee_custom_converts_sat_vb_to_sat_kvb_with_boundaries() {
        let custom = |r: f64| resolve_send_fee(Some(&SendFeeChoice::Custom { sat_per_vb: r }));
        assert_eq!(custom(1.5).unwrap().txfee, Some(1_500));
        assert_eq!(custom(1.001).unwrap().txfee, Some(1_001));
        assert_eq!(custom(200.0).unwrap().txfee, Some(200_000));
        // 1000 and below would be read as a block target, not a rate.
        for bad in [1.0, 0.5, 0.0, -3.0, 200.1, 1_000.0, f64::NAN, f64::INFINITY] {
            assert!(custom(bad).is_err(), "{bad} must reject");
        }
        assert!(custom(1.0).unwrap_err().to_string().contains("1.001"));
        // Warnings, not blocks, at the extremes.
        assert!(custom(1.5).unwrap().warning.unwrap().contains("Very low"));
        assert!(custom(60.0).unwrap().warning.unwrap().contains("Very high"));
        assert!(custom(10.0).unwrap().warning.is_none());
        // JSON shape from the GUI bridge.
        let choice: SendFeeChoice =
            serde_json::from_str(r#"{"kind":"custom","sat_per_vb":1.5}"#).unwrap();
        assert_eq!(choice, SendFeeChoice::Custom { sat_per_vb: 1.5 });
    }

    #[test]
    fn fee_choice_binds_preview_and_drives_estimates() {
        let (_d, w) = wallet(Network::Signet);
        let coins = vec![coin("ok:0", 0, 50_000, 3, false)];
        let preview = |choice: Option<&SendFeeChoice>, amount: Option<u64>, sweep: bool| {
            preview_send_selection_explicit_with_fee(
                &w, &coins, EXT_DEST, amount, sweep, 0, None, SpendUiMode::Easy, choice,
            )
            .unwrap()
        };
        let normal = preview(Some(&SendFeeChoice::Normal), Some(10_000), false);
        assert_eq!(normal.fee_option, "normal");
        assert_eq!(normal.fee_txfee, Some(3));
        assert_eq!(normal.fee_block_target, Some(3));
        assert_eq!(normal.estimated_fee_sats, normal.estimated_vsize * 2);
        assert_eq!(normal.fee_reserve_sats, normal.estimated_fee_sats);
        assert_eq!(
            normal.estimated_change_sats,
            Some(50_000 - 10_000 - normal.estimated_fee_sats)
        );
        assert!(normal.binding_is_intact());
        assert!(normal.fee_matches(Some(&SendFeeChoice::Normal)));
        assert!(!normal.fee_matches(Some(&SendFeeChoice::Fast)));
        assert!(!normal.fee_matches(None));

        let fast = preview(Some(&SendFeeChoice::Fast), Some(10_000), false);
        assert_ne!(fast.preview_binding, normal.preview_binding, "fee change invalidates preview");
        assert_eq!(fast.estimated_fee_sats, fast.estimated_vsize * 5);

        let custom = preview(
            Some(&SendFeeChoice::Custom { sat_per_vb: 1.5 }),
            Some(10_000),
            false,
        );
        assert_eq!(custom.fee_txfee, Some(1_500));
        assert_eq!(
            custom.estimated_fee_sats,
            (custom.estimated_vsize * 1_500 + 999) / 1000
        );
        assert!(custom.fee_warning.as_deref().unwrap().contains("Very low"));
        // Tampering with the bound fee breaks the fingerprint.
        let mut tampered = custom.clone();
        tampered.fee_txfee = Some(2_000);
        assert!(!tampered.binding_is_intact());
        // Revalidation reconstructs the same fee.
        let fresh = revalidate_preview(&w, &coins, &custom).unwrap();
        assert_eq!(fresh.preview_binding, custom.preview_binding);

        // Sweep recipient accounts for the chosen rate.
        let sweep = preview(Some(&SendFeeChoice::Fast), None, true);
        assert_eq!(
            sweep.estimated_recipient_sats,
            Some(50_000 - sweep.estimated_fee_sats)
        );
        // Legacy default unchanged: 1 sat/vB reserve, no txfee.
        let legacy = preview(None, Some(10_000), false);
        assert_eq!(legacy.fee_option, "default");
        assert_eq!(legacy.fee_txfee, None);
        assert_eq!(legacy.fee_reserve_sats, legacy.estimated_vsize);
    }

    #[test]
    fn fee_high_rate_blocks_when_no_room_and_caps() {
        let (_d, w) = wallet(Network::Signet);
        let coins = vec![coin("ok:0", 0, 50_000, 3, false)];
        // 200 sat/vB on ~141 vB = ~28,200 sats: amount 40,000 leaves no room.
        let preview = preview_send_selection_explicit_with_fee(
            &w,
            &coins,
            EXT_DEST,
            Some(40_000),
            false,
            0,
            None,
            SpendUiMode::Easy,
            Some(&SendFeeChoice::Custom { sat_per_vb: 200.0 }),
        )
        .unwrap();
        assert!(!preview.check.allowed);
        assert!(preview.estimated_fee_sats <= preview.max_fee_sats);
        // Invalid custom rate fails the preview call itself.
        assert!(preview_send_selection_explicit_with_fee(
            &w,
            &coins,
            EXT_DEST,
            Some(10_000),
            false,
            0,
            None,
            SpendUiMode::Easy,
            Some(&SendFeeChoice::Custom { sat_per_vb: 1.0 }),
        )
        .is_err());
    }
}

#[cfg(test)]
mod tests_051 {
    use super::*;
    use crate::mixdepth::CoinRef;

    fn cc(id: &str, addr: &str, value: u64, change: bool) -> ClassifiedCoin {
        ClassifiedCoin {
            coin: CoinRef {
                utxo: id.into(),
                mixdepth: 0,
                value_sats: value,
                address: addr.into(),
                confirmations: 10,
                frozen: false,
                locktime: None,
            },
            change,
            index: 0,
        }
    }

    #[test]
    fn group_choice_by_amount_plus_fee_falls_through() {
        // Cleaner exactly amount+small, needs-care larger: cleaner cannot
        // cover amount+fee, care can .
        let coins = vec![
            cc("clean:0", "tb1qclean", 100_000, false),
            cc("care:0", "tb1qcare", 200_000, true),
        ];
        let sel = auto_send_selection_with_fee_rate(&coins, 0, 99_950, 1_000).unwrap();
        assert_eq!(sel.utxo_ids, vec!["care:0".to_string()]);
        assert!(sel.disclosure.is_some());
        // Sweep with dust cleaner chooses care group; Max = group total.
        let coins2 = vec![
            cc("clean:0", "tb1qclean", 600, false),
            cc("care:0", "tb1qcare", 200_000, true),
        ];
        let sweep = auto_send_selection_with_fee_rate(&coins2, 0, 0, 1_000).unwrap();
        assert_eq!(sweep.group_total_sats, 200_000);
        assert_eq!(send_max_group_total_sats(&coins2, 0), Some(200_000));
    }

    #[test]
    fn auto_selection_respects_cap_by_whole_groups() {
        // 600 coins on one reused address: never pin 600, disclose.
        let coins: Vec<ClassifiedCoin> = (0..600)
            .map(|i| cc(&format!("c{i}:0"), "tb1qreused", 10_000, false))
            .collect();
        let sel = auto_send_selection_with_fee_rate(&coins, 0, 0, 1_000).unwrap();
        assert!(sel.utxo_ids.len() <= MAX_SEND_INPUTS + 1);
        assert!(sel.truncated);
        assert!(sel.disclosure.is_some());
    }

    #[test]
    fn vsize_by_destination_script_type() {
        // P2WPKH 31, P2TR 43 output vB (probe: 141 vs 153).
        assert_eq!(
            destination_output_vsize("tb1qw508d6qejxtdg4y5r3zarvary0c5xw7kxpjzsx", Network::Signet).unwrap(),
            31
        );
        assert_eq!(estimate_send_vsize_with_output(1, true, 43), 153);
        assert_eq!(witness_program_version(&[0x51, 32]), None); // truncated
        let mut script = vec![0x52u8, 32];
        script.extend([7u8; 32]);
        assert_eq!(witness_program_version(&script), Some(2));
    }

    #[test]
    fn parser_parity_and_bip21() {
        assert_eq!(parse_amount_strict(".5", true).unwrap(), 50_000_000);
        assert_eq!(parse_amount_strict("5.", true).unwrap(), 500_000_000);
        let err = parse_amount_strict("0,5", true).unwrap_err();
        assert!(err.to_string().contains("comma"), "{err}");
        let uri = "bitcoin:tb1qw508d6qejxtdg4y5r3zarvary0c5xw7kxpjzsx?amount=0.001";
        let parsed = parse_bip21(uri, Network::Signet).unwrap();
        assert_eq!(parsed.amount_sats, Some(100_000));
        assert!(require_bip21_amount_match(&parsed, Some(100_000)).is_ok());
        assert!(require_bip21_amount_match(&parsed, Some(1)).is_err());
    }

    #[test]
    fn pending_unknown_locks_and_reconciles() {
        let txid = "a".repeat(64);
        let input = format!("{txid}:0");
        let created = 1_700_000_000u64;
        let pending = PendingUnknownSend {
            input_utxo_ids: vec![input.clone()],
            destination: "tb1qdest".into(),
            amount_sats: 10_000,
            sweep: false,
            mixdepth: 0,
            preview_binding: "b".into(),
            reason: "lost".into(),
            created_unix_seconds: created,
            created_tip_height: Some(100),
            quarantined_corrupt: false,
        };
        assert!(require_no_pending_unknown(&[input.clone()], &[pending.clone()]).is_err());
        let aged = created + PENDING_UNKNOWN_MIN_AGE_SECS;
        fn evidence<'a>(
            daemon: Option<&'a [String]>,
            history: &'a [(String, Vec<String>)],
            history_complete: bool,
            sync_complete: bool,
            now: u64,
            tip: Option<u64>,
        ) -> PendingReconcileEvidence<'a> {
            PendingReconcileEvidence {
            daemon_utxo_ids: daemon,
            history_spends: history,
            history_complete,
            sync_complete,
            now_unix_seconds: now,
                current_tip_height: tip,
            }
        }
        let daemon = vec![input.clone()];
        // History spend of every input proves broadcast at any age.
        let spend_txid = "b".repeat(64);
        assert_eq!(
            reconcile_pending_unknown(
                &pending,
                &evidence(None, &[(spend_txid.clone(), vec![input.clone()])], true, false, created, None),
            ),
            PendingReconcile::Broadcast { txid: spend_txid }
        );
        // Neutrino-report-only presence (no daemon list) never releases.
        assert_eq!(
            reconcile_pending_unknown(&pending, &evidence(None, &[], true, true, aged, Some(200))),
            PendingReconcile::StillUnknown
        );
        // Incomplete sync or incomplete history never releases.
        assert_eq!(
            reconcile_pending_unknown(&pending, &evidence(Some(&daemon), &[], true, false, aged, Some(200))),
            PendingReconcile::StillUnknown
        );
        assert_eq!(
            reconcile_pending_unknown(&pending, &evidence(Some(&daemon), &[], false, true, aged, Some(200))),
            PendingReconcile::StillUnknown
        );
        // Too young / tip has not advanced enough / tip unknown.
        assert_eq!(
            reconcile_pending_unknown(&pending, &evidence(Some(&daemon), &[], true, true, created + 60, Some(200))),
            PendingReconcile::StillUnknown
        );
        assert_eq!(
            reconcile_pending_unknown(&pending, &evidence(Some(&daemon), &[], true, true, aged, Some(101))),
            PendingReconcile::StillUnknown
        );
        assert_eq!(
            reconcile_pending_unknown(&pending, &evidence(Some(&daemon), &[], true, true, aged, None)),
            PendingReconcile::StillUnknown
        );
        // All evidence present and aged: release.
        assert_eq!(
            reconcile_pending_unknown(&pending, &evidence(Some(&daemon), &[], true, true, aged, Some(102))),
            PendingReconcile::NotBroadcastSafeToRelease
        );
        // Inputs gone from daemon, no history spend: still unknown.
        assert_eq!(
            reconcile_pending_unknown(&pending, &evidence(Some(&[]), &[], true, true, aged, Some(200))),
            PendingReconcile::StillUnknown
        );
        // Quarantined sentinel never reconciles and blocks any selection.
        let sentinel = PendingUnknownSend::quarantined_corrupt_sentinel();
        assert_eq!(
            reconcile_pending_unknown(&sentinel, &evidence(Some(&daemon), &[], true, true, aged, Some(200))),
            PendingReconcile::StillUnknown
        );
        assert!(require_no_pending_unknown(&["c".repeat(64) + ":1"], &[sentinel]).is_err());
    }

    #[test]
    fn pending_unknown_persistence_roundtrip_and_quarantine() {
        let dir = tempfile::TempDir::new().unwrap();
        let wallet_path = dir.path().join("alice.wallet");
        let txid = "a".repeat(64);
        let entry = PendingUnknownSend {
            input_utxo_ids: vec![format!("{txid}:0")],
            destination: "tb1qsecretdestination".into(),
            amount_sats: 123_456,
            sweep: false,
            mixdepth: 1,
            preview_binding: "bond:tb1qsecretdestination:x".into(),
            reason: "lost".into(),
            created_unix_seconds: 1_700_000_000,
            created_tip_height: Some(100),
            quarantined_corrupt: false,
        };
        save_pending_unknown(&wallet_path, "alice", &[entry.clone()]).unwrap();
        let path = pending_unknown_path(&wallet_path);
        assert_eq!(path.file_name().unwrap(), "alice.pending-unknown-send.json");
        let on_disk = std::fs::read_to_string(&path).unwrap();
        // Destination/amount never persisted.
        assert!(!on_disk.contains("tb1qsecretdestination"), "{on_disk}");
        assert!(!on_disk.contains("123456"), "{on_disk}");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        let loaded = load_pending_unknown(&wallet_path, "alice");
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].input_utxo_ids, entry.input_utxo_ids);
        assert_eq!(loaded[0].created_unix_seconds, 1_700_000_000);
        assert!(loaded[0].destination.is_empty());
        // Wrong wallet name: quarantined + fail-closed sentinel.
        let loaded = load_pending_unknown(&wallet_path, "bob");
        assert_eq!(loaded.len(), 1);
        assert!(loaded[0].quarantined_corrupt);
        assert!(
            std::fs::read_dir(dir.path()).unwrap().any(|e| {
                e.unwrap().file_name().to_string_lossy().contains("corrupt-")
            }),
            "corrupt file must be quarantined aside, not deleted"
        );
        // Sentinel persists across the next load.
        let loaded = load_pending_unknown(&wallet_path, "bob");
        assert!(loaded[0].quarantined_corrupt);
        // Corrupt JSON likewise.
        std::fs::write(&path, "{not json").unwrap();
        let loaded = load_pending_unknown(&wallet_path, "alice");
        assert!(loaded[0].quarantined_corrupt);
        // Clearing removes the file.
        save_pending_unknown(&wallet_path, "alice", &[]).unwrap();
        assert!(!path.exists());
        assert!(load_pending_unknown(&wallet_path, "alice").is_empty());
    }

}

//! Auto-Mix (JoinMarket NG Tumbler) types, parameter validation, and the
//! wallet-owned destination allocation.
//!
//! The daemon plan always finishes by sweeping the last mixdepths to the
//! supplied destinations, so Velum only ever supplies a fresh, unused
//! address of this same wallet, allocated here from the final pocket's
//! receive chain — never an address typed by the user, and never the
//! address currently shown on the Receive screen (that one is burned
//! first, so giving it out can never link it to the Auto-Mix payout).

use std::collections::HashSet;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::gui_api::GuiError;
use crate::hygiene::allocate_fresh_receive;
use crate::mixdepth::Mixdepth;
use crate::wallet_file::UnlockedWallet;

/// Pocket Auto-Mix pays out to: the final mixdepth of a standard
/// five-pocket wallet. Wallets with fewer pockets use their last pocket.
pub const TUMBLER_DESTINATION_MIXDEPTH: u32 = 4;

/// Optional overrides of the daemon's tumbler parameters. Every field is
/// optional; omitted fields keep the daemon defaults (maker count 5–9,
/// 6-hour mean wait, maker sessions included, 100,000 sat minimum).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TumblerParameters {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub maker_count_min: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub maker_count_max: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time_lambda_seconds: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage1_wait_multiplier: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub include_maker_sessions: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mincjamount_sats: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub maker_session_seconds: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub maker_session_idle_timeout_seconds: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mintxcount: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_phase_retries: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rounding_chance: Option<f64>,
    /// Human schedule pace from the GUI: `standard`, `faster`, or
    /// `maximum_privacy`. Expanded into the real parameters above by
    /// [`TumblerParameters::expanded`] and never sent to the daemon
    /// (`skip_serializing`): explicit fields always win over the preset.
    #[serde(default, skip_serializing)]
    pub schedule_preset: Option<String>,
}

/// Schedule pace presets (mean wait / rounds / maker sessions):
/// - `standard`: 6-hour mean wait, maker sessions on (daemon-like).
/// - `faster`: 45-minute mean wait, single round per phase, no maker
///   sessions — quicker, with less timing privacy.
/// - `maximum_privacy`: 24-hour mean wait, at least 3 rounds per
///   phase, maker sessions on, 8–12 makers.
pub const TUMBLER_SCHEDULE_PRESETS: [&str; 3] = ["standard", "faster", "maximum_privacy"];

/// Daemon defaults, used to validate a partially specified maker range.
const DEFAULT_MAKER_COUNT_MIN: u32 = 5;
const DEFAULT_MAKER_COUNT_MAX: u32 = 9;
/// Longest single wait/session we accept (30 days). Plans may run longer
/// in total; one phase waiting longer than this is a configuration error.
const MAX_PHASE_SECONDS: f64 = 30.0 * 24.0 * 3600.0;

fn check_seconds(name: &str, value: Option<f64>) -> Result<()> {
    if let Some(v) = value {
        if !v.is_finite() || !(0.0..=MAX_PHASE_SECONDS).contains(&v) {
            return Err(Error::Config(format!(
                "Auto-Mix {name} must be between 0 and {} seconds",
                MAX_PHASE_SECONDS as u64
            )));
        }
    }
    Ok(())
}

impl TumblerParameters {
    /// Expand `schedule_preset` into concrete parameters. Fields the
    /// caller set explicitly are kept; the preset only fills gaps.
    /// The returned value carries no preset, so it is safe to send to
    /// the daemon.
    pub fn expanded(&self) -> Result<TumblerParameters> {
        let mut out = self.clone();
        out.schedule_preset = None;
        match self.schedule_preset.as_deref() {
            None => {}
            Some(name) => {
                let preset = tumbler_schedule_preset(name).ok_or_else(|| {
                    Error::Config(
                        "Auto-Mix schedule preset must be standard, faster, or maximum_privacy"
                            .into(),
                    )
                })?;
                // Explicit fields win; untouched (None) fields take the
                // preset. An untouched Expert checkbox is None, never a
                // silent false overriding the preset ().
                out.time_lambda_seconds
                    .get_or_insert(preset.time_lambda_seconds);
                if let Some(mintxcount) = preset.mintxcount {
                    out.mintxcount.get_or_insert(mintxcount);
                }
                out.include_maker_sessions
                    .get_or_insert(preset.include_maker_sessions);
                if let Some(min) = preset.maker_count_min {
                    out.maker_count_min.get_or_insert(min);
                }
                if let Some(max) = preset.maker_count_max {
                    out.maker_count_max.get_or_insert(max);
                }
            }
        }
        out.validate()?;
        Ok(out)
    }

    /// Reject out-of-range overrides before they reach the daemon, with a
    /// message that names the offending setting. The daemon remains the
    /// authority and its own refusal is surfaced unchanged.
    pub fn validate(&self) -> Result<()> {
        let min = self.maker_count_min.unwrap_or(DEFAULT_MAKER_COUNT_MIN);
        let max = self.maker_count_max.unwrap_or(DEFAULT_MAKER_COUNT_MAX);
        if !(2..=20).contains(&min) || !(2..=20).contains(&max) {
            return Err(Error::Config(
                "Auto-Mix maker count must be between 2 and 20".into(),
            ));
        }
        if min > max {
            return Err(Error::Config(format!(
                "Auto-Mix maker count minimum ({min}) must not exceed the maximum ({max})"
            )));
        }
        check_seconds("mean wait (time_lambda_seconds)", self.time_lambda_seconds)?;
        check_seconds("maker session length", self.maker_session_seconds)?;
        check_seconds(
            "maker session idle timeout",
            self.maker_session_idle_timeout_seconds,
        )?;
        if let Some(v) = self.stage1_wait_multiplier {
            if !v.is_finite() || !(0.0..=100.0).contains(&v) {
                return Err(Error::Config(
                    "Auto-Mix stage-1 wait multiplier must be between 0 and 100".into(),
                ));
            }
        }
        if let Some(v) = self.mincjamount_sats {
            if v == 0 || v > 21_000_000 * 100_000_000 {
                return Err(Error::Config(
                    "Auto-Mix minimum CoinJoin amount is out of range".into(),
                ));
            }
        }
        if let Some(v) = self.mintxcount {
            if !(1..=100).contains(&v) {
                return Err(Error::Config(
                    "Auto-Mix mintxcount must be between 1 and 100".into(),
                ));
            }
        }
        if let Some(v) = self.max_phase_retries {
            if v > 20 {
                return Err(Error::Config(
                    "Auto-Mix max phase retries must be at most 20".into(),
                ));
            }
        }
        if let Some(preset) = &self.schedule_preset {
            if !TUMBLER_SCHEDULE_PRESETS.contains(&preset.as_str()) {
                return Err(Error::Config(
                    "Auto-Mix schedule preset must be standard, faster, or maximum_privacy"
                        .into(),
                ));
            }
        }
        if let Some(v) = self.rounding_chance {
            if !v.is_finite() || !(0.0..=1.0).contains(&v) {
                return Err(Error::Config(
                    "Auto-Mix rounding chance must be between 0 and 1".into(),
                ));
            }
        }
        Ok(())
    }
}

/// One phase of an Auto-Mix plan, mirroring the daemon response. Fields
/// that only apply to one phase kind are `None` on the other. Status and
/// kind stay plain strings so unknown daemon values are shown truthfully
/// instead of failing to parse.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TumblerPhaseView {
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub index: u32,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub wait_seconds: f64,
    #[serde(default)]
    pub started_at: Option<String>,
    #[serde(default)]
    pub finished_at: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub attempt_count: Option<u32>,
    #[serde(default)]
    pub mixdepth: Option<u32>,
    #[serde(default)]
    pub amount: Option<u64>,
    #[serde(default)]
    pub amount_fraction: Option<f64>,
    #[serde(default)]
    pub counterparty_count: Option<u32>,
    #[serde(default)]
    pub destination: Option<String>,
    #[serde(default)]
    pub txid: Option<String>,
    #[serde(default)]
    pub duration_seconds: Option<f64>,
    #[serde(default)]
    pub target_cj_count: Option<u32>,
    #[serde(default)]
    pub idle_timeout_seconds: Option<f64>,
    #[serde(default)]
    pub cj_served: Option<u32>,
}

/// An Auto-Mix plan as the GUI shows it: the daemon plan response plus
/// derived summary fields (`total_phases`, `estimated_duration_seconds`,
/// `destination_mixdepth`) filled by [`TumblerPlanView::refresh_derived`].
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TumblerPlanView {
    #[serde(default)]
    pub plan_id: String,
    #[serde(default)]
    pub wallet_name: String,
    /// `pending`, `running`, `completed`, `failed`, `cancelled`, or an
    /// unknown future daemon value, passed through as-is.
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub destinations: Vec<String>,
    #[serde(default)]
    pub current_phase: u32,
    #[serde(default)]
    pub phases: Vec<TumblerPhaseView>,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
    #[serde(default)]
    pub error: Option<String>,
    /// True when the daemon found the plan `running` on disk with no live
    /// runner (it restarted mid-run); see the daemon status contract.
    #[serde(default)]
    pub stale: bool,
    /// Derived: `phases.len()`.
    #[serde(default)]
    pub total_phases: u32,
    /// Derived: sum of phase waits plus maker-session durations. A rough
    /// expectation only — confirmation waits between phases add more.
    #[serde(default)]
    pub estimated_duration_seconds: f64,
    /// Derived: pocket the plan pays out to (the final pocket, 4).
    #[serde(default = "default_destination_mixdepth")]
    pub destination_mixdepth: u32,
    /// Daemon fee estimate in sats, when the daemon reports one ().
    /// Carried through instead of dropped; `None` = not reported, and the
    /// UI must say so rather than inventing a number.
    #[serde(default, alias = "feeEstimateSats")]
    pub fee_estimate_sats: Option<u64>,
    /// Daemon fee cap in sats, when reported.
    #[serde(default, alias = "feeCapSats")]
    pub fee_cap_sats: Option<u64>,
}

fn default_destination_mixdepth() -> u32 {
    TUMBLER_DESTINATION_MIXDEPTH
}

impl TumblerPlanView {
    /// Recompute the derived summary fields from the daemon fields and
    /// bound daemon-supplied strings before they reach the UI.
    pub fn refresh_derived(&mut self) {
        self.total_phases = u32::try_from(self.phases.len()).unwrap_or(u32::MAX);
        let mut total = 0.0f64;
        for phase in &self.phases {
            if phase.wait_seconds.is_finite() && phase.wait_seconds > 0.0 {
                total += phase.wait_seconds;
            }
            if let Some(d) = phase.duration_seconds {
                if d.is_finite() && d > 0.0 {
                    total += d;
                }
            }
        }
        self.estimated_duration_seconds = total;
        if self.destination_mixdepth >= 1_000 {
            self.destination_mixdepth = TUMBLER_DESTINATION_MIXDEPTH;
        }
        if let Some(e) = &mut self.error {
            *e = crate::logutil::scrub_daemon_error_text(e);
        }
        for phase in &mut self.phases {
            if let Some(e) = &mut phase.error {
                *e = crate::logutil::scrub_daemon_error_text(e);
            }
        }
        // Implausible daemon fee figures are dropped, not displayed.
        if self.fee_estimate_sats.map(|v| v > crate::mixdepth::MAX_MONEY_SATS).unwrap_or(false) {
            self.fee_estimate_sats = None;
        }
        if self.fee_cap_sats.map(|v| v > crate::mixdepth::MAX_MONEY_SATS).unwrap_or(false) {
            self.fee_cap_sats = None;
        }
    }

    pub fn is_running(&self) -> bool {
        self.status.eq_ignore_ascii_case("running")
    }

    pub fn is_terminal(&self) -> bool {
        ["completed", "failed", "cancelled"]
            .iter()
            .any(|s| self.status.eq_ignore_ascii_case(s))
    }
}

/// Pocket an Auto-Mix plan for this wallet pays out to by default.
pub fn destination_mixdepth(wallet: &UnlockedWallet) -> u32 {
    TUMBLER_DESTINATION_MIXDEPTH.min(wallet.mixdepth_count.saturating_sub(1))
}

/// Pocket an Auto-Mix plan pays out to when the user picked a target:
/// the chosen pocket, validated against this wallet. `None` keeps the
/// default final pocket.
pub fn destination_mixdepth_for(
    wallet: &UnlockedWallet,
    target_mixdepth: Option<u32>,
) -> std::result::Result<u32, GuiError> {
    match target_mixdepth {
        None => Ok(destination_mixdepth(wallet)),
        Some(target) if target < wallet.mixdepth_count => Ok(target),
        Some(target) => Err(GuiError::invalid(format!(
            "Auto-Mix target pocket {target} does not exist in this wallet (pockets 0–{})",
            wallet.mixdepth_count.saturating_sub(1)
        ))),
    }
}

/// Allocate the one destination an Auto-Mix plan may pay: a fresh, unused
/// receive-chain address of the wallet's final pocket.
///
/// The address currently shown for Receive is burned first, so the
/// destination has never been displayed for someone else to pay. Any
/// candidate that already holds a known coin is skipped. The advanced
/// index is persisted before the address is returned, so a crash cannot
/// hand it out again; on a persist failure the in-memory index rolls
/// back and no address is returned. If plan creation later fails, the
/// address is simply burned — never reused for anything else.
pub fn allocate_tumbler_destination(
    wallet: &mut UnlockedWallet,
    wallet_path: &Path,
    known_addresses: &HashSet<String>,
) -> std::result::Result<(String, u32), GuiError> {
    allocate_tumbler_destination_to(wallet, wallet_path, known_addresses, None)
}

/// Like [`allocate_tumbler_destination`], paying out to a user-chosen
/// target pocket. The destination is still always a fresh, unused,
/// wallet-owned address allocated here — the target only chooses
/// which pocket's receive chain it comes from, never an address the
/// user typed or the one shown on Receive.
pub fn allocate_tumbler_destination_to(
    wallet: &mut UnlockedWallet,
    wallet_path: &Path,
    known_addresses: &HashSet<String>,
    target_mixdepth: Option<u32>,
) -> std::result::Result<(String, u32), GuiError> {
    let md_index = destination_mixdepth_for(wallet, target_mixdepth)?;
    let md = Mixdepth::new(md_index, wallet.mixdepth_count).ok_or_else(|| {
        GuiError::invalid("Auto-Mix needs a wallet with at least one pocket")
    })?;
    let slot = md_index as usize;
    let before = wallet.next_receive_index.get(slot).copied().unwrap_or(0);
    let allocate = |wallet: &mut UnlockedWallet| -> std::result::Result<String, GuiError> {
        Ok(allocate_fresh_receive(wallet, md)?)
    };
    let outcome = (|| -> std::result::Result<String, GuiError> {
        // Burn the address currently shown on the Receive screen.
        let _shown = allocate(wallet)?;
        for _ in 0..100 {
            let candidate = allocate(wallet)?;
            if !known_addresses.contains(&candidate) {
                return Ok(candidate);
            }
            // Candidate already holds a coin; burn the newly shown
            // Receive address before trying the next candidate.
            let _shown = allocate(wallet)?;
        }
        Err(GuiError::invalid(
            "Could not find a fresh unused address for Auto-Mix — Sync the wallet and try again",
        ))
    })();
    let address = match outcome {
        Ok(a) => a,
        Err(e) => {
            if let Some(v) = wallet.next_receive_index.get_mut(slot) {
                *v = before;
            }
            return Err(e);
        }
    };
    if let Err(e) = wallet.persist_indices(wallet_path) {
        if let Some(v) = wallet.next_receive_index.get_mut(slot) {
            *v = before;
        }
        return Err(e.into());
    }
    Ok((address, md_index))
}

/// One Auto-Mix schedule preset: the single source of truth for pace,
/// rounds, maker sessions and maker range (). UI hints must be
/// generated from this struct, never hand-written separately.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TumblerSchedulePreset {
    pub name: &'static str,
    pub time_lambda_seconds: f64,
    pub mintxcount: Option<u32>,
    pub include_maker_sessions: bool,
    pub maker_count_min: Option<u32>,
    pub maker_count_max: Option<u32>,
    pub hint: &'static str,
}

pub const TUMBLER_PRESET_STANDARD: TumblerSchedulePreset = TumblerSchedulePreset {
    name: "standard",
    time_lambda_seconds: 21_600.0,
    mintxcount: None,
    include_maker_sessions: true,
    maker_count_min: None,
    maker_count_max: None,
    hint: "Standard: about 6 hours mean wait between phases, maker sessions included.",
};
pub const TUMBLER_PRESET_FASTER: TumblerSchedulePreset = TumblerSchedulePreset {
    name: "faster",
    time_lambda_seconds: 2_700.0,
    mintxcount: Some(1),
    include_maker_sessions: false,
    maker_count_min: None,
    maker_count_max: None,
    hint: "Faster: about 45 minutes mean wait, 1 round per phase, no maker sessions. Less timing privacy.",
};
pub const TUMBLER_PRESET_MAXIMUM_PRIVACY: TumblerSchedulePreset = TumblerSchedulePreset {
    name: "maximum_privacy",
    time_lambda_seconds: 86_400.0,
    mintxcount: Some(3),
    include_maker_sessions: true,
    maker_count_min: Some(8),
    maker_count_max: Some(12),
    hint: "Maximum privacy: about 24 hours mean wait, at least 3 rounds per phase, 8-12 makers, maker sessions included. Much longer and pricier.",
};

pub fn tumbler_schedule_presets() -> [TumblerSchedulePreset; 3] {
    [
        TUMBLER_PRESET_STANDARD.clone(),
        TUMBLER_PRESET_FASTER.clone(),
        TUMBLER_PRESET_MAXIMUM_PRIVACY.clone(),
    ]
}

pub fn tumbler_schedule_preset(name: &str) -> Option<TumblerSchedulePreset> {
    tumbler_schedule_presets()
        .into_iter()
        .find(|p| p.name == name)
}

/// Default minimum CoinJoin amount for Auto-Mix eligibility (daemon default).
pub const TUMBLER_DEFAULT_MINCJAMOUNT_SATS: u64 = 100_000;

/// Auto-Mix eligibility (): eligible = unfrozen, non-bond, at least
/// 5 confirmations; their total must reach the minimum CoinJoin amount.
/// Bond-only / dust / 1-conf wallets are not eligible.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TumblerEligibility {
    pub eligible_sats: u64,
    pub eligible_coin_count: usize,
    pub mincjamount_sats: u64,
    pub eligible: bool,
    pub message: String,
}

pub fn tumbler_eligibility(
    coins: &[crate::mixdepth::CoinRef],
    mincjamount_sats: Option<u64>,
) -> TumblerEligibility {
    let mincj = mincjamount_sats
        .filter(|v| *v > 0)
        .unwrap_or(TUMBLER_DEFAULT_MINCJAMOUNT_SATS);
    let eligible: Vec<&crate::mixdepth::CoinRef> = coins
        .iter()
        .filter(|c| crate::mix::coin_is_mix_eligible(c))
        .collect();
    let total = eligible
        .iter()
        .fold(0u64, |a, c| a.saturating_add(c.value_sats).min(crate::mixdepth::MAX_MONEY_SATS));
    let ok = total >= mincj;
    TumblerEligibility {
        eligible_sats: total,
        eligible_coin_count: eligible.len(),
        mincjamount_sats: mincj,
        eligible: ok,
        message: if ok {
            "Eligible coins can fill Auto-Mix rounds.".to_string()
        } else if eligible.is_empty() {
            "No eligible coins yet: Auto-Mix needs unfrozen, non-timelocked coins with at least 5 confirmations. Wait for confirmations, then Sync.".to_string()
        } else {
            "Eligible coins are below the Auto-Mix minimum CoinJoin amount. Receive more, wait for confirmations, or lower the minimum in Expert settings.".to_string()
        },
    }
}

/// Pending Auto-Mix plan binding (): start is bound to the exact
/// plan, destination and parameters the user previewed, with a TTL.
/// Editing pace/target/advanced settings changes the parameters hash and
/// therefore invalidates Start until the plan is recreated.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TumblerPlanBinding {
    pub plan_id: String,
    pub destination: String,
    pub destination_mixdepth: u32,
    pub parameters_hash: String,
    pub created_at_unix: i64,
    pub ttl_seconds: i64,
}

/// Default pending-plan TTL: 10 minutes, like other preview bindings.
pub const TUMBLER_PLAN_BINDING_TTL_SECONDS: i64 = 600;

pub fn tumbler_parameters_hash(parameters: &TumblerParameters) -> String {
    use bitcoin::hashes::{sha256, Hash};
    // Expanded form is what the daemon received; hash that canonically.
    let expanded = parameters.expanded().unwrap_or_else(|_| parameters.clone());
    let canonical = serde_json::to_string(&expanded).unwrap_or_default();
    sha256::Hash::hash(canonical.as_bytes()).to_string()
}

impl TumblerPlanBinding {
    pub fn new(
        plan: &TumblerPlanView,
        destination: &str,
        destination_mixdepth: u32,
        parameters: &TumblerParameters,
        now_unix: i64,
    ) -> Self {
        Self {
            plan_id: plan.plan_id.clone(),
            destination: destination.to_string(),
            destination_mixdepth,
            parameters_hash: tumbler_parameters_hash(parameters),
            created_at_unix: now_unix,
            ttl_seconds: TUMBLER_PLAN_BINDING_TTL_SECONDS,
        }
    }

    pub fn is_expired(&self, now_unix: i64) -> bool {
        now_unix > self.created_at_unix.saturating_add(self.ttl_seconds)
    }

    /// Verify Start still matches the previewed plan/destination/params
    /// and the binding has not expired. Any drift refuses with a
    /// recreate-the-plan message; Start never silently uses a stale plan.
    pub fn verify_start(
        &self,
        plan: &TumblerPlanView,
        parameters: &TumblerParameters,
        now_unix: i64,
    ) -> Result<()> {
        if self.is_expired(now_unix) {
            return Err(Error::Mix(
                "this Auto-Mix plan preview has expired; discard it and create a fresh plan so coins and settings are re-checked".into(),
            ));
        }
        if plan.plan_id != self.plan_id
            || !plan.destinations.iter().any(|d| d == &self.destination)
            || tumbler_parameters_hash(parameters) != self.parameters_hash
        {
            return Err(Error::Mix(
                "Auto-Mix settings changed since this plan was created; discard the plan and create a new one with the new settings".into(),
            ));
        }
        if plan.is_terminal() {
            return Err(Error::Mix(
                "this Auto-Mix plan has already finished; create a new plan to run Auto-Mix again".into(),
            ));
        }
        Ok(())
    }
}

/// Reconciliation after a lost tumbler start/create response ().
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TumblerReconcile {
    /// Daemon plan is running: adopt it (sleep prevention, mutual
    /// exclusion and quit handling must treat it as running).
    AdoptRunning { plan_id: String },
    /// Daemon confirms no running plan: safe to treat as not started.
    NotRunning,
    /// Cannot tell: treat as running for safety until status is known.
    StillUnknown,
}

pub fn reconcile_tumbler_start(
    status: Option<&TumblerPlanView>,
    status_query_succeeded: bool,
) -> TumblerReconcile {
    match status {
        Some(plan) if plan.is_running() => TumblerReconcile::AdoptRunning {
            plan_id: plan.plan_id.clone(),
        },
        Some(plan) if plan.is_terminal() => TumblerReconcile::NotRunning,
        Some(_) => {
            // Pending/other non-running plan exists but is not running.
            if status_query_succeeded {
                TumblerReconcile::NotRunning
            } else {
                TumblerReconcile::StillUnknown
            }
        }
        None => {
            if status_query_succeeded {
                TumblerReconcile::NotRunning
            } else {
                TumblerReconcile::StillUnknown
            }
        }
    }
}

/// warning data for an Auto-Mix target at/below the highest funded
/// source pocket, or target 0. `highest_funded_source` is the highest
/// pocket holding eligible coins, when known.
pub fn tumbler_destination_warning(
    target_mixdepth: u32,
    highest_funded_source: Option<u32>,
) -> Option<String> {
    if target_mixdepth == 0 {
        return Some(
            "Warning: Auto-Mix would pay finished coins into Pocket 0, the deposit pocket, where they will sit alongside unmixed and future deposit coins. That can link them together."
                .to_string(),
        );
    }
    if let Some(source) = highest_funded_source {
        if target_mixdepth <= source {
            return Some(format!(
                "Warning: Auto-Mix target Pocket {target_mixdepth} is not ahead of Pocket {source}, which holds coins being mixed; finished coins may merge with less-mixed coins there."
            ));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::addresses::{address_window, locate_in_window, DEFAULT_GAP_LIMIT};
    use crate::hygiene::peek_receive_address;
    use crate::seed::MnemonicLength;
    use bitcoin::Network;
    use tempfile::TempDir;

    fn wallet(network: Network) -> (TempDir, std::path::PathBuf, UnlockedWallet) {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("w.wallet");
        let w = UnlockedWallet::create(
            &path,
            "unit-test-password",
            MnemonicLength::Words12,
            network,
            5,
        )
        .unwrap();
        (dir, path, w)
    }

    #[test]
    fn parameters_default_and_valid_overrides_pass() {
        assert!(TumblerParameters::default().validate().is_ok());
        let p = TumblerParameters {
            maker_count_min: Some(2),
            maker_count_max: Some(20),
            time_lambda_seconds: Some(3600.0),
            stage1_wait_multiplier: Some(3.0),
            include_maker_sessions: Some(false),
            mincjamount_sats: Some(100_000),
            maker_session_seconds: Some(43_200.0),
            maker_session_idle_timeout_seconds: Some(3600.0),
            mintxcount: Some(2),
            max_phase_retries: Some(3),
            rounding_chance: Some(0.25),
            schedule_preset: None,
        };
        assert!(p.validate().is_ok());
        // Omitted fields are not sent to the daemon.
        let json = serde_json::to_value(TumblerParameters {
            maker_count_min: Some(4),
            ..Default::default()
        })
        .unwrap();
        assert_eq!(json, serde_json::json!({"maker_count_min": 4}));
    }

    #[test]
    fn parameters_out_of_range_are_rejected_with_reasons() {
        let bad = [
            TumblerParameters { maker_count_min: Some(1), ..Default::default() },
            TumblerParameters { maker_count_max: Some(21), ..Default::default() },
            // Against the daemon defaults (5-9) these ranges are empty.
            TumblerParameters { maker_count_min: Some(10), ..Default::default() },
            TumblerParameters { maker_count_max: Some(3), ..Default::default() },
            TumblerParameters {
                maker_count_min: Some(8),
                maker_count_max: Some(6),
                ..Default::default()
            },
            TumblerParameters { time_lambda_seconds: Some(-1.0), ..Default::default() },
            TumblerParameters { time_lambda_seconds: Some(f64::NAN), ..Default::default() },
            TumblerParameters { stage1_wait_multiplier: Some(-0.5), ..Default::default() },
            TumblerParameters { mincjamount_sats: Some(0), ..Default::default() },
            TumblerParameters { maker_session_seconds: Some(f64::INFINITY), ..Default::default() },
            TumblerParameters { mintxcount: Some(0), ..Default::default() },
            TumblerParameters { max_phase_retries: Some(21), ..Default::default() },
            TumblerParameters { rounding_chance: Some(1.5), ..Default::default() },
        ];
        for p in bad {
            let err = p.validate().unwrap_err().to_string();
            assert!(err.contains("Auto-Mix"), "{err}");
        }
    }

    #[test]
    fn plan_view_parses_daemon_shape_and_derives_summary() {
        let mut plan: TumblerPlanView = serde_json::from_value(serde_json::json!({
            "plan_id": "p1", "wallet_name": "w", "status": "running",
            "destinations": ["tb1qdest"], "current_phase": 1,
            "phases": [
                {"kind": "taker_coinjoin", "index": 0, "status": "completed",
                 "wait_seconds": 3600.0, "started_at": "2026-01-01T00:00:00Z",
                 "finished_at": null, "error": null, "attempt_count": 1,
                 "mixdepth": 0, "amount": 100000, "amount_fraction": null,
                 "counterparty_count": 6, "destination": "INTERNAL",
                 "txid": "ab", "duration_seconds": null,
                 "target_cj_count": null, "idle_timeout_seconds": null,
                 "cj_served": null},
                {"kind": "maker_session", "index": 1, "status": "some_future_status",
                 "wait_seconds": 60.0, "duration_seconds": 43200.0,
                 "target_cj_count": 3, "cj_served": 1}
            ],
            "created_at": "2026-01-01T00:00:00Z",
            "updated_at": "2026-01-01T01:00:00Z",
            "error": null, "stale": true
        }))
        .unwrap();
        plan.refresh_derived();
        assert_eq!(plan.total_phases, 2);
        assert_eq!(plan.estimated_duration_seconds, 3600.0 + 60.0 + 43200.0);
        assert_eq!(plan.destination_mixdepth, 4);
        assert!(plan.stale && plan.is_running() && !plan.is_terminal());
        // Unknown phase status strings pass through untouched.
        assert_eq!(plan.phases[1].status, "some_future_status");
        assert_eq!(plan.phases[0].destination.as_deref(), Some("INTERNAL"));
    }

    #[test]
    fn destination_is_fresh_wallet_owned_final_pocket_and_never_reused() {
        for network in [Network::Bitcoin, Network::Signet] {
            let (_dir, path, mut w) = wallet(network);
            let shown = peek_receive_address(&w, Mixdepth(4)).unwrap();
            let (dest, md) =
                allocate_tumbler_destination(&mut w, &path, &HashSet::new()).unwrap();
            assert_eq!(md, 4);
            assert_ne!(dest, shown, "destination must not be the shown Receive address");
            // Wallet-owned: in this wallet's own derivation window, final
            // pocket, receive (external) chain.
            let window = address_window(&w, DEFAULT_GAP_LIMIT).unwrap();
            let loc = locate_in_window(&window, &dest).expect("wallet-owned address");
            assert_eq!(loc.mixdepth, 4);
            assert!(!loc.change, "receive chain, like a Mix destination");
            // Persisted: reopening keeps the index past the destination,
            // and a second allocation is a different address again.
            let mut reopened = UnlockedWallet::unlock(&path, "unit-test-password").unwrap();
            assert!(reopened.next_receive_index[4] > loc.index);
            let (dest2, _) =
                allocate_tumbler_destination(&mut reopened, &path, &HashSet::new()).unwrap();
            assert_ne!(dest, dest2);
            assert_ne!(dest2, peek_receive_address(&reopened, Mixdepth(4)).unwrap());
        }
    }

    #[test]
    fn destination_skips_addresses_that_already_hold_coins() {
        let (_dir, path, mut w) = wallet(Network::Signet);
        // Simulate the first candidate already holding a coin: burn the
        // shown address in a scratch copy to learn that candidate.
        let mut scratch = UnlockedWallet::unlock(&path, "unit-test-password").unwrap();
        let _shown = allocate_fresh_receive(&mut scratch, Mixdepth(4)).unwrap();
        let candidate = allocate_fresh_receive(&mut scratch, Mixdepth(4)).unwrap();
        let known: HashSet<String> = [candidate.clone()].into_iter().collect();
        let (dest, _) = allocate_tumbler_destination(&mut w, &path, &known).unwrap();
        assert_ne!(dest, candidate, "a funded address is never the destination");
    }

    #[test]
    fn destination_persist_failure_rolls_back_and_returns_nothing() {
        let (_dir, path, mut w) = wallet(Network::Signet);
        let missing = path.with_file_name("missing-dir").join("w.wallet");
        let before = w.next_receive_index[4];
        assert!(allocate_tumbler_destination(&mut w, &missing, &HashSet::new()).is_err());
        assert_eq!(w.next_receive_index[4], before, "index must roll back");
    }

    #[test]
    fn schedule_presets_expand_and_explicit_fields_win() {
        let standard = TumblerParameters {
            schedule_preset: Some("standard".into()),
            ..Default::default()
        }
        .expanded()
        .unwrap();
        assert_eq!(standard.time_lambda_seconds, Some(21_600.0));
        assert_eq!(standard.include_maker_sessions, Some(true));
        assert!(standard.schedule_preset.is_none());
        // The preset name is never serialized to the daemon.
        let json = serde_json::to_value(&standard).unwrap();
        assert!(json.get("schedule_preset").is_none(), "{json}");

        let faster = TumblerParameters {
            schedule_preset: Some("faster".into()),
            time_lambda_seconds: Some(1_800.0),
            ..Default::default()
        }
        .expanded()
        .unwrap();
        assert_eq!(faster.time_lambda_seconds, Some(1_800.0), "explicit wins");
        assert_eq!(faster.mintxcount, Some(1));
        assert_eq!(faster.include_maker_sessions, Some(false));

        let max = TumblerParameters {
            schedule_preset: Some("maximum_privacy".into()),
            ..Default::default()
        }
        .expanded()
        .unwrap();
        assert_eq!(max.time_lambda_seconds, Some(86_400.0));
        assert_eq!(max.mintxcount, Some(3));
        assert_eq!(max.maker_count_min, Some(8));
        assert_eq!(max.maker_count_max, Some(12));

        let bad = TumblerParameters {
            schedule_preset: Some("instant".into()),
            ..Default::default()
        };
        assert!(bad.validate().is_err());
        assert!(bad.expanded().is_err());
    }

    #[test]
    fn destination_target_pocket_is_fresh_wallet_owned() {
        let (_dir, path, mut w) = wallet(Network::Signet);
        let shown = peek_receive_address(&w, Mixdepth(2)).unwrap();
        let (dest, md) =
            allocate_tumbler_destination_to(&mut w, &path, &HashSet::new(), Some(2)).unwrap();
        assert_eq!(md, 2);
        assert_ne!(dest, shown);
        let window = address_window(&w, DEFAULT_GAP_LIMIT).unwrap();
        let loc = locate_in_window(&window, &dest).expect("wallet-owned address");
        assert_eq!(loc.mixdepth, 2);
        assert!(!loc.change);
        // Out-of-range targets refuse before allocating anything.
        let before = w.next_receive_index.clone();
        assert!(
            allocate_tumbler_destination_to(&mut w, &path, &HashSet::new(), Some(5)).is_err()
        );
        assert_eq!(w.next_receive_index, before);
        assert_eq!(destination_mixdepth_for(&w, None).unwrap(), 4);
    }
}

#[cfg(test)]
mod tests_051 {
    use super::*;
    use crate::mixdepth::CoinRef;

    fn coin(value: u64, conf: u32, locktime: Option<&str>) -> CoinRef {
        CoinRef {
            utxo: format!("c{value}:0"),
            mixdepth: 0,
            value_sats: value,
            address: "bc1qa".into(),
            confirmations: conf,
            frozen: false,
            locktime: locktime.map(str::to_string),
        }
    }

    #[test]
    fn preset_is_single_source_and_untouched_fields_take_preset() {
        let p = tumbler_schedule_preset("maximum_privacy").unwrap();
        assert_eq!(p.mintxcount, Some(3));
        assert_eq!((p.maker_count_min, p.maker_count_max), (Some(8), Some(12)));
        assert!(p.hint.contains("3 rounds"));
        let params = TumblerParameters {
            schedule_preset: Some("maximum_privacy".into()),
            ..Default::default()
        };
        let expanded = params.expanded().unwrap();
        assert_eq!(expanded.include_maker_sessions, Some(true));
        assert_eq!(expanded.mintxcount, Some(3));
        // Explicit false still wins when the user actually set it.
        let explicit = TumblerParameters {
            schedule_preset: Some("maximum_privacy".into()),
            include_maker_sessions: Some(false),
            ..Default::default()
        };
        assert_eq!(explicit.expanded().unwrap().include_maker_sessions, Some(false));
    }

    #[test]
    fn eligibility_requires_non_bond_five_conf_minimum() {
        assert!(!tumbler_eligibility(&[coin(1_000_000, 100, Some("2027-06-01 00:00:00"))], None).eligible);
        assert!(!tumbler_eligibility(&[coin(1_000_000, 1, None)], None).eligible);
        assert!(!tumbler_eligibility(&[coin(1_000, 10, None)], None).eligible);
        assert!(tumbler_eligibility(&[coin(200_000, 10, None)], None).eligible);
    }

    #[test]
    fn plan_binding_expires_and_detects_edits() {
        let mut plan = TumblerPlanView::default();
        plan.plan_id = "plan-1".into();
        plan.status = "pending".into();
        plan.destinations = vec!["bc1qdest".into()];
        let params = TumblerParameters::default();
        let binding = TumblerPlanBinding::new(&plan, "bc1qdest", 4, &params, 1_000);
        assert!(binding.verify_start(&plan, &params, 1_100).is_ok());
        assert!(binding.verify_start(&plan, &params, 1_000 + 601).is_err());
        let edited = TumblerParameters {
            maker_count_min: Some(3),
            ..Default::default()
        };
        assert!(binding.verify_start(&plan, &edited, 1_100).is_err());
    }

    #[test]
    fn reconcile_and_destination_warning() {
        let mut plan = TumblerPlanView::default();
        plan.plan_id = "p".into();
        plan.status = "running".into();
        assert!(matches!(
            reconcile_tumbler_start(Some(&plan), true),
            TumblerReconcile::AdoptRunning { .. }
        ));
        assert_eq!(reconcile_tumbler_start(None, false), TumblerReconcile::StillUnknown);
        assert!(tumbler_destination_warning(0, Some(2)).is_some());
        assert!(tumbler_destination_warning(4, Some(2)).is_none());
    }
}

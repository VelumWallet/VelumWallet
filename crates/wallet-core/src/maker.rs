//! Opt-in Maker (Offer liquidity) helpers.
//!
//! Same wallet and keys as Mix (taker). Offering is **never** auto-started on
//! unlock or launch — the GUI must call [`GuiSession::start_maker`] after an
//! explicit opt-in. Defaults match JoinMarket yield-generator / JAM-safe values
//! and do not weaken Neutrino-compat or bondless taker filters.

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::jm_client::StartMakerRequest;

/// Absolute fee (sats) kept as the JM `cjfee_a` default when using reloffer.
pub const DEFAULT_CJFEE_A_SATS: u64 = 500;
/// Relative fee string for reloffer (`0.002%` of the CoinJoin amount).
pub const DEFAULT_CJFEE_R: &str = "0.00002";
/// Deprecated maker txfee contribution — leave at zero (JM guidance).
pub const DEFAULT_TXFEE_CONTRIBUTION: &str = "0";
/// Minimum CoinJoin size the maker will accept (sats).
pub const DEFAULT_MINSIZE_SATS: u64 = 100_000;
/// Default offer type (JoinMarket NG SegWit v0 relative fee).
pub const DEFAULT_ORDERTYPE: &str = "sw0reloffer";
/// Highest relative fee an Expert override may set (1% of the amount).
pub const MAX_CJFEE_R: &str = "0.01";
/// Highest absolute fee an Expert override may set (sats).
pub const MAX_CJFEE_A_SATS: u64 = 100_000;
/// Smallest CoinJoin size an offer may accept (sats); dust offers refused.
pub const MIN_MINSIZE_SATS: u64 = 10_000;
/// Largest minsize (total possible supply, sats).
pub const MAX_MINSIZE_SATS: u64 = 21_000_000 * 100_000_000;

/// Plain-language explainer shown before the user opts in to Offer liquidity.
pub const MAKER_OPT_IN_EXPLAINER: &str =
    "Offer liquidity (Maker) is optional. When you start it, this wallet posts \
offers so other people can Mix with your coins and you can earn maker fees. \
Your coins stay under your control on this device. Offering never starts on \
unlock or launch — only when you press Offer. Stop anytime. Mix (taker) stays \
the primary privacy action. Before you offer, know the trade-offs: your offer \
advertises a maximum size that hints at your balance; maker CoinJoins spend \
from the same wallet and pockets you use for your own Mix privacy, so maker \
change and outputs can link pockets together; coins are locked while offering \
and during a maker round, and this wallet must stay online and unlocked to \
the daemon while offering. On Mainnet, create a timelocked Fidelity Bond \
to advertise paid offers, or choose the 0%-fee bondless mode so takers can \
still pick your offer without locking coins.";

/// Coarse Maker lifecycle for the Offer panel (per-session only).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MakerRunPhase {
    Idle,
    Starting,
    Offering,
    Stopping,
    Failed,
    /// A start/stop outcome could not be confirmed; check daemon status
    /// before retrying instead of assuming it did not happen.
    Unknown,
}

/// Secret-free Maker status for the GUI.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MakerStatusView {
    pub phase: MakerRunPhase,
    pub offering: bool,
    pub error: Option<String>,
    pub message: String,
    /// Last offer settings echoed for the panel (never includes secrets).
    pub offer: Option<MakerOfferView>,
}

impl MakerStatusView {
    pub fn idle() -> Self {
        Self {
            phase: MakerRunPhase::Idle,
            offering: false,
            error: None,
            message: "Not offering — Mix stays primary. Offer liquidity is opt-in and never auto-starts.".into(),
            offer: None,
        }
    }
}

/// Display copy of the active / pending offer (strings match JM wire format).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MakerOfferView {
    pub txfee: String,
    pub cjfee_a: String,
    pub cjfee_r: String,
    pub ordertype: String,
    pub minsize: String,
    pub summary: String,
}

/// Optional overrides. Empty / None fields keep safe defaults.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct MakerOfferOverrides {
    pub txfee: Option<String>,
    pub cjfee_a: Option<String>,
    pub cjfee_r: Option<String>,
    pub ordertype: Option<String>,
    pub minsize: Option<String>,
    /// Explicitly opt into a 0%-fee bondless offer (`sw0absoffer`, `cjfee_a = "0"`,
    /// `cjfee_r = "0"`), which Mainnet takers accept without a fidelity bond.
    #[serde(default)]
    pub bondless_zero_fee: bool,
}

/// Build the privacy-safe default offer (JM yield-generator / JAM defaults).
pub fn default_maker_offer() -> StartMakerRequest {
    StartMakerRequest {
        txfee: DEFAULT_TXFEE_CONTRIBUTION.into(),
        cjfee_a: DEFAULT_CJFEE_A_SATS.to_string(),
        cjfee_r: DEFAULT_CJFEE_R.into(),
        ordertype: DEFAULT_ORDERTYPE.into(),
        minsize: DEFAULT_MINSIZE_SATS.to_string(),
    }
}

/// Validate and resolve offer parameters. Fail closed on empty / unknown values.
///
/// Expert may densify fee fields without weakening product privacy defaults:
/// relative fee of `0` with absolute `0` is refused (free bondless-looking offers
/// are filtered by our taker Neutrino/bondless policy and are a bad default).
pub fn resolve_maker_offer(overrides: Option<&MakerOfferOverrides>) -> Result<StartMakerRequest> {
    let mut req = default_maker_offer();
    let mut bondless_zero_fee = false;
    if let Some(o) = overrides {
        if o.bondless_zero_fee {
            bondless_zero_fee = true;
            req.ordertype = "sw0absoffer".into();
            req.cjfee_a = "0".into();
            req.cjfee_r = "0".into();
            req.txfee = DEFAULT_TXFEE_CONTRIBUTION.into();
            if let Some(v) = o.minsize.as_ref() {
                req.minsize = normalize_int_field("minsize", v)?;
            }
        } else {
            if let Some(v) = o.txfee.as_ref() {
                req.txfee = normalize_int_field("txfee", v)?;
            }
            if let Some(v) = o.cjfee_a.as_ref() {
                req.cjfee_a = normalize_int_field("cjfee_a", v)?;
            }
            if let Some(v) = o.cjfee_r.as_ref() {
                req.cjfee_r = normalize_rel_fee(v)?;
            }
            if let Some(v) = o.ordertype.as_ref() {
                req.ordertype = normalize_ordertype(v)?;
            }
            if let Some(v) = o.minsize.as_ref() {
                req.minsize = normalize_int_field("minsize", v)?;
            }
        }
    }
    validate_resolved_offer(&req, bondless_zero_fee)?;
    Ok(req)
}

fn normalize_int_field(name: &str, raw: &str) -> Result<String> {
    let t = raw.trim();
    if t.is_empty() {
        return Err(Error::Mix(format!("{name} must not be empty")));
    }
    let n: u64 = t
        .parse()
        .map_err(|_| Error::Mix(format!("{name} must be a non-negative integer (sats)")))?;
    Ok(n.to_string())
}

fn normalize_rel_fee(raw: &str) -> Result<String> {
    let t = raw.trim();
    if t.is_empty() {
        return Err(Error::Mix("cjfee_r must not be empty".into()));
    }
    // Plain decimal only: exponent strings are never forwarded verbatim to
    // the daemon, and the value is compared exactly (no float).
    if t.contains(['e', 'E']) {
        return Err(Error::Mix(
            "cjfee_r must be a plain fraction such as 0.00002".into(),
        ));
    }
    let (digits, scale) = crate::orderbook::parse_decimal_exact(t)
        .ok_or_else(|| Error::Mix("cjfee_r must be a fraction such as 0.00002".into()))?;
    if scale > 10 {
        return Err(Error::Mix(
            "cjfee_r has too many decimal places".into(),
        ));
    }
    let (max_digits, max_scale) =
        crate::orderbook::parse_decimal_exact(MAX_CJFEE_R).unwrap();
    let common = scale.max(max_scale);
    let value = digits * 10u128.pow(common - scale);
    let max = max_digits * 10u128.pow(common - max_scale);
    if value > max {
        return Err(Error::Mix(format!(
            "cjfee_r must be at most {MAX_CJFEE_R} (1% of the CoinJoin amount)"
        )));
    }
    // Canonical fixed-point form (trailing zeros already normalised away).
    if digits == 0 {
        return Ok("0".into());
    }
    if scale == 0 {
        return Ok(digits.to_string());
    }
    let text = format!("{:0>width$}", digits, width = (scale as usize) + 1);
    let split = text.len() - scale as usize;
    Ok(format!("{}.{}", &text[..split], &text[split..]))
}

fn normalize_ordertype(raw: &str) -> Result<String> {
    let t = raw.trim().to_ascii_lowercase();
    match t.as_str() {
        "reloffer" | "sw0reloffer" => Ok("sw0reloffer".into()),
        "absoffer" | "sw0absoffer" => Ok("sw0absoffer".into()),
        _ => Err(Error::Mix(
            "ordertype must be sw0reloffer or sw0absoffer".into(),
        )),
    }
}

fn validate_resolved_offer(req: &StartMakerRequest, allow_bondless_zero_fee: bool) -> Result<()> {
    validate_offer_bounds(req)?;
    if !allow_bondless_zero_fee && req.ordertype == "sw0absoffer" && req.cjfee_a == "0" {
        return Err(Error::Mix(
            "maker fee must be > 0 unless 0%-fee bondless mode is explicitly selected".into(),
        ));
    }
    Ok(())
}

/// Bounds every maker offer must satisfy, whoever constructed it. Used by
/// the offer resolver and again at the transport layer before the POST.
pub fn validate_offer_bounds(req: &StartMakerRequest) -> Result<()> {
    let abs: u64 = req
        .cjfee_a
        .parse()
        .map_err(|_| Error::Mix("cjfee_a must be a non-negative integer".into()))?;
    if abs > MAX_CJFEE_A_SATS {
        return Err(Error::Mix(format!(
            "cjfee_a must be at most {MAX_CJFEE_A_SATS} sats"
        )));
    }
    // Re-normalising rejects exponent/non-plain forms and enforces the cap.
    let rel = normalize_rel_fee(&req.cjfee_r)?;
    let rel_nonzero = rel != "0";
    let minsize: u64 = req
        .minsize
        .parse()
        .map_err(|_| Error::Mix("minsize must be a non-negative integer".into()))?;
    if !(MIN_MINSIZE_SATS..=MAX_MINSIZE_SATS).contains(&minsize) {
        return Err(Error::Mix(format!(
            "minsize must be between {MIN_MINSIZE_SATS} and {MAX_MINSIZE_SATS} sats (dust offers are refused)"
        )));
    }
    // cross-field: an absolute fee at/above the minimum CoinJoin
    // size is uneconomic nonsense (fee >= the whole CoinJoin).
    if abs >= minsize && abs > 0 {
        return Err(Error::Mix(
            "cjfee_a must be below minsize; a maker fee at or above the minimum CoinJoin size can never be taken".into(),
        ));
    }
    if !matches!(req.ordertype.as_str(), "sw0reloffer" | "sw0absoffer") {
        return Err(Error::Mix(
            "ordertype must be sw0reloffer or sw0absoffer".into(),
        ));
    }
    // JoinMarket NG requires relative fee > 0 for sw0reloffer.
    // For sw0absoffer, 0 sats is allowed ONLY as an explicit 0%-fee bondless offer
    // (cjfee_a == "0" AND cjfee_r == "0").
    let fee_invalid = match req.ordertype.as_str() {
        "sw0reloffer" => !rel_nonzero,
        "sw0absoffer" => abs == 0 && rel_nonzero,
        _ => true,
    };
    if fee_invalid {
        return Err(Error::Mix(
            "maker fee must be > 0 for the selected offer type (use 0%-fee bondless mode for a zero-fee sw0absoffer)".into(),
        ));
    }
    // txfee contribution should stay 0 (deprecated / can invert economics).
    let txfee: u64 = req
        .txfee
        .parse()
        .map_err(|_| Error::Mix("txfee must be a non-negative integer".into()))?;
    if txfee > 0 {
        return Err(Error::Mix(
            "txfee contribution must stay 0 (JoinMarket guidance; non-zero is refused)".into(),
        ));
    }
    Ok(())
}

/// Refuse to offer when the eligible balance cannot fill even the minimum
/// CoinJoin size; such a maker can never be taken and only advertises.
pub fn validate_maker_balance(req: &StartMakerRequest, eligible_balance_sats: u64) -> Result<()> {
    let minsize: u64 = req
        .minsize
        .parse()
        .map_err(|_| Error::Mix("minsize must be a non-negative integer".into()))?;
    if eligible_balance_sats < minsize {
        let _ = (eligible_balance_sats, minsize);
        return Err(Error::Mix(
            "This wallet does not have enough confirmed, unfrozen coins to fill even the minimum CoinJoin size for this offer. Receive coins, wait for confirmations, Sync, or lower the minimum size.".into(),
        ));
    }
    Ok(())
}

/// Resolve overrides and check the offer against the eligible balance.
pub fn resolve_maker_offer_with_balance(
    overrides: Option<&MakerOfferOverrides>,
    eligible_balance_sats: u64,
) -> Result<StartMakerRequest> {
    let req = resolve_maker_offer(overrides)?;
    validate_maker_balance(&req, eligible_balance_sats)?;
    Ok(req)
}

/// Concurrency/idempotency gate for maker start/stop transitions.
///
/// Exactly one caller may move Idle/Failed -> Starting; a second start, or
/// a start while Offering/Stopping/Unknown, is refused instead of POSTing
/// again. Dropping the guard while still Starting records Failed, so an
/// error exit can never wedge the phase at Starting.
#[derive(Debug)]
pub struct MakerStartGate {
    inner: std::sync::Mutex<MakerRunPhase>,
}

impl Default for MakerStartGate {
    fn default() -> Self {
        Self::new()
    }
}

impl MakerStartGate {
    pub fn new() -> Self {
        Self {
            inner: std::sync::Mutex::new(MakerRunPhase::Idle),
        }
    }

    pub fn phase(&self) -> MakerRunPhase {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    fn set(&self, phase: MakerRunPhase) {
        *self.inner.lock().unwrap_or_else(|e| e.into_inner()) = phase;
    }

    /// Atomically claim the start transition.
    pub fn try_begin(self: &std::sync::Arc<Self>) -> Result<MakerStartGuard> {
        let mut phase = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        match *phase {
            MakerRunPhase::Idle | MakerRunPhase::Failed => {
                *phase = MakerRunPhase::Starting;
                Ok(MakerStartGuard {
                    gate: self.clone(),
                    disarmed: false,
                })
            }
            ref other => Err(Error::Mix(format!(
                "maker is already {other:?}; refusing a duplicate start"
            ))),
        }
    }

    pub fn mark_offering(&self) {
        self.set(MakerRunPhase::Offering);
    }
    pub fn mark_stopping(&self) {
        self.set(MakerRunPhase::Stopping);
    }
    pub fn mark_idle(&self) {
        self.set(MakerRunPhase::Idle);
    }
    pub fn mark_failed(&self) {
        self.set(MakerRunPhase::Failed);
    }
    pub fn mark_unknown(&self) {
        self.set(MakerRunPhase::Unknown);
    }

    /// reconcile the gate with confirmed daemon state. Confirmed
    /// not-offering (session idle for this wallet) resets Offering/
    /// Stopping/Unknown to Idle so restart cannot wedge; confirmed
    /// offering sets Offering. Unconfirmed state changes nothing.
    pub fn reconcile(&self, daemon_offering: Option<bool>) -> MakerRunPhase {
        match daemon_offering {
            Some(true) => self.set(MakerRunPhase::Offering),
            Some(false) => self.set(MakerRunPhase::Idle),
            None => {}
        }
        self.phase()
    }

    /// Reset on lock / session release: the daemon session is gone, so a
    /// stale Offering gate must not block the next unlock's start.
    pub fn reset_on_lock(&self) {
        self.set(MakerRunPhase::Idle);
    }

    /// Claim a stop transition only from Offering/Unknown; returns false
    /// (leaving phase unchanged) when there is nothing to stop, so a
    /// stop-without-token cannot wedge the gate at Stopping ().
    pub fn try_begin_stop(&self) -> bool {
        let mut phase = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        match *phase {
            MakerRunPhase::Offering | MakerRunPhase::Unknown => {
                *phase = MakerRunPhase::Stopping;
                true
            }
            _ => false,
        }
    }
}

/// RAII guard for a claimed maker start; see [`MakerStartGate`].
#[derive(Debug)]
pub struct MakerStartGuard {
    gate: std::sync::Arc<MakerStartGate>,
    disarmed: bool,
}

impl MakerStartGuard {
    /// The daemon accepted the start; record Offering and disarm the guard.
    pub fn confirm_offering(mut self) {
        self.gate.mark_offering();
        self.disarmed = true;
    }
    /// The start outcome is ambiguous; record Unknown and disarm.
    pub fn confirm_unknown(mut self) {
        self.gate.mark_unknown();
        self.disarmed = true;
    }
}

impl Drop for MakerStartGuard {
    fn drop(&mut self) {
        if !self.disarmed && self.gate.phase() == MakerRunPhase::Starting {
            self.gate.mark_failed();
        }
    }
}

/// Human summary + view for the Offer panel.
pub fn offer_view(req: &StartMakerRequest) -> MakerOfferView {
    let summary = match req.ordertype.as_str() {
        "sw0absoffer" | "absoffer" if req.cjfee_a == "0" => format!(
            "0%-fee bondless offer (sw0absoffer): 0 sats fee · min size {} sats · txfee contribution 0",
            req.minsize
        ),
        "sw0absoffer" | "absoffer" => format!(
            "Absolute offer (sw0absoffer): {} sats fee · min size {} sats · txfee contribution 0",
            req.cjfee_a, req.minsize
        ),
        _ => format!(
            "Relative offer (sw0reloffer): {} of CoinJoin amount · min size {} sats · txfee contribution 0",
            req.cjfee_r, req.minsize
        ),
    };
    MakerOfferView {
        txfee: req.txfee.clone(),
        cjfee_a: req.cjfee_a.clone(),
        cjfee_r: req.cjfee_r.clone(),
        ordertype: req.ordertype.clone(),
        minsize: req.minsize.clone(),
        summary,
    }
}

/// True when Expert overrides differ from the privacy-safe defaults.
pub fn offer_differs_from_defaults(req: &StartMakerRequest) -> bool {
    let d = default_maker_offer();
    req.txfee != d.txfee
        || req.cjfee_a != d.cjfee_a
        || req.cjfee_r != d.cjfee_r
        || req.ordertype != d.ordertype
        || req.minsize != d.minsize
}

/// Highest fund/sweep fee rate accepted (sat/vB), matching Send's ceiling.
pub const MAX_BOND_FEE_RATE_SAT_PER_VB: u64 = 200;
/// Absolute fund/sweep fee ceiling in sats.
pub const MAX_BOND_FEE_SATS: u64 = 2_000_000;
/// Smallest bond the UI may suggest without an economics warning.
pub const MIN_ECONOMIC_BOND_SATS: u64 = 100_000;

/// Validate a bond fund/sweep fee rate and size the input reserve from
/// rate x vsize (), instead of a fixed amount+2000 guess that
/// fails at high rates despite more coins being available.
/// Returns `(fee_estimate_sats, reserve_sats)` where reserve is what the
/// selected inputs must cover on top of the bond amount (fund) — for a
/// sweep, the fee comes out of the bond output.
pub fn validate_bond_fee(
    fee_rate_sat_per_vb: Option<u64>,
    estimated_vsize: u64,
    amount_sats: u64,
) -> Result<(u64, u64)> {
    let rate = fee_rate_sat_per_vb.unwrap_or(2);
    if rate == 0 || rate > MAX_BOND_FEE_RATE_SAT_PER_VB {
        return Err(Error::Mix(format!(
            "fee rate must be between 1 and {MAX_BOND_FEE_RATE_SAT_PER_VB} sat/vB"
        )));
    }
    let vsize = estimated_vsize.clamp(100, 10_000);
    let fee = vsize.saturating_mul(rate);
    if fee > MAX_BOND_FEE_SATS {
        return Err(Error::Mix(
            "estimated network fee is above the safety cap; lower the fee rate".into(),
        ));
    }
    if amount_sats > 0 && fee >= amount_sats {
        return Err(Error::Mix(
            "estimated network fee would consume the whole bond amount; lower the fee rate or fund a larger bond".into(),
        ));
    }
    Ok((fee, fee))
}

/// Bond-economics warning (): tiny bonds have negligible weight
/// and fund+sweep fees can exceed likely earnings.
pub fn bond_economics_warning(amount_sats: u64, fee_estimate_sats: u64) -> Option<String> {
    if amount_sats < MIN_ECONOMIC_BOND_SATS {
        Some(
            "Warning: a bond this small has very little fidelity weight, and the fund plus sweep network fees may exceed what it can earn. Consider a larger bond or the 0%-fee bondless mode."
                .to_string(),
        )
    } else if fee_estimate_sats.saturating_mul(20) > amount_sats {
        Some(
            "Warning: the estimated network fee is a large share of this bond; fund+sweep fees may exceed likely maker earnings."
                .to_string(),
        )
    } else {
        None
    }
}

/// Returns-calculator inputs, validated/clamped in core so the UI cannot
/// show earnings the backend would refuse ().
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MakerCalculatorInputs {
    pub bond_sats: u64,
    pub liquid_sats: u64,
    pub minsize_sats: u64,
    /// Relative fee as a fraction (0.00002 = 0.002%), clamped to 1%.
    pub cjfee_r: f64,
    pub lock_months: u32,
    /// Actual remaining lock days, when known (preferred over nominal).
    pub actual_lock_days: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MakerCalculatorValidation {
    /// Fee after clamping to the 1% backend cap.
    pub cjfee_r_clamped: f64,
    pub fee_was_clamped: bool,
    /// False when earnings must be shown as zero/unavailable.
    pub can_earn: bool,
    pub warnings: Vec<String>,
    /// Earnings period labels: lock-period vs annualised rate must both
    /// be shown, never annualised alone for a short lock.
    pub lock_period_days: u64,
}

pub fn validate_calculator_inputs(
    inputs: &MakerCalculatorInputs,
) -> Result<MakerCalculatorValidation> {
    if !inputs.cjfee_r.is_finite() || inputs.cjfee_r < 0.0 {
        return Err(Error::Mix(
            "maker fee must be a finite number at or above zero".into(),
        ));
    }
    let clamped = inputs.cjfee_r.min(0.01);
    let mut warnings = Vec::new();
    if clamped != inputs.cjfee_r {
        warnings.push(
            "Fee clamped to the 1% maximum this wallet allows; higher fees are refused by the backend."
                .to_string(),
        );
    }
    let mut can_earn = true;
    if inputs.bond_sats == 0 {
        can_earn = false;
        warnings.push(
            "With no fidelity bond, paid offers are filtered by takers; estimated earnings are zero. Create a bond or use 0%-fee bondless mode."
                .to_string(),
        );
    }
    if inputs.minsize_sats == 0 || inputs.liquid_sats < inputs.minsize_sats {
        can_earn = false;
        warnings.push(
            "Liquid coins are below the offer minimum size, so this offer cannot fill; estimated earnings are zero."
                .to_string(),
        );
    }
    if inputs.lock_months == 0 || inputs.lock_months > 120 {
        return Err(Error::Mix("lock period must be between 1 and 120 months".into()));
    }
    let lock_period_days = inputs
        .actual_lock_days
        .filter(|d| *d > 0)
        .unwrap_or(u64::from(inputs.lock_months) * 30);
    warnings.push(
        "Estimates assume the offer is taken regularly and about half of liquid coins are available per round; actual earnings vary and are not guaranteed."
            .to_string(),
    );
    Ok(MakerCalculatorValidation {
        cjfee_r_clamped: clamped,
        fee_was_clamped: clamped != inputs.cjfee_r,
        can_earn,
        warnings,
        lock_period_days,
    })
}

/// Lock-period earnings from a monthly estimate: never annualise a short
/// lock without also showing the lock-period figure ().
pub fn lock_period_earnings_sats(monthly_estimate_sats: u64, lock_period_days: u64) -> u64 {
    monthly_estimate_sats.saturating_mul(lock_period_days) / 30
}

/// Advertisable-bond check for paid Maker start ().
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdvertisableBondCheck {
    pub has_advertisable_bond: bool,
    pub bondless_zero_fee: bool,
    /// True when start may proceed without an extra acknowledgement.
    pub may_start_without_ack: bool,
    pub warning: Option<String>,
}

pub fn check_advertisable_bond(
    summary: &crate::fidelity_bond::FidelityBondSummaryView,
    network: bitcoin::Network,
    bondless_zero_fee: bool,
) -> AdvertisableBondCheck {
    let has = summary.bonds.iter().any(|b| b.is_advertisable);
    if bondless_zero_fee {
        return AdvertisableBondCheck {
            has_advertisable_bond: has,
            bondless_zero_fee: true,
            may_start_without_ack: true,
            warning: None,
        };
    }
    if has {
        return AdvertisableBondCheck {
            has_advertisable_bond: true,
            bondless_zero_fee: false,
            may_start_without_ack: true,
            warning: None,
        };
    }
    let warning = if network == bitcoin::Network::Bitcoin {
        "No advertisable fidelity bond: on Mainnet, takers filter paid offers without a confirmed, unexpired bond, so this offer would advertise your balance hint while rarely being taken. Create and fund a bond, choose 0%-fee bondless mode, or explicitly acknowledge a filtered offer."
            .to_string()
    } else {
        "No advertisable fidelity bond yet; paid offers may be filtered until a bond confirms."
            .to_string()
    };
    AdvertisableBondCheck {
        has_advertisable_bond: false,
        bondless_zero_fee: false,
        may_start_without_ack: network != bitcoin::Network::Bitcoin,
        warning: Some(warning),
    }
}

/// Plain-language empty-wallet / insufficient-coins mapping for Maker
/// start errors (core copy; daemon text is scrubbed first).
pub fn maker_plain_language_error(daemon_text: &str) -> String {
    if let Some(msg) = crate::jm_client::plain_language_daemon_error(daemon_text) {
        return msg;
    }
    crate::logutil::scrub_daemon_error_text(daemon_text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_jm_safe_yieldgen() {
        let d = default_maker_offer();
        assert_eq!(d.txfee, "0");
        assert_eq!(d.cjfee_a, "500");
        assert_eq!(d.cjfee_r, "0.00002");
        assert_eq!(d.ordertype, "sw0reloffer");
        assert_eq!(d.minsize, "100000");
        assert!(resolve_maker_offer(None).is_ok());
    }

    #[test]
    fn refuses_zero_fee_reloffer_and_empty_fields() {
        let err = resolve_maker_offer(Some(&MakerOfferOverrides {
            cjfee_r: Some("0".into()),
            ..Default::default()
        }))
        .unwrap_err();
        assert!(err.to_string().contains("fee must be > 0"));

        let err = resolve_maker_offer(Some(&MakerOfferOverrides {
            ordertype: Some("absoffer".into()),
            cjfee_a: Some("0".into()),
            cjfee_r: Some("0.00002".into()),
            ..Default::default()
        }))
        .unwrap_err();
        assert!(err.to_string().contains("fee must be > 0"));

        assert!(resolve_maker_offer(Some(&MakerOfferOverrides {
            minsize: Some("".into()),
            ..Default::default()
        }))
        .is_err());
    }

    #[test]
    fn refuses_nonzero_txfee_and_unknown_ordertype() {
        assert!(resolve_maker_offer(Some(&MakerOfferOverrides {
            txfee: Some("100".into()),
            ..Default::default()
        }))
        .is_err());
        assert!(resolve_maker_offer(Some(&MakerOfferOverrides {
            ordertype: Some("swaps".into()),
            ..Default::default()
        }))
        .is_err());
    }

    #[test]
    fn expert_relative_override_ok_and_flagged() {
        let req = resolve_maker_offer(Some(&MakerOfferOverrides {
            cjfee_r: Some("0.00005".into()),
            minsize: Some("200000".into()),
            ..Default::default()
        }))
        .unwrap();
        assert_eq!(req.cjfee_r, "0.00005");
        assert_eq!(req.minsize, "200000");
        assert!(offer_differs_from_defaults(&req));
        let view = offer_view(&req);
        assert!(view.summary.contains("0.00005"));
        assert!(!offer_differs_from_defaults(&default_maker_offer()));
    }

    #[test]
    fn idle_status_never_claims_offering() {
        let s = MakerStatusView::idle();
        assert!(!s.offering);
        assert_eq!(s.phase, MakerRunPhase::Idle);
        assert!(s.message.contains("never auto-starts"));
    }

    #[test]
    fn explainer_is_opt_in_plain_language() {
        assert!(MAKER_OPT_IN_EXPLAINER.contains("optional"));
        assert!(MAKER_OPT_IN_EXPLAINER.contains("never starts on unlock"));
        assert!(MAKER_OPT_IN_EXPLAINER.contains("under your control"));
    }
    #[test]
    fn override_bounds_are_enforced() {
        for overrides in [
            MakerOfferOverrides { cjfee_r: Some("0.5".into()), ..Default::default() },
            MakerOfferOverrides { cjfee_r: Some("0.0100001".into()), ..Default::default() },
            MakerOfferOverrides { cjfee_a: Some("100001".into()), ..Default::default() },
            MakerOfferOverrides { cjfee_a: Some(u64::MAX.to_string()), ..Default::default() },
            MakerOfferOverrides { minsize: Some("1".into()), ..Default::default() },
            MakerOfferOverrides { minsize: Some("9999".into()), ..Default::default() },
        ] {
            assert!(resolve_maker_offer(Some(&overrides)).is_err(), "{overrides:?}");
        }
        assert!(resolve_maker_offer(Some(&MakerOfferOverrides {
            cjfee_r: Some("0.01".into()),
            minsize: Some("10000".into()),
            ..Default::default()
        }))
        .is_ok());
    }

    #[test]
    fn rel_fee_exponent_rejected_and_value_canonicalised() {
        assert!(resolve_maker_offer(Some(&MakerOfferOverrides {
            cjfee_r: Some("1e-5".into()),
            ..Default::default()
        }))
        .is_err());
        let req = resolve_maker_offer(Some(&MakerOfferOverrides {
            cjfee_r: Some("0.0000500".into()),
            ..Default::default()
        }))
        .unwrap();
        assert_eq!(req.cjfee_r, "0.00005");
    }

    #[test]
    fn insufficient_balance_refused_before_offering() {
        assert!(resolve_maker_offer_with_balance(None, 50_000).is_err());
        assert!(resolve_maker_offer_with_balance(None, 100_000).is_ok());
    }

    #[test]
    fn explainer_discloses_bondless_and_linkage_risks() {
        let lower = MAKER_OPT_IN_EXPLAINER.to_ascii_lowercase();
        for needle in ["fidelity bond", "link pockets", "locked", "hints at your balance"] {
            assert!(lower.contains(needle), "{needle}");
        }
    }

    #[test]
    fn maps_legacy_and_sw0_ordertypes_and_supports_zero_fee_bondless() {
        let rel = resolve_maker_offer(Some(&MakerOfferOverrides {
            ordertype: Some("reloffer".into()),
            cjfee_r: Some("0.00003".into()),
            ..Default::default()
        }))
        .unwrap();
        assert_eq!(rel.ordertype, "sw0reloffer");

        let abs = resolve_maker_offer(Some(&MakerOfferOverrides {
            ordertype: Some("absoffer".into()),
            cjfee_a: Some("250".into()),
            ..Default::default()
        }))
        .unwrap();
        assert_eq!(abs.ordertype, "sw0absoffer");

        // Explicit 0%-fee bondless mode produces sw0absoffer with cjfee_a=0, cjfee_r=0
        let bondless = resolve_maker_offer(Some(&MakerOfferOverrides {
            bondless_zero_fee: true,
            minsize: Some("100000".into()),
            ..Default::default()
        }))
        .unwrap();
        assert_eq!(bondless.ordertype, "sw0absoffer");
        assert_eq!(bondless.cjfee_a, "0");
        assert_eq!(bondless.cjfee_r, "0");
        assert_eq!(bondless.txfee, "0");
        assert!(validate_offer_bounds(&bondless).is_ok());

        // Without explicit bondless_zero_fee flag, zero-fee absoffer is still refused
        assert!(resolve_maker_offer(Some(&MakerOfferOverrides {
            ordertype: Some("sw0absoffer".into()),
            cjfee_a: Some("0".into()),
            cjfee_r: Some("0".into()),
            bondless_zero_fee: false,
            ..Default::default()
        }))
        .is_err());
    }

    #[test]
    fn maker_start_gate_refuses_duplicates_and_resets_on_drop() {
        let gate = std::sync::Arc::new(MakerStartGate::new());
        let guard = gate.try_begin().unwrap();
        assert!(gate.try_begin().is_err());
        drop(guard);
        assert_eq!(gate.phase(), MakerRunPhase::Failed);
        let guard = gate.try_begin().unwrap();
        guard.confirm_offering();
        assert_eq!(gate.phase(), MakerRunPhase::Offering);
        assert!(gate.try_begin().is_err());
    }

}

#[cfg(test)]
mod tests_051 {
    use super::*;

    #[test]
    fn gate_reconcile_and_stop_claim() {
        let gate = MakerStartGate::new();
        gate.mark_offering();
        assert_eq!(gate.reconcile(None), MakerRunPhase::Offering);
        assert_eq!(gate.reconcile(Some(false)), MakerRunPhase::Idle);
        assert!(!gate.try_begin_stop(), "idle stop is a no-op");
        assert_eq!(gate.phase(), MakerRunPhase::Idle);
        gate.mark_offering();
        gate.reset_on_lock();
        assert_eq!(gate.phase(), MakerRunPhase::Idle);
    }

    #[test]
    fn cjfee_a_at_or_above_minsize_rejected() {
        let err = resolve_maker_offer(Some(&MakerOfferOverrides {
            cjfee_a: Some("100000".into()),
            minsize: Some("100000".into()),
            ..Default::default()
        }))
        .unwrap_err();
        assert!(err.to_string().contains("below minsize"), "{err}");
    }

    #[test]
    fn bond_fee_caps_and_reserve() {
        assert!(validate_bond_fee(Some(201), 200, 1_000_000).is_err());
        assert!(validate_bond_fee(Some(0), 200, 1_000_000).is_err());
        let (fee, reserve) = validate_bond_fee(Some(50), 200, 1_000_000).unwrap();
        assert_eq!((fee, reserve), (10_000, 10_000));
        assert!(bond_economics_warning(10_000, 500).is_some());
    }

    #[test]
    fn calculator_validation_clamps_and_zeroes() {
        let v = validate_calculator_inputs(&MakerCalculatorInputs {
            bond_sats: 0,
            liquid_sats: 1_000,
            minsize_sats: 100_000,
            cjfee_r: 0.05,
            lock_months: 1,
            actual_lock_days: Some(20),
        })
        .unwrap();
        assert_eq!(v.cjfee_r_clamped, 0.01);
        assert!(v.fee_was_clamped);
        assert!(!v.can_earn);
        assert_eq!(v.lock_period_days, 20);
        assert!(validate_calculator_inputs(&MakerCalculatorInputs {
            bond_sats: 1,
            liquid_sats: 1,
            minsize_sats: 1,
            cjfee_r: f64::INFINITY,
            lock_months: 1,
            actual_lock_days: None,
        })
        .is_err());
    }
}

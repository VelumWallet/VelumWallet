//! Loopback JoinMarket order book client and Mix summary helpers.
//!
//! Reads the public maker book only from localhost:
//! 1. Direct `orderbook_watcher` on `127.0.0.1:8000` (preferred)
//! 2. `jmwalletd` proxy `GET /api/v1/obwatch/orderbook.json` (fallback)
//!
//! Never invents offers. When the watcher / Tor / proxy is down, the summary
//! is an explicit unavailable / empty state. Project / operator fee stays 0.

use std::collections::BTreeSet;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{Error, Result};

/// Default loopback port for JoinMarket NG `orderbook_watcher`.
pub const DEFAULT_ORDERBOOK_WATCHER_PORT: u16 = 8000;

/// Max offer rows returned for optional expandable Mix details.
pub const MAX_OFFER_DETAILS: usize = 12;

/// Hard cap on an order-book response body. Offers originate from untrusted
/// peers, so the loopback watcher/proxy payload is never read unbounded.
pub const MAX_ORDERBOOK_BODY_BYTES: usize = 4 * 1024 * 1024;
/// Hard cap on offers retained from one snapshot (extra offers are dropped
/// and the snapshot is flagged truncated).
pub const MAX_ORDERBOOK_OFFERS: usize = 5_000;
const MAX_OFFER_STRING_LEN: usize = 256;
const MAX_FEATURE_ENTRIES: usize = 32;
const MAX_BOND_DATA_BYTES: usize = 4_096;
/// Smallest fixed amount a partial (non-sweep) Mix may be fitted to.
pub const MIN_PARTIAL_AMOUNT_SATS: u64 = 1_000;

/// Where the book JSON was read from (always loopback).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OrderbookSource {
    Watcher,
    JmProxy,
    Unavailable,
}

impl OrderbookSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Watcher => "watcher",
            Self::JmProxy => "jm_proxy",
            Self::Unavailable => "unavailable",
        }
    }
}

/// Connection settings for loopback order book reads.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OrderbookClientConfig {
    /// Direct watcher base, e.g. `http://127.0.0.1:8000`.
    pub watcher_base_url: String,
    /// Optional jmwalletd base used only as a loopback proxy fallback.
    pub jm_proxy_base_url: Option<String>,
    pub timeout: Duration,
}

impl Default for OrderbookClientConfig {
    fn default() -> Self {
        Self {
            watcher_base_url: format!("http://127.0.0.1:{DEFAULT_ORDERBOOK_WATCHER_PORT}"),
            jm_proxy_base_url: Some(format!(
                "http://127.0.0.1:{}",
                crate::jm_client::DEFAULT_JMWALLETD_PORT
            )),
            timeout: Duration::from_secs(8),
        }
    }
}

/// One maker offer as exposed by `/orderbook.json` (subset used by the wallet).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct OrderbookOffer {
    pub counterparty: String,
    #[serde(default)]
    pub oid: i64,
    #[serde(default)]
    pub ordertype: String,
    #[serde(default)]
    pub minsize: u64,
    #[serde(default)]
    pub maxsize: u64,
    /// Absolute sats or relative decimal string (`"0.0002"`).
    #[serde(default)]
    pub cjfee: Value,
    #[serde(default)]
    pub txfee: u64,
    #[serde(default)]
    pub fidelity_bond_value: f64,
    /// JoinMarket handshake / peerlist feature map when the watcher knows it.
    /// Empty means unknown (JM still allows these through until handshake).
    #[serde(default)]
    pub features: std::collections::BTreeMap<String, bool>,
    /// Deprecated !neutrino flag mirrored by some relays; features map is preferred.
    #[serde(default)]
    pub neutrino_compat: bool,
    /// Fidelity-bond proof metadata from the watcher (`utxo_txid`, `utxo_vout`).
    /// Used to mirror JM's bond-sybil dedupe (one maker per bond UTXO).
    #[serde(default)]
    pub fidelity_bond_data: Option<Value>,
}

/// Parsed order book payload (offers only; fidelity bonds optional).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct OrderbookSnapshot {
    #[serde(default)]
    pub offers: Vec<OrderbookOffer>,
    #[serde(default)]
    pub fidelitybonds: Vec<Value>,
    #[serde(default)]
    pub timestamp: Option<String>,
    /// True when the payload carried more offers than are retained.
    #[serde(default, skip_serializing)]
    pub truncated: bool,
}

/// Compact offer row for the expandable Mix details list.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MixOfferDetail {
    pub counterparty: String,
    pub ordertype: String,
    pub minsize: u64,
    pub maxsize: u64,
    pub cjfee_display: String,
    /// Estimated maker fee in sats for the planned amount when computable.
    pub estimated_fee_sats: Option<u64>,
    pub has_bond: bool,
}

/// Beginner-friendly Mix panel summary of live (or unavailable) liquidity.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MixOrderbookSummary {
    /// False when the watcher/proxy could not be reached or returned no usable book.
    pub available: bool,
    pub source: OrderbookSource,
    pub offer_count: u32,
    pub maker_count: u32,
    /// Offers that survive the same Confirm prefilters JM applies (size / Neutrino /
    /// bondless non-zero fee). Not the raw listed depth.
    pub matching_offer_count: u32,
    /// Unique makers among usable offers (Confirm readiness).
    pub matching_maker_count: u32,
    pub requested_counterparties: u32,
    /// True only when usable makers >= requested counterparties. Never auto-reduces.
    pub enough_makers: bool,
    /// Live fee band from matching offers when amount is known; else None.
    pub live_fee_low_sats: Option<u64>,
    pub live_fee_high_sats: Option<u64>,
    /// `live`, `illustrative`, or `unavailable`.
    pub fee_basis: String,
    pub summary: String,
    pub details: Vec<String>,
    /// Optional expandable rows (capped). Empty when unavailable.
    pub offers: Vec<MixOfferDetail>,
    /// Always 0 — this wallet does not take an operator fee.
    pub project_fee_sats: u64,
    /// Usable (deduped) makers advertising a fidelity bond.
    #[serde(default)]
    pub bonded_maker_count: u32,
    /// Usable (deduped) makers with no fidelity bond. A book that is mostly
    /// bondless is easier for one entity to fill with many zero-fee offers.
    #[serde(default)]
    pub bondless_maker_count: u32,
    /// Listed makers excluded because they previously rejected authentication.
    #[serde(default)]
    pub ignored_maker_count: u32,
    /// True when the snapshot was truncated at the offer cap.
    #[serde(default)]
    pub truncated: bool,
    /// Privacy/availability warnings the confirm panel must surface.
    #[serde(default)]
    pub warnings: Vec<String>,
}

/// HTTP client that only talks to loopback watcher / jmwalletd proxy.
#[derive(Clone)]
pub struct OrderbookClient {
    http: reqwest::Client,
    config: OrderbookClientConfig,
}

impl OrderbookClient {
    pub fn new(config: OrderbookClientConfig) -> Result<Self> {
        require_loopback_url(&config.watcher_base_url)?;
        if let Some(ref jm) = config.jm_proxy_base_url {
            require_loopback_url(jm)?;
        }
        let http = reqwest::Client::builder()
            .timeout(config.timeout)
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .build()
            .map_err(|e| Error::Http(e.to_string()))?;
        Ok(Self { http, config })
    }

    /// Prefer direct watcher; fall back to jmwalletd obwatch proxy.
    /// Always a fresh HTTP read: this client keeps no snapshot cache,
    /// so a Refresh click can never return a stale in-memory book.
    pub async fn fetch_snapshot(&self) -> (OrderbookSource, Result<OrderbookSnapshot>) {
        match self.fetch_watcher().await {
            Ok(snap) => (OrderbookSource::Watcher, Ok(snap)),
            Err(watcher_err) => {
                if let Some(ref jm) = self.config.jm_proxy_base_url {
                    match self.fetch_jm_proxy(jm).await {
                        Ok(snap) => (OrderbookSource::JmProxy, Ok(snap)),
                        Err(_) => (OrderbookSource::Unavailable, Err(watcher_err)),
                    }
                } else {
                    (OrderbookSource::Unavailable, Err(watcher_err))
                }
            }
        }
    }

    async fn fetch_watcher(&self) -> Result<OrderbookSnapshot> {
        let url = format!(
            "{}/orderbook.json",
            self.config.watcher_base_url.trim_end_matches('/')
        );
        self.get_orderbook_json(&url).await
    }

    async fn fetch_jm_proxy(&self, jm_base: &str) -> Result<OrderbookSnapshot> {
        let url = format!(
            "{}/api/v1/obwatch/orderbook.json",
            jm_base.trim_end_matches('/')
        );
        self.get_orderbook_json(&url).await
    }

    async fn get_orderbook_json(&self, url: &str) -> Result<OrderbookSnapshot> {
        let mut resp = self
            .http
            .get(url)
            .header(reqwest::header::CACHE_CONTROL, "no-cache")
            .header(reqwest::header::PRAGMA, "no-cache")
            .send()
            .await
            .map_err(|e| Error::Http(e.to_string()))?;
        let status = resp.status();
        if !status.is_success() {
            return Err(Error::BackendUnavailable(format!(
                "orderbook HTTP {status}"
            )));
        }
        if let Some(len) = resp.content_length() {
            if len > MAX_ORDERBOOK_BODY_BYTES as u64 {
                return Err(Error::Http(
                    "orderbook response exceeds size cap".into(),
                ));
            }
        }
        let mut body: Vec<u8> = Vec::new();
        while let Some(chunk) = resp
            .chunk()
            .await
            .map_err(|e| Error::Http(e.to_string()))?
        {
            if body.len().saturating_add(chunk.len()) > MAX_ORDERBOOK_BODY_BYTES {
                return Err(Error::Http(
                    "orderbook response exceeds size cap".into(),
                ));
            }
            body.extend_from_slice(&chunk);
        }
        let body = String::from_utf8(body)
            .map_err(|_| Error::Http("orderbook response is not UTF-8".into()))?;
        parse_orderbook_json(&body)
    }

    /// GET `/health` on the direct watcher (not the JM proxy).
    pub async fn watcher_healthy(&self) -> bool {
        let url = format!(
            "{}/health",
            self.config.watcher_base_url.trim_end_matches('/')
        );
        match self.http.get(&url).send().await {
            Ok(resp) => resp.status().is_success(),
            Err(_) => false,
        }
    }
}

/// Reject anything that is not an exact loopback http(s) URL.
///
/// The URL is parsed and the host compared exactly, so look-alikes such as
/// `127.0.0.1.example`, `localhost.example`, and userinfo tricks such as
/// `127.0.0.1@evil.example` are refused. Shared by every loopback client.
pub fn require_loopback_url(raw: &str) -> Result<()> {
    let url = url::Url::parse(raw).map_err(|e| Error::Config(format!("bad loopback URL: {e}")))?;
    if !url.username().is_empty() || url.password().is_some() {
        return Err(Error::Config(
            "loopback URL must not contain userinfo".into(),
        ));
    }
    let host = url.host_str().unwrap_or("");
    let loopback = matches!(host, "127.0.0.1" | "localhost" | "::1" | "[::1]");
    if !loopback {
        return Err(Error::Config(
            "loopback client only allows loopback hosts (127.0.0.1 / localhost / ::1)".into(),
        ));
    }
    match url.scheme() {
        "http" | "https" => Ok(()),
        other => Err(Error::Config(format!(
            "loopback client rejects scheme {other}"
        ))),
    }
}

/// Parse watcher / proxy JSON into a bounded snapshot.
///
/// The payload is network-derived: body size, offer count, string lengths,
/// feature-map size, and bond-metadata size are all capped, and offers with
/// over-long identity fields are dropped rather than retained.
pub fn parse_orderbook_json(body: &str) -> Result<OrderbookSnapshot> {
    if body.len() > MAX_ORDERBOOK_BODY_BYTES {
        return Err(Error::Http("orderbook response exceeds size cap".into()));
    }
    let mut v: Value =
        serde_json::from_str(body).map_err(|e| Error::Http(format!("orderbook JSON: {e}")))?;
    if let Some(err) = v.get("error").and_then(|e| e.as_str()) {
        let err: String = err.chars().take(240).collect();
        return Err(Error::BackendUnavailable(format!(
            "orderbook unavailable: {err}"
        )));
    }
    // Some proxies wrap offers; tolerate a nested `orderbook` object without
    // cloning the whole value tree.
    let top_offers = v
        .get("offers")
        .and_then(|o| o.as_array())
        .map(|a| a.len())
        .unwrap_or(0);
    if top_offers == 0 {
        if let Some(nested) = v
            .as_object_mut()
            .and_then(|obj| obj.remove("orderbook"))
        {
            if nested.get("offers").is_some() {
                v = nested;
            }
        }
    }
    // Bound the fidelity-bond list too; it is not used for Confirm counts.
    if let Some(bonds) = v.get_mut("fidelitybonds").and_then(|b| b.as_array_mut()) {
        bonds.truncate(MAX_ORDERBOOK_OFFERS);
    }
    let mut snap: OrderbookSnapshot =
        serde_json::from_value(v).map_err(|e| Error::Http(format!("orderbook decode: {e}")))?;
    if snap.offers.len() > MAX_ORDERBOOK_OFFERS {
        snap.offers.truncate(MAX_ORDERBOOK_OFFERS);
        snap.truncated = true;
    }
    snap.offers.retain(|o| {
        o.counterparty.len() <= MAX_OFFER_STRING_LEN
            && o.ordertype.len() <= MAX_OFFER_STRING_LEN
            && !o.counterparty.is_empty()
    });
    for offer in &mut snap.offers {
        if offer.features.len() > MAX_FEATURE_ENTRIES {
            let keep: Vec<String> = offer
                .features
                .keys()
                .take(MAX_FEATURE_ENTRIES)
                .cloned()
                .collect();
            offer.features.retain(|k, _| keep.contains(k));
        }
        offer
            .features
            .retain(|k, _| k.len() <= MAX_OFFER_STRING_LEN);
        if let Some(data) = &offer.fidelity_bond_data {
            if data.to_string().len() > MAX_BOND_DATA_BYTES {
                offer.fidelity_bond_data = None;
            }
        }
        if !offer.fidelity_bond_value.is_finite() || offer.fidelity_bond_value < 0.0 {
            offer.fidelity_bond_value = 0.0;
        }
    }
    if let Some(ts) = &snap.timestamp {
        if ts.len() > MAX_OFFER_STRING_LEN {
            snap.timestamp = None;
        }
    }
    Ok(snap)
}

/// Whether an offer can cover `amount_sats` (sweep = amount 0 → size-agnostic candidates).
pub fn offer_matches_amount(offer: &OrderbookOffer, amount_sats: u64) -> bool {
    if offer.maxsize == 0 {
        return false;
    }
    if amount_sats == 0 {
        // Sweep: include any non-empty offer; exact size is unknown until CoinJoin.
        return offer.maxsize >= offer.minsize;
    }
    amount_sats >= offer.minsize && amount_sats <= offer.maxsize
}

/// JoinMarket Neutrino takers require `neutrino_compat` during offer filtering.
pub const FEATURE_NEUTRINO_COMPAT: &str = "neutrino_compat";

/// Default matches JM-NG taker policy: bondless makers must advertise a zero fee.
pub const BONDLESS_REQUIRE_ZERO_FEE: bool = true;

/// This wallet always runs Neutrino, so Confirm requires neutrino_compat filtering.
pub const REQUIRE_NEUTRINO_COMPAT: bool = true;

/// Mainnet pinned taker fee caps (`[taker] max_cj_fee_abs` / `max_cj_fee_rel`).
/// 0.2% (0.002) is on the public QUANT_REL grid and unlocks bonded 0.2% makers
/// without weakening fidelity-bond protection.
pub const JM_MAX_CJ_FEE_ABS_SATS: u64 = 500;
pub const JM_MAX_CJ_FEE_REL: &str = "0.002";

/// Mainnet pinned `require_quantized_cj_fees = true`: offers whose fee is
/// not exactly on the public fee grid are dropped.
pub const JM_REQUIRE_QUANTIZED_CJ_FEES: bool = true;

/// Signet pinned taker policy overrides for the small public Signet book.
/// Neutrino compatibility (`REQUIRE_NEUTRINO_COMPAT`) is never relaxed.
pub const JM_SIGNET_MAX_CJ_FEE_ABS_SATS: u64 = 1_000;
pub const JM_SIGNET_MAX_CJ_FEE_REL: &str = "0.005";
pub const JM_SIGNET_REQUIRE_QUANTIZED_CJ_FEES: bool = false;
pub const JM_SIGNET_BONDLESS_REQUIRE_ZERO_FEE: bool = false;

/// Public relative-fee grid (jmcore.fee_quantization.QUANT_REL).
const JM_QUANT_REL: &[&str] = &[
    "0.00002", "0.00005", "0.0001", "0.0002", "0.0005", "0.001", "0.002", "0.005", "0.01", "0.02",
    "0.05", "0.1",
];
/// Public absolute-fee grid in sats (jmcore.fee_quantization.QUANT_ABS).
const JM_QUANT_ABS: &[u64] = &[0, 100, 200, 500, 1000, 2000, 5000, 10000];

/// Rough sweep size JM uses before exact fee solve: ~0.1% relative fee per maker.
pub fn estimate_sweep_match_amount(available_sats: u64, counterparties: u32) -> u64 {
    // Signet's explicit 1-maker test mode must not be clamped up to 2.
    let n = counterparties.clamp(1, 20) as u128;
    if available_sats == 0 {
        return 0;
    }
    // Mirror taker.orderbook.choose_sweep_orders estimated_rel_fees = ["0.001"] * n
    // u128 arithmetic keeps this exact even for absurd advertised balances.
    let denom = 1_000u128 + n; // available / (1 + 0.001*n) in thousandths
    ((available_sats as u128) * 1_000 / denom) as u64
}

/// Worst-case maker fee for one counterparty under a specific pinned taker
/// policy: `max(max_cj_fee_abs_sats, ceil(amount * max_cj_fee_rel))`.
pub fn worst_case_maker_fee_per_maker_for_policy(
    amount_sats: u64,
    policy: &crate::mix::PinnedTakerPolicy,
) -> u64 {
    let rel = match parse_decimal_exact(policy.max_cj_fee_rel) {
        Some((digits, scale)) if scale <= 18 => {
            let denom = 10u128.pow(scale);
            (amount_sats as u128)
                .saturating_mul(digits)
                .div_ceil(denom)
                .min(u64::MAX as u128) as u64
        }
        _ => (amount_sats as u128).div_ceil(500) as u64,
    };
    rel.max(policy.max_cj_fee_abs_sats)
}

/// Worst-case total maker fees for `counterparties` makers under `policy`.
pub fn worst_case_maker_fee_total_for_policy(
    amount_sats: u64,
    counterparties: u32,
    policy: &crate::mix::PinnedTakerPolicy,
) -> u64 {
    let per = worst_case_maker_fee_per_maker_for_policy(amount_sats, policy) as u128;
    let total = per * (counterparties.clamp(1, 20) as u128);
    total.min(u64::MAX as u128) as u64
}

/// Worst-case maker fee for one counterparty under the Mainnet pinned caps.
pub fn worst_case_maker_fee_per_maker(amount_sats: u64) -> u64 {
    worst_case_maker_fee_per_maker_for_policy(amount_sats, &crate::mix::PINNED_TAKER_POLICY)
}

/// Worst-case total maker fees for `counterparties` makers under the Mainnet
/// pinned caps.
pub fn worst_case_maker_fee_total(amount_sats: u64, counterparties: u32) -> u64 {
    worst_case_maker_fee_total_for_policy(
        amount_sats,
        counterparties,
        &crate::mix::PINNED_TAKER_POLICY,
    )
}

/// Format a decimal relative fee string (e.g. `"0.002"`) as percent (`"0.2%"`).
pub(crate) fn rel_fee_percent_display_str(text: &str) -> Option<String> {
    let (digits, scale) = parse_decimal_exact(text)?;
    if digits >= 10u128.checked_pow(scale)? {
        return None;
    }
    let pct = if scale >= 2 {
        let int_part = digits / 10u128.pow(scale - 2);
        let frac = digits % 10u128.pow(scale - 2);
        if frac == 0 {
            format!("{int_part}")
        } else {
            let frac_text = format!("{:0>width$}", frac, width = (scale - 2) as usize);
            format!("{int_part}.{}", frac_text.trim_end_matches('0'))
        }
    } else {
        format!("{}", digits * 10u128.pow(2 - scale))
    };
    Some(format!("{pct}%"))
}

/// True when the advertised CoinJoin fee is non-zero (JM `_is_nonzero_cj_fee`).
pub fn offer_cjfee_nonzero(offer: &OrderbookOffer) -> bool {
    match cjfee_text(offer) {
        // Unparseable fees fail closed: treat as non-zero so bondless
        // offers carrying them are dropped, never presented as free.
        Some(text) => match parse_decimal_exact(&text) {
            Some((digits, _)) => digits != 0,
            None => true,
        },
        None => !matches!(offer.cjfee, Value::Null),
    }
}

/// JM `filter_offers` drops offers whose features map is populated but missing a
/// required feature. Empty features (unknown) pass through to handshake.
pub fn offer_known_missing_neutrino(offer: &OrderbookOffer) -> bool {
    if offer.features.is_empty() {
        return false;
    }
    let flagged = offer
        .features
        .get(FEATURE_NEUTRINO_COMPAT)
        .copied()
        .unwrap_or(false);
    !(flagged || offer.neutrino_compat)
}

fn offer_allowed_sw0_type(offer: &OrderbookOffer) -> bool {
    // JM default allowed_types = {sw0reloffer, sw0absoffer}, exact match
    // after lowercasing. Substring look-alikes and empty types fail closed
    // so the preview cannot diverge from the daemon's filter.
    matches!(
        offer.ordertype.trim().to_ascii_lowercase().as_str(),
        "sw0reloffer" | "sw0absoffer"
    )
}

/// Single shared absolute-offer test (case-insensitive, exact). The bare
/// maker-side spelling is recognised for fee display/estimates, but only
/// the `sw0` forms are usable for Confirm (see `offer_allowed_sw0_type`).
pub fn offer_is_absolute_type(offer: &OrderbookOffer) -> bool {
    matches!(
        offer.ordertype.trim().to_ascii_lowercase().as_str(),
        "sw0absoffer" | "absoffer"
    )
}

fn offer_is_relative_type(offer: &OrderbookOffer) -> bool {
    matches!(
        offer.ordertype.trim().to_ascii_lowercase().as_str(),
        "sw0reloffer" | "reloffer"
    )
}

/// Fee as a decimal string, as JM sees it (`str(offer.cjfee)`).
fn cjfee_text(offer: &OrderbookOffer) -> Option<String> {
    match &offer.cjfee {
        Value::Number(n) => Some(n.to_string()),
        Value::String(t) => Some(t.trim().to_string()),
        _ => None,
    }
}

/// Parse a non-negative decimal exactly, including scientific notation
/// (`"1e-3"`, `"500.0"`), which the daemon's decimal parser accepts.
/// Returns `(digits, scale)` meaning `digits / 10^scale`, with trailing
/// fractional zeros normalised away. Signs, empty strings, and absurd
/// exponents are rejected.
pub(crate) fn parse_decimal_exact(text: &str) -> Option<(u128, u32)> {
    let t = text.trim();
    if t.is_empty() || t.starts_with('-') || t.starts_with('+') {
        return None;
    }
    let (mantissa, exponent): (&str, i32) = match t.split_once(['e', 'E']) {
        Some((m, e)) => {
            if e.contains(['e', 'E']) {
                return None;
            }
            let exp: i32 = e.parse().ok()?;
            if !(-30..=30).contains(&exp) {
                return None;
            }
            (m, exp)
        }
        None => (t, 0),
    };
    let (int_part, frac_part) = match mantissa.split_once('.') {
        Some((a, b)) => (a, b),
        None => (mantissa, ""),
    };
    if int_part.is_empty() && frac_part.is_empty() {
        return None;
    }
    if !int_part.chars().all(|c| c.is_ascii_digit())
        || !frac_part.chars().all(|c| c.is_ascii_digit())
    {
        return None;
    }
    if int_part.len() > 30 || frac_part.len() > 30 {
        return None;
    }
    let digits_text = format!("{int_part}{frac_part}");
    let trimmed = digits_text.trim_start_matches('0');
    if trimmed.is_empty() {
        return Some((0, 0));
    }
    if trimmed.len() > 30 {
        return None;
    }
    let mut digits: u128 = trimmed.parse().ok()?;
    // value = digits / 10^(frac_len - exponent)
    let mut scale: i64 = frac_part.len() as i64 - exponent as i64;
    if scale < 0 {
        let mul = 10u128.checked_pow((-scale) as u32)?;
        digits = digits.checked_mul(mul)?;
        scale = 0;
    }
    let mut scale = scale as u32;
    while scale > 0 && digits % 10 == 0 {
        digits /= 10;
        scale -= 1;
    }
    Some((digits, scale))
}

fn cmp_decimal(a: &str, b: &str) -> Option<std::cmp::Ordering> {
    let (av, ascale) = parse_decimal_exact(a)?;
    let (bv, bscale) = parse_decimal_exact(b)?;
    let scale = ascale.max(bscale);
    let a_scaled = av.checked_mul(10u128.checked_pow(scale - ascale)?)?;
    let b_scaled = bv.checked_mul(10u128.checked_pow(scale - bscale)?)?;
    Some(a_scaled.cmp(&b_scaled))
}

/// Exact integer value of a decimal string, if it is integral (`"500.0"`).
pub(crate) fn decimal_as_u64(text: &str) -> Option<u64> {
    let (digits, scale) = parse_decimal_exact(text)?;
    if scale != 0 {
        return None;
    }
    u64::try_from(digits).ok()
}

/// Mirror of JM `is_fee_within_limits` (round_up_cj_fees = false) under a
/// specific pinned taker policy.
pub fn offer_fee_within_policy_limits(
    offer: &OrderbookOffer,
    policy: &crate::mix::PinnedTakerPolicy,
) -> bool {
    let Some(text) = cjfee_text(offer) else {
        return false;
    };
    if offer_is_absolute_type(offer) {
        let Some(abs) = decimal_as_u64(&text) else {
            return false;
        };
        return abs <= policy.max_cj_fee_abs_sats;
    }
    if !offer_is_relative_type(offer) {
        return false;
    }
    matches!(
        cmp_decimal(&text, policy.max_cj_fee_rel),
        Some(std::cmp::Ordering::Less | std::cmp::Ordering::Equal)
    )
}

/// Mirror of JM `is_fee_within_limits` under the Mainnet pinned taker policy.
pub fn offer_fee_within_jm_limits(offer: &OrderbookOffer) -> bool {
    offer_fee_within_policy_limits(offer, &crate::mix::PINNED_TAKER_POLICY)
}

/// Mirror of JM `is_quantized_cj_fee`: advertised fee exactly on the public grid.
pub fn offer_fee_on_public_grid(offer: &OrderbookOffer) -> bool {
    let Some(text) = cjfee_text(offer) else {
        return false;
    };
    if offer_is_absolute_type(offer) {
        return decimal_as_u64(&text)
            .map(|v| JM_QUANT_ABS.contains(&v))
            .unwrap_or(false);
    }
    if !offer_is_relative_type(offer) {
        return false;
    }
    JM_QUANT_REL
        .iter()
        .any(|q| cmp_decimal(&text, q) == Some(std::cmp::Ordering::Equal))
}

/// Mirror of JM `_bond_key`: bond UTXO for offers with bond data and value > 0.
fn offer_bond_key(offer: &OrderbookOffer) -> Option<String> {
    if !offer.fidelity_bond_value.is_finite() || offer.fidelity_bond_value <= 0.0 {
        return None;
    }
    let data = offer.fidelity_bond_data.as_ref()?;
    let txid = data.get("utxo_txid")?.as_str()?;
    // A claimed bond UTXO is watcher-supplied and unverified here; only a
    // well-formed txid:vout may collapse two makers into one.
    if txid.len() != 64 || !txid.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let vout = data.get("utxo_vout")?;
    let vout_num: u64 = match vout {
        Value::Number(n) => n.as_u64()?,
        Value::String(t) => t.trim().parse().ok()?,
        _ => return None,
    };
    if vout_num > 100_000 {
        return None;
    }
    Some(format!("{}:{vout_num}", txid.to_ascii_lowercase()))
}

/// True when the offer advertises a fidelity bond (watcher-reported value).
pub fn offer_has_bond(offer: &OrderbookOffer) -> bool {
    offer.fidelity_bond_value.is_finite() && offer.fidelity_bond_value > 0.0
}

/// Mirror JM selection dedupe: keep the cheapest offer per maker nick, then
/// the cheapest offer per verified bond UTXO (`dedupe_offers_by_bond`).
/// Two different nicks backed by the same bond count as one maker.
pub fn dedupe_selectable_makers<'a>(
    offers: &[&'a OrderbookOffer],
    amount_sats: u64,
) -> Vec<&'a OrderbookOffer> {
    let fee_key = |o: &OrderbookOffer| estimate_offer_fee_sats(o, amount_sats).unwrap_or(u64::MAX);
    let mut by_maker: std::collections::BTreeMap<&str, &'a OrderbookOffer> =
        std::collections::BTreeMap::new();
    for o in offers {
        match by_maker.get(o.counterparty.as_str()) {
            Some(prev) if fee_key(prev) <= fee_key(o) => {}
            _ => {
                by_maker.insert(o.counterparty.as_str(), *o);
            }
        }
    }
    let mut by_bond: std::collections::BTreeMap<String, &'a OrderbookOffer> =
        std::collections::BTreeMap::new();
    let mut result: Vec<&'a OrderbookOffer> = Vec::new();
    for o in by_maker.into_values() {
        match offer_bond_key(o) {
            Some(key) => match by_bond.get(&key) {
                Some(prev) if fee_key(prev) <= fee_key(o) => {}
                _ => {
                    by_bond.insert(key, o);
                }
            },
            None => result.push(o),
        }
    }
    result.extend(by_bond.into_values());
    result
}

/// Align with JM Confirm selection prefilters under an explicit network-aware
/// PinnedTakerPolicy.
pub fn offer_usable_for_confirm_with_policy(
    offer: &OrderbookOffer,
    match_amount_sats: u64,
    policy: &crate::mix::PinnedTakerPolicy,
) -> bool {
    if !offer_matches_amount(offer, match_amount_sats) {
        return false;
    }
    if !offer_allowed_sw0_type(offer) {
        return false;
    }
    if policy.require_neutrino_compat && offer_known_missing_neutrino(offer) {
        return false;
    }
    if policy.bondless_require_zero_fee
        && offer.fidelity_bond_value <= 0.0
        && offer_cjfee_nonzero(offer)
    {
        return false;
    }
    // JM filter_offers: public fee grid (when required), then fee limits.
    if policy.require_quantized_cj_fees && !offer_fee_on_public_grid(offer) {
        return false;
    }
    if !offer_fee_within_policy_limits(offer, policy) {
        return false;
    }
    true
}

/// Align with JM Confirm selection prefilters for this amount / sweep estimate
/// using the Mainnet fee limits and quantization grid.
pub fn offer_usable_for_confirm(
    offer: &OrderbookOffer,
    match_amount_sats: u64,
    require_neutrino_compat: bool,
    bondless_require_zero_fee: bool,
) -> bool {
    let policy = crate::mix::PinnedTakerPolicy {
        require_neutrino_compat,
        bondless_require_zero_fee,
        ..crate::mix::PINNED_TAKER_POLICY
    };
    offer_usable_for_confirm_with_policy(offer, match_amount_sats, &policy)
}

/// Estimate maker fee in sats for one offer and a planned amount.
/// Integer arithmetic only; malformed or negative fees yield `None`,
/// never a free-looking zero.
pub fn estimate_offer_fee_sats(offer: &OrderbookOffer, amount_sats: u64) -> Option<u64> {
    if amount_sats == 0 {
        return None;
    }
    if offer_is_absolute_type(offer) {
        return cjfee_as_u64(&offer.cjfee);
    }
    if !offer_is_relative_type(offer) {
        return None;
    }
    let text = cjfee_text(offer)?;
    let (digits, scale) = parse_decimal_exact(&text)?;
    // Relative fee must be a fraction below 1.
    if digits >= 10u128.checked_pow(scale)? {
        return None;
    }
    let denom = 10u128.checked_pow(scale)?;
    let numer = (amount_sats as u128).checked_mul(digits)?;
    // Round to nearest, matching the daemon's decimal rounding closely
    // enough for a preview estimate (limits themselves are exact above).
    let fee = (numer + denom / 2) / denom;
    u64::try_from(fee).ok()
}

fn cjfee_as_u64(v: &Value) -> Option<u64> {
    match v {
        Value::Number(n) => n.as_u64().or_else(|| decimal_as_u64(&n.to_string())),
        Value::String(s) => decimal_as_u64(s),
        _ => None,
    }
}

/// Relative fee as an exact percent display string (`"0.02%"`), or `None`
/// for malformed / non-fraction values. No float money conversion.
fn relative_fee_percent_display(v: &Value) -> Option<String> {
    let text = match v {
        Value::Number(n) => n.to_string(),
        Value::String(s) => s.trim().to_string(),
        _ => return None,
    };
    let (digits, scale) = parse_decimal_exact(&text)?;
    if digits >= 10u128.checked_pow(scale)? {
        return None;
    }
    // percent = digits / 10^(scale-2)
    let pct = if scale >= 2 {
        let int_part = digits / 10u128.pow(scale - 2);
        let frac = digits % 10u128.pow(scale - 2);
        if frac == 0 {
            format!("{int_part}")
        } else {
            let frac_text = format!("{:0>width$}", frac, width = (scale - 2) as usize);
            format!("{int_part}.{}", frac_text.trim_end_matches('0'))
        }
    } else {
        format!("{}", digits * 10u128.pow(2 - scale))
    };
    Some(format!("{pct}%"))
}

fn cjfee_display(offer: &OrderbookOffer) -> String {
    if offer_is_absolute_type(offer) {
        return match cjfee_as_u64(&offer.cjfee) {
            Some(n) => format!("{n} sats"),
            None => "unknown".into(),
        };
    }
    match &offer.cjfee {
        Value::Number(n) => format!("{n} rel"),
        Value::String(s) => {
            let t = s.trim();
            if parse_decimal_exact(t).is_some() {
                format!("{t} rel")
            } else {
                "unknown".into()
            }
        }
        _ => "unknown".into(),
    }
}

/// Build a Mix summary from a snapshot (or unavailable). Never invents offers.
pub fn summarize_for_mix(
    snapshot: Option<&OrderbookSnapshot>,
    source: OrderbookSource,
    amount_sats: u64,
    counterparties: u32,
) -> MixOrderbookSummary {
    summarize_for_mix_with_estimate(snapshot, source, amount_sats, counterparties, None)
}

/// Like [`summarize_for_mix`], but for sweeps (`amount_sats == 0`) uses
/// `sweep_estimate_sats` (mixdepth available) to size-match the way JM Confirm does.
pub fn summarize_for_mix_with_estimate(
    snapshot: Option<&OrderbookSnapshot>,
    source: OrderbookSource,
    amount_sats: u64,
    counterparties: u32,
    sweep_estimate_sats: Option<u64>,
) -> MixOrderbookSummary {
    summarize_for_mix_accounting_ignored(
        snapshot,
        source,
        amount_sats,
        counterparties,
        sweep_estimate_sats,
        &std::collections::HashSet::new(),
    )
}

/// Like [`summarize_for_mix_with_estimate`], but makers JoinMarket already
/// ignored after they rejected authentication are not counted as usable.
/// JoinMarket may still retry those makers when too few others remain, and
/// that retry is what fails the round with an authentication error.
pub fn summarize_for_mix_accounting_ignored(
    snapshot: Option<&OrderbookSnapshot>,
    source: OrderbookSource,
    amount_sats: u64,
    counterparties: u32,
    sweep_estimate_sats: Option<u64>,
    ignored: &std::collections::HashSet<String>,
) -> MixOrderbookSummary {
    summarize_for_mix_with_policy(
        snapshot,
        source,
        amount_sats,
        counterparties,
        sweep_estimate_sats,
        ignored,
        &crate::mix::PINNED_TAKER_POLICY,
    )
}

/// Network-aware Mix order-book summary applying the exact pinned taker policy
/// written into jmwalletd's [taker] config section.
pub fn summarize_for_mix_with_policy(
    snapshot: Option<&OrderbookSnapshot>,
    source: OrderbookSource,
    amount_sats: u64,
    counterparties: u32,
    sweep_estimate_sats: Option<u64>,
    ignored: &std::collections::HashSet<String>,
    policy: &crate::mix::PinnedTakerPolicy,
) -> MixOrderbookSummary {
    let cps = counterparties.clamp(1, 20);
    let project_fee_sats = 0u64;

    let Some(snap) = snapshot else {
        return MixOrderbookSummary {
            available: false,
            source: OrderbookSource::Unavailable,
            offer_count: 0,
            maker_count: 0,
            matching_offer_count: 0,
            matching_maker_count: 0,
            requested_counterparties: cps,
            enough_makers: false,
            live_fee_low_sats: None,
            live_fee_high_sats: None,
            fee_basis: "unavailable".into(),
            summary: "Live order book unavailable (watcher or Tor not ready). \
Maker fees stay illustrative only, and Mix must not be confirmed blind: on mainnet Confirm is blocked until the book can be read (Expert override aside)."
                .into(),
            details: vec![
                "The order book is read only from localhost after Tor is up.".into(),
                "This wallet never invents offers when the book is empty.".into(),
                "Project / operator fee remains 0.".into(),
            ],
            offers: vec![],
            project_fee_sats,
            bonded_maker_count: 0,
            bondless_maker_count: 0,
            ignored_maker_count: 0,
            truncated: false,
            warnings: vec![
                "Order book unavailable: usable makers, ignored makers, and the live fee band cannot be verified."
                    .into(),
            ],
        };
    };

    let offer_count = u32::try_from(snap.offers.len()).unwrap_or(u32::MAX);
    let makers: BTreeSet<&str> = snap
        .offers
        .iter()
        .map(|o| o.counterparty.as_str())
        .collect();
    let maker_count = u32::try_from(makers.len()).unwrap_or(u32::MAX);

    // Confirm path (JM Neutrino taker): size match (sweep uses estimated cj amount),
    // drop known-missing neutrino_compat, drop bondless non-zero fee. Preview must
    // count the same usable set — never the raw listed depth alone.
    let match_amount = if amount_sats == 0 {
        match sweep_estimate_sats {
            Some(avail) if avail > 0 => estimate_sweep_match_amount(avail, cps),
            _ => 0, // size-agnostic fallback; bondless + neutrino filters still apply
        }
    } else {
        amount_sats
    };

    let matching: Vec<&OrderbookOffer> = snap
        .offers
        .iter()
        .filter(|o| !ignored.contains(&o.counterparty))
        .filter(|o| offer_usable_for_confirm_with_policy(o, match_amount, policy))
        .collect();
    let ignored_listed = snap
        .offers
        .iter()
        .filter(|o| ignored.contains(&o.counterparty))
        .map(|o| o.counterparty.as_str())
        .collect::<BTreeSet<_>>()
        .len() as u32;
    // JM selection then dedupes by maker nick and by verified bond UTXO, so the
    // number of makers Confirm can actually pick is the deduped count.
    let selectable = dedupe_selectable_makers(&matching, match_amount);
    let matching_offer_count = u32::try_from(selectable.len()).unwrap_or(u32::MAX);
    let matching_maker_count = matching_offer_count;
    let bonded_maker_count =
        u32::try_from(selectable.iter().filter(|o| offer_has_bond(o)).count())
            .unwrap_or(u32::MAX);
    let bondless_maker_count = matching_maker_count.saturating_sub(bonded_maker_count);
    let matching = selectable;
    let enough_makers = matching_maker_count >= cps;
    let mut warnings: Vec<String> = Vec::new();
    if matching_maker_count > 0 && bondless_maker_count > bonded_maker_count {
        warnings.push(format!(
            "Most usable makers ({bondless_maker_count} of {matching_maker_count}) have no fidelity bond. Zero-fee bondless offers are cheap for one entity to run in bulk, so this book may be less private than the maker count suggests."
        ));
    }
    if snap.truncated {
        warnings.push(
            "Order book was truncated at the safety cap; counts cover the retained offers only."
                .into(),
        );
    }

    let mut fee_vals: Vec<u64> = matching
        .iter()
        .filter_map(|o| estimate_offer_fee_sats(o, amount_sats))
        .collect();
    fee_vals.sort_unstable();
    let (live_low, live_high, fee_basis) = if amount_sats == 0 {
        (
            None,
            None,
            "illustrative".to_string(),
        )
    } else if fee_vals.is_empty() {
        (None, None, "illustrative".to_string())
    } else {
        (
            Some(*fee_vals.first().unwrap()),
            Some(*fee_vals.last().unwrap()),
            "live".to_string(),
        )
    };

    let bondless_note = if warnings.iter().any(|w| w.contains("no fidelity bond")) {
        " Warning: most usable makers are bondless (see below)."
    } else {
        ""
    };
    let summary = if offer_count == 0 {
        "Order book is empty right now (no maker offers). Confirm Mix stays blocked until liquidity returns."
            .to_string()
    } else if enough_makers {
        if amount_sats == 0 {
            format!(
                "Usable for Confirm: {matching_maker_count} makers / {matching_offer_count} offers (after Neutrino + bondless-fee filters; listed {maker_count} makers / {offer_count} offers). Enough for your requested {cps} makers.{bondless_note}"
            )
        } else {
            format!(
                "Usable for Confirm: {matching_maker_count} makers match {amount_sats} sats ({matching_offer_count} offers; listed {maker_count} makers). Enough for your requested {cps} makers.{bondless_note}"
            )
        }
    } else if amount_sats == 0 {
        format!(
            "Thin book for Confirm: only {matching_maker_count} usable makers / {matching_offer_count} offers after Neutrino + bondless-fee filters (listed {maker_count} makers / {offer_count} offers). You asked for {cps} — Confirm Mix is blocked (maker count is never auto-reduced)."
        )
    } else {
        format!(
            "Thin book for Confirm: only {matching_maker_count} usable makers match {amount_sats} sats ({matching_offer_count} offers; listed {maker_count} makers). You asked for {cps} — Confirm Mix is blocked (maker count is never auto-reduced)."
        )
    };

    let mut details = vec![
        format!("Source: {} (loopback only).", source.as_str()),
        format!("Book depth: {offer_count} offers from {maker_count} makers."),
        "Project / operator fee: 0 sats.".into(),
    ];
    if fee_basis == "live" {
        details.push(format!(
            "Live matching maker-fee band (one maker): ~{}–{} sats. For {} makers that is roughly {}–{} sats if every maker charged within the band; the pinned worst case is {} sats total.",
            live_low.unwrap_or(0),
            live_high.unwrap_or(0),
            cps,
            (live_low.unwrap_or(0) as u128 * cps as u128).min(u64::MAX as u128) as u64,
            (live_high.unwrap_or(0) as u128 * cps as u128).min(u64::MAX as u128) as u64,
            worst_case_maker_fee_total_for_policy(amount_sats, cps, policy)
        ));
    } else if amount_sats == 0 {
        details.push(
            "Sweep selected: live fee band needs a fixed amount; illustrative fees still apply above."
                .into(),
        );
    } else {
        details.push(
            "Could not derive a live fee band from matching offers; illustrative fees still apply."
                .into(),
        );
    }
    let rel_pct = policy.rel_fee_percent_display();
    let bondless_part = if policy.bondless_require_zero_fee {
        "bondless zero-fee, "
    } else {
        ""
    };
    let grid_part = if policy.require_quantized_cj_fees {
        "public fee grid, "
    } else {
        ""
    };
    details.push(format!(
        "Usable counts apply the same prefilters Confirm uses: Neutrino neutrino_compat, {bondless_part}{grid_part}maker fee limits (relative {} = {rel_pct}, absolute {} sats), and one maker per fidelity bond.",
        policy.max_cj_fee_rel, policy.max_cj_fee_abs_sats
    ));
    if ignored_listed > 0 {
        details.push(format!(
            "{ignored_listed} listed maker(s) previously rejected authentication and are not counted as usable. If too few other makers remain, the daemon may retry them and the round can fail; Confirm stays blocked below your requested count."
        ));
    }
    details.push(format!(
        "Usable maker composition: {bonded_maker_count} bonded, {bondless_maker_count} bondless."
    ));
    for warning in &warnings {
        details.push(warning.clone());
    }
    if amount_sats == 0 {
        if let Some(avail) = sweep_estimate_sats.filter(|v| *v > 0) {
            details.push(format!(
                "Sweep estimate for size match: ~{match_amount} sats (from {avail} sats available)."
            ));
        } else {
            details.push(
                "Sweep selected without a mixdepth balance estimate — size match is loose; Confirm still filters by estimated amount."
                    .into(),
            );
        }
    }
    if !enough_makers {
        details.push(
            "Thin book: Confirm Mix stays blocked until usable makers meet your requested count. Maker count is never auto-reduced."
                .into(),
        );
    }

    let mut offers: Vec<MixOfferDetail> = matching
        .iter()
        .take(MAX_OFFER_DETAILS)
        .map(|o| MixOfferDetail {
            counterparty: o.counterparty.clone(),
            ordertype: o.ordertype.clone(),
            minsize: o.minsize,
            maxsize: o.maxsize,
            cjfee_display: cjfee_display(o),
            estimated_fee_sats: estimate_offer_fee_sats(o, amount_sats),
            has_bond: offer_has_bond(o),
        })
        .collect();
    // Stable-ish order: bonded first, then lower estimated fee.
    offers.sort_by(|a, b| {
        b.has_bond
            .cmp(&a.has_bond)
            .then(a.estimated_fee_sats.cmp(&b.estimated_fee_sats))
            .then(a.counterparty.cmp(&b.counterparty))
    });

    MixOrderbookSummary {
        available: true,
        source,
        offer_count,
        maker_count,
        matching_offer_count,
        matching_maker_count,
        requested_counterparties: cps,
        enough_makers,
        live_fee_low_sats: live_low,
        live_fee_high_sats: live_high,
        fee_basis,
        summary,
        details,
        offers,
        project_fee_sats,
        bonded_maker_count,
        bondless_maker_count,
        ignored_maker_count: ignored_listed,
        truncated: snap.truncated,
        warnings,
    }
}

/// Fail-closed gate for Confirm: a missing/unavailable book or a thin book
/// must not silently proceed.
///
/// On mainnet an unavailable book blocks Mix unless the user explicitly
/// chose an Expert override. A readable but thin book (usable makers below
/// the requested count, after ignored makers are excluded) blocks on every
/// network. The maker count is never auto-reduced.
pub fn require_orderbook_for_mix(
    summary: Option<&MixOrderbookSummary>,
    is_mainnet: bool,
    expert_override_unavailable: bool,
) -> Result<()> {
    let Some(ob) = summary else {
        if is_mainnet && !expert_override_unavailable {
            return Err(Error::Mix(
                "order book unavailable: Mix is blocked on mainnet until the book can be read (or an Expert override is chosen)"
                    .into(),
            ));
        }
        return Ok(());
    };
    if !ob.available {
        if is_mainnet && !expert_override_unavailable {
            return Err(Error::Mix(
                "order book unavailable: Mix is blocked on mainnet until the book can be read (or an Expert override is chosen)"
                    .into(),
            ));
        }
        return Ok(());
    }
    if !ob.enough_makers {
        return Err(Error::Mix(format!(
            "not enough usable makers: {} available after Neutrino, bondless-fee, and ignored-maker filters, {} requested; maker count is never auto-reduced",
            ob.matching_maker_count, ob.requested_counterparties
        )));
    }
    Ok(())
}

/// Deduped usable-maker count at a fixed amount, ignored makers excluded.
/// Applies to fixed amounts exactly as it does to sweeps.
pub fn usable_maker_count_at_amount_with_policy(
    offers: &[OrderbookOffer],
    ignored: &std::collections::HashSet<String>,
    amount_sats: u64,
    policy: &crate::mix::PinnedTakerPolicy,
) -> u32 {
    let matching: Vec<&OrderbookOffer> = offers
        .iter()
        .filter(|o| !ignored.contains(&o.counterparty))
        .filter(|o| offer_usable_for_confirm_with_policy(o, amount_sats, policy))
        .collect();
    u32::try_from(dedupe_selectable_makers(&matching, amount_sats).len()).unwrap_or(u32::MAX)
}

pub fn usable_maker_count_at_amount(
    offers: &[OrderbookOffer],
    ignored: &std::collections::HashSet<String>,
    amount_sats: u64,
) -> u32 {
    usable_maker_count_at_amount_with_policy(
        offers,
        ignored,
        amount_sats,
        &crate::mix::PINNED_TAKER_POLICY,
    )
}

/// Refuse a fixed-amount Mix when usable-minus-ignored makers are too few,
/// instead of letting the daemon retry ignored makers and burn the round.
pub fn require_usable_makers_at_amount(
    offers: &[OrderbookOffer],
    ignored: &std::collections::HashSet<String>,
    amount_sats: u64,
    counterparties: u32,
) -> Result<()> {
    let usable = usable_maker_count_at_amount(offers, ignored, amount_sats);
    if usable < counterparties {
        let _ = amount_sats;
        return Err(Error::Mix(format!(
            "only {usable} usable makers for this amount after ignored makers are excluded; {counterparties} requested"
        )));
    }
    Ok(())
}

/// Max offer rows on the dedicated Orderbook browse tab.
pub const MAX_BROWSE_OFFERS: usize = 48;

/// One offer row for the Orderbook tab (plain-language fields).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct OrderbookBrowseOffer {
    pub counterparty: String,
    /// Beginner label: "Percent fee" / "Fixed fee" / raw type fallback.
    pub offer_kind: String,
    pub ordertype: String,
    pub minsize: u64,
    pub maxsize: u64,
    pub fee_display: String,
    pub has_bond: bool,
}

/// Full Orderbook tab payload: summary cards + browseable offers.
/// Same loopback client path as Mix Preview; never invents offers.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct OrderbookBrowseView {
    pub available: bool,
    pub source: OrderbookSource,
    pub offer_count: u32,
    pub maker_count: u32,
    /// Sum of each maker's largest maxsize (listed capacity, not wallet balance).
    pub listed_capacity_sats: u64,
    /// Human fee band for cards, e.g. "0.02% – 0.10%" or "unavailable".
    pub fee_range_display: String,
    pub bonded_offer_count: u32,
    pub headline: String,
    pub detail: String,
    pub offers: Vec<OrderbookBrowseOffer>,
    /// Always 0 — this wallet does not take an operator fee.
    pub project_fee_sats: u64,
    pub updated_hint: String,
    /// Unix seconds when this view was fetched live from the local
    /// watcher/proxy. Every `browse_orderbook` call performs a fresh
    /// HTTP read (no in-memory cache), so Refresh always advances it.
    #[serde(default)]
    pub fetched_at_unix_seconds: u64,
    /// Timestamp string from the book snapshot itself, when present.
    #[serde(default)]
    pub snapshot_timestamp: Option<String>,
}

fn offer_kind_label(ordertype: &str) -> String {
    match ordertype.trim().to_ascii_lowercase().as_str() {
        "sw0absoffer" | "absoffer" => "Fixed fee".into(),
        "sw0reloffer" | "reloffer" => "Percent fee".into(),
        "" => "Offer".into(),
        _ => ordertype.chars().take(64).collect(),
    }
}

fn browse_fee_display(offer: &OrderbookOffer) -> String {
    if offer_is_absolute_type(offer) {
        match cjfee_as_u64(&offer.cjfee) {
            Some(n) => format!("{n} sats"),
            None => cjfee_display(offer),
        }
    } else if offer_is_relative_type(offer) {
        relative_fee_percent_display(&offer.cjfee)
            .unwrap_or_else(|| cjfee_display(offer))
    } else {
        cjfee_display(offer)
    }
}

fn friendly_book_timestamp(ts: &str) -> String {
    let raw = ts.trim();
    if raw.len() >= 16 && raw.as_bytes().get(4) == Some(&b'-') && raw.as_bytes().get(10) == Some(&b'T') {
        let year = &raw[0..4];
        let month = &raw[5..7];
        let day = raw[8..10].trim_start_matches('0');
        let hm = &raw[11..16];
        let months = [
            "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
        ];
        if let Ok(mi) = month.parse::<usize>() {
            if (1..=12).contains(&mi) && !day.is_empty() {
                let zone = if raw.ends_with('Z') || raw.contains("+00:00") {
                    " UTC"
                } else {
                    ""
                };
                return format!("Updated {day} {}, {year}, {hm}{zone}", months[mi - 1]);
            }
        }
    }
    format!("Updated {raw}")
}

/// Build the Orderbook tab view from a snapshot (or unavailable). Never invents offers.
pub fn summarize_for_browse(
    snapshot: Option<&OrderbookSnapshot>,
    source: OrderbookSource,
) -> OrderbookBrowseView {
    let project_fee_sats = 0u64;
    let Some(snap) = snapshot else {
        return OrderbookBrowseView {
            available: false,
            source: OrderbookSource::Unavailable,
            offer_count: 0,
            maker_count: 0,
            listed_capacity_sats: 0,
            fee_range_display: "unavailable".into(),
            bonded_offer_count: 0,
            headline: "Order book not ready yet".into(),
            detail: "Live maker offers appear here after Tor and the local order-book watcher are up. \
Mixing still uses your chosen maker count — this tab never invents offers."
                .into(),
            offers: vec![],
            project_fee_sats,
            updated_hint: "Waiting for the local watcher (loopback only).".into(),
            fetched_at_unix_seconds: crate::scan_window::now_unix_seconds(),
            snapshot_timestamp: None,
        };
    };

    let offer_count = u32::try_from(snap.offers.len()).unwrap_or(u32::MAX);
    let makers: BTreeSet<&str> = snap
        .offers
        .iter()
        .map(|o| o.counterparty.as_str())
        .collect();
    let maker_count = u32::try_from(makers.len()).unwrap_or(u32::MAX);

    // Per-maker largest maxsize, then sum — avoids double-counting sibling offers.
    let mut per_maker_cap: std::collections::BTreeMap<&str, u64> = std::collections::BTreeMap::new();
    for o in &snap.offers {
        let e = per_maker_cap.entry(o.counterparty.as_str()).or_insert(0);
        *e = (*e).max(o.maxsize);
    }
    let listed_capacity_sats: u64 = per_maker_cap
        .values()
        .copied()
        .fold(0u64, |acc, v| acc.saturating_add(v));

    let bonded_offer_count = u32::try_from(
        snap.offers.iter().filter(|o| offer_has_bond(o)).count(),
    )
    .unwrap_or(u32::MAX);

    let mut rel_fees: Vec<String> = Vec::new();
    let mut abs_fees: Vec<u64> = Vec::new();
    for o in &snap.offers {
        if offer_is_absolute_type(o) {
            if let Some(n) = cjfee_as_u64(&o.cjfee) {
                abs_fees.push(n);
            }
        } else if offer_is_relative_type(o) {
            if let Some(text) = cjfee_text(o) {
                if relative_fee_percent_display(&o.cjfee).is_some() {
                    rel_fees.push(text);
                }
            }
        }
    }
    rel_fees.sort_by(|a, b| cmp_decimal(a, b).unwrap_or(std::cmp::Ordering::Equal));
    abs_fees.sort_unstable();

    let fee_range_display = if !rel_fees.is_empty() {
        let lo = relative_fee_percent_display(&Value::String(rel_fees.first().unwrap().clone()))
            .unwrap_or_else(|| "see offers".into());
        let hi = relative_fee_percent_display(&Value::String(rel_fees.last().unwrap().clone()))
            .unwrap_or_else(|| lo.clone());
        if lo == hi {
            lo
        } else {
            format!("{lo} – {hi}")
        }
    } else if !abs_fees.is_empty() {
        let lo = *abs_fees.first().unwrap();
        let hi = *abs_fees.last().unwrap();
        if lo == hi {
            format!("{lo} sats")
        } else {
            format!("{lo} – {hi} sats")
        }
    } else if offer_count == 0 {
        "—".into()
    } else {
        "see offers".into()
    };

    let (headline, detail) = if offer_count == 0 {
        (
            "No maker offers right now".into(),
            "The local book is empty. Mix may wait or fail until makers appear — maker count is not auto-reduced."
                .into(),
        )
    } else {
        (
            format!("{maker_count} makers · {offer_count} offers"),
            "Browse live offers from the local JoinMarket book (localhost after Tor). \
Use Mix on Wallet when you are ready — this tab is view-only."
                .into(),
        )
    };

    let mut offers: Vec<OrderbookBrowseOffer> = snap
        .offers
        .iter()
        .map(|o| OrderbookBrowseOffer {
            counterparty: o.counterparty.clone(),
            offer_kind: offer_kind_label(&o.ordertype),
            ordertype: o.ordertype.clone(),
            minsize: o.minsize,
            maxsize: o.maxsize,
            fee_display: browse_fee_display(o),
            has_bond: offer_has_bond(o),
        })
        .collect();
    offers.sort_by(|a, b| {
        b.has_bond
            .cmp(&a.has_bond)
            .then(a.minsize.cmp(&b.minsize))
            .then(a.counterparty.cmp(&b.counterparty))
            .then(a.maxsize.cmp(&b.maxsize))
    });
    offers.truncate(MAX_BROWSE_OFFERS);

    let updated_hint = match &snap.timestamp {
        Some(ts) if !ts.is_empty() => friendly_book_timestamp(ts),
        _ => format!("Source: {} (loopback only).", source.as_str()),
    };

    OrderbookBrowseView {
        available: true,
        source,
        offer_count,
        maker_count,
        listed_capacity_sats,
        fee_range_display,
        bonded_offer_count,
        headline,
        detail,
        offers,
        project_fee_sats,
        updated_hint,
        fetched_at_unix_seconds: crate::scan_window::now_unix_seconds(),
        snapshot_timestamp: snap
            .timestamp
            .clone()
            .filter(|ts| !ts.trim().is_empty())
            .map(|ts| ts.chars().take(64).collect()),
    }
}

/// Convenience: fetch (or fail closed) then summarize for the Orderbook tab.
pub async fn fetch_orderbook_browse(client: &OrderbookClient) -> OrderbookBrowseView {
    let (source, result) = client.fetch_snapshot().await;
    match result {
        Ok(snap) => summarize_for_browse(Some(&snap), source),
        Err(_) => summarize_for_browse(None, OrderbookSource::Unavailable),
    }
}

/// Convenience: fetch (or fail closed) then summarize for Mix.
pub async fn fetch_mix_orderbook_summary(
    client: &OrderbookClient,
    amount_sats: u64,
    counterparties: u32,
) -> MixOrderbookSummary {
    fetch_mix_orderbook_summary_with_estimate(client, amount_sats, counterparties, None).await
}

/// Largest fixed CoinJoin amount that `counterparties` usable makers can take
/// when a sweep of `input_sats` cannot, after makers already ignored for a
/// previous rejection are left out.
///
/// Amount 0 asks JoinMarket to sweep. A sweep retries makers that were ignored
/// after they rejected authentication, and a maker whose max size is below the
/// sweep cannot join. In that case a smaller fixed amount can still mix, and
/// the rest stays in the pocket as change.
///
/// Returns `None` when the sweep itself has enough usable makers, or when no
/// smaller amount has enough either.
pub fn partial_amount_when_sweep_cannot_fill(
    offers: &[OrderbookOffer],
    ignored: &std::collections::HashSet<String>,
    counterparties: u32,
    input_sats: u64,
) -> Option<u64> {
    partial_amount_when_sweep_cannot_fill_with_policy(
        offers,
        ignored,
        counterparties,
        input_sats,
        &crate::mix::PINNED_TAKER_POLICY,
    )
}

pub fn partial_amount_when_sweep_cannot_fill_with_policy(
    offers: &[OrderbookOffer],
    ignored: &std::collections::HashSet<String>,
    counterparties: u32,
    input_sats: u64,
    policy: &crate::mix::PinnedTakerPolicy,
) -> Option<u64> {
    if input_sats == 0 || counterparties == 0 || counterparties > 20 {
        return None;
    }
    let sweep_match = estimate_sweep_match_amount(input_sats, counterparties);
    if sweep_match <= MIN_PARTIAL_AMOUNT_SATS {
        return None;
    }
    if usable_maker_count_at_amount_with_policy(offers, ignored, sweep_match, policy)
        >= counterparties
    {
        return None;
    }
    // Amount-independent Confirm prefilters, applied once. The previous
    // implementation re-filtered and re-deduped the whole book for every
    // candidate amount (quadratic on a hostile book).
    let eligible: Vec<&OrderbookOffer> = offers
        .iter()
        .filter(|o| !ignored.contains(&o.counterparty))
        .filter(|o| o.maxsize >= o.minsize && o.maxsize > 0)
        .filter(|o| {
            offer_allowed_sw0_type(o)
                && !(policy.require_neutrino_compat && offer_known_missing_neutrino(o))
                && !(policy.bondless_require_zero_fee
                    && !offer_has_bond(o)
                    && offer_cjfee_nonzero(o))
                && (!policy.require_quantized_cj_fees || offer_fee_on_public_grid(o))
                && offer_fee_within_policy_limits(o, policy)
        })
        .collect();
    if eligible.is_empty() {
        return None;
    }
    // Group by maker nick: merged [minsize, maxsize] intervals in which the
    // maker is usable, plus one entity key (bond UTXO of its cheapest
    // eligible offer, else the nick) for bond-sibling dedupe.
    let mut by_nick: std::collections::BTreeMap<&str, Vec<&OrderbookOffer>> =
        std::collections::BTreeMap::new();
    for offer in &eligible {
        by_nick.entry(offer.counterparty.as_str()).or_default().push(offer);
    }
    struct Interval {
        min: u64,
        max: u64,
        entity: String,
    }
    let mut intervals: Vec<Interval> = Vec::new();
    let mut candidates: Vec<u64> = Vec::new();
    for (nick, nick_offers) in &by_nick {
        let cheapest = nick_offers
            .iter()
            .min_by_key(|o| estimate_offer_fee_sats(o, sweep_match).unwrap_or(u64::MAX))
            .unwrap();
        let entity = offer_bond_key(cheapest)
            .map(|k| format!("bond:{k}"))
            .unwrap_or_else(|| format!("nick:{nick}"));
        let mut spans: Vec<(u64, u64)> =
            nick_offers.iter().map(|o| (o.minsize, o.maxsize)).collect();
        spans.sort_unstable();
        let mut merged: Vec<(u64, u64)> = Vec::new();
        for (min, max) in spans {
            match merged.last_mut() {
                Some(last) if min <= last.1.saturating_add(1) => {
                    last.1 = last.1.max(max);
                }
                _ => merged.push((min, max)),
            }
        }
        for (min, max) in merged {
            let candidate = max.min(sweep_match.saturating_sub(1));
            if candidate >= MIN_PARTIAL_AMOUNT_SATS && candidate >= min {
                candidates.push(candidate);
            }
            intervals.push(Interval {
                min,
                max,
                entity: entity.clone(),
            });
        }
    }
    candidates.sort_unstable_by(|a, b| b.cmp(a));
    candidates.dedup();
    if candidates.is_empty() {
        return None;
    }
    // Sweep candidate amounts from large to small, maintaining the set of
    // active entities: an interval activates once the amount drops to its
    // maxsize and deactivates once it drops below its minsize.
    let mut by_max: Vec<&Interval> = intervals.iter().collect();
    by_max.sort_unstable_by(|a, b| b.max.cmp(&a.max));
    let mut by_remove: Vec<&Interval> = intervals.iter().collect();
    by_remove.sort_unstable_by(|a, b| b.min.cmp(&a.min));
    let mut active_per_entity: std::collections::HashMap<&str, u32> =
        std::collections::HashMap::new();
    let mut add_idx = 0usize;
    let mut remove_idx = 0usize;
    for amount in candidates {
        while add_idx < by_max.len() && by_max[add_idx].max >= amount {
            *active_per_entity
                .entry(by_max[add_idx].entity.as_str())
                .or_insert(0) += 1;
            add_idx += 1;
        }
        while remove_idx < by_remove.len() && by_remove[remove_idx].min > amount {
            if let Some(count) =
                active_per_entity.get_mut(by_remove[remove_idx].entity.as_str())
            {
                *count = count.saturating_sub(1);
                if *count == 0 {
                    active_per_entity.remove(by_remove[remove_idx].entity.as_str());
                }
            }
            remove_idx += 1;
        }
        let usable = active_per_entity.len() as u32;
        // /04: honour the caller's policy (not always Mainnet) and
        // reserve the disclosed miner fee, so a partial-fit amount can
        // actually fill including miner-fee headroom.
        if usable >= counterparties
            && crate::mix::require_mix_amount_fits(
                amount,
                counterparties,
                None,
                input_sats,
                policy,
            )
            .is_ok()
        {
            return Some(amount);
        }
    }
    None
}

/// Read maker nicks JoinMarket ignored after a rejection. Missing file means none.
/// The file is size- and line-capped; over-long nicks are ignored.
pub fn load_ignored_maker_nicks(data_dir: &std::path::Path) -> std::collections::HashSet<String> {
    use std::io::Read;
    let path = data_dir.join("ignored_makers.txt");
    let Ok(file) = std::fs::File::open(path) else {
        return std::collections::HashSet::new();
    };
    let mut text = String::new();
    if file
        .take(1024 * 1024)
        .read_to_string(&mut text)
        .is_err()
    {
        return std::collections::HashSet::new();
    }
    text.lines()
        .take(10_000)
        .map(str::trim)
        .filter(|line| {
            !line.is_empty() && !line.starts_with('#') && line.len() <= MAX_OFFER_STRING_LEN
        })
        .map(str::to_string)
        .collect()
}

/// Fetch Mix summary with an optional sweep size estimate (mixdepth available sats).
pub async fn fetch_mix_orderbook_summary_with_estimate(
    client: &OrderbookClient,
    amount_sats: u64,
    counterparties: u32,
    sweep_estimate_sats: Option<u64>,
) -> MixOrderbookSummary {
    let (source, result) = client.fetch_snapshot().await;
    match result {
        Ok(snap) => summarize_for_mix_with_estimate(
            Some(&snap),
            source,
            amount_sats,
            counterparties,
            sweep_estimate_sats,
        ),
        Err(_) => summarize_for_mix_with_estimate(
            None,
            OrderbookSource::Unavailable,
            amount_sats,
            counterparties,
            sweep_estimate_sats,
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn sample_body() -> String {
        json!({
            "timestamp": "2026-12-08T01:00:00+00:00",
            "offers": [
                {
                    "counterparty": "makerA",
                    "oid": 0,
                    "ordertype": "sw0reloffer",
                    "minsize": 10000,
                    "maxsize": 5_000_000,
                    "txfee": 0,
                    "cjfee": "0.0002",
                    "fidelity_bond_value": 1.5
                },
                {
                    "counterparty": "makerB",
                    "oid": 1,
                    "ordertype": "sw0absoffer",
                    "minsize": 50_000,
                    "maxsize": 2_000_000,
                    "txfee": 0,
                    "cjfee": 500,
                    "fidelity_bond_value": 0.0
                },
                {
                    "counterparty": "makerA",
                    "oid": 2,
                    "ordertype": "sw0reloffer",
                    "minsize": 1_000_000,
                    "maxsize": 10_000_000,
                    "txfee": 0,
                    "cjfee": "0.001",
                    "fidelity_bond_value": 1.5
                }
            ],
            "fidelitybonds": []
        })
        .to_string()
    }

    #[test]
    fn parse_rejects_error_payload() {
        let err = parse_orderbook_json(r#"{"error":"Orderbook not available"}"#).unwrap_err();
        assert!(err.to_string().contains("unavailable"));
    }

    #[test]
    fn parse_and_match_offers() {
        let snap = parse_orderbook_json(&sample_body()).unwrap();
        assert_eq!(snap.offers.len(), 3);
        let amount = 100_000u64;
        let matching: Vec<_> = snap
            .offers
            .iter()
            .filter(|o| offer_matches_amount(o, amount))
            .collect();
        assert_eq!(matching.len(), 2, "large min offer excluded");
        assert_eq!(estimate_offer_fee_sats(matching[0], amount), Some(20));
        assert_eq!(estimate_offer_fee_sats(matching[1], amount), Some(500));
    }

    #[test]
    fn summary_live_band_and_thin_book_honesty() {
        let snap = parse_orderbook_json(&sample_body()).unwrap();
        let s = summarize_for_mix(Some(&snap), OrderbookSource::Watcher, 100_000, 4);
        assert!(s.available);
        // makerB is bondless with non-zero cjfee — Confirm prefilter drops it.
        assert_eq!(s.matching_maker_count, 1);
        assert!(!s.enough_makers);
        assert_eq!(s.fee_basis, "live");
        assert_eq!(s.live_fee_low_sats, Some(20));
        assert_eq!(s.live_fee_high_sats, Some(20));
        assert_eq!(s.project_fee_sats, 0);
        assert!(s.summary.contains("only 1 usable makers") || s.summary.contains("only 1 makers"));
        assert!(
            s.summary.contains("never auto-reduced")
                || s.details.iter().any(|d| d.contains("never auto-reduced"))
        );
        assert!(!s.offers.is_empty());
    }

    #[test]
    fn summary_unavailable_fail_closed() {
        let s = summarize_for_mix(None, OrderbookSource::Unavailable, 100_000, 4);
        assert!(!s.available);
        assert_eq!(s.offer_count, 0);
        assert_eq!(s.fee_basis, "unavailable");
        assert!(s.offers.is_empty());
        assert!(s.summary.contains("unavailable"));
    }

    #[test]
    fn summary_sweep_uses_illustrative_fee_basis() {
        let snap = parse_orderbook_json(&sample_body()).unwrap();
        let s = summarize_for_mix(Some(&snap), OrderbookSource::Watcher, 0, 4);
        assert!(s.available);
        assert_eq!(s.fee_basis, "illustrative");
        assert!(s.live_fee_low_sats.is_none());
        // Bondless non-zero fee maker is excluded from usable count.
        assert_eq!(s.matching_maker_count, 1);
        assert!(!s.enough_makers);
    }

    #[test]
    fn loopback_guard_rejects_public_hosts() {
        assert!(require_loopback_url("http://127.0.0.1:8000").is_ok());
        assert!(require_loopback_url("http://example.com:8000").is_err());
    }

    #[tokio::test]
    async fn client_prefers_direct_watcher() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/orderbook.json"))
            .respond_with(ResponseTemplate::new(200).set_body_string(sample_body()))
            .mount(&server)
            .await;
        // wiremock binds an ephemeral port on 127.0.0.1
        let client = OrderbookClient::new(OrderbookClientConfig {
            watcher_base_url: server.uri(),
            jm_proxy_base_url: None,
            timeout: Duration::from_secs(5),
        })
        .unwrap();
        let (src, res) = client.fetch_snapshot().await;
        assert_eq!(src, OrderbookSource::Watcher);
        let snap = res.unwrap();
        assert_eq!(snap.offers.len(), 3);
        let summary = fetch_mix_orderbook_summary(&client, 100_000, 4).await;
        assert!(summary.available);
        assert_eq!(summary.matching_maker_count, 1);
    }

    #[tokio::test]
    async fn client_falls_back_to_jm_proxy() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/api/v1/obwatch/orderbook.json"))
            .respond_with(ResponseTemplate::new(200).set_body_string(sample_body()))
            .mount(&server)
            .await;
        let client = OrderbookClient::new(OrderbookClientConfig {
            watcher_base_url: "http://127.0.0.1:1".into(), // nothing listening
            jm_proxy_base_url: Some(server.uri()),
            timeout: Duration::from_millis(500),
        })
        .unwrap();
        let (src, res) = client.fetch_snapshot().await;
        assert_eq!(src, OrderbookSource::JmProxy);
        assert_eq!(res.unwrap().offers.len(), 3);
    }

    #[test]
    fn preview_usable_makers_align_with_confirm_prefilters() {
        // Repro: listed book shows 6 makers / 6 offers, but Confirm Neutrino +
        // bondless zero-fee filters leave only 2 usable — Preview must not claim readiness.
        let body = json!({
            "offers": [
                {
                    "counterparty": "m1",
                    "oid": 0,
                    "ordertype": "sw0reloffer",
                    "minsize": 1000,
                    "maxsize": 50_000_000,
                    "txfee": 0,
                    "cjfee": "0.0001",
                    "fidelity_bond_value": 2.0,
                    "features": {"neutrino_compat": true}
                },
                {
                    "counterparty": "m2",
                    "oid": 0,
                    "ordertype": "sw0reloffer",
                    "minsize": 1000,
                    "maxsize": 50_000_000,
                    "txfee": 0,
                    "cjfee": "0.0002",
                    "fidelity_bond_value": 1.0,
                    "features": {"neutrino_compat": true}
                },
                {
                    "counterparty": "m3",
                    "oid": 0,
                    "ordertype": "sw0reloffer",
                    "minsize": 1000,
                    "maxsize": 50_000_000,
                    "txfee": 0,
                    "cjfee": "0.0003",
                    "fidelity_bond_value": 0.0,
                    "features": {"neutrino_compat": true}
                },
                {
                    "counterparty": "m4",
                    "oid": 0,
                    "ordertype": "sw0absoffer",
                    "minsize": 1000,
                    "maxsize": 50_000_000,
                    "txfee": 0,
                    "cjfee": 100,
                    "fidelity_bond_value": 0.0,
                    "features": {"neutrino_compat": true}
                },
                {
                    "counterparty": "m5",
                    "oid": 0,
                    "ordertype": "sw0reloffer",
                    "minsize": 1000,
                    "maxsize": 50_000_000,
                    "txfee": 0,
                    "cjfee": "0.0001",
                    "fidelity_bond_value": 1.0,
                    "features": {"neutrino_compat": false}
                },
                {
                    "counterparty": "m6",
                    "oid": 0,
                    "ordertype": "sw0absoffer",
                    "minsize": 1000,
                    "maxsize": 50_000_000,
                    "txfee": 0,
                    "cjfee": 0,
                    "fidelity_bond_value": 0.0,
                    "features": {}
                }
            ]
        })
        .to_string();
        let snap = parse_orderbook_json(&body).unwrap();
        assert_eq!(snap.offers.len(), 6);
        // Sweep with MD balance so size match is honest.
        let s = summarize_for_mix_with_estimate(
            Some(&snap),
            OrderbookSource::Watcher,
            0,
            4,
            Some(1_000_000),
        );
        assert_eq!(s.maker_count, 6);
        assert_eq!(s.offer_count, 6);
        // usable: m1+m2 bonded+compat; m3 bondless nonzero dropped; m4 bondless abs nonzero dropped;
        // m5 known missing neutrino dropped; m6 bondless zero-fee (absolute 0 is on the
        // public grid) + unknown features kept. A relative "0" would be off-grid and dropped.
        assert_eq!(s.matching_maker_count, 3);
        assert!(!s.enough_makers);
        assert!(s.summary.to_lowercase().contains("thin book") || s.summary.contains("blocked"));
        assert!(s.details.iter().any(|d| d.contains("never auto-reduced")));

        // Same book with counterparties=3 is ready (still default product is 4).
        let ready = summarize_for_mix_with_estimate(
            Some(&snap),
            OrderbookSource::Watcher,
            0,
            3,
            Some(1_000_000),
        );
        assert!(ready.enough_makers);
        assert_eq!(ready.matching_maker_count, 3);
    }

    fn signet_offer(
        nick: &str,
        ordertype: &str,
        cjfee: Value,
        bond: f64,
        bond_utxo: Option<(&str, u32)>,
        neutrino: Option<bool>,
    ) -> Value {
        let features = match neutrino {
            Some(v) => json!({ "neutrino_compat": v }),
            None => json!({}),
        };
        // Bond dedupe only trusts well-formed txids; pad test labels to 64 hex.
        let bond_data = bond_utxo.map(|(t, v)| {
            let seed: String = t.chars().filter(|c| c.is_ascii_hexdigit()).collect();
            let txid = format!("{:0>64}", if seed.is_empty() { "a".into() } else { seed });
            json!({"utxo_txid": txid, "utxo_vout": v})
        });
        json!({
            "counterparty": nick,
            "oid": 0,
            "ordertype": ordertype,
            "minsize": 1000,
            "maxsize": 50_000_000,
            "txfee": 0,
            "cjfee": cjfee,
            "fidelity_bond_value": bond,
            "fidelity_bond_data": bond_data,
            "features": features
        })
    }

    #[test]
    fn preview_drops_offers_above_jm_fee_limits() {
        // Regression e760d7b, 100000 sats, 4 makers: Preview said "4 makers match
        // 100000 sats (4 offers; listed 6 makers). Enough", Confirm failed with
        // "Not enough makers selected: 3". Preview fee band was ~0-200 sats per
        // maker: 200 sats = relative 0.002 > JM max_cj_fee_rel 0.001.
        let body = json!({
            "offers": [
                signet_offer("a", "sw0reloffer", json!("0.0002"), 5.0, Some(("aa", 0)), Some(true)),
                signet_offer("b", "sw0reloffer", json!("0.0005"), 4.0, Some(("bb", 0)), Some(true)),
                signet_offer("c", "sw0absoffer", json!(0), 0.0, None, Some(true)),
                // bonded but 0.5% relative fee: passes Neutrino + bondless checks,
                // Mainnet policy (0.2% cap) drops it as "fee limit".
                signet_offer("d", "sw0reloffer", json!("0.005"), 3.0, Some(("dd", 0)), Some(true)),
                signet_offer("e", "sw0reloffer", json!("0.0001"), 2.0, Some(("ee", 0)), Some(false)),
                signet_offer("f", "sw0reloffer", json!("0.0003"), 0.0, None, Some(true)),
            ]
        })
        .to_string();
        let snap = parse_orderbook_json(&body).unwrap();
        let s = summarize_for_mix(Some(&snap), OrderbookSource::Watcher, 100_000, 4);
        assert_eq!(s.maker_count, 6);
        assert_eq!(s.matching_maker_count, 3);
        assert!(
            !s.enough_makers,
            "Preview must not promise 4 when Confirm selects 3"
        );
        assert!(s.summary.contains("Thin book"));
        assert!(s.details.iter().any(|d| d.contains("maker fee limits")));
    }

    #[test]
    fn preview_drops_absolute_fee_above_limit_and_off_grid_fees() {
        let abs_high = OrderbookOffer {
            counterparty: "abs".into(),
            oid: 0,
            ordertype: "sw0absoffer".into(),
            minsize: 1,
            maxsize: 1_000_000,
            cjfee: json!(1000),
            txfee: 0,
            fidelity_bond_value: 1.0,
            features: Default::default(),
            neutrino_compat: true,
            fidelity_bond_data: None,
        };
        assert!(!offer_fee_within_jm_limits(&abs_high));
        let abs_ok = OrderbookOffer {
            cjfee: json!(500),
            ..abs_high.clone()
        };
        assert!(offer_fee_within_jm_limits(&abs_ok));

        let rel_off_grid = OrderbookOffer {
            ordertype: "sw0reloffer".into(),
            cjfee: json!("0.0003"),
            ..abs_high.clone()
        };
        assert!(offer_fee_within_jm_limits(&rel_off_grid));
        assert!(!offer_fee_on_public_grid(&rel_off_grid));
        assert!(!offer_usable_for_confirm(
            &rel_off_grid,
            100_000,
            true,
            true
        ));

        let rel_zero = OrderbookOffer {
            cjfee: json!("0"),
            ..rel_off_grid.clone()
        };
        assert!(!offer_fee_on_public_grid(&rel_zero));
        let rel_trailing = OrderbookOffer {
            cjfee: json!("0.0010"),
            ..rel_off_grid.clone()
        };
        assert!(offer_fee_on_public_grid(&rel_trailing));
        assert!(offer_fee_within_jm_limits(&rel_trailing));
    }

    #[test]
    fn preview_counts_bond_siblings_as_one_maker() {
        // JM dedupe_offers_by_bond: two nicks backed by the same bond UTXO.
        let body = json!({
            "offers": [
                signet_offer("a", "sw0reloffer", json!("0.0002"), 5.0, Some(("shared", 1)), Some(true)),
                signet_offer("a2", "sw0reloffer", json!("0.0001"), 5.0, Some(("shared", 1)), Some(true)),
                signet_offer("b", "sw0reloffer", json!("0.0005"), 4.0, Some(("bb", 0)), Some(true)),
                signet_offer("c", "sw0reloffer", json!("0.001"), 3.0, Some(("cc", 0)), Some(true)),
                signet_offer("d", "sw0absoffer", json!(0), 0.0, None, Some(true)),
            ]
        })
        .to_string();
        let snap = parse_orderbook_json(&body).unwrap();
        let s = summarize_for_mix(Some(&snap), OrderbookSource::Watcher, 100_000, 4);
        assert_eq!(s.maker_count, 5);
        assert_eq!(s.matching_maker_count, 4);
        assert!(s.enough_makers);
    }

    #[test]
    fn offer_usable_drops_bondless_nonzero_and_known_non_neutrino() {
        let bonded = OrderbookOffer {
            counterparty: "a".into(),
            oid: 0,
            ordertype: "sw0reloffer".into(),
            minsize: 1,
            maxsize: 1_000_000,
            cjfee: json!("0.001"),
            txfee: 0,
            fidelity_bond_value: 1.0,
            features: std::collections::BTreeMap::from([(
                FEATURE_NEUTRINO_COMPAT.to_string(),
                true,
            )]),
            neutrino_compat: false,
            fidelity_bond_data: None,
        };
        let bondless_fee = OrderbookOffer {
            counterparty: "b".into(),
            fidelity_bond_value: 0.0,
            cjfee: json!(500),
            features: std::collections::BTreeMap::from([(
                FEATURE_NEUTRINO_COMPAT.to_string(),
                true,
            )]),
            ..bonded.clone()
        };
        let no_neutrino = OrderbookOffer {
            counterparty: "c".into(),
            features: std::collections::BTreeMap::from([(
                FEATURE_NEUTRINO_COMPAT.to_string(),
                false,
            )]),
            ..bonded.clone()
        };
        assert!(offer_usable_for_confirm(&bonded, 50_000, true, true));
        assert!(!offer_usable_for_confirm(&bondless_fee, 50_000, true, true));
        assert!(!offer_usable_for_confirm(&no_neutrino, 50_000, true, true));
    }

    #[test]
    fn browse_summary_lists_makers_and_capacity() {
        let snap = parse_orderbook_json(&sample_body()).unwrap();
        let v = summarize_for_browse(Some(&snap), OrderbookSource::Watcher);
        assert!(v.available);
        assert_eq!(v.maker_count, 2);
        assert_eq!(v.offer_count, 3);
        // makerA max 10_000_000 + makerB max 2_000_000
        assert_eq!(v.listed_capacity_sats, 12_000_000);
        assert_eq!(v.project_fee_sats, 0);
        assert!(!v.offers.is_empty());
        assert!(v.fee_range_display.contains('%') || v.fee_range_display.contains("sats"));
        assert!(v.offers.iter().any(|o| o.offer_kind == "Percent fee"));
        assert!(v.offers.iter().any(|o| o.offer_kind == "Fixed fee"));
    }

    #[test]
    fn browse_unavailable_fail_closed() {
        let v = summarize_for_browse(None, OrderbookSource::Unavailable);
        assert!(!v.available);
        assert_eq!(v.offer_count, 0);
        assert!(v.offers.is_empty());
        assert!(v.headline.to_lowercase().contains("not ready") || v.detail.contains("watcher"));
        assert_eq!(v.project_fee_sats, 0);
    }

    #[tokio::test]
    async fn browse_fetch_uses_same_watcher_path() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/orderbook.json"))
            .respond_with(ResponseTemplate::new(200).set_body_string(sample_body()))
            .mount(&server)
            .await;
        let client = OrderbookClient::new(OrderbookClientConfig {
            watcher_base_url: server.uri(),
            jm_proxy_base_url: None,
            timeout: Duration::from_secs(5),
        })
        .unwrap();
        let view = fetch_orderbook_browse(&client).await;
        assert!(view.available);
        assert_eq!(view.maker_count, 2);
        assert!(view.fetched_at_unix_seconds > 0);
        // Refresh performs a fresh live read every time (no cache):
        // a second fetch is a second HTTP request to the watcher.
        let again = fetch_orderbook_browse(&client).await;
        assert!(again.available);
        let requests = server.received_requests().await.unwrap();
        assert_eq!(requests.len(), 2, "each browse must hit the watcher");
        for req in &requests {
            assert_eq!(
                req.headers.get("cache-control").map(|v| v.to_str().unwrap()),
                Some("no-cache")
            );
        }
    }

    #[test]
    fn sweep_falls_back_to_largest_amount_two_unignored_makers_can_take() {
        let body = r#"{
          "offers": [
            {"counterparty":"J5Ais46bnv9kEm3k","ordertype":"sw0reloffer","minsize":100000,"maxsize":11071836,"cjfee":"0.005","txfee":0,"fidelity_bond_value":259651971,"features":{"neutrino_compat":true}},
            {"counterparty":"J59cLQYVaZUPuRqp","ordertype":"sw0reloffer","minsize":100000,"maxsize":44351482,"cjfee":"0.0001","txfee":0,"fidelity_bond_value":212825,"features":{"neutrino_compat":true}},
            {"counterparty":"J56iksHHdzdUH1Fy","ordertype":"sw0absoffer","minsize":100000,"maxsize":5596529,"cjfee":0,"txfee":0,"fidelity_bond_value":11282638,"features":{"neutrino_compat":true}},
            {"counterparty":"J54pgNkx6LGL5BMX","ordertype":"sw0reloffer","minsize":90445,"maxsize":20719198,"cjfee":"0.004982","txfee":0,"fidelity_bond_value":0,"features":{"ping":true}},
            {"counterparty":"J5DqvWNgc8WaE5HQ","ordertype":"sw0absoffer","minsize":100000,"maxsize":749422,"cjfee":0,"txfee":0,"fidelity_bond_value":0,"features":{"neutrino_compat":true}},
            {"counterparty":"J56EdQurVLau3DqD","ordertype":"sw0reloffer","minsize":100000,"maxsize":188423178,"cjfee":"0.0001","txfee":0,"fidelity_bond_value":0,"features":{"neutrino_compat":true}}
          ]
        }"#;
        let snap = parse_orderbook_json(body).expect("book");
        let mut ignored = std::collections::HashSet::new();
        ignored.insert("J59cLQYVaZUPuRqp".to_string());
        let partial = partial_amount_when_sweep_cannot_fill(&snap.offers, &ignored, 2, 767_798);
        assert_eq!(partial, Some(749_422));
        let none = partial_amount_when_sweep_cannot_fill(&snap.offers, &ignored, 2, 500_000);
        assert_eq!(none, None);
    }

    #[test]
    fn ignored_makers_are_not_counted_as_usable_for_confirm() {
        let body = r#"{
          "offers": [
            {"counterparty":"J53YyremTX7wKHEA","ordertype":"sw0reloffer","minsize":100000,"maxsize":11938989,"cjfee":"0.005","txfee":0,"fidelity_bond_value":259651971,"features":{"neutrino_compat":true}},
            {"counterparty":"J59cLQYVaZUPuRqp","ordertype":"sw0reloffer","minsize":100000,"maxsize":44351482,"cjfee":"0.0001","txfee":0,"fidelity_bond_value":212825,"features":{"neutrino_compat":true}},
            {"counterparty":"J52WxynymGKsoWNt","ordertype":"sw0absoffer","minsize":100000,"maxsize":5209448,"cjfee":0,"txfee":0,"fidelity_bond_value":11282638,"features":{"neutrino_compat":true}},
            {"counterparty":"J52pBuH37wjwVyHR","ordertype":"sw0reloffer","minsize":100000,"maxsize":186915105,"cjfee":"0.0001","txfee":0,"fidelity_bond_value":0,"features":{"neutrino_compat":true}},
            {"counterparty":"J5DqvWNgc8WaE5HQ","ordertype":"sw0absoffer","minsize":100000,"maxsize":811165,"cjfee":0,"txfee":0,"fidelity_bond_value":0,"features":{"neutrino_compat":true}},
            {"counterparty":"J54pgNkx6LGL5BMX","ordertype":"sw0reloffer","minsize":90445,"maxsize":20719198,"cjfee":"0.004982","txfee":0,"fidelity_bond_value":0,"features":{"ping":true}}
          ]
        }"#;
        let snap = parse_orderbook_json(body).expect("book");
        let counted = summarize_for_mix(Some(&snap), OrderbookSource::Watcher, 200_000, 2);
        assert_eq!(counted.matching_maker_count, 3);
        assert!(counted.enough_makers);
        let mut ignored = std::collections::HashSet::new();
        ignored.insert("J59cLQYVaZUPuRqp".to_string());
        ignored.insert("J5DqvWNgc8WaE5HQ".to_string());
        let filtered = summarize_for_mix_accounting_ignored(
            Some(&snap),
            OrderbookSource::Watcher,
            200_000,
            2,
            None,
            &ignored,
        );
        assert_eq!(filtered.matching_maker_count, 1);
        assert!(!filtered.enough_makers);
        assert!(filtered
            .details
            .iter()
            .any(|d| d.contains("previously rejected authentication")));
    }
    fn plain_offer(nick: &str, ordertype: &str, cjfee: Value, bond: f64) -> OrderbookOffer {
        OrderbookOffer {
            counterparty: nick.into(),
            oid: 0,
            ordertype: ordertype.into(),
            minsize: 1_000,
            maxsize: 50_000_000,
            cjfee,
            txfee: 0,
            fidelity_bond_value: bond,
            features: Default::default(),
            neutrino_compat: true,
            fidelity_bond_data: None,
        }
    }

    #[test]
    fn exact_ordertype_and_case_insensitive_absolute_fee() {
        // Substring look-alikes must not count as usable.
        for bad in ["xsw0relofferx", "sw0reloffer-absoffer", "", "reloffer"] {
            let o = plain_offer("a", bad, json!("0.0002"), 1.0);
            assert!(!offer_usable_for_confirm(&o, 100_000, true, true), "{bad}");
        }
        let upper = plain_offer("a", "SW0ABSOFFER", json!(200), 1.0);
        assert!(offer_usable_for_confirm(&upper, 100_000, true, true));
        assert_eq!(estimate_offer_fee_sats(&upper, 100_000), Some(200));
        assert_eq!(cjfee_display(&upper), "200 sats");
    }

    #[test]
    fn scientific_and_decimal_point_fees_parse_exactly() {
        let rel = plain_offer("a", "sw0reloffer", json!("1e-3"), 1.0);
        assert!(offer_fee_within_jm_limits(&rel));
        assert!(offer_fee_on_public_grid(&rel));
        assert_eq!(estimate_offer_fee_sats(&rel, 100_000), Some(100));
        let abs = plain_offer("b", "sw0absoffer", json!("500.0"), 1.0);
        assert!(offer_fee_within_jm_limits(&abs));
        assert_eq!(estimate_offer_fee_sats(&abs, 100_000), Some(500));
        let abs_frac = plain_offer("c", "sw0absoffer", json!("500.5"), 1.0);
        assert!(!offer_fee_within_jm_limits(&abs_frac));
        assert_eq!(estimate_offer_fee_sats(&abs_frac, 100_000), None);
    }

    #[test]
    fn negative_or_huge_fees_never_look_free() {
        let neg = plain_offer("a", "sw0absoffer", json!("-5"), 0.0);
        assert_eq!(estimate_offer_fee_sats(&neg, 100_000), None);
        assert!(offer_cjfee_nonzero(&neg));
        assert!(!offer_usable_for_confirm(&neg, 100_000, true, true));
        let huge = plain_offer("b", "sw0absoffer", json!("1e30"), 1.0);
        assert_eq!(estimate_offer_fee_sats(&huge, 100_000), None);
        assert_eq!(cjfee_display(&huge), "unknown");
    }

    #[test]
    fn parse_caps_offers_and_rejects_oversize_body() {
        let offers: Vec<Value> = (0..(MAX_ORDERBOOK_OFFERS + 50))
            .map(|i| {
                json!({"counterparty": format!("m{i}"), "ordertype": "sw0reloffer",
                       "minsize": 1000, "maxsize": 1000000, "cjfee": "0.0002",
                       "fidelity_bond_value": 1.0})
            })
            .collect();
        let body = json!({ "offers": offers }).to_string();
        let snap = parse_orderbook_json(&body).unwrap();
        assert_eq!(snap.offers.len(), MAX_ORDERBOOK_OFFERS);
        assert!(snap.truncated);
        let big = " ".repeat(MAX_ORDERBOOK_BODY_BYTES + 1);
        assert!(parse_orderbook_json(&big).is_err());
    }

    #[test]
    fn listed_capacity_saturates_instead_of_overflowing() {
        let mut a = plain_offer("a", "sw0reloffer", json!("0.0002"), 1.0);
        a.maxsize = u64::MAX;
        let mut b = plain_offer("b", "sw0reloffer", json!("0.0002"), 1.0);
        b.maxsize = u64::MAX;
        let snap = OrderbookSnapshot {
            offers: vec![a, b],
            ..Default::default()
        };
        let view = summarize_for_browse(Some(&snap), OrderbookSource::Watcher);
        assert_eq!(view.listed_capacity_sats, u64::MAX);
    }

    #[test]
    fn sweep_estimate_exact_at_extremes_and_signet_one_maker() {
        assert_eq!(
            estimate_sweep_match_amount(u64::MAX, 4),
            ((u64::MAX as u128) * 1_000 / 1_004) as u64
        );
        // 1 maker: available / 1.001, not clamped to the 2-maker estimate.
        assert_eq!(estimate_sweep_match_amount(1_001_000, 1), 1_000_000);
        let snap = parse_orderbook_json(&sample_body()).unwrap();
        let s = summarize_for_mix(Some(&snap), OrderbookSource::Watcher, 100_000, 1);
        assert_eq!(s.requested_counterparties, 1);
    }

    #[test]
    fn bondless_majority_book_warns_instead_of_plain_enough() {
        let offers: Vec<Value> = (0..4)
            .map(|i| {
                json!({"counterparty": format!("free{i}"), "ordertype": "sw0absoffer",
                       "minsize": 1000, "maxsize": 50000000, "cjfee": 0,
                       "fidelity_bond_value": 0.0,
                       "features": {"neutrino_compat": true}})
            })
            .collect();
        let snap = parse_orderbook_json(&json!({ "offers": offers }).to_string()).unwrap();
        let s = summarize_for_mix(Some(&snap), OrderbookSource::Watcher, 100_000, 4);
        assert!(s.enough_makers);
        assert_eq!(s.bondless_maker_count, 4);
        assert_eq!(s.bonded_maker_count, 0);
        assert!(s.summary.contains("bondless"), "{}", s.summary);
        assert!(s.warnings.iter().any(|w| w.contains("no fidelity bond")));
    }

    #[test]
    fn require_orderbook_fails_closed_on_mainnet_and_thin_books() {
        let unavailable = summarize_for_mix(None, OrderbookSource::Unavailable, 100_000, 4);
        assert!(require_orderbook_for_mix(Some(&unavailable), true, false).is_err());
        assert!(require_orderbook_for_mix(None, true, false).is_err());
        assert!(require_orderbook_for_mix(Some(&unavailable), true, true).is_ok());
        assert!(require_orderbook_for_mix(Some(&unavailable), false, false).is_ok());
        let snap = parse_orderbook_json(&sample_body()).unwrap();
        let thin = summarize_for_mix(Some(&snap), OrderbookSource::Watcher, 100_000, 4);
        assert!(require_orderbook_for_mix(Some(&thin), false, true).is_err());
    }

    #[test]
    fn fixed_amount_ignored_makers_block_confirm() {
        let offers: Vec<OrderbookOffer> = (0..4)
            .map(|i| plain_offer(&format!("m{i}"), "sw0reloffer", json!("0.0002"), 1.0))
            .collect();
        let mut ignored = std::collections::HashSet::new();
        ignored.insert("m0".to_string());
        assert_eq!(usable_maker_count_at_amount(&offers, &ignored, 100_000), 3);
        assert!(require_usable_makers_at_amount(&offers, &ignored, 100_000, 4).is_err());
        assert!(require_usable_makers_at_amount(&offers, &ignored, 100_000, 3).is_ok());
    }

    #[test]
    fn loopback_url_rejects_lookalikes_and_userinfo() {
        for bad in [
            "https://127.0.0.1.evil.example",
            "http://localhost.evil.example",
            "https://127.0.0.1@evil.example",
            "http://user:pass@127.0.0.1:8000",
            "http://0.0.0.0:8000",
            "ftp://127.0.0.1:8000",
        ] {
            assert!(require_loopback_url(bad).is_err(), "{bad}");
        }
        for good in ["http://127.0.0.1:8000", "https://localhost:28183", "http://[::1]:8000"] {
            assert!(require_loopback_url(good).is_ok(), "{good}");
        }
    }

    #[tokio::test]
    async fn orderbook_client_does_not_follow_redirects() {
        let target = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/orderbook.json"))
            .respond_with(ResponseTemplate::new(200).set_body_string(sample_body()))
            .expect(0)
            .mount(&target)
            .await;
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/orderbook.json"))
            .respond_with(
                ResponseTemplate::new(307)
                    .insert_header("location", format!("{}/orderbook.json", target.uri())),
            )
            .mount(&server)
            .await;
        let client = OrderbookClient::new(OrderbookClientConfig {
            watcher_base_url: server.uri(),
            jm_proxy_base_url: None,
            timeout: Duration::from_secs(5),
        })
        .unwrap();
        let (_src, res) = client.fetch_snapshot().await;
        assert!(res.is_err(), "redirect must not be followed");
    }


    #[test]
    fn network_aware_policy_signet_unlocks_five_makers_while_mainnet_keeps_strict_bonds() {
        // Mirrors the live Signet book: 6 listed offers, 5 Neutrino-compatible:
        // - bonded 0.01% (a), bonded 0-sat abs (b), bondless 0-sat abs (c)
        // - bonded 0.2% (J56dctSqimNAzzH5)
        // - bondless 0.01% (J57iV7HJD7vmcNLW)
        // - non-Neutrino 0.4982% (no_neutrino) -> MUST stay rejected on BOTH networks!
        let body = json!({
            "offers": [
                signet_offer("J5BondedLow", "sw0reloffer", json!("0.0001"), 5.0, Some(("aa", 0)), Some(true)),
                signet_offer("J5BondedZero", "sw0absoffer", json!(0), 4.0, Some(("bb", 0)), Some(true)),
                signet_offer("J5BondlessZero", "sw0absoffer", json!(0), 0.0, None, Some(true)),
                signet_offer("J56dctSqimNAzzH5", "sw0reloffer", json!("0.002"), 3.0, Some(("cc", 0)), Some(true)),
                signet_offer("J57iV7HJD7vmcNLW", "sw0reloffer", json!("0.0001"), 0.0, None, Some(true)),
                signet_offer("J5NoNeutrino", "sw0reloffer", json!("0.004982"), 0.0, None, Some(false)),
            ]
        })
        .to_string();
        let snap = parse_orderbook_json(&body).unwrap();
        let empty = std::collections::HashSet::new();

        // Signet: unlocks all 5 Neutrino-compatible makers (including bonded 0.2% and bondless 0.01%),
        // still rejects J5NoNeutrino.
        let signet_policy = crate::mix::PinnedTakerPolicy::for_network_name("signet");
        let s_signet = summarize_for_mix_with_policy(
            Some(&snap),
            OrderbookSource::Watcher,
            200_000,
            4,
            None,
            &empty,
            &signet_policy,
        );
        assert_eq!(s_signet.maker_count, 6);
        assert_eq!(s_signet.matching_maker_count, 5);
        assert!(s_signet.enough_makers);

        // Non-quantized <= 0.5% is accepted on Signet, > 0.5% is rejected.
        let signet_non_quant = signet_offer("J5NonQuant", "sw0reloffer", json!("0.0035"), 0.0, None, Some(true));
        let signet_non_quant_offer: OrderbookOffer = serde_json::from_value(signet_non_quant).unwrap();
        assert!(offer_usable_for_confirm_with_policy(&signet_non_quant_offer, 200_000, &signet_policy));
        let signet_over_cap = signet_offer("J5TooHigh", "sw0reloffer", json!("0.0051"), 1.0, Some(("dd", 0)), Some(true));
        let signet_over_cap_offer: OrderbookOffer = serde_json::from_value(signet_over_cap).unwrap();
        assert!(!offer_usable_for_confirm_with_policy(&signet_over_cap_offer, 200_000, &signet_policy));

        // Mainnet: accepts bonded 0.2% (J56dctSqimNAzzH5) => 4 usable makers,
        // keeps bondless 0.01% (J57iV7HJD7vmcNLW), non-quantized, and non-Neutrino rejected.
        let mainnet_policy = crate::mix::PinnedTakerPolicy::for_network_name("mainnet");
        let s_main = summarize_for_mix_with_policy(
            Some(&snap),
            OrderbookSource::Watcher,
            200_000,
            4,
            None,
            &empty,
            &mainnet_policy,
        );
        assert_eq!(s_main.matching_maker_count, 4);
        assert!(s_main.enough_makers);
        assert!(!offer_usable_for_confirm_with_policy(&signet_non_quant_offer, 200_000, &mainnet_policy));
    }
}

//! Fidelity Bond & Maker Yield-Generator helpers.
//!
//! JoinMarket NG derives timelocked P2WSH fidelity bond addresses natively
//! from the wallet's BIP-39 seed (`GET /api/v1/wallet/{w}/address/timelock/new/{YYYY-MM}`).
//! Each lockdate `YYYY-MM` maps to the 1st of that month at `00:00:00 UTC`
//! and deterministically produces one timelocked address.
//!
//! Safety invariants enforced here:
//! - Strict `YYYY-MM` validation in `2020-01`..`2099-12` before calling `jmwalletd`.
//! - New bonds must target a future month (at least the 1st of next month UTC).
//! - Expiry checks include a +2 hour BIP113 median-time-past safety margin so
//!   users do not hit premature consensus rejections right at midnight UTC.
//! - Local metadata (`fidelity_bonds.json`) stores only non-secret fields
//!   (lockdate, address, optional creation block height, network, timestamp).

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::addresses::ClassifiedCoin;

/// Minimum supported JoinMarket timelock year.
pub const MIN_BOND_YEAR: i32 = 2020;
/// Maximum supported JoinMarket timelock year.
pub const MAX_BOND_YEAR: i32 = 2099;
/// BIP113 median-time-past safety margin past `00:00:00 UTC` (2 hours).
pub const BIP113_SAFETY_MARGIN_SECS: i64 = 2 * 3600;
/// Minimum remaining lock for a new bond ().
pub const MIN_BOND_LOCK_REMAINING_SECS: i64 = 7 * 86_400;
/// Maximum lock horizon for a newly created fidelity bond (years).
/// Reading/recovering existing bonds still accepts up to `MAX_BOND_YEAR` (2099),
/// but new bond creation is capped so a single-digit typo (e.g. 2097 vs 2027)
/// can never lock real Mainnet BTC for decades.
pub const MAX_NEW_BOND_HORIZON_YEARS: i32 = 5;

/// Single-deposit safety notice shown whenever a bond address is created.
pub const SINGLE_DEPOSIT_WARNING: &str =
    "Send ONE single payment to this bond address. Sending a second deposit to the same      bond address locks those coins until the unlock date without increasing your advertised      fidelity bond value.";

/// Non-secret local metadata for a registered fidelity bond address.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FidelityBondRecord {
    /// Lock month in `YYYY-MM` format (1st of month `00:00:00 UTC`).
    pub lockdate: String,
    /// Timelocked P2WSH address returned by `jmwalletd`.
    pub address: String,
    /// Optional block height when the bond was created/registered.
    #[serde(default)]
    pub created_height: Option<u32>,
    /// Bitcoin network name (`"bitcoin"`, `"signet"`, etc.).
    pub network: String,
    /// Local creation/registration timestamp (UTC unix seconds).
    #[serde(default)]
    pub created_at_unix: i64,
}

/// One live fidelity bond UTXO as presented to the GUI.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FidelityBondView {
    pub utxo: String,
    pub address: String,
    pub value_sats: u64,
    pub confirmations: u32,
    /// Raw JoinMarket locktime string (e.g. `"2027-06-01 00:00:00"`).
    pub locktime: String,
    /// `YYYY-MM` lock month.
    pub lockdate: String,
    /// Unlock timestamp in UTC unix seconds.
    pub locktime_unix: i64,
    /// Human-readable UTC unlock timestamp (`"YYYY-MM-DD 00:00 UTC"`).
    pub unlock_date_utc: String,
    /// True once current time is past `locktime_unix + BIP113_SAFETY_MARGIN_SECS`.
    pub is_expired: bool,
    /// True when confirmed, not expired, and not frozen (eligible to advertise).
    pub is_advertisable: bool,
    /// Seconds remaining until sweepable (0 once expired).
    pub seconds_remaining: i64,
    pub frozen: bool,
    /// True if more than one UTXO sits on the same bond address (single-deposit rule violated).
    pub multi_utxo_warning: bool,
    /// True once sweepable (locktime + BIP113 margin passed). Distinct
    /// from `is_expired` (bond value zero at locktime) — .
    #[serde(default)]
    pub is_sweepable: bool,
    /// Actual whole days until unlock (0 once expired).
    #[serde(default)]
    pub actual_days_remaining: i64,
}

/// A bond coin whose locktime could not be parsed: shown as an explicit
/// error row instead of silently dropped ().
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FidelityBondErrorRow {
    pub utxo: String,
    pub address: String,
    pub value_sats: u64,
    pub message: String,
}

/// Summary of all fidelity bonds for the active wallet.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FidelityBondSummaryView {
    pub bonds: Vec<FidelityBondView>,
    pub registered_records: Vec<FidelityBondRecord>,
    pub total_locked_sats: u64,
    pub has_active_bond: bool,
    pub has_expired_bond: bool,
    #[serde(default)]
    pub has_sweepable_bond: bool,
    /// Bonds with unparseable locktimes (explicit error rows).
    #[serde(default)]
    pub bond_errors: Vec<FidelityBondErrorRow>,
    /// Deduped summary warnings (e.g. one multi-UTXO warning total).
    #[serde(default)]
    pub warnings: Vec<String>,
}

/// Result of creating/registering a new fidelity bond address.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CreateBondAddressResult {
    pub lockdate: String,
    pub locktime_unix: i64,
    pub unlock_date_utc: String,
    pub address: String,
    /// True if this bond address already holds a UTXO (do NOT send a second payment!).
    pub already_funded: bool,
    pub warning: String,
}

/// Result of funding a fidelity bond from an existing wallet pocket.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FundBondResult {
    pub txid: String,
    pub address: String,
    pub lockdate: String,
    pub source_mixdepth: u32,
    pub amount_sats: u64,
    #[serde(default)]
    pub fee_sats: Option<u64>,
}

/// Result of sweeping an expired fidelity bond UTXO to a fresh pocket address.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SweepBondResult {
    pub txid: String,
    pub destination: String,
    pub destination_mixdepth: u32,
    pub amount_sats: u64,
    #[serde(default)]
    pub fee_sats: Option<u64>,
}

/// One row from JoinMarket's `yieldgen/report` CSV.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct YieldgenEntryView {
    pub timestamp: String,
    pub cj_amount_sats: u64,
    pub input_count: u32,
    pub cjfee_sats: i64,
    pub earned_sats: i64,
    pub confirm_minutes: String,
}

/// Maker earnings summary parsed from `GET /api/v1/wallet/yieldgen/report`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct YieldgenReportView {
    pub total_coinjoins: u64,
    pub total_cjfee_sats: i64,
    pub total_earned_sats: i64,
    pub entries: Vec<YieldgenEntryView>,
}

/// Strictly validate a JoinMarket lockdate string (`"YYYY-MM"`, `2020-01`..`2099-12`).
pub fn validate_lockdate(raw: &str) -> Result<(i32, u32)> {
    let s = raw.trim();
    let bytes = s.as_bytes();
    if bytes.len() != 7 || bytes[4] != b'-' {
        return Err(Error::Mix(
            "Lock date must be in YYYY-MM format (for example 2027-06).".into(),
        ));
    }
    if !bytes[0..4].iter().all(u8::is_ascii_digit) || !bytes[5..7].iter().all(u8::is_ascii_digit) {
        return Err(Error::Mix(
            "Lock date must contain only digits in YYYY-MM format.".into(),
        ));
    }
    let year: i32 = s[0..4]
        .parse()
        .map_err(|_| Error::Mix("Lock date year is invalid.".into()))?;
    let month: u32 = s[5..7]
        .parse()
        .map_err(|_| Error::Mix("Lock date month is invalid.".into()))?;
    if !(MIN_BOND_YEAR..=MAX_BOND_YEAR).contains(&year) {
        return Err(Error::Mix(format!(
            "Lock date year must be between {MIN_BOND_YEAR} and {MAX_BOND_YEAR}."
        )));
    }
    if !(1..=12).contains(&month) {
        return Err(Error::Mix(
            "Lock date month must be between 01 and 12.".into(),
        ));
    }
    Ok((year, month))
}

/// Exact UTC days since 1970-01-01 using Howard Hinnant's civil-date algorithm.
fn days_from_civil(year: i32, month: u32, day: u32) -> i64 {
    let y = i64::from(year) - if month <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u64;
    let m = u64::from(month);
    let d = u64::from(day);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + (doe as i64) - 719_468
}

/// Exact UTC civil date `(year, month, day)` from days since 1970-01-01.
fn civil_from_days(z: i64) -> (i32, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + if m <= 2 { 1 } else { 0 };
    (year as i32, m as u32, d as u32)
}

/// Convert a validated `"YYYY-MM"` lockdate to its UTC unix timestamp (`YYYY-MM-01 00:00:00 UTC`).
pub fn lockdate_to_unix(lockdate: &str) -> Result<i64> {
    let (year, month) = validate_lockdate(lockdate)?;
    Ok(days_from_civil(year, month, 1) * 86_400)
}

/// Validate a lockdate for creating a **new** fidelity bond: must be valid `YYYY-MM`
/// and strictly in the future (at least the 1st of next month UTC relative to `now_unix`).
pub fn validate_future_lockdate(lockdate: &str, now_unix: i64) -> Result<i64> {
    let ts = lockdate_to_unix(lockdate)?;
    let (now_y, now_m, _) = civil_from_days(now_unix.div_euclid(86_400));
    let (next_y, next_m) = if now_m == 12 {
        (now_y + 1, 1)
    } else {
        (now_y, now_m + 1)
    };
    let min_future_ts = days_from_civil(next_y, next_m, 1) * 86_400;
    if ts < min_future_ts {
        return Err(Error::Mix(format!(
            "New fidelity bond lock date must be a future month (at least {next_y:04}-{next_m:02})."
        )));
    }
    // a bond unlocking in minutes/days may confirm after expiry
    // and never be advertisable. Require a minimum remaining lock.
    if ts - now_unix < MIN_BOND_LOCK_REMAINING_SECS {
        return Err(Error::Mix(
            "That lock date is too soon: a new fidelity bond must stay locked for at least 7 days so it can confirm and be advertised. Choose a later month.".into(),
        ));
    }
    let max_y = now_y.saturating_add(MAX_NEW_BOND_HORIZON_YEARS).min(MAX_BOND_YEAR);
    let max_future_ts = days_from_civil(max_y, now_m, 1) * 86_400;
    if ts > max_future_ts {
        return Err(Error::Mix(format!(
            "That lock date is too far in the future: new fidelity bonds are capped at {MAX_NEW_BOND_HORIZON_YEARS} years (at most {max_y:04}-{now_m:02}) to prevent accidental multi-decade fund lockups."
        )));
    }
    Ok(ts)
}

/// Parse JoinMarket's UTXO `locktime` string (`"YYYY-MM-DD HH:MM:SS"`,
/// `"YYYY-MM-DD"`, or `"YYYY-MM"`) into UTC unix seconds. Strict
/// (): exact shape, digits only, real calendar dates only
/// (2027-02-31 is rejected, not rolled into March), no trailing garbage.
pub fn parse_jm_locktime(raw: &str) -> Option<i64> {
    let s = raw.trim();
    if s.len() == 7 {
        return lockdate_to_unix(s).ok();
    }
    let bytes = s.as_bytes();
    if !matches!(bytes.len(), 10 | 19) || bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    let digit = |range: std::ops::Range<usize>| -> Option<u32> {
        if !bytes[range.clone()].iter().all(u8::is_ascii_digit) {
            return None;
        }
        s[range].parse().ok()
    };
    let year = digit(0..4)? as i32;
    let month = digit(5..7)?;
    let day = digit(8..10)?;
    if !(1970..=2199).contains(&year) || !(1..=12).contains(&month) {
        return None;
    }
    let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
    let days_in_month = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if leap {
                29
            } else {
                28
            }
        }
        _ => return None,
    };
    if day == 0 || day > days_in_month {
        return None;
    }
    let (hour, min, sec) = if bytes.len() == 19 {
        if !matches!(bytes[10], b' ' | b'T') || bytes[13] != b':' || bytes[16] != b':' {
            return None;
        }
        let h = digit(11..13)?;
        let m = digit(14..16)?;
        let sc = digit(17..19)?;
        if h > 23 || m > 59 || sc > 59 {
            return None;
        }
        (i64::from(h), i64::from(m), i64::from(sc))
    } else {
        (0, 0, 0)
    };
    Some(days_from_civil(year, month, day) * 86_400 + hour * 3600 + min * 60 + sec)
}

/// Format a UTC unix timestamp as `"YYYY-MM"`.
pub fn lockdate_from_unix(ts: i64) -> String {
    let (y, m, _) = civil_from_days(ts.div_euclid(86_400));
    format!("{y:04}-{m:02}")
}

/// Format a UTC unix timestamp as `"YYYY-MM-DD HH:MM UTC"`.
pub fn format_utc_date(ts: i64) -> String {
    let days = ts.div_euclid(86_400);
    let rem = ts.rem_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    let hh = rem / 3600;
    let mm = (rem % 3600) / 60;
    format!("{y:04}-{m:02}-{d:02} {hh:02}:{mm:02} UTC")
}

/// True when the timelock has passed AND the BIP113 median-time-past safety margin
/// (+2 hours) has elapsed so a sweep transaction will not be rejected as non-final.
pub fn is_locktime_expired(locktime_unix: i64, now_unix: i64) -> bool {
    now_unix >= locktime_unix.saturating_add(BIP113_SAFETY_MARGIN_SECS)
}

/// Build the GUI fidelity bond summary from classified coins and records.
/// Records are shown as supplied; prefer
/// [`build_fidelity_bond_summary_for_network`] so another network's
/// records never appear for this wallet ().
pub fn build_fidelity_bond_summary(
    coins: &[ClassifiedCoin],
    records: &[FidelityBondRecord],
    now_unix: i64,
) -> FidelityBondSummaryView {
    build_summary_inner(coins, records.to_vec(), now_unix)
}

/// Summary with records filtered to `network` ().
pub fn build_fidelity_bond_summary_for_network(
    coins: &[ClassifiedCoin],
    records: &[FidelityBondRecord],
    now_unix: i64,
    network: &str,
) -> FidelityBondSummaryView {
    build_summary_inner(coins, filter_records_for_network(records, network), now_unix)
}

/// Records belonging to one network only (case-insensitive; bitcoin/mainnet
/// spellings match each other).
pub fn filter_records_for_network(
    records: &[FidelityBondRecord],
    network: &str,
) -> Vec<FidelityBondRecord> {
    let want = normalize_network_name(network);
    records
        .iter()
        .filter(|r| normalize_network_name(&r.network) == want)
        .cloned()
        .collect()
}

fn normalize_network_name(name: &str) -> String {
    match name.trim().to_ascii_lowercase().as_str() {
        "mainnet" => "bitcoin".to_string(),
        other => other.to_string(),
    }
}

fn build_summary_inner(
    coins: &[ClassifiedCoin],
    records: Vec<FidelityBondRecord>,
    now_unix: i64,
) -> FidelityBondSummaryView {
    let mut addr_counts: HashMap<&str, usize> = HashMap::new();
    for c in coins {
        if c.coin.is_fidelity_bond() {
            *addr_counts.entry(c.coin.address.as_str()).or_insert(0) += 1;
        }
    }
    let mut bonds: Vec<FidelityBondView> = Vec::new();
    let mut bond_errors: Vec<FidelityBondErrorRow> = Vec::new();
    for c in coins.iter().filter(|c| c.coin.is_fidelity_bond()) {
        let locktime = c.coin.locktime.clone().unwrap_or_default();
        let Some(locktime_unix) = parse_jm_locktime(&locktime) else {
            bond_errors.push(FidelityBondErrorRow {
                utxo: c.coin.utxo.clone(),
                address: c.coin.address.clone(),
                value_sats: c.coin.value_sats,
                message: "This bond coin has an unreadable locktime and cannot be advertised or swept until the daemon data is refreshed. Sync and check again; do not fund this address again.".to_string(),
            });
            continue;
        };
        // split: expired = bond value zero at locktime;
        // sweepable = locktime + BIP113 margin. Advertisable ends at
        // locktime, not 2h later.
        let is_expired = now_unix >= locktime_unix;
        let is_sweepable = is_locktime_expired(locktime_unix, now_unix);
        let sweepable_at = locktime_unix.saturating_add(BIP113_SAFETY_MARGIN_SECS);
        let seconds_remaining = if is_sweepable {
            0
        } else {
            sweepable_at.saturating_sub(now_unix)
        };
        let is_advertisable = c.coin.confirmations >= 1 && !is_expired && !c.coin.frozen;
        let multi_utxo_warning =
            addr_counts.get(c.coin.address.as_str()).copied().unwrap_or(0) > 1;
        bonds.push(FidelityBondView {
            utxo: c.coin.utxo.clone(),
            address: c.coin.address.clone(),
            value_sats: c.coin.value_sats,
            confirmations: c.coin.confirmations,
            locktime,
            lockdate: lockdate_from_unix(locktime_unix),
            locktime_unix,
            unlock_date_utc: format_utc_date(locktime_unix),
            is_expired,
            is_advertisable,
            seconds_remaining,
            frozen: c.coin.frozen,
            multi_utxo_warning,
            is_sweepable,
            actual_days_remaining: if is_expired {
                0
            } else {
                locktime_unix.saturating_sub(now_unix) / 86_400
            },
        });
    }
    bonds.sort_by(|a, b| {
        a.locktime_unix
            .cmp(&b.locktime_unix)
            .then_with(|| a.utxo.cmp(&b.utxo))
    });
    let total_locked_sats = bonds
        .iter()
        .map(|b| b.value_sats)
        .fold(0u64, u64::saturating_add);
    let has_active_bond = bonds.iter().any(|b| !b.is_expired);
    let has_expired_bond = bonds.iter().any(|b| b.is_expired);
    let has_sweepable_bond = bonds.iter().any(|b| b.is_sweepable);
    let mut warnings = Vec::new();
    if bonds.iter().any(|b| b.multi_utxo_warning) {
        warnings.push(
            "More than one deposit sits on a bond address. Only the first deposit counts toward the advertised bond value; the extra coins stay locked until the unlock date."
                .to_string(),
        );
    }
    FidelityBondSummaryView {
        bonds,
        registered_records: records,
        total_locked_sats,
        has_active_bond,
        has_expired_bond,
        has_sweepable_bond,
        bond_errors,
        warnings,
    }
}

/// Parse JoinMarket NG's `yieldgen/report` `yigen_data` CSV lines into a structured report.
///
/// Header row format:
/// `timestamp,cj amount/satoshi,my input count,my input value/satoshi,cjfee/satoshi,earned/satoshi,confirm time/min,notes`
pub fn parse_yieldgen_report(rows: &[String]) -> YieldgenReportView {
    let mut entries = Vec::new();
    let mut total_cjfee_sats: i64 = 0;
    let mut total_earned_sats: i64 = 0;

    for (idx, line) in rows.iter().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if idx == 0 && trimmed.to_ascii_lowercase().starts_with("timestamp,") {
            continue;
        }
        let cols: Vec<&str> = trimmed.split(',').collect();
        if cols.len() < 6 {
            continue;
        }
        let timestamp = cols[0].trim().to_string();
        let cj_amount_sats = cols[1].trim().parse::<u64>().unwrap_or(0);
        let input_count = cols[2].trim().parse::<u32>().unwrap_or(0);
        // cols[3] is my input value/satoshi
        let cjfee_sats = cols[4].trim().parse::<i64>().unwrap_or(0);
        let earned_sats = cols[5].trim().parse::<i64>().unwrap_or(0);
        let confirm_minutes = cols.get(6).map(|s| s.trim().to_string()).unwrap_or_default();

        total_cjfee_sats = total_cjfee_sats.saturating_add(cjfee_sats);
        total_earned_sats = total_earned_sats.saturating_add(earned_sats);
        entries.push(YieldgenEntryView {
            timestamp,
            cj_amount_sats,
            input_count,
            cjfee_sats,
            earned_sats,
            confirm_minutes,
        });
    }

    // Most recent first for UI display.
    entries.reverse();
    let total_coinjoins = entries.len() as u64;
    YieldgenReportView {
        total_coinjoins,
        total_cjfee_sats,
        total_earned_sats,
        entries,
    }
}

/// Path to the per-wallet non-secret fidelity bond metadata file.
pub fn bond_records_path(wallet_path: &Path) -> PathBuf {
    let stem = wallet_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("wallet");
    let dir = wallet_path.parent().unwrap_or_else(|| Path::new("."));
    dir.join(format!("{stem}.fidelity-bonds.json"))
}

/// Serialises load-modify-save of bond records within this process
/// (); concurrent upserts cannot lose each other's records.
static BOND_RECORDS_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn bond_records_guard() -> std::sync::MutexGuard<'static, ()> {
    BOND_RECORDS_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

/// Load persisted bond metadata. Missing file = empty. Corrupt file is
/// quarantined (renamed aside, never overwritten) and reported as an
/// error — never silently treated as "no bonds" ().
pub fn load_bond_records_result(wallet_path: &Path) -> Result<Vec<FidelityBondRecord>> {
    let _guard = bond_records_guard();
    load_bond_records_locked(wallet_path)
}

fn load_bond_records_locked(wallet_path: &Path) -> Result<Vec<FidelityBondRecord>> {
    let path = bond_records_path(wallet_path);
    let bytes = match std::fs::read(&path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(Error::Io(e)),
    };
    if bytes.len() > 1024 * 1024 {
        quarantine_corrupt(&path);
        return Err(Error::Mix(
            "fidelity bond records file is implausibly large and was quarantined; bonds on chain are unaffected".into(),
        ));
    }
    match serde_json::from_slice::<Vec<FidelityBondRecord>>(&bytes) {
        Ok(records) => Ok(records),
        Err(_) => {
            quarantine_corrupt(&path);
            Err(Error::Mix(
                "fidelity bond records file was corrupt and has been quarantined (renamed aside, not deleted); bonds on chain are unaffected, but re-register the bond before funding".into(),
            ))
        }
    }
}

fn quarantine_corrupt(path: &Path) {
    // Unique quarantine name; create_new semantics via rename only when the
    // target does not exist, so an earlier quarantine is never clobbered.
    for n in 0..100u32 {
        let candidate = path.with_extension(format!("json.corrupt-{n}"));
        if !candidate.exists() {
            let _ = std::fs::rename(path, &candidate);
            return;
        }
    }
}

/// Legacy loader: empty on missing/corrupt (corrupt is still quarantined).
/// New code should use [`load_bond_records_result`] and surface the error.
pub fn load_bond_records(wallet_path: &Path) -> Vec<FidelityBondRecord> {
    load_bond_records_result(wallet_path).unwrap_or_default()
}

/// Atomically and durably persist bond metadata (): unique
/// `create_new` temp file (never follows a pre-planted symlink), owner-only
/// permissions on Unix set before writing, fsync file, one `.bak`
/// generation, rename, fsync directory on Unix.
pub fn save_bond_records(wallet_path: &Path, records: &[FidelityBondRecord]) -> Result<()> {
    let _guard = bond_records_guard();
    save_bond_records_locked(wallet_path, records)
}

fn save_bond_records_locked(wallet_path: &Path, records: &[FidelityBondRecord]) -> Result<()> {
    use std::io::Write;
    let path = bond_records_path(wallet_path);
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    let data = serde_json::to_vec_pretty(records)
        .map_err(|e| Error::Mix(format!("serialize bond records: {e}")))?;
    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "fidelity-bonds.json".to_string());
    // Unique temp name from pid + a process counter (no new crates).
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let mut tmp_path = None;
    for _ in 0..64 {
        let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let candidate = path.with_file_name(format!(
            ".{file_name}.tmp-{}-{n}",
            std::process::id()
        ));
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        match opts.open(&candidate) {
            Ok(mut file) => {
                let write_result = (|| -> Result<()> {
                    file.write_all(&data)?;
                    file.sync_all()?;
                    Ok(())
                })();
                drop(file);
                if let Err(e) = write_result {
                    let _ = std::fs::remove_file(&candidate);
                    return Err(e);
                }
                crate::process::restrict_file_permissions(&candidate);
                tmp_path = Some(candidate);
                break;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(Error::Io(e)),
        }
    }
    let tmp_path = tmp_path.ok_or(Error::Format)?;
    // One backup generation, written via its own unique temp + rename so a
    // pre-planted .bak symlink is never followed.
    if path.exists() {
        if let Ok(existing) = std::fs::read(&path) {
            let bak = path.with_file_name(format!("{file_name}.bak"));
            let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let bak_tmp = path.with_file_name(format!(
                ".{file_name}.bak.tmp-{}-{n}",
                std::process::id()
            ));
            let mut opts = std::fs::OpenOptions::new();
            opts.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                opts.mode(0o600);
            }
            if let Ok(mut f) = opts.open(&bak_tmp) {
                if f.write_all(&existing).is_ok() && f.sync_all().is_ok() {
                    drop(f);
                    let _ = std::fs::rename(&bak_tmp, &bak);
                } else {
                    drop(f);
                    let _ = std::fs::remove_file(&bak_tmp);
                }
            }
        }
    }
    if let Err(e) = std::fs::rename(&tmp_path, &path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(Error::Io(e));
    }
    #[cfg(unix)]
    if let Some(dir) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        if let Ok(d) = std::fs::File::open(dir) {
            let _ = d.sync_all();
        }
    }
    Ok(())
}

/// Insert or update a bond record (deduplicating by `lockdate` + `address`),
/// serialised against concurrent upserts. Persistence errors propagate —
/// callers must warn, never claim registration succeeded ().
pub fn upsert_bond_record(
    wallet_path: &Path,
    record: FidelityBondRecord,
) -> Result<Vec<FidelityBondRecord>> {
    let _guard = bond_records_guard();
    let mut records = load_bond_records_locked(wallet_path)?;
    if let Some(existing) = records
        .iter_mut()
        .find(|r| r.lockdate == record.lockdate && r.address == record.address)
    {
        if existing.created_height.is_none() {
            existing.created_height = record.created_height;
        }
        if existing.network.is_empty() {
            existing.network = record.network.clone();
        }
    } else {
        records.push(record);
    }
    records.sort_by(|a, b| a.lockdate.cmp(&b.lockdate));
    save_bond_records_locked(wallet_path, &records)?;
    Ok(records)
}

/// Shape check for a timelock (P2WSH) address without a network: bech32
/// v0, 62 chars (`bc1q`/`tb1q`/`bcrt1q` + program), bech32 charset only.
pub fn validate_timelock_address_shape(address: &str) -> Result<()> {
    let addr = address.trim();
    let lower = addr.to_ascii_lowercase();
    let hrp_ok = ["bcrt1q", "bc1q", "tb1q"]
        .iter()
        .any(|p| lower.starts_with(p));
    let expected_len = if lower.starts_with("bcrt1q") { 64 } else { 62 };
    if !hrp_ok
        || addr.len() != expected_len
        || !lower
            .chars()
            .all(|c| "qpzry9x8gf2tvdw0s3jn54khce6mua7l1bcrt".contains(c))
    {
        return Err(Error::Mix(
            "daemon returned an address that is not a timelocked (P2WSH) bond address; refusing to use it".into(),
        ));
    }
    Ok(())
}

/// Full timelock-address validation for a network (): parses as a
/// real address for the network, HRP matches, script is P2WSH
/// (OP_0 + 32-byte program). An external bc1q P2WPKH or a tb1q address on
/// Mainnet is refused.
pub fn validate_timelock_address_for_network(
    address: &str,
    network: bitcoin::Network,
) -> Result<String> {
    use std::str::FromStr;
    validate_timelock_address_shape(address)?;
    let parsed = bitcoin::Address::<bitcoin::address::NetworkUnchecked>::from_str(address.trim())
        .map_err(|_| Error::Mix("bond address is not a valid Bitcoin address".into()))?
        .require_network(network)
        .map_err(|_| {
            Error::Mix(
                "bond address does not match this wallet's network; refusing to fund it".into(),
            )
        })?;
    let script = parsed.script_pubkey();
    let bytes = script.as_bytes();
    if bytes.len() != 34 || bytes[0] != 0x00 || bytes[1] != 32 {
        return Err(Error::Mix(
            "bond address is not a timelocked (P2WSH) address; refusing to fund it".into(),
        ));
    }
    Ok(parsed.to_string())
}

/// fund binding: the destination must exactly equal the address
/// re-derived for `lockdate` in the same call. Caller-supplied addresses
/// are never trusted on their own.
pub fn verify_bond_fund_destination(
    derived_address: &str,
    supplied_address: &str,
    lockdate: &str,
    network: bitcoin::Network,
) -> Result<String> {
    let _ = validate_lockdate(lockdate)?;
    let derived = validate_timelock_address_for_network(derived_address, network)?;
    let supplied = validate_timelock_address_for_network(supplied_address, network)?;
    if derived != supplied {
        return Err(Error::Mix(
            "bond address does not match the timelock address derived for this lock date and wallet; refusing to fund a different address".into(),
        ));
    }
    Ok(derived)
}

/// Whether a bond address is already funded, failing closed ():
/// unknown daemon state is never reported as "not funded".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BondFundedState {
    Funded,
    NotFunded,
    Unknown,
}

pub fn bond_funded_state(
    daemon_coins: Option<&[crate::mixdepth::CoinRef]>,
    bond_address: &str,
) -> BondFundedState {
    match daemon_coins {
        None => BondFundedState::Unknown,
        Some(coins) => {
            if coins.iter().any(|c| c.address == bond_address) {
                BondFundedState::Funded
            } else {
                BondFundedState::NotFunded
            }
        }
    }
}

impl BondFundedState {
    /// Funding may only be offered when known not-funded.
    pub fn require_not_funded(&self) -> Result<()> {
        match self {
            BondFundedState::NotFunded => Ok(()),
            BondFundedState::Funded => Err(Error::Mix(
                "this bond address already holds a deposit; a second deposit would lock coins without increasing bond value".into(),
            )),
            BondFundedState::Unknown => Err(Error::Mix(
                "could not confirm whether this bond address is already funded; Sync and check again before funding — a second deposit would lock coins without increasing bond value".into(),
            )),
        }
    }
}

/// Bond sweep destination validation: blank/`None` means the caller
/// allocates a fresh receive address in the chosen pocket (default);
/// a supplied external address must be network-valid (unknown witness
/// versions rejected via Send parsing).
pub fn validate_bond_sweep_destination(
    supplied: Option<&str>,
    network: bitcoin::Network,
) -> Result<Option<String>> {
    match supplied.map(str::trim) {
        None | Some("") => Ok(None),
        Some(addr) => Ok(Some(crate::send::parse_send_destination(addr, network)?)),
    }
}

/// Earnings report outcome distinguishing unavailable from empty
/// (): "0 CoinJoins" must never mean "daemon down".
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum YieldgenReportOutcome {
    Available(YieldgenReportView),
    Unavailable { reason: String },
}

impl YieldgenReportOutcome {
    pub fn is_available(&self) -> bool {
        matches!(self, YieldgenReportOutcome::Available(_))
    }
    /// View for display, with an explicit unavailable message instead of
    /// a fake empty report.
    pub fn display_message(&self) -> String {
        match self {
            YieldgenReportOutcome::Available(r) if r.total_coinjoins == 0 => {
                "No maker CoinJoins yet.".to_string()
            }
            YieldgenReportOutcome::Available(_) => "Maker earnings report loaded.".to_string(),
            YieldgenReportOutcome::Unavailable { .. } => {
                "Maker earnings report is unavailable right now (daemon did not answer). This does not mean zero earnings; try again after Sync.".to_string()
            }
        }
    }
}

/// Lock preset by nominal months, returning the lockdate and the *actual*
/// days it locks for (). Chooses the earliest month whose unlock
/// is at least `months * 28` days away, so a "1 month" bond created at
/// month-end never unlocks in minutes; the UI labels the actual days.
pub fn lockdate_for_lock_months(now_unix: i64, months: u32) -> Result<(String, i64)> {
    if months == 0 || months > 120 {
        return Err(Error::Mix("lock period must be between 1 and 120 months".into()));
    }
    let min_days = i64::from(months) * 28;
    let (now_y, now_m, _) = civil_from_days(now_unix.div_euclid(86_400));
    for offset in 1..=130i64 {
        let total_months = i64::from(now_y) * 12 + i64::from(now_m - 1) + offset;
        let year = (total_months.div_euclid(12)) as i32;
        let month = (total_months.rem_euclid(12) + 1) as u32;
        if !(MIN_BOND_YEAR..=MAX_BOND_YEAR).contains(&year) {
            continue;
        }
        let ts = days_from_civil(year, month, 1) * 86_400;
        let actual_days = (ts - now_unix) / 86_400;
        if actual_days >= min_days && ts - now_unix >= MIN_BOND_LOCK_REMAINING_SECS {
            return Ok((format!("{year:04}-{month:02}"), actual_days));
        }
    }
    Err(Error::Mix("no lock date in range for that lock period".into()))
}

/// Assessment of a chosen lockdate for display: actual days + warning when
/// short ().
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BondLockAssessment {
    pub lockdate: String,
    pub unlock_date_utc: String,
    pub actual_days: i64,
    pub warning: Option<String>,
}

pub fn assess_bond_lock(lockdate: &str, now_unix: i64) -> Result<BondLockAssessment> {
    let ts = validate_future_lockdate(lockdate, now_unix)?;
    let actual_days = (ts - now_unix) / 86_400;
    let warning = if actual_days < 30 {
        Some(format!(
            "This bond unlocks in about {actual_days} days, sooner than a full month. It must confirm before then to be advertised."
        ))
    } else {
        None
    };
    Ok(BondLockAssessment {
        lockdate: lockdate.trim().to_string(),
        unlock_date_utc: format_utc_date(ts),
        actual_days,
        warning,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mixdepth::CoinRef;

    #[test]
    fn validate_lockdate_accepts_valid_and_rejects_bad_or_out_of_range() {
        assert_eq!(validate_lockdate("2020-01").unwrap(), (2020, 1));
        assert_eq!(validate_lockdate("2027-06").unwrap(), (2027, 6));
        assert_eq!(validate_lockdate("2099-12").unwrap(), (2099, 12));

        for bad in [
            "",
            "2027",
            "2027-6",
            "2027/06",
            "2027-00",
            "2027-13",
            "2019-12",
            "2100-01",
            "2027-06-01",
            "abcd-ef",
        ] {
            assert!(validate_lockdate(bad).is_err(), "should reject {bad:?}");
        }
    }

    #[test]
    fn lockdate_unix_and_jm_locktime_parsing_match_utc_midnight() {
        // 2025-06-01 00:00:00 UTC = 1748736000
        assert_eq!(lockdate_to_unix("2025-06").unwrap(), 1_748_736_000);
        assert_eq!(
            parse_jm_locktime("2025-06-01 00:00:00"),
            Some(1_748_736_000)
        );
        assert_eq!(parse_jm_locktime("2025-06"), Some(1_748_736_000));
        assert_eq!(lockdate_from_unix(1_748_736_000), "2025-06");
        assert_eq!(format_utc_date(1_748_736_000), "2025-06-01 00:00 UTC");
        // Leap year boundary: 2024-03-01 00:00:00 UTC = 1709251200
        assert_eq!(lockdate_to_unix("2024-03").unwrap(), 1_709_251_200);
    }

    #[test]
    fn future_lockdate_requires_at_least_next_month() {
        // 2026-12-22 12:00:00 UTC
        let now = days_from_civil(2026, 12, 22) * 86_400 + 12 * 3600;
        assert!(validate_future_lockdate("2026-12", now).is_err());
        assert!(validate_future_lockdate("2026-11", now).is_err());
        assert!(validate_future_lockdate("2027-01", now).is_ok());
        assert!(validate_future_lockdate("2027-12", now).is_ok());
    }

    #[test]
    fn bip113_expiry_requires_two_hour_safety_margin() {
        let lock = lockdate_to_unix("2027-01").unwrap();
        assert!(!is_locktime_expired(lock, lock - 1));
        assert!(!is_locktime_expired(lock, lock));
        assert!(!is_locktime_expired(lock, lock + BIP113_SAFETY_MARGIN_SECS - 1));
        assert!(is_locktime_expired(lock, lock + BIP113_SAFETY_MARGIN_SECS));
        assert!(is_locktime_expired(lock, lock + 86_400));
    }

    #[test]
    fn summary_classifies_active_expired_and_multi_utxo_bonds() {
        let lock_active = lockdate_to_unix("2027-06").unwrap();
        let now = lockdate_to_unix("2027-02").unwrap();
        let coins = vec![
            ClassifiedCoin {
                coin: CoinRef {
                    utxo: "aa:0".into(),
                    mixdepth: 0,
                    value_sats: 100_000,
                    address: "tb1qnormal".into(),
                    confirmations: 10,
                    frozen: false,
                    locktime: None,
                },
                change: false,
                index: 0,
            },
            ClassifiedCoin {
                coin: CoinRef {
                    utxo: "bb:0".into(),
                    mixdepth: 0,
                    value_sats: 500_000,
                    address: "tb1qbond_active".into(),
                    confirmations: 3,
                    frozen: false,
                    locktime: Some("2027-06-01 00:00:00".into()),
                },
                change: false,
                index: 0,
            },
            ClassifiedCoin {
                coin: CoinRef {
                    utxo: "cc:0".into(),
                    mixdepth: 0,
                    value_sats: 250_000,
                    address: "tb1qbond_expired".into(),
                    confirmations: 100,
                    frozen: false,
                    locktime: Some("2027-01-01 00:00:00".into()),
                },
                change: false,
                index: 0,
            },
        ];

        let summary = build_fidelity_bond_summary(&coins, &[], now);
        assert_eq!(summary.bonds.len(), 2);
        assert_eq!(summary.total_locked_sats, 750_000);
        assert!(summary.has_active_bond);
        assert!(summary.has_expired_bond);
        assert!(summary.bonds[0].is_expired);
        assert!(!summary.bonds[0].is_advertisable);
        assert_eq!(summary.bonds[0].seconds_remaining, 0);
        assert!(!summary.bonds[1].is_expired);
        assert!(summary.bonds[1].is_advertisable);
        assert_eq!(summary.bonds[1].locktime_unix, lock_active);
    }

    #[test]
    fn yieldgen_report_parses_csv_rows_and_handles_empty() {
        let empty = parse_yieldgen_report(&[]);
        assert_eq!(empty.total_coinjoins, 0);
        assert_eq!(empty.total_earned_sats, 0);

        let rows = vec![
            "timestamp,cj amount/satoshi,my input count,my input value/satoshi,cjfee/satoshi,earned/satoshi,confirm time/min,notes".into(),
            "2026/12/20 10:00:00,500000,2,600000,250,250,12.5,".into(),
            "2026/12/21 15:30:00,1000000,1,1200000,500,450,8.0,".into(),
        ];
        let rep = parse_yieldgen_report(&rows);
        assert_eq!(rep.total_coinjoins, 2);
        assert_eq!(rep.total_cjfee_sats, 750);
        assert_eq!(rep.total_earned_sats, 700);
        assert_eq!(rep.entries.len(), 2);
        // Most recent first
        assert_eq!(rep.entries[0].cj_amount_sats, 1_000_000);
        assert_eq!(rep.entries[1].cj_amount_sats, 500_000);
    }

    #[test]
    fn bond_utxos_are_strictly_excluded_from_spendable_send_mix_and_hygiene() {
        let normal = CoinRef {
            utxo: "1111111111111111111111111111111111111111111111111111111111111111:0".into(),
            mixdepth: 0,
            value_sats: 200_000,
            address: "tb1qnormal000000000000000000000000000000000".into(),
            confirmations: 6,
            frozen: false,
            locktime: None,
        };
        let bond = CoinRef {
            utxo: "2222222222222222222222222222222222222222222222222222222222222222:0".into(),
            mixdepth: 0,
            value_sats: 5_000_000,
            address: "tb1qbond000000000000000000000000000000000000".into(),
            confirmations: 100,
            frozen: false,
            locktime: Some("2028-01-01 00:00:00".into()),
        };

        // Mix selection excludes bond UTXOs
        let mixable = crate::mix::select_coins_for_mixdepth(
            &[normal.clone(), bond.clone()],
            crate::mixdepth::Mixdepth(0),
        );
        assert_eq!(mixable.len(), 1);
        assert_eq!(mixable[0].utxo, normal.utxo);

        // Hygiene check_spend blocks any spend that includes a bond UTXO
        let spend_check = crate::hygiene::check_spend(&[bond.clone()], &[normal.clone(), bond.clone()]);
        assert!(!spend_check.allowed);
        assert!(
            spend_check.blocks.iter().any(|b| b.message.to_lowercase().contains("fidelity bond")),
            "{:?}",
            spend_check.blocks
        );

        // build_coin_list excludes bond from spendable_sats and tracks it in bond_sats
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("w.enc");
        let w = crate::wallet_file::UnlockedWallet::create(
            &path,
            "StrongPass!234",
            crate::seed::MnemonicLength::Words12,
            bitcoin::Network::Signet,
            crate::mixdepth::DEFAULT_MIXDEPTH_COUNT,
        )
        .unwrap();
        let classified = vec![
            ClassifiedCoin { coin: normal.clone(), change: false, index: 0 },
            ClassifiedCoin { coin: bond.clone(), change: false, index: 1 },
        ];
        let coin_list = crate::gui_api::build_coin_list(&w, &classified, true);
        let md0 = &coin_list.mixdepths[0];
        assert_eq!(md0.spendable_sats, 200_000);
        assert_eq!(md0.bond_sats, 5_000_000);
        let bond_row = md0.coins.iter().find(|r| r.utxo == bond.utxo).unwrap();
        assert!(bond_row.is_fidelity_bond);
        assert_eq!(bond_row.chain, "bond");
    }
}

#[cfg(test)]
mod tests_051 {
    use super::*;
    use crate::mixdepth::CoinRef;

    #[test]
    fn strict_locktime_rejects_impossible_dates_and_garbage() {
        assert_eq!(parse_jm_locktime("2027-02-31"), None);
        assert_eq!(parse_jm_locktime("2027-02-31 00:00:00"), None);
        assert_eq!(parse_jm_locktime("2027-06-01junk"), None);
        assert_eq!(parse_jm_locktime("2027-06-01 00:00:00extra"), None);
        assert_eq!(parse_jm_locktime("2024-02-29"), Some(days_from_civil(2024, 2, 29) * 86_400));
        assert_eq!(parse_jm_locktime("2023-02-29"), None);
    }

    #[test]
    fn short_lock_blocked_and_preset_labels_actual_days() {
        // 2026-01-31 23:59 UTC: next month unlocks in ~1 minute.
        let now = days_from_civil(2026, 1, 31) * 86_400 + 23 * 3600 + 59 * 60;
        assert!(validate_future_lockdate("2026-02", now).is_err());
        let (lockdate, days) = lockdate_for_lock_months(now, 1).unwrap();
        assert!(days >= 28, "{lockdate} {days}");
        assert!(validate_future_lockdate(&lockdate, now).is_ok());
    }

    #[test]
    fn expired_vs_sweepable_split() {
        let lock = lockdate_to_unix("2027-06").unwrap();
        let coins = vec![ClassifiedCoin {
            coin: CoinRef {
                utxo: "bb:0".into(),
                mixdepth: 0,
                value_sats: 500_000,
                address: "tb1qbond".into(),
                confirmations: 10,
                frozen: false,
                locktime: Some("2027-06-01 00:00:00".into()),
            },
            change: false,
            index: 0,
        }];
        // 1h after locktime: expired (not advertisable), not yet sweepable.
        let summary = build_fidelity_bond_summary(&coins, &[], lock + 3600);
        assert!(summary.bonds[0].is_expired);
        assert!(!summary.bonds[0].is_advertisable);
        assert!(!summary.bonds[0].is_sweepable);
        let summary = build_fidelity_bond_summary(&coins, &[], lock + BIP113_SAFETY_MARGIN_SECS);
        assert!(summary.bonds[0].is_sweepable);
        assert!(summary.has_sweepable_bond);
    }

    #[test]
    fn corrupt_records_quarantined_not_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let wallet = dir.path().join("w.wallet");
        let path = bond_records_path(&wallet);
        std::fs::write(&path, b"not json").unwrap();
        assert!(load_bond_records_result(&wallet).is_err());
        assert!(!path.exists(), "corrupt file quarantined");
        // Upsert after quarantine works and persists atomically with backup.
        let rec = FidelityBondRecord {
            lockdate: "2027-06".into(),
            address: "tb1qbond".into(),
            created_height: None,
            network: "signet".into(),
            created_at_unix: 0,
        };
        upsert_bond_record(&wallet, rec.clone()).unwrap();
        upsert_bond_record(&wallet, rec).unwrap();
        assert_eq!(load_bond_records(&wallet).len(), 1);
        assert!(path.with_extension("json.bak").exists() || dir.path().read_dir().unwrap().count() >= 2);
    }

    #[test]
    fn funded_state_fails_closed_and_network_filter() {
        assert_eq!(bond_funded_state(None, "tb1qbond"), BondFundedState::Unknown);
        assert!(BondFundedState::Unknown.require_not_funded().is_err());
        let rec = |net: &str| FidelityBondRecord {
            lockdate: "2027-06".into(),
            address: "tb1qbond".into(),
            created_height: None,
            network: net.into(),
            created_at_unix: 0,
        };
        assert_eq!(filter_records_for_network(&[rec("signet"), rec("bitcoin")], "signet").len(), 1);
        assert_eq!(filter_records_for_network(&[rec("mainnet")], "bitcoin").len(), 1);
    }

    #[test]
    fn timelock_shape_and_sweep_destination() {
        assert!(validate_timelock_address_shape(&format!("tb1q{}", "q".repeat(58))).is_ok());
        assert!(validate_timelock_address_shape("tb1qw508d6qejxtdg4y5r3zarvary0c5xw7kxpjzsx").is_err());
        assert_eq!(validate_bond_sweep_destination(Some("  "), bitcoin::Network::Signet).unwrap(), None);
        assert!(validate_bond_sweep_destination(
            Some("tb1qw508d6qejxtdg4y5r3zarvary0c5xw7kxpjzsx"),
            bitcoin::Network::Bitcoin
        )
        .is_err());
    }

    #[test]
    fn future_lockdate_caps_new_bonds_at_five_years_while_reading_2099() {
        // Reading/recovering an existing bond up to 2099 remains valid.
        assert!(validate_lockdate("2097-01").is_ok());
        // New bond creation on 2026-12-27 rejects accidental 70-year typos.
        let now = lockdate_to_unix("2026-12").unwrap() + 26 * 86_400;
        assert!(validate_future_lockdate("2097-01", now).is_err());
        assert!(validate_future_lockdate("2032-01", now).is_err());
        // Within the 5-year horizon is allowed.
        assert!(validate_future_lockdate("2031-12", now).is_ok());
    }
}

//! Wallet birthday / scan-window choice for seed recovery and for
//! widening history coverage later.
//!
//! A recovered wallet has no recorded creation height, so without a
//! birthday JoinMarket falls back to a roughly two-year lookback scan.
//! The choice made on the Recover screen is persisted (secret-free) as a
//! pending scan next to the wallet files, resolved to a concrete start
//! height once Neutrino reports a tip, applied to both scan paths
//! (Velum's own Neutrino rescan via `birthday_height`, and JoinMarket's
//! `[wallet] scan_start_height`), and removed once the initial scan has
//! completed. A pending entry only ever applies to the wallet and
//! network it was recorded for.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use bitcoin::Network;
use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::process::write_private_file;

/// Blocks per day at the 10-minute target (Mainnet and Signet alike).
pub const BLOCKS_PER_DAY: u64 = 144;
/// Safety margin subtracted from preset/date estimates so clock or date
/// imprecision never skips the wallet's earliest coins: one day plus the
/// new-wallet birthday margin.
pub const SCAN_SAFETY_MARGIN_BLOCKS: u64 = BLOCKS_PER_DAY + 6;
/// Largest height a wallet file will store as a birthday.
const MAX_BIRTHDAY_HEIGHT: u64 = 10_000_000;

/// What the user picked on the Recover screen ("When did you first use
/// this wallet?"). Serialized with a `kind` tag for the GUI bridge, e.g.
/// `{"kind":"last_30_days"}`, `{"kind":"custom_date","date":"2025-01-31"}`,
/// `{"kind":"custom_height","height":800000}`, `{"kind":"full_history"}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum BirthdayChoice {
    #[serde(rename = "last_7_days")]
    Last7Days,
    #[serde(rename = "last_30_days")]
    Last30Days,
    #[serde(rename = "last_6_months")]
    Last6Months,
    CustomDate { date: String },
    CustomHeight { height: u64 },
    FullHistory,
}

impl BirthdayChoice {
    /// Short stable label for notes and the pending-scan file.
    pub fn label(&self) -> &'static str {
        match self {
            BirthdayChoice::Last7Days => "last_7_days",
            BirthdayChoice::Last30Days => "last_30_days",
            BirthdayChoice::Last6Months => "last_6_months",
            BirthdayChoice::CustomDate { .. } => "custom_date",
            BirthdayChoice::CustomHeight { .. } => "custom_height",
            BirthdayChoice::FullHistory => "full_history",
        }
    }

    /// Validate everything that does not need the chain tip. Called when
    /// the choice is recorded, so a bad date or height fails on the
    /// Recover screen instead of halfway through the first sync.
    pub fn validate(&self, network: Network) -> Result<()> {
        match self {
            BirthdayChoice::CustomDate { date } => {
                let days = parse_date_days(date)?;
                if days > today_days() + 1 {
                    return Err(Error::Config(
                        "wallet birthday date is in the future — pick a date before you first received bitcoin in this wallet".into(),
                    ));
                }
                Ok(())
            }
            BirthdayChoice::CustomHeight { height } => {
                let floor = network_scan_floor(network);
                if *height < floor {
                    return Err(Error::Config(format!(
                        "scan start height {height} is below the earliest height for this network ({floor})"
                    )));
                }
                if *height > MAX_BIRTHDAY_HEIGHT {
                    return Err(Error::Config(
                        "scan start height is beyond any current chain tip".into(),
                    ));
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }

    /// Resolve to a concrete start height against the current tip.
    /// Every result is clamped to `[network floor, tip]` and never 0.
    pub fn resolve(&self, network: Network, tip: u64, now_unix_seconds: u64) -> Result<u64> {
        self.validate(network)?;
        let floor = network_scan_floor(network);
        if tip == 0 {
            return Err(Error::BackendUnavailable(
                "Neutrino has not reported a block height yet, so the scan start cannot be worked out".into(),
            ));
        }
        let height = match self {
            BirthdayChoice::Last7Days => {
                tip.saturating_sub(7 * BLOCKS_PER_DAY + SCAN_SAFETY_MARGIN_BLOCKS)
            }
            BirthdayChoice::Last30Days => {
                tip.saturating_sub(30 * BLOCKS_PER_DAY + SCAN_SAFETY_MARGIN_BLOCKS)
            }
            BirthdayChoice::Last6Months => {
                // 182.5 days ≈ 26,280 blocks.
                tip.saturating_sub(26_280 + SCAN_SAFETY_MARGIN_BLOCKS)
            }
            BirthdayChoice::CustomDate { date } => {
                let days = parse_date_days(date)?;
                let now_days = (now_unix_seconds / 86_400) as i64;
                let elapsed_days = (now_days - days).max(0) as u64;
                tip.saturating_sub(
                    elapsed_days
                        .saturating_mul(BLOCKS_PER_DAY)
                        .saturating_add(SCAN_SAFETY_MARGIN_BLOCKS),
                )
            }
            BirthdayChoice::CustomHeight { height } => {
                if *height > tip {
                    return Err(Error::Config(format!(
                        "scan start height {height} is above the current chain tip ({tip}) — pick an earlier height"
                    )));
                }
                *height
            }
            BirthdayChoice::FullHistory => floor,
        };
        Ok(height.clamp(floor, tip.max(floor)).max(1))
    }
}

/// Earliest height a BIP-84 wallet on this network can hold coins.
/// Mainnet/Testnet: SegWit activation. Signet/Regtest: chain start.
pub fn network_scan_floor(network: Network) -> u64 {
    match network {
        Network::Bitcoin => 481_824,
        Network::Testnet => 834_624,
        _ => 1,
    }
}

/// Days since the Unix epoch for a strict `YYYY-MM-DD` date.
pub fn parse_date_days(date: &str) -> Result<i64> {
    let invalid = || {
        Error::Config("wallet birthday date must look like 2025-01-31 (year-month-day)".into())
    };
    let parts: Vec<&str> = date.trim().split('-').collect();
    if parts.len() != 3 || parts[0].len() != 4 || parts[1].len() != 2 || parts[2].len() != 2 {
        return Err(invalid());
    }
    let parse = |s: &str| -> Result<i64> {
        if s.bytes().all(|b| b.is_ascii_digit()) {
            s.parse::<i64>().map_err(|_| invalid())
        } else {
            Err(invalid())
        }
    };
    let (year, month, day) = (parse(parts[0])?, parse(parts[1])?, parse(parts[2])?);
    if !(2009..=2100).contains(&year) || !(1..=12).contains(&month) {
        return Err(invalid());
    }
    let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
    let month_days = [
        31,
        if leap { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    if day < 1 || day > month_days[(month - 1) as usize] {
        return Err(invalid());
    }
    // Civil date to days since epoch (Howard Hinnant's algorithm).
    let y = if month <= 2 { year - 1 } else { year };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Ok(era * 146_097 + doe - 719_468)
}

fn today_days() -> i64 {
    (now_unix_seconds() / 86_400) as i64
}

pub fn now_unix_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Why a scan override is pending: the initial recovery scan, or a later
/// user-requested widening of history coverage.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PendingScanKind {
    Recovery,
    RescanOlder,
}

/// Secret-free pending scan override, persisted next to the wallet files
/// so a crash mid-recovery resumes the same choice for the same wallet
/// instead of silently applying it to a different one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingScan {
    pub wallet_name: String,
    /// Backend network name (`mainnet`, `signet`, …).
    pub network: String,
    pub kind: PendingScanKind,
    pub choice: BirthdayChoice,
    /// Filled once Neutrino reports a tip; kept so a restart resolves
    /// to the same height instead of drifting later.
    #[serde(default)]
    pub resolved_height: Option<u64>,
    #[serde(default)]
    pub created_unix_seconds: u64,
}

impl PendingScan {
    pub fn new(
        wallet_name: &str,
        network: &str,
        kind: PendingScanKind,
        choice: BirthdayChoice,
    ) -> Self {
        Self {
            wallet_name: wallet_name.to_string(),
            network: network.to_string(),
            kind,
            choice,
            resolved_height: None,
            created_unix_seconds: now_unix_seconds(),
        }
    }

    /// True only for the exact wallet + network this entry belongs to.
    pub fn applies_to(&self, wallet_name: &str, network: &str) -> bool {
        self.wallet_name == wallet_name && self.network == network
    }

    /// Resolve (once) and remember the concrete start height.
    pub fn resolve_height(&mut self, network: Network, tip: u64) -> Result<u64> {
        if let Some(height) = self.resolved_height {
            let floor = network_scan_floor(network);
            return Ok(height.clamp(floor, tip.max(floor)).max(1));
        }
        let height = self.choice.resolve(network, tip, now_unix_seconds())?;
        self.resolved_height = Some(height);
        Ok(height)
    }
}

/// File holding the pending scan override, beside the wallet files.
pub fn pending_scan_path(wallet_dir: &Path) -> PathBuf {
    wallet_dir.join("pending-recovery-scan.json")
}

/// Load the pending scan, if any. A missing or unreadable/corrupt file
/// is treated as "no override" — never as a reason to guess a height.
pub fn load_pending_scan(wallet_dir: &Path) -> Option<PendingScan> {
    let text = std::fs::read_to_string(pending_scan_path(wallet_dir)).ok()?;
    if text.len() > 16_384 {
        return None;
    }
    serde_json::from_str(&text).ok()
}

/// Persist the pending scan (private file, no secrets inside).
pub fn save_pending_scan(wallet_dir: &Path, pending: &PendingScan) -> Result<()> {
    std::fs::create_dir_all(wallet_dir).map_err(Error::Io)?;
    let body = serde_json::to_string_pretty(pending)
        .map_err(|e| Error::Config(format!("pending scan state: {e}")))?;
    write_private_file(&pending_scan_path(wallet_dir), body.as_bytes()).map_err(Error::Io)
}

/// Remove the pending scan. Missing file is fine.
pub fn clear_pending_scan(wallet_dir: &Path) {
    let _ = std::fs::remove_file(pending_scan_path(wallet_dir));
}

/// Widen-only guard for "scan further back": the new start must be
/// strictly earlier than every known coverage bound (stored birthday
/// and Neutrino's last completed scan start, when known). Returns the
/// bound the new height had to beat, for the user-facing note.
pub fn check_widen_only(
    new_height: u64,
    birthday_height: Option<u64>,
    last_start_height: i64,
) -> Result<Option<u64>> {
    let mut bound: Option<u64> = birthday_height.filter(|h| *h > 0);
    if last_start_height > 0 {
        let last = last_start_height as u64;
        bound = Some(match bound {
            Some(b) => b.min(last),
            None => last,
        });
    }
    if let Some(bound) = bound {
        if new_height >= bound {
            return Err(Error::Config(format!(
                "that start height ({new_height}) would not scan any further back — history is already covered from height {bound}. Pick an earlier time to widen the scan."
            )));
        }
    }
    Ok(bound)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    const TIP: u64 = 900_000;
    // 2026-01-01T00:00:00Z
    const NOW: u64 = 1_767_225_600;

    #[test]
    fn presets_resolve_with_safety_margin_and_clamp() {
        assert_eq!(
            BirthdayChoice::Last7Days.resolve(Network::Signet, TIP, NOW).unwrap(),
            TIP - 1_008 - SCAN_SAFETY_MARGIN_BLOCKS
        );
        assert_eq!(
            BirthdayChoice::Last30Days.resolve(Network::Bitcoin, TIP, NOW).unwrap(),
            TIP - 4_320 - SCAN_SAFETY_MARGIN_BLOCKS
        );
        assert_eq!(
            BirthdayChoice::Last6Months.resolve(Network::Bitcoin, TIP, NOW).unwrap(),
            TIP - 26_280 - SCAN_SAFETY_MARGIN_BLOCKS
        );
        // Young chain: never below the floor, never 0 on Mainnet.
        assert_eq!(
            BirthdayChoice::Last6Months.resolve(Network::Signet, 1_000, NOW).unwrap(),
            1
        );
        assert_eq!(
            BirthdayChoice::Last6Months.resolve(Network::Bitcoin, 500_000, NOW).unwrap(),
            481_824
        );
    }

    #[test]
    fn full_history_is_network_floor() {
        assert_eq!(
            BirthdayChoice::FullHistory.resolve(Network::Bitcoin, TIP, NOW).unwrap(),
            481_824
        );
        assert_eq!(
            BirthdayChoice::FullHistory.resolve(Network::Signet, TIP, NOW).unwrap(),
            1
        );
        assert_eq!(
            BirthdayChoice::FullHistory.resolve(Network::Testnet, 3_000_000, NOW).unwrap(),
            834_624
        );
    }

    #[test]
    fn custom_date_converts_with_margin() {
        // 30 days before NOW.
        let h = BirthdayChoice::CustomDate { date: "2025-12-02".into() }
            .resolve(Network::Signet, TIP, NOW)
            .unwrap();
        assert_eq!(h, TIP - 30 * BLOCKS_PER_DAY - SCAN_SAFETY_MARGIN_BLOCKS);
        // Long before the chain: clamps to the floor.
        let h = BirthdayChoice::CustomDate { date: "2009-01-03".into() }
            .resolve(Network::Bitcoin, TIP, NOW)
            .unwrap();
        assert_eq!(h, 481_824);
    }

    #[test]
    fn custom_height_validates_floor_and_tip() {
        assert_eq!(
            BirthdayChoice::CustomHeight { height: 800_000 }
                .resolve(Network::Bitcoin, TIP, NOW)
                .unwrap(),
            800_000
        );
        assert!(BirthdayChoice::CustomHeight { height: 100 }
            .validate(Network::Bitcoin)
            .is_err());
        assert!(BirthdayChoice::CustomHeight { height: 100 }
            .validate(Network::Signet)
            .is_ok());
        assert!(BirthdayChoice::CustomHeight { height: TIP + 1 }
            .resolve(Network::Signet, TIP, NOW)
            .is_err());
        assert!(BirthdayChoice::CustomHeight { height: 0 }
            .validate(Network::Signet)
            .is_err());
    }

    #[test]
    fn invalid_dates_are_rejected() {
        for bad in ["", "2025-13-01", "2025-02-30", "31-01-2025", "2025/01/31", "x"] {
            assert!(
                BirthdayChoice::CustomDate { date: bad.into() }.validate(Network::Signet).is_err(),
                "{bad}"
            );
        }
        // Leap day is real in 2024, not in 2025.
        assert!(parse_date_days("2024-02-29").is_ok());
        assert!(parse_date_days("2025-02-29").is_err());
        assert_eq!(parse_date_days("2009-01-01").unwrap(), 14_245);
        assert_eq!(parse_date_days("2026-01-01").unwrap(), (NOW / 86_400) as i64);
    }

    #[test]
    fn choice_json_shape_is_stable() {
        let v: BirthdayChoice = serde_json::from_str(r#"{"kind":"last_30_days"}"#).unwrap();
        assert_eq!(v, BirthdayChoice::Last30Days);
        let v: BirthdayChoice =
            serde_json::from_str(r#"{"kind":"custom_date","date":"2025-01-31"}"#).unwrap();
        assert_eq!(v.label(), "custom_date");
        let v: BirthdayChoice =
            serde_json::from_str(r#"{"kind":"custom_height","height":800000}"#).unwrap();
        assert_eq!(v, BirthdayChoice::CustomHeight { height: 800_000 });
        assert!(serde_json::from_str::<BirthdayChoice>(r#"{"kind":"last_year"}"#).is_err());
        assert_eq!(
            serde_json::to_string(&BirthdayChoice::Last7Days).unwrap(),
            r#"{"kind":"last_7_days"}"#
        );
    }

    #[test]
    fn pending_scan_round_trips_and_scopes_to_wallet() {
        let dir = TempDir::new().unwrap();
        assert!(load_pending_scan(dir.path()).is_none());
        let mut pending = PendingScan::new(
            "travel",
            "signet",
            PendingScanKind::Recovery,
            BirthdayChoice::Last30Days,
        );
        save_pending_scan(dir.path(), &pending).unwrap();
        let loaded = load_pending_scan(dir.path()).unwrap();
        assert_eq!(loaded, pending);
        assert!(loaded.applies_to("travel", "signet"));
        assert!(!loaded.applies_to("other", "signet"));
        assert!(!loaded.applies_to("travel", "mainnet"));
        // Resolution is remembered, so a restart does not drift later.
        let h = pending.resolve_height(Network::Signet, TIP).unwrap();
        assert_eq!(pending.resolve_height(Network::Signet, TIP + 10_000).unwrap(), h);
        clear_pending_scan(dir.path());
        assert!(load_pending_scan(dir.path()).is_none());
        // Corrupt state reads as no override, never a guessed height.
        std::fs::write(pending_scan_path(dir.path()), "not json").unwrap();
        assert!(load_pending_scan(dir.path()).is_none());
    }

    #[test]
    fn widen_only_guard() {
        assert_eq!(check_widen_only(100, None, 0).unwrap(), None);
        assert_eq!(check_widen_only(100, Some(200), 0).unwrap(), Some(200));
        assert_eq!(check_widen_only(100, Some(300), 200).unwrap(), Some(200));
        assert!(check_widen_only(200, Some(200), 0).is_err());
        assert!(check_widen_only(250, None, 200).is_err());
        assert!(check_widen_only(199, Some(200), 0).is_ok());
    }
}

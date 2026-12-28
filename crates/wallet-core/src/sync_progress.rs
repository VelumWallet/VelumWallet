//! Live Neutrino scan progress for the sync banner.
//!
//! `/v1/rescan/status` only reports coverage from the *previous*
//! completed scan while a scan runs, so the live position comes from
//! the neutrinod process log (`Scan progress: …` lines, roughly every
//! 10 s). Only numbers are parsed out of the log tail with a strict
//! pattern; raw log lines (which can contain local paths) never reach
//! the UI. When no fresh progress line exists the result is an honest
//! indeterminate state, never an invented percentage.

use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::neutrino_client::{NeutrinoRescanStatus, NeutrinoStatus};

/// How much of each log file tail to read per poll.
const LOG_TAIL_BYTES: u64 = 256 * 1024;

/// Sanitized progress snapshot for the GUI. All heights are block
/// heights; `percent` is 0–100 with one decimal. Fields that are not
/// known are `None` (indeterminate), never estimated.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SyncProgress {
    /// `starting`, `downloading_filters`, `scanning_history`,
    /// `finishing`, `idle`, or `error`.
    pub phase: String,
    pub in_progress: bool,
    pub percent: Option<f64>,
    pub current_height: Option<u64>,
    pub start_height: Option<u64>,
    pub target_height: Option<u64>,
    pub blocks_per_sec: Option<f64>,
    pub eta_seconds: Option<u64>,
    /// Seconds since the current scan started, when known.
    pub elapsed_seconds: Option<u64>,
    /// Plain-language line for the banner. Never contains paths.
    pub message: String,
}

impl SyncProgress {
    pub fn starting() -> Self {
        Self {
            phase: "starting".into(),
            in_progress: true,
            message: "Starting wallet services…".into(),
            ..Default::default()
        }
    }
}

/// One parsed `Scan progress:` log line.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScanProgressLine {
    pub done_blocks: u64,
    pub total_blocks: u64,
    pub percent: f64,
    pub height: u64,
    pub blocks_per_sec: f64,
    pub eta_seconds: u64,
}

/// One parsed `Starting rescan from height …` log line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScanStartLine {
    pub start_height: u64,
    pub addresses: u64,
}

fn parse_u64(text: &str) -> Option<u64> {
    let text = text.trim().trim_end_matches(',');
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

fn parse_f64(text: &str) -> Option<f64> {
    let value: f64 = text.trim().parse().ok()?;
    value.is_finite().then_some(value)
}

/// Parse `Scan progress: <done>/<total> blocks (<pct>%) | height <h> |
/// <rate> blocks/sec | ~<secs>s remaining | <m> filter matches`.
/// The marker may sit behind a timestamp prefix; anything malformed
/// returns `None`.
pub fn parse_scan_progress_line(line: &str) -> Option<ScanProgressLine> {
    let rest = line.split("Scan progress:").nth(1)?.trim();
    let mut parts = rest.split('|').map(str::trim);
    let counts = parts.next()?;
    let (done_total, pct) = counts.split_once('(')?;
    let (done, total) = done_total.trim().trim_end_matches("blocks").trim().split_once('/')?;
    let done_blocks = parse_u64(done)?;
    let total_blocks = parse_u64(total)?;
    let percent = parse_f64(pct.trim().trim_end_matches(')').trim_end_matches('%'))?;
    if total_blocks == 0 || done_blocks > total_blocks || !(0.0..=100.0).contains(&percent) {
        return None;
    }
    let height_part = parts.next()?;
    let height = parse_u64(height_part.strip_prefix("height")?)?;
    let rate_part = parts.next()?;
    let blocks_per_sec = parse_f64(rate_part.trim_end_matches("blocks/sec").trim())?;
    if blocks_per_sec < 0.0 {
        return None;
    }
    let eta_part = parts.next()?;
    let eta_seconds = parse_u64(
        eta_part
            .trim()
            .trim_start_matches('~')
            .trim_end_matches("remaining")
            .trim()
            .trim_end_matches('s')
            .trim(),
    )?;
    Some(ScanProgressLine {
        done_blocks,
        total_blocks,
        percent,
        height,
        blocks_per_sec,
        eta_seconds,
    })
}

/// Parse `Starting rescan from height <start> for <n> addresses …`.
pub fn parse_scan_start_line(line: &str) -> Option<ScanStartLine> {
    let rest = line.split("Starting rescan from height").nth(1)?.trim();
    let mut words = rest.split_whitespace();
    let start_height = parse_u64(words.next()?)?;
    if words.next()? != "for" {
        return None;
    }
    let addresses = parse_u64(words.next()?)?;
    Some(ScanStartLine {
        start_height,
        addresses,
    })
}

/// Latest scan state found in a log text: the most recent start line
/// and the most recent progress line *after* it. A progress line from
/// an earlier scan (before the latest start, or after a completion)
/// is stale and dropped.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct LogScanState {
    pub start: Option<ScanStartLine>,
    pub progress: Option<ScanProgressLine>,
    pub completed: bool,
}

pub fn scan_state_from_log(text: &str) -> LogScanState {
    let mut state = LogScanState::default();
    for line in text.lines() {
        if let Some(start) = parse_scan_start_line(line) {
            state.start = Some(start);
            state.progress = None;
            state.completed = false;
        } else if line.contains("Scan complete:") {
            state.progress = None;
            state.completed = true;
        } else if let Some(progress) = parse_scan_progress_line(line) {
            if !state.completed {
                state.progress = Some(progress);
            }
        }
    }
    state
}

/// Read the tail of a log file (bounded; rotation-safe because a
/// rotated file is simply read from its new start).
pub fn read_log_tail(path: &Path, max_bytes: u64) -> String {
    let Ok(mut file) = std::fs::File::open(path) else {
        return String::new();
    };
    let Ok(meta) = file.metadata() else {
        return String::new();
    };
    let len = meta.len();
    let start = len.saturating_sub(max_bytes);
    if file.seek(SeekFrom::Start(start)).is_err() {
        return String::new();
    }
    let mut buf = Vec::with_capacity((len - start) as usize);
    if file.read_to_end(&mut buf).is_err() {
        return String::new();
    }
    // Lossy is fine: only ASCII digits/markers are parsed, and a split
    // multi-byte character at the tail boundary must not fail the read.
    String::from_utf8_lossy(&buf).into_owned()
}

/// Log files that may carry neutrinod scan lines, in preference order.
pub fn neutrino_log_paths(datadir: &Path) -> Vec<PathBuf> {
    vec![
        datadir.join("proc-logs").join("neutrino.stdout.log"),
        datadir.join("proc-logs").join("neutrino.stderr.log"),
        datadir.join("neutrinod.log"),
    ]
}

/// Freshest scan state across the known log files. A state with a live
/// progress line wins over one without; ties keep the first file.
pub fn scan_state_from_logs(datadir: &Path) -> LogScanState {
    let mut best = LogScanState::default();
    for path in neutrino_log_paths(datadir) {
        let text = read_log_tail(&path, LOG_TAIL_BYTES);
        if text.is_empty() {
            continue;
        }
        let state = scan_state_from_log(&text);
        if state.progress.is_some() {
            return state;
        }
        if best.start.is_none() && state.start.is_some() {
            best = state;
        }
    }
    best
}

/// Combine Neutrino status, rescan status, and parsed log state into
/// the sanitized banner snapshot. `now_unix_seconds` is injected for
/// tests. Raw daemon error text is never forwarded (it can carry
/// paths); the banner gets a calm generic line instead.
pub fn combine_sync_progress(
    status: Option<&NeutrinoStatus>,
    rescan: Option<&NeutrinoRescanStatus>,
    log: &LogScanState,
    now_unix_seconds: u64,
) -> SyncProgress {
    let tip = status.map(|s| s.block_height).filter(|h| *h > 0);
    let elapsed = rescan
        .filter(|r| r.in_progress && r.last_started > 0)
        .map(|r| now_unix_seconds.saturating_sub(r.last_started as u64));

    if let Some(rescan) = rescan {
        if rescan.in_progress {
            if let Some(progress) = log.progress {
                // Cross-check the log line against the scan the daemon
                // says is running: a line whose height range cannot
                // belong to it is stale and must not be shown.
                let start = log.start.map(|s| s.start_height);
                let plausible = progress.height <= tip.unwrap_or(u64::MAX)
                    && start.map(|s| progress.height >= s).unwrap_or(true);
                if plausible {
                    let target = start
                        .map(|s| s.saturating_add(progress.total_blocks))
                        .or(tip);
                    return SyncProgress {
                        phase: "scanning_history".into(),
                        in_progress: true,
                        percent: Some(progress.percent),
                        current_height: Some(progress.height),
                        start_height: start,
                        target_height: target,
                        blocks_per_sec: Some(progress.blocks_per_sec),
                        eta_seconds: Some(progress.eta_seconds),
                        elapsed_seconds: elapsed,
                        message: format!(
                            "Scanning blockchain history… {}%",
                            progress.percent.round() as u64
                        ),
                    };
                }
            }
            return SyncProgress {
                phase: "scanning_history".into(),
                in_progress: true,
                start_height: log.start.map(|s| s.start_height),
                target_height: tip,
                elapsed_seconds: elapsed,
                message: "Scanning blockchain history…".into(),
                ..Default::default()
            };
        }
        if rescan
            .last_error
            .as_deref()
            .map(str::trim)
            .is_some_and(|e| !e.is_empty())
            && rescan.last_finished >= rescan.last_started
            && rescan.last_started > 0
        {
            return SyncProgress {
                phase: "error".into(),
                in_progress: false,
                target_height: tip,
                message: "The history scan hit a problem. Your wallet is safe — try Sync again."
                    .into(),
                ..Default::default()
            };
        }
    }

    if let Some(status) = status {
        if status.block_height > 0 && status.filter_height + 2 < status.block_height {
            let percent = (status.filter_height as f64 / status.block_height as f64 * 100.0)
                .clamp(0.0, 100.0);
            return SyncProgress {
                phase: "downloading_filters".into(),
                in_progress: true,
                percent: Some((percent * 10.0).round() / 10.0),
                current_height: Some(status.filter_height),
                target_height: Some(status.block_height),
                message: "Downloading block filters…".into(),
                ..Default::default()
            };
        }
        if status.block_height == 0 {
            return SyncProgress::starting();
        }
        return SyncProgress {
            phase: "idle".into(),
            in_progress: false,
            percent: Some(100.0),
            current_height: tip,
            target_height: tip,
            message: "Wallet is ready".into(),
            ..Default::default()
        };
    }

    SyncProgress::starting()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status(block: u64, filter: u64) -> NeutrinoStatus {
        NeutrinoStatus {
            synced: filter + 2 >= block && block > 0,
            block_height: block,
            filter_height: filter,
            peers: 4,
        }
    }

    #[test]
    fn parses_real_progress_line() {
        let line = "2026-12-21T10:00:00Z Scan progress: 50000/105121 blocks (47.6%) | height 286045 | 123.4 blocks/sec | ~446s remaining | 3 filter matches";
        let p = parse_scan_progress_line(line).unwrap();
        assert_eq!(p.done_blocks, 50_000);
        assert_eq!(p.total_blocks, 105_121);
        assert_eq!(p.percent, 47.6);
        assert_eq!(p.height, 286_045);
        assert_eq!(p.blocks_per_sec, 123.4);
        assert_eq!(p.eta_seconds, 446);
    }

    #[test]
    fn parses_start_and_complete_lines() {
        let log = "\
Starting rescan from height 231045 for 200 addresses (force=true)
Scan progress: 1000/105121 blocks (1.0%) | height 232045 | 90.0 blocks/sec | ~1157s remaining | 0 filter matches
Scan complete: 105121 blocks in 19m30s (90.0 blocks/sec) | 12 filter matches";
        let state = scan_state_from_log(log);
        assert_eq!(state.start.unwrap().start_height, 231_045);
        assert!(state.progress.is_none(), "completed scan has no live progress");
        assert!(state.completed);
    }

    #[test]
    fn stale_progress_before_latest_start_is_dropped() {
        let log = "\
Starting rescan from height 100000 for 200 addresses (force=true)
Scan progress: 90000/100000 blocks (90.0%) | height 190000 | 100.0 blocks/sec | ~100s remaining | 1 filter matches
Scan complete: 100000 blocks in 16m40s (100.0 blocks/sec) | 2 filter matches
Starting rescan from height 330000 for 200 addresses (force=false)";
        let state = scan_state_from_log(log);
        assert_eq!(state.start.unwrap().start_height, 330_000);
        assert!(state.progress.is_none(), "old scan progress must not leak into the new scan");
        assert!(!state.completed);
    }

    #[test]
    fn malformed_lines_are_ignored() {
        for bad in [
            "Scan progress: lots of blocks",
            "Scan progress: 5/0 blocks (0%) | height 1 | 1.0 blocks/sec | ~1s remaining | 0 filter matches",
            "Scan progress: 10/5 blocks (200%) | height 1 | 1.0 blocks/sec | ~1s remaining | 0 filter matches",
            "Scan progress: -1/5 blocks (0%) | height 1 | 1.0 blocks/sec | ~1s remaining | 0 filter matches",
            "Starting rescan from height soon for many addresses",
            "unrelated /home/someone/secret/path line",
        ] {
            assert!(parse_scan_progress_line(bad).is_none(), "{bad}");
            assert!(parse_scan_start_line(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn combine_scanning_with_fresh_line() {
        let rescan = NeutrinoRescanStatus {
            in_progress: true,
            last_started: 1_000,
            ..Default::default()
        };
        let log = scan_state_from_log(
            "Starting rescan from height 231045 for 200 addresses (force=true)\n\
             Scan progress: 44255/105121 blocks (42.1%) | height 275300 | 100.0 blocks/sec | ~360s remaining | 0 filter matches",
        );
        let p = combine_sync_progress(Some(&status(336_166, 336_166)), Some(&rescan), &log, 1_600);
        assert_eq!(p.phase, "scanning_history");
        assert_eq!(p.percent, Some(42.1));
        assert_eq!(p.current_height, Some(275_300));
        assert_eq!(p.start_height, Some(231_045));
        assert_eq!(p.target_height, Some(231_045 + 105_121));
        assert_eq!(p.eta_seconds, Some(360));
        assert_eq!(p.elapsed_seconds, Some(600));
        assert!(!p.message.contains('/'), "no paths in banner text: {}", p.message);
    }

    #[test]
    fn combine_scanning_without_line_is_indeterminate() {
        let rescan = NeutrinoRescanStatus {
            in_progress: true,
            last_started: 1_000,
            last_start_height: 100,
            last_scanned_tip: 200,
            ..Default::default()
        };
        let p = combine_sync_progress(
            Some(&status(336_166, 336_166)),
            Some(&rescan),
            &LogScanState::default(),
            1_120,
        );
        assert_eq!(p.phase, "scanning_history");
        assert_eq!(p.percent, None, "never invent a percentage");
        assert_eq!(p.elapsed_seconds, Some(120));
    }

    #[test]
    fn combine_filter_download_and_idle_and_error() {
        let p = combine_sync_progress(
            Some(&status(900_000, 450_000)),
            None,
            &LogScanState::default(),
            0,
        );
        assert_eq!(p.phase, "downloading_filters");
        assert_eq!(p.percent, Some(50.0));
        assert_eq!(p.current_height, Some(450_000));
        assert_eq!(p.target_height, Some(900_000));

        let p = combine_sync_progress(
            Some(&status(900_000, 900_000)),
            Some(&NeutrinoRescanStatus::default()),
            &LogScanState::default(),
            0,
        );
        assert_eq!(p.phase, "idle");
        assert!(!p.in_progress);

        let rescan = NeutrinoRescanStatus {
            in_progress: false,
            last_started: 100,
            last_finished: 200,
            last_error: Some("open /private/path/rescan_state.db: permission denied".into()),
            ..Default::default()
        };
        let p = combine_sync_progress(
            Some(&status(900_000, 900_000)),
            Some(&rescan),
            &LogScanState::default(),
            300,
        );
        assert_eq!(p.phase, "error");
        assert!(!p.message.contains("/private"), "daemon error text must not leak: {}", p.message);
    }

    #[test]
    fn log_tail_reads_only_the_end() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("neutrino.stdout.log");
        let mut body = "x".repeat(10_000);
        body.push_str("\nStarting rescan from height 42 for 10 addresses (force=true)\n");
        std::fs::write(&path, body).unwrap();
        let tail = read_log_tail(&path, 200);
        assert!(tail.len() <= 200);
        assert!(tail.contains("height 42"));
        assert_eq!(read_log_tail(&dir.path().join("missing.log"), 200), "");
    }
}

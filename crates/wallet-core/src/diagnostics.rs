//! Diagnostic log inspection and redacted ZIP export for Expert Mode bug reports.
//!
//! Strictly whitelists only:
//! - `<jm_data_dir>/proc-logs/*.log` (and rotated `.log.*` / `.txt`)
//! - `<jm_data_dir>/schedules/*.yaml`
//! - Optional Velum app log files (`velum*.log`)
//!
//! Never includes `wallets/`, `cmtdata/`, `auth_token`, seed material, or config secrets.
//! Redacts Bitcoin addresses, 64-char hex strings (txids/hashes/commitments),
//! onion hostnames, non-loopback IP addresses, and OS user home paths.

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};

/// Maximum size per single log file included in an export (8 MiB).
const MAX_SINGLE_LOG_BYTES: u64 = 8 * 1024 * 1024;
/// Maximum total uncompressed bytes across all exported files (24 MiB).
const MAX_TOTAL_EXPORT_BYTES: u64 = 24 * 1024 * 1024;

/// Summary returned after exporting a redacted diagnostic ZIP.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExportLogsResult {
    pub zip_path: String,
    pub files_included: Vec<String>,
    pub total_bytes: u64,
    pub redactions_applied: usize,
}

/// Resolve the primary JoinMarket log folder (`<jm_data_dir>/proc-logs`).
pub fn log_folder_path(jm_data_dir: &Path) -> PathBuf {
    jm_data_dir.join("proc-logs")
}

/// Redact sensitive values from a log line or document.
///
/// Returns `(redacted_text, replacement_count)`.
pub fn redact_log_text(input: &str) -> (String, usize) {
    let mut out = String::with_capacity(input.len());
    let mut count = 0usize;

    // Step 1: Redact OS user home paths (C:\Users\<user>\..., /home/<user>/..., /Users/<user>/...)
    let step1 = redact_user_paths(input, &mut count);

    // Step 2: Token-by-token scan preserving separators, redacting addresses,
    // 64-char hex strings, onion hosts, and non-loopback IPs.
    let bytes = step1.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if is_token_char(bytes[i]) {
            let start = i;
            while i < bytes.len() && is_token_char(bytes[i]) {
                i += 1;
            }
            let tok = &step1[start..i];
            if let Some(replacement) = classify_sensitive_token(tok) {
                out.push_str(replacement);
                count += 1;
            } else {
                out.push_str(tok);
            }
        } else {
            let ch = step1[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
    }

    (out, count)
}

fn is_token_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'.' | b':' | b'_' | b'-')
}

fn redact_user_paths(input: &str, count: &mut usize) -> String {
    let mut result = input.to_string();
    for (prefix, sep) in [
        ("C:\\Users\\", '\\'),
        ("c:\\users\\", '\\'),
        ("C:/Users/", '/'),
        ("c:/users/", '/'),
        ("/home/", '/'),
        ("/Users/", '/'),
    ] {
        let mut search_from = 0usize;
        while let Some(rel) = result[search_from..].find(prefix) {
            let pos = search_from + rel;
            let name_start = pos + prefix.len();
            let rest = &result[name_start..];
            let name_len = rest
                .find(|c: char| c == sep || c.is_whitespace() || matches!(c, '"' | '\'' | ')' | ']' | ',' | ';'))
                .unwrap_or(rest.len());
            if name_len > 0 && &rest[..name_len] != "[USER]" {
                let replacement = format!("{prefix}[USER]");
                result.replace_range(pos..name_start + name_len, &replacement);
                *count += 1;
                search_from = pos + replacement.len();
            } else {
                search_from = name_start;
            }
        }
    }
    result
}

fn classify_sensitive_token(tok: &str) -> Option<&'static str> {
    let trimmed = tok.trim_matches(|c: char| matches!(c, '.' | ':' | '-'));
    if trimmed.is_empty() {
        return None;
    }

    // Onion hostnames (v2/v3, optionally with :port)
    let lower = trimmed.to_ascii_lowercase();
    let host_part = lower.split(':').next().unwrap_or(&lower);
    if let Some(stem) = host_part.strip_suffix(".onion") {
        if stem.len() >= 16 && stem.bytes().all(|b| b.is_ascii_lowercase() || (b'2'..=b'7').contains(&b)) {
            return Some("[REDACTED_ONION]");
        }
    }

    // Bech32 / Bech32m Bitcoin addresses (bc1..., tb1..., bcrt1...)
    if (lower.starts_with("bc1") || lower.starts_with("tb1") || lower.starts_with("bcrt1"))
        && trimmed.len() >= 26
        && trimmed.len() <= 90
        && trimmed.bytes().all(|b| b.is_ascii_alphanumeric())
    {
        return Some("[REDACTED_ADDR]");
    }

    // 64-char hex strings (txids, hashes, commitments, private/public keys) or outpoints <64-hex>:<vout>
    if let Some((hex_part, vout_part)) = trimmed.split_once(':') {
        if hex_part.len() == 64
            && hex_part.bytes().all(|b| b.is_ascii_hexdigit())
            && !vout_part.is_empty()
            && vout_part.bytes().all(|b| b.is_ascii_digit())
        {
            return Some("[REDACTED_UTXO]");
        }
    }
    if trimmed.len() == 64 && trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Some("[REDACTED_HEX]");
    }

    // Base58 legacy / P2SH Bitcoin addresses (26-35 chars, starts with 1, 3, m, n, or 2)
    if (26..=35).contains(&trimmed.len())
        && matches!(trimmed.as_bytes()[0], b'1' | b'3' | b'm' | b'n' | b'2')
        && trimmed.bytes().all(is_base58_byte)
        && trimmed.bytes().any(|b| b.is_ascii_uppercase())
        && trimmed.bytes().any(|b| b.is_ascii_lowercase())
        && trimmed.bytes().any(|b| b.is_ascii_digit())
    {
        return Some("[REDACTED_ADDR]");
    }

    // Non-loopback IPv4 addresses (optionally with :port)
    let ip_candidate = trimmed.split(':').next().unwrap_or(trimmed);
    if let Ok(ipv4) = ip_candidate.parse::<std::net::Ipv4Addr>() {
        if !ipv4.is_loopback() && !ipv4.is_unspecified() {
            return Some("[REDACTED_IP]");
        }
    }

    None
}

fn is_base58_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() && !matches!(b, b'0' | b'O' | b'I' | b'l')
}

/// Export redacted daemon logs and schedule YAMLs to a standard ZIP archive at `dest_zip`.
pub fn export_redacted_logs_zip(
    jm_data_dir: &Path,
    extra_log_dir: Option<&Path>,
    dest_zip: &Path,
) -> Result<ExportLogsResult> {
    let mut entries: Vec<(String, Vec<u8>)> = Vec::new();
    let mut total_raw = 0u64;
    let mut total_redactions = 0usize;

    let mut collect_dir = |dir: &Path, zip_prefix: &str, allowed_exts: &[&str]| {
        let Ok(read_dir) = fs::read_dir(dir) else {
            return;
        };
        let mut paths: Vec<PathBuf> = read_dir
            .filter_map(|e| e.ok().map(|e| e.path()))
            .collect();
        paths.sort();
        for path in paths {
            let Ok(meta) = path.symlink_metadata() else {
                continue;
            };
            if meta.file_type().is_symlink() || !meta.is_file() {
                continue;
            }
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            let lower = name.to_ascii_lowercase();
            // Never include anything resembling secrets or wallet data.
            if lower.contains("wallet") && lower.ends_with(".jmdat")
                || lower.contains("auth_token")
                || lower.contains("commitment")
                || lower.contains("seed")
            {
                continue;
            }
            if !allowed_exts.iter().any(|ext| lower.ends_with(ext)) {
                continue;
            }
            let len = meta.len();
            if len > MAX_SINGLE_LOG_BYTES || total_raw.saturating_add(len) > MAX_TOTAL_EXPORT_BYTES {
                continue;
            }
            let Ok(bytes) = fs::read(&path) else {
                continue;
            };
            let text = String::from_utf8_lossy(&bytes);
            let (redacted, n) = redact_log_text(&text);
            total_redactions += n;
            total_raw = total_raw.saturating_add(redacted.len() as u64);
            entries.push((format!("{zip_prefix}/{name}"), redacted.into_bytes()));
        }
    };

    collect_dir(&jm_data_dir.join("proc-logs"), "proc-logs", &[".log", ".txt"]);
    collect_dir(&jm_data_dir.join("schedules"), "schedules", &[".yaml", ".yml"]);
    if let Some(extra) = extra_log_dir {
        collect_dir(extra, "app-logs", &[".log"]);
    }

    if let Some(parent) = dest_zip.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| Error::Config(format!("could not create export folder: {e}")))?;
    }

    let zip_bytes = build_stored_zip(&entries);
    let mut file = File::create(dest_zip)
        .map_err(|e| Error::Config(format!("could not create log archive: {e}")))?;
    file.write_all(&zip_bytes)
        .map_err(|e| Error::Config(format!("could not write log archive: {e}")))?;

    let files_included: Vec<String> = entries.iter().map(|(name, _)| name.clone()).collect();
    Ok(ExportLogsResult {
        zip_path: dest_zip.display().to_string(),
        files_included,
        total_bytes: zip_bytes.len() as u64,
        redactions_applied: total_redactions,
    })
}

/// Minimal, standard-compliant ZIP (method 0 / stored) writer with IEEE CRC-32.
fn build_stored_zip(entries: &[(String, Vec<u8>)]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();

    for (name, data) in entries {
        let name_bytes = name.as_bytes();
        let crc = crc32_ieee(data);
        let size = data.len() as u32;
        let offset = out.len() as u32;

        // Local file header
        out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes()); // version needed
        out.extend_from_slice(&0u16.to_le_bytes()); // flags
        out.extend_from_slice(&0u16.to_le_bytes()); // method: stored
        out.extend_from_slice(&0u16.to_le_bytes()); // mod time
        out.extend_from_slice(&0u16.to_le_bytes()); // mod date
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // extra len
        out.extend_from_slice(name_bytes);
        out.extend_from_slice(data);

        // Central directory header
        central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes()); // version made by
        central.extend_from_slice(&20u16.to_le_bytes()); // version needed
        central.extend_from_slice(&0u16.to_le_bytes()); // flags
        central.extend_from_slice(&0u16.to_le_bytes()); // method: stored
        central.extend_from_slice(&0u16.to_le_bytes()); // mod time
        central.extend_from_slice(&0u16.to_le_bytes()); // mod date
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes()); // extra len
        central.extend_from_slice(&0u16.to_le_bytes()); // comment len
        central.extend_from_slice(&0u16.to_le_bytes()); // disk start
        central.extend_from_slice(&0u16.to_le_bytes()); // internal attrs
        central.extend_from_slice(&0u32.to_le_bytes()); // external attrs
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name_bytes);
    }

    let central_offset = out.len() as u32;
    let central_size = central.len() as u32;
    let count = entries.len() as u16;
    out.extend_from_slice(&central);

    // End of central directory record
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes()); // disk number
    out.extend_from_slice(&0u16.to_le_bytes()); // disk with central dir
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&central_size.to_le_bytes());
    out.extend_from_slice(&central_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes()); // comment len
    out
}

fn crc32_ieee(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc ^= u32::from(b);
        for _ in 0..8 {
            if crc & 1 != 0 {
                crc = (crc >> 1) ^ 0xEDB8_8320;
            } else {
                crc >>= 1;
            }
        }
    }
    !crc
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn redacts_addresses_txids_onions_ips_and_user_paths_while_keeping_localhost() {
        let sample = concat!(
            "2026-12-29 ERROR path=C:\\Users\\alice\\AppData\\Local\\Privacy Wallet\\log ",
            "addr=tb1qw508d6qejxtdg4y5r3zarvary0c5xw7kxpjzsx ",
            "utxo=aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa:1 ",
            "onion=abcdefghijklmnopqrstuvwxyz234567abcdefghijklmnopqrstuvwx.onion:5222 ",
            "peer=203.0.113.42:8333 local=127.0.0.1:28183"
        );
        let (redacted, count) = redact_log_text(sample);
        assert!(count >= 5, "expected >= 5 redactions, got {count}: {redacted}");
        assert!(!redacted.contains("alice"));
        assert!(!redacted.contains("tb1qw508"));
        assert!(!redacted.contains("aaaaaaaaaaaa"));
        assert!(!redacted.contains(".onion"));
        assert!(!redacted.contains("203.0.113.42"));
        assert!(redacted.contains("127.0.0.1:28183"));
    }

    #[test]
    fn export_zip_includes_only_logs_and_schedules_never_wallets_or_cmtdata() {
        let dir = tempdir().unwrap();
        fs::create_dir_all(dir.path().join("proc-logs")).unwrap();
        fs::create_dir_all(dir.path().join("schedules")).unwrap();
        fs::create_dir_all(dir.path().join("wallets")).unwrap();
        fs::create_dir_all(dir.path().join("cmtdata")).unwrap();

        fs::write(
            dir.path().join("proc-logs/jmwalletd.stderr.log"),
            "failed addr tb1qw508d6qejxtdg4y5r3zarvary0c5xw7kxpjzsx\n",
        )
        .unwrap();
        fs::write(
            dir.path().join("schedules/plan-1.yaml"),
            "status: failed\nerror: Failed to generate any fresh PoDLE commitment\n",
        )
        .unwrap();
        fs::write(dir.path().join("wallets/privacy-wallet.jmdat"), "SECRET_WALLET").unwrap();
        fs::write(dir.path().join("cmtdata/commitments.json"), "{\"used\":[]}").unwrap();
        fs::write(dir.path().join("auth_token"), "SECRET_TOKEN").unwrap();

        let zip_path = dir.path().join("out/diag.zip");
        let res = export_redacted_logs_zip(dir.path(), None, &zip_path).unwrap();
        assert_eq!(res.files_included.len(), 2);
        assert!(res.files_included.contains(&"proc-logs/jmwalletd.stderr.log".to_string()));
        assert!(res.files_included.contains(&"schedules/plan-1.yaml".to_string()));
        assert!(res.redactions_applied >= 1);

        let raw = fs::read(&zip_path).unwrap();
        let raw_str = String::from_utf8_lossy(&raw);
        assert!(!raw_str.contains("SECRET_WALLET"));
        assert!(!raw_str.contains("SECRET_TOKEN"));
        assert!(!raw_str.contains("tb1qw508"));
        assert!(raw_str.contains("[REDACTED_ADDR]"));
    }
}

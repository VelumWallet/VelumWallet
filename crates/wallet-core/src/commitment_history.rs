//! JoinMarket taker commitment history: unused-directory checks and official init.
//!
//! JoinMarket NG 0.44.1 auto-initializes empty history only when
//! `POST /wallet/create` saves the first generated wallet in an unused data
//! directory. Recovery must never call `initialize_commitment_history_for_new_wallet`.
//! For a recovered seed in a still-unused directory, Mix may run the documented
//! operator step: `jm-taker init-commitment-history` /
//! `initialize_commitment_history` / `create_commitment_history` (missing file
//! only, never overwrite, never `generated_wallets_only`).
//!
//! This module does not write `commitments.json` itself.

use std::path::{Path, PathBuf};
use std::process::Command;

use crate::error::{Error, Result};
#[cfg(debug_assertions)]
use crate::runtime_paths::dev_workspace_root;
use crate::runtime_paths::{
    portable_jmwalletd_env, portable_runtime_root, resolve_binary, RuntimeBinary,
};

/// Filename of the used-commitments file (JoinMarket NG / reference compatible).
pub const COMMITMENTS_FILENAME: &str = "commitments.json";
/// Current transaction-history artifact at the data-dir root.
pub const HISTORY_FILENAME: &str = "history.csv";
/// Legacy CoinJoin history artifact at the data-dir root.
pub const LEGACY_HISTORY_FILENAME: &str = "coinjoin_history.csv";

const CMTDATA: &str = "cmtdata";
const WALLETS: &str = "wallets";
const WALLET_OPERATION_LOCK: &str = ".wallet-operation.lock";

/// Default daemon wallet name. MIGRATION-FROZEN (): existing
/// installs already have a daemon wallet file under this legacy name;
/// renaming it would orphan that wallet and its commitment history.
/// New wallets get their own mapped names; this fallback stays only so
/// the legacy wallet keeps opening. Do not rename without a migration.
pub const DEFAULT_JM_WALLETNAME: &str = "privacy-wallet";

/// Official init was skipped or performed without writing a homemade file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommitmentHistoryInit {
    /// `cmtdata/commitments.json` already exists; nothing was changed.
    AlreadyPresent,
    /// Official initialize_commitment_history created a missing empty file.
    Initialized,
}

/// Why a data directory is not treated as unused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsedDataDir {
    pub reason: String,
}

/// Path to `cmtdata/commitments.json` under a JoinMarket data directory.
pub fn commitments_path(data_dir: &Path) -> PathBuf {
    data_dir.join(CMTDATA).join(COMMITMENTS_FILENAME)
}

/// Path to the daemon wallet file (`<data-dir>/wallets/<walletname>`).
pub fn jm_wallet_file(data_dir: &Path, walletname: &str) -> PathBuf {
    data_dir.join(WALLETS).join(walletname)
}

/// True if `path` exists or is a dangling symlink (`os.path.lexists`).
pub fn lexists(path: &Path) -> bool {
    path.symlink_metadata().is_ok()
}

/// Largest commitment-history file that will be read for validation.
pub const MAX_COMMITMENTS_BYTES: u64 = 64 * 1024 * 1024;

/// Validate an existing `commitments.json`: it must be a regular file (not a
/// symlink or directory), within the size cap, and parse as the expected
/// schema (a JSON object whose `used` is an array and `external` is an
/// object). Existence alone never proves history is intact — a corrupt or
/// truncated file must stop Mix here, with restore guidance, instead of
/// failing inside the daemon or, worst case, allowing commitment reuse.
pub fn validate_commitment_history_file(path: &Path) -> Result<()> {
    let restore = |why: &str| {
        Error::JmApi(format!(
            "Commitment history is not usable ({why}). Restore trusted history for previously used wallets before Mix; do not delete it to force a fresh start."
        ))
    };
    let meta = path
        .symlink_metadata()
        .map_err(|_| restore("file is missing"))?;
    if meta.file_type().is_symlink() {
        return Err(restore("path is a symlink"));
    }
    if !meta.is_file() {
        return Err(restore("path is not a regular file"));
    }
    if meta.len() == 0 {
        return Err(restore("file is empty"));
    }
    if meta.len() > MAX_COMMITMENTS_BYTES {
        return Err(restore("file exceeds the size cap"));
    }
    let body = std::fs::read_to_string(path).map_err(|e| restore(&format!("unreadable: {e}")))?;
    let value: serde_json::Value =
        serde_json::from_str(&body).map_err(|_| restore("file is not valid JSON"))?;
    let Some(obj) = value.as_object() else {
        return Err(restore("top level is not a JSON object"));
    };
    match obj.get("used") {
        Some(serde_json::Value::Array(_)) => {}
        _ => return Err(restore("missing or invalid `used` array")),
    }
    match obj.get("external") {
        Some(serde_json::Value::Object(_)) => {}
        _ => return Err(restore("missing or invalid `external` object")),
    }
    Ok(())
}

fn same_dir(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(left), Ok(right)) => left == right,
        _ => a == b,
    }
}

fn has_entries(path: &Path, ignore: &[&str]) -> bool {
    if !lexists(path) {
        return false;
    }
    let meta = match path.symlink_metadata() {
        Ok(m) => m,
        Err(_) => return true,
    };
    if !meta.is_dir() {
        return true;
    }
    let Ok(rd) = path.read_dir() else {
        return true;
    };
    rd.flatten()
        .any(|entry| !ignore.iter().any(|name| entry.file_name() == *name))
}

/// Artifacts of this exact saved wallet that may be ignored when rechecking
/// after the file has already been written (JoinMarket `saved_wallet=True`).
fn ignored_wallet_names(wallet_file: &Path, saved_wallet: bool) -> Vec<String> {
    let mut names = vec![WALLET_OPERATION_LOCK.to_string()];
    if saved_wallet {
        if let Some(name) = wallet_file.file_name().and_then(|n| n.to_str()) {
            // JoinMarket NG wallet containers are `.jmdat` files, but this app
            // names its daemon wallet `privacy-wallet` (no suffix). Accept the
            // same wallet under either spelling so `privacy-wallet` vs
            // `privacy-wallet.jmdat` never counts as "another wallet".
            for alias in wallet_file_aliases(name) {
                names.push(alias.clone());
                names.push(format!("{alias}.meta"));
                names.push(format!("{alias}.meta.lock"));
                names.push(format!("{alias}.meta.recovery.lock"));
            }
        }
    }
    names
}

/// The wallet file name plus its `.jmdat` / suffix-less counterpart.
fn wallet_file_aliases(name: &str) -> Vec<String> {
    let mut out = vec![name.to_string()];
    if let Some(stem) = name.strip_suffix(".jmdat") {
        if !stem.is_empty() {
            out.push(stem.to_string());
        }
    } else {
        out.push(format!("{name}.jmdat"));
    }
    out
}

/// Whether a new or already-saved wallet file would start an unused data directory.
///
/// Mirrors JoinMarket NG `is_first_wallet_in_data_dir`: unknown files, hidden
/// wallets, history CSVs, and any `cmtdata` artifacts (including backups) never
/// prove that a directory is unused.
pub fn is_unused_jm_data_dir(
    data_dir: &Path,
    wallet_file: &Path,
    saved_wallet: bool,
) -> std::result::Result<(), UsedDataDir> {
    let wallets_dir = data_dir.join(WALLETS);
    let parent = wallet_file.parent().ok_or_else(|| UsedDataDir {
        reason: "wallet file is not under the JoinMarket wallets directory".into(),
    })?;
    if !same_dir(parent, &wallets_dir) {
        return Err(UsedDataDir {
            reason: "wallet file is not under the JoinMarket wallets directory".into(),
        });
    }
    for name in [HISTORY_FILENAME, LEGACY_HISTORY_FILENAME] {
        if lexists(&data_dir.join(name)) {
            return Err(UsedDataDir {
                reason: format!("transaction history artifact present: {name}"),
            });
        }
    }
    let ignored = ignored_wallet_names(wallet_file, saved_wallet);
    let ignored_refs: Vec<&str> = ignored.iter().map(String::as_str).collect();
    if has_entries(&wallets_dir, &ignored_refs) {
        return Err(UsedDataDir {
            reason: "other wallet files or backups are present".into(),
        });
    }
    if has_entries(&data_dir.join(CMTDATA), &[]) {
        return Err(UsedDataDir {
            reason: "cmtdata already contains history, backups, or other artifacts".into(),
        });
    }
    Ok(())
}

/// Largest \x60history.csv\x60 that is parsed when deciding whether a missing
/// commitment history may be initialized.
pub const MAX_HISTORY_CSV_BYTES: u64 = 64 * 1024 * 1024;

const RESTORE_HINT: &str = "Restore the previous cmtdata/commitments.json (and its cmtdata backups) from the installation that ran those CoinJoins, then try Mix again. Do not delete history to force a fresh start.";

/// Minimal RFC 4180 style CSV reader (quoted fields, doubled quotes, CRLF).
fn parse_csv(text: &str) -> std::result::Result<Vec<Vec<String>>, &'static str> {
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut field = String::new();
    let mut in_quotes = false;
    let mut chars = text.chars().peekable();
    let mut row_started = false;
    while let Some(c) = chars.next() {
        if in_quotes {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    field.push('"');
                } else {
                    in_quotes = false;
                }
            } else {
                field.push(c);
            }
            continue;
        }
        match c {
            '"' if field.is_empty() => {
                in_quotes = true;
                row_started = true;
            }
            ',' => {
                row.push(std::mem::take(&mut field));
                row_started = true;
            }
            '\r' if chars.peek() == Some(&'\n') => {}
            '\n' | '\r' => {
                row.push(std::mem::take(&mut field));
                rows.push(std::mem::take(&mut row));
                row_started = false;
            }
            _ => {
                field.push(c);
                row_started = true;
            }
        }
    }
    if in_quotes {
        return Err("unterminated quoted field");
    }
    if row_started || !field.is_empty() || !row.is_empty() {
        row.push(field);
        rows.push(row);
    }
    Ok(rows)
}

/// Whether \x60history.csv\x60 shows only chain-reconstructed activity.
///
/// A wallet imported from a seed has no local protocol history. JoinMarket NG
/// rebuilds a best-effort history from the chain and writes it to
/// \x60history.csv\x60 with every row tagged \x60source="onchain"\x60. Those rows are not
/// evidence that this installation ever ran a CoinJoin, so a missing
/// \x60commitments.json\x60 may still be initialized. Any row that is not
/// explicitly \x60onchain\x60 (protocol maker/taker/send rows, legacy files without
/// a \x60source\x60 column, unknown values) means real local JoinMarket activity:
/// refuse. Returns \x60Ok(true)\x60 for an empty or header-only file.
fn history_csv_is_reconstructed_only(path: &Path) -> std::result::Result<bool, String> {
    if !lexists(path) {
        return Ok(true);
    }
    let meta = path
        .symlink_metadata()
        .map_err(|e| format!("history.csv cannot be inspected: {e}"))?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err("history.csv is not a regular file".into());
    }
    if meta.len() > MAX_HISTORY_CSV_BYTES {
        return Err("history.csv exceeds the size cap".into());
    }
    let bytes = std::fs::read(path).map_err(|e| format!("history.csv cannot be read: {e}"))?;
    let text =
        String::from_utf8(bytes).map_err(|_| "history.csv is not valid UTF-8".to_string())?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    if text.trim().is_empty() {
        return Ok(true);
    }
    let rows = parse_csv(text).map_err(|e| format!("history.csv cannot be parsed: {e}"))?;
    let mut rows = rows.into_iter();
    let Some(header) = rows.next() else {
        return Ok(true);
    };
    let Some(source_idx) = header.iter().position(|h| h.trim() == "source") else {
        // Legacy layout without provenance: every row counts as protocol.
        return Ok(rows.all(|r| r.iter().all(|f| f.trim().is_empty())));
    };
    for row in rows {
        if row.iter().all(|f| f.trim().is_empty()) {
            continue;
        }
        match row.get(source_idx).map(|v| v.trim()) {
            Some("onchain") => {}
            _ => return Ok(false),
        }
    }
    Ok(true)
}

/// Mix-time directory check for a missing \x60cmtdata/commitments.json\x60.
///
/// Like [\x60is_unused_jm_data_dir\x60], except that a \x60history.csv\x60 holding only
/// chain-reconstructed (\x60source="onchain"\x60) rows, as JoinMarket writes after
/// a seed import, does not count as prior use. Everything else that shows
/// prior use still refuses: \x60cmtdata\x60 files or backups, the legacy
/// \x60coinjoin_history.csv\x60, other wallet files, and any non-\x60onchain\x60 row.
fn mix_init_allowed_for_missing_history(
    data_dir: &Path,
    wallet_file: &Path,
) -> std::result::Result<(), UsedDataDir> {
    let wallets_dir = data_dir.join(WALLETS);
    let parent = wallet_file.parent().ok_or_else(|| UsedDataDir {
        reason: "wallet file is not under the JoinMarket wallets directory".into(),
    })?;
    if !same_dir(parent, &wallets_dir) {
        return Err(UsedDataDir {
            reason: "wallet file is not under the JoinMarket wallets directory".into(),
        });
    }
    if lexists(&data_dir.join(LEGACY_HISTORY_FILENAME)) {
        return Err(UsedDataDir {
            reason: format!(
                "legacy CoinJoin history artifact present: {LEGACY_HISTORY_FILENAME}. {RESTORE_HINT}"
            ),
        });
    }
    if has_entries(&data_dir.join(CMTDATA), &[]) {
        return Err(UsedDataDir {
            reason: format!(
                "cmtdata already contains history, backups, or other artifacts. {RESTORE_HINT}"
            ),
        });
    }
    let ignored = ignored_wallet_names(wallet_file, true);
    let ignored_refs: Vec<&str> = ignored.iter().map(String::as_str).collect();
    if has_entries(&wallets_dir, &ignored_refs) {
        return Err(UsedDataDir {
            reason: format!("other wallet files or backups are present. {RESTORE_HINT}"),
        });
    }
    match history_csv_is_reconstructed_only(&data_dir.join(HISTORY_FILENAME)) {
        Ok(true) => Ok(()),
        Ok(false) => Err(UsedDataDir {
            reason: format!(
                "history.csv records JoinMarket CoinJoin or send activity from this installation (rows not marked source=onchain). {RESTORE_HINT}"
            ),
        }),
        Err(why) => Err(UsedDataDir {
            reason: format!("{why}. {RESTORE_HINT}"),
        }),
    }
}

/// Initialize empty commitment history only when the file is missing and the
/// data directory is unused. Never overwrites. Never invents a JSON file.
///
/// `init` must be the official JoinMarket step (`initialize_commitment_history`
/// / `create_commitment_history`). It is not called when the file already
/// exists or the directory is not unused.
pub fn ensure_commitment_history_if_unused(
    data_dir: &Path,
    wallet_file: &Path,
    mut init: impl FnMut(&Path) -> Result<()>,
) -> Result<CommitmentHistoryInit> {
    let history = commitments_path(data_dir);
    if lexists(&history) {
        validate_commitment_history_file(&history)?;
        return Ok(CommitmentHistoryInit::AlreadyPresent);
    }
    if let Err(used) = mix_init_allowed_for_missing_history(data_dir, wallet_file) {
        return Err(Error::JmApi(format!(
            "Commitment history is missing. Restore trusted history for previously used wallets. {}",
            used.reason
        )));
    }
    // Recheck immediately before the official create (JoinMarket also rechecks
    // after preparation). A newly appeared file must not be replaced, and the
    // directory must still be unused at the moment of creation.
    if lexists(&history) {
        validate_commitment_history_file(&history)?;
        return Ok(CommitmentHistoryInit::AlreadyPresent);
    }
    if let Err(used) = mix_init_allowed_for_missing_history(data_dir, wallet_file) {
        return Err(Error::JmApi(format!(
            "Commitment history is missing. Restore trusted history for previously used wallets. {}",
            used.reason
        )));
    }
    init(data_dir)?;
    if !lexists(&history) {
        return Err(Error::Process(
            "official init-commitment-history did not create commitments.json".into(),
        ));
    }
    validate_commitment_history_file(&history)?;
    Ok(CommitmentHistoryInit::Initialized)
}

/// Mix-time helper: official init only if history is missing and the directory
/// is unused. If history already exists, Mix may proceed.
pub fn ensure_commitment_history_for_mix(
    data_dir: &Path,
    walletname: &str,
) -> Result<CommitmentHistoryInit> {
    let wallet_file = jm_wallet_file(data_dir, walletname);
    ensure_commitment_history_if_unused(data_dir, &wallet_file, |dir| {
        run_official_init_commitment_history(dir).map(|_| ())
    })
}

/// Run the bundled official wrapper around `initialize_commitment_history`.
///
/// The wrapper refuses to touch an existing file. This function also refuses
/// to spawn the tool when the file already exists.
pub fn run_official_init_commitment_history(data_dir: &Path) -> Result<PathBuf> {
    let history = commitments_path(data_dir);
    if lexists(&history) {
        validate_commitment_history_file(&history)?;
        return Ok(history);
    }
    let python = find_portable_python()?;
    let script = find_init_script()?;
    let mut cmd = Command::new(&python);
    cmd.arg(&script).arg("--data-dir").arg(data_dir);
    // Scrubbed allowlist environment (C6): no inherited proxy/Python
    // injection vars or secrets reach the init script.
    let mut explicit: Vec<(String, String)> =
        vec![("JOINMARKET_DATA_DIR".into(), data_dir.display().to_string())];
    if let Some(jmw) = resolve_binary(RuntimeBinary::JmWalletd) {
        explicit.extend(portable_jmwalletd_env(&jmw));
    }
    cmd.env_clear();
    for (k, v) in crate::process::sanitized_child_env(&explicit) {
        cmd.env(k, v);
    }
    // python.exe is a console program; do not flash a console window.
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(crate::process::CREATE_NO_WINDOW);
    }
    let output = cmd.output().map_err(|e| {
        Error::Process(format!(
            "failed to run official init-commitment-history: {e}"
        ))
    })?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        let detail = if !stderr.trim().is_empty() {
            stderr.trim().to_string()
        } else {
            stdout.trim().chars().take(240).collect()
        };
        return Err(Error::Process(format!(
            "official init-commitment-history failed: {detail}"
        )));
    }
    Ok(history)
}

fn find_portable_python() -> Result<PathBuf> {
    // Environment overrides and developer-machine paths exist only in debug
    // builds. A release build resolves the interpreter solely inside the
    // bundled runtime tree, so setting an environment variable can never
    // turn Mix into arbitrary local code execution.
    #[cfg(debug_assertions)]
    if let Some(explicit) = std::env::var_os("PRIVACY_WALLET_PYTHON") {
        let p = PathBuf::from(explicit);
        if p.is_file() {
            return Ok(p);
        }
    }
    if let Some(jmw) = resolve_binary(RuntimeBinary::JmWalletd) {
        if let Some(root) = portable_runtime_root(&jmw) {
            for name in ["python.exe", "python", "python3"] {
                let p = root.join("python").join(name);
                if p.is_file() {
                    return Ok(p);
                }
            }
        }
    }
    #[cfg(debug_assertions)]
    {
        let well_known = PathBuf::from(r"C:\src\jmwalletd-runtime\python\python.exe");
        if well_known.is_file() {
            return Ok(well_known);
        }
    }
    Err(Error::BinaryNotFound(
        "portable Python for official init-commitment-history".into(),
    ))
}

fn find_init_script() -> Result<PathBuf> {
    #[cfg(debug_assertions)]
    if let Some(explicit) =
        std::env::var_os("PRIVACY_WALLET_INIT_COMMITMENT_HISTORY_SCRIPT")
    {
        let p = PathBuf::from(explicit);
        if p.is_file() {
            return Ok(p);
        }
    }
    let mut candidates: Vec<PathBuf> = Vec::new();
    // Bundled runtime tree first (the only release location).
    if let Some(jmw) = resolve_binary(RuntimeBinary::JmWalletd) {
        if let Some(root) = portable_runtime_root(&jmw) {
            candidates.push(root.join("scripts").join("jm-init-commitment-history.py"));
            candidates.push(root.join("jm-init-commitment-history.py"));
            // Layout where the portable runtime sits under runtime/bin.
            candidates.push(
                root.join("bin")
                    .join("jmwalletd-runtime")
                    .join("scripts")
                    .join("jm-init-commitment-history.py"),
            );
        }
    }
    // Bundled runtime beside the GUI executable (installer layout:
    // <install>\runtime\jmwalletd-runtime\scripts\...).
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            for base in [dir.to_path_buf(), dir.join("runtime")] {
                candidates.push(
                    base.join("jmwalletd-runtime")
                        .join("scripts")
                        .join("jm-init-commitment-history.py"),
                );
            }
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("scripts").join("jm-init-commitment-history.py"));
            #[cfg(debug_assertions)]
            if let Some(root) = dev_workspace_root(dir) {
                candidates.push(root.join("scripts").join("jm-init-commitment-history.py"));
            }
        }
    }
    #[cfg(debug_assertions)]
    {
        if let Ok(cwd) = std::env::current_dir() {
            if let Some(root) = dev_workspace_root(&cwd) {
                candidates.push(root.join("scripts").join("jm-init-commitment-history.py"));
            }
            candidates.push(cwd.join("scripts").join("jm-init-commitment-history.py"));
        }
        candidates.push(PathBuf::from(
            r"C:\src\velum-wallet\scripts\jm-init-commitment-history.py",
        ));
    }
    for p in candidates {
        if p.is_file() {
            return Ok(p);
        }
    }
    Err(Error::BinaryNotFound(
        "jm-init-commitment-history.py".into(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tempfile::TempDir;

    fn data_layout(tmp: &TempDir, walletname: &str) -> (PathBuf, PathBuf) {
        let data = tmp.path().to_path_buf();
        fs::create_dir_all(data.join(WALLETS)).unwrap();
        let wallet = jm_wallet_file(&data, walletname);
        fs::write(&wallet, b"wallet").unwrap();
        (data, wallet)
    }

    #[test]
    fn unused_dir_with_only_this_wallet_is_unused() {
        let tmp = TempDir::new().unwrap();
        let (data, wallet) = data_layout(&tmp, DEFAULT_JM_WALLETNAME);
        assert!(is_unused_jm_data_dir(&data, &wallet, true).is_ok());
    }

    #[test]
    fn history_csv_means_not_unused() {
        let tmp = TempDir::new().unwrap();
        let (data, wallet) = data_layout(&tmp, DEFAULT_JM_WALLETNAME);
        fs::write(data.join(HISTORY_FILENAME), b"rows").unwrap();
        let err = is_unused_jm_data_dir(&data, &wallet, true).unwrap_err();
        assert!(err.reason.contains("history.csv"));
    }

    #[test]
    fn legacy_coinjoin_history_means_not_unused() {
        let tmp = TempDir::new().unwrap();
        let (data, wallet) = data_layout(&tmp, DEFAULT_JM_WALLETNAME);
        fs::write(data.join(LEGACY_HISTORY_FILENAME), b"rows").unwrap();
        let err = is_unused_jm_data_dir(&data, &wallet, true).unwrap_err();
        assert!(err.reason.contains("coinjoin_history.csv"));
    }

    #[test]
    fn other_wallet_file_means_not_unused() {
        let tmp = TempDir::new().unwrap();
        let (data, wallet) = data_layout(&tmp, DEFAULT_JM_WALLETNAME);
        fs::write(data.join(WALLETS).join("old.jmdat"), b"other").unwrap();
        assert!(is_unused_jm_data_dir(&data, &wallet, true).is_err());
    }

    #[test]
    fn hidden_wallet_backup_means_not_unused() {
        let tmp = TempDir::new().unwrap();
        let (data, wallet) = data_layout(&tmp, DEFAULT_JM_WALLETNAME);
        fs::write(data.join(WALLETS).join(".privacy-wallet"), b"backup").unwrap();
        assert!(is_unused_jm_data_dir(&data, &wallet, true).is_err());
    }

    #[test]
    fn corrupt_commitments_backup_means_not_unused() {
        let tmp = TempDir::new().unwrap();
        let (data, wallet) = data_layout(&tmp, DEFAULT_JM_WALLETNAME);
        fs::create_dir_all(data.join(CMTDATA)).unwrap();
        fs::write(data.join(CMTDATA).join("commitments.json.corrupt.1"), b"{}").unwrap();
        let err = is_unused_jm_data_dir(&data, &wallet, true).unwrap_err();
        assert!(err.reason.contains("cmtdata"));
    }

    #[test]
    fn generated_wallets_dir_means_not_unused() {
        let tmp = TempDir::new().unwrap();
        let (data, wallet) = data_layout(&tmp, DEFAULT_JM_WALLETNAME);
        fs::create_dir_all(data.join(CMTDATA).join("generated-wallets")).unwrap();
        fs::write(
            data.join(CMTDATA).join("generated-wallets").join("proof"),
            b"x",
        )
        .unwrap();
        assert!(is_unused_jm_data_dir(&data, &wallet, true).is_err());
    }

    #[test]
    fn init_is_skipped_when_commitments_already_exist() {
        let tmp = TempDir::new().unwrap();
        let (data, wallet) = data_layout(&tmp, DEFAULT_JM_WALLETNAME);
        fs::create_dir_all(data.join(CMTDATA)).unwrap();
        fs::write(commitments_path(&data), b"{\"used\": [], \"external\": {}}\n").unwrap();
        let called = AtomicUsize::new(0);
        let outcome = ensure_commitment_history_if_unused(&data, &wallet, |_| {
            called.fetch_add(1, Ordering::SeqCst);
            Ok(())
        })
        .unwrap();
        assert_eq!(outcome, CommitmentHistoryInit::AlreadyPresent);
        assert_eq!(called.load(Ordering::SeqCst), 0);
        // Official tool must not be given a chance to overwrite.
        let body = fs::read_to_string(commitments_path(&data)).unwrap();
        assert!(body.contains("\"used\""));
    }

    #[test]
    fn init_is_refused_when_directory_is_not_unused() {
        let tmp = TempDir::new().unwrap();
        let (data, wallet) = data_layout(&tmp, DEFAULT_JM_WALLETNAME);
        fs::write(data.join(LEGACY_HISTORY_FILENAME), b"prior").unwrap();
        let called = AtomicUsize::new(0);
        let err = ensure_commitment_history_if_unused(&data, &wallet, |_| {
            called.fetch_add(1, Ordering::SeqCst);
            Ok(())
        })
        .unwrap_err();
        assert_eq!(called.load(Ordering::SeqCst), 0);
        let msg = err.to_string();
        assert!(msg.contains("Restore trusted history"), "{msg}");
        assert!(!lexists(&commitments_path(&data)));
    }

    #[test]
    fn init_runs_only_when_missing_and_unused() {
        let tmp = TempDir::new().unwrap();
        let (data, wallet) = data_layout(&tmp, DEFAULT_JM_WALLETNAME);
        let called = AtomicUsize::new(0);
        let outcome = ensure_commitment_history_if_unused(&data, &wallet, |dir| {
            called.fetch_add(1, Ordering::SeqCst);
            assert_eq!(dir, data.as_path());
            fs::create_dir_all(dir.join(CMTDATA)).unwrap();
            // Official schema without generated_wallets_only (recovered seed).
            fs::write(
                commitments_path(dir),
                b"{\"used\": [], \"external\": {}}\n",
            )
            .unwrap();
            Ok(())
        })
        .unwrap();
        assert_eq!(outcome, CommitmentHistoryInit::Initialized);
        assert_eq!(called.load(Ordering::SeqCst), 1);
        let body = fs::read_to_string(commitments_path(&data)).unwrap();
        assert!(body.contains("\"used\""));
        assert!(!body.contains("generated_wallets_only"));
    }

    #[test]
    fn wallet_file_outside_wallets_dir_is_not_unused() {
        let tmp = TempDir::new().unwrap();
        let data = tmp.path().to_path_buf();
        fs::create_dir_all(data.join(WALLETS)).unwrap();
        let outsider = tmp.path().join("elsewhere");
        fs::write(&outsider, b"x").unwrap();
        assert!(is_unused_jm_data_dir(&data, &outsider, true).is_err());
    }
    #[test]
    fn corrupt_empty_or_wrong_schema_history_refuses_mix() {
        for body in [
            &b""[..],
            b"not json",
            b"{}",
            b"{\"used\": {}}",
            b"{\"used\": [], \"external\": []}",
            b"[]",
        ] {
            let tmp = TempDir::new().unwrap();
            let (data, wallet) = data_layout(&tmp, DEFAULT_JM_WALLETNAME);
            fs::create_dir_all(data.join(CMTDATA)).unwrap();
            fs::write(commitments_path(&data), body).unwrap();
            let called = AtomicUsize::new(0);
            let err = ensure_commitment_history_if_unused(&data, &wallet, |_| {
                called.fetch_add(1, Ordering::SeqCst);
                Ok(())
            })
            .unwrap_err();
            assert_eq!(called.load(Ordering::SeqCst), 0);
            assert!(err.to_string().contains("Restore trusted history"), "{err}");
        }
    }

    #[test]
    fn directory_in_place_of_history_refuses_mix() {
        let tmp = TempDir::new().unwrap();
        let (data, wallet) = data_layout(&tmp, DEFAULT_JM_WALLETNAME);
        fs::create_dir_all(commitments_path(&data)).unwrap();
        assert!(ensure_commitment_history_if_unused(&data, &wallet, |_| Ok(())).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_history_refuses_mix() {
        let tmp = TempDir::new().unwrap();
        let (data, wallet) = data_layout(&tmp, DEFAULT_JM_WALLETNAME);
        fs::create_dir_all(data.join(CMTDATA)).unwrap();
        let target = tmp.path().join("elsewhere.json");
        fs::write(&target, b"{\"used\": [], \"external\": {}}").unwrap();
        std::os::unix::fs::symlink(&target, commitments_path(&data)).unwrap();
        assert!(ensure_commitment_history_if_unused(&data, &wallet, |_| Ok(())).is_err());
    }

    #[test]
    fn init_that_creates_corrupt_history_is_refused() {
        let tmp = TempDir::new().unwrap();
        let (data, wallet) = data_layout(&tmp, DEFAULT_JM_WALLETNAME);
        let err = ensure_commitment_history_if_unused(&data, &wallet, |dir| {
            fs::create_dir_all(dir.join(CMTDATA)).unwrap();
            fs::write(commitments_path(dir), b"{}").unwrap();
            Ok(())
        })
        .unwrap_err();
        assert!(err.to_string().contains("Restore trusted history"), "{err}");
    }

    const JM_HEADER: &str = "timestamp,completed_at,role,success,confirmations,txid,cj_amount,source_mixdepth,destination_address,source_addresses,source\n";

    fn official_init_stub(dir: &Path) -> Result<()> {
        fs::create_dir_all(dir.join(CMTDATA)).unwrap();
        fs::write(commitments_path(dir), b"{\"used\": [], \"external\": {}}\n").unwrap();
        Ok(())
    }

    #[test]
    fn imported_seed_with_onchain_only_history_is_initialized() {
        let tmp = TempDir::new().unwrap();
        let (data, wallet) = data_layout(&tmp, DEFAULT_JM_WALLETNAME);
        let csv = format!(
            "{JM_HEADER}2026-01-01T00:00:00,,deposit,True,3,aa,50000,0,tb1qexample,\"tb1qsrc,tb1qsrc2\",onchain\n2026-01-02T00:00:00,,taker,True,2,bb,100000,0,tb1qexample,,onchain\n"
        );
        fs::write(data.join(HISTORY_FILENAME), csv).unwrap();
        let called = AtomicUsize::new(0);
        let outcome = ensure_commitment_history_if_unused(&data, &wallet, |dir| {
            called.fetch_add(1, Ordering::SeqCst);
            official_init_stub(dir)
        })
        .unwrap();
        assert_eq!(outcome, CommitmentHistoryInit::Initialized);
        assert_eq!(called.load(Ordering::SeqCst), 1);
        // The reconstructed history itself is left untouched.
        assert!(fs::read_to_string(data.join(HISTORY_FILENAME))
            .unwrap()
            .contains("onchain"));
    }

    #[test]
    fn imported_seed_with_empty_or_header_only_history_is_initialized() {
        for csv in ["", "\n", JM_HEADER, "\u{feff}timestamp,role,source\r\n"] {
            let tmp = TempDir::new().unwrap();
            let (data, wallet) = data_layout(&tmp, DEFAULT_JM_WALLETNAME);
            fs::write(data.join(HISTORY_FILENAME), csv.as_bytes()).unwrap();
            let outcome =
                ensure_commitment_history_if_unused(&data, &wallet, official_init_stub).unwrap();
            assert_eq!(outcome, CommitmentHistoryInit::Initialized, "{csv:?}");
        }
    }

    #[test]
    fn protocol_coinjoin_row_in_history_still_refuses_init() {
        for bad in [
            format!("{JM_HEADER}t,,deposit,True,3,aa,1,0,x,,onchain\nt,,taker,True,2,bb,1,0,x,,protocol\n"),
            // Legacy rows without provenance default to protocol.
            format!("{JM_HEADER}t,,maker,True,2,bb,1,0,x,,\n"),
            // Legacy header without a source column.
            "timestamp,role,success,txid\nt,taker,True,bb\n".to_string(),
            "timestamp,role,success,txid\nrows\n".to_string(),
            // Unterminated quote: unparsable files fail closed.
            format!("{JM_HEADER}t,,taker,True,2,\"bb,1,0,x,,onchain\n"),
        ] {
            let tmp = TempDir::new().unwrap();
            let (data, wallet) = data_layout(&tmp, DEFAULT_JM_WALLETNAME);
            fs::write(data.join(HISTORY_FILENAME), bad.as_bytes()).unwrap();
            let called = AtomicUsize::new(0);
            let err = ensure_commitment_history_if_unused(&data, &wallet, |_| {
                called.fetch_add(1, Ordering::SeqCst);
                Ok(())
            })
            .unwrap_err();
            assert_eq!(called.load(Ordering::SeqCst), 0, "{bad:?}");
            let msg = err.to_string();
            assert!(msg.contains("Restore"), "{msg}");
            assert!(!lexists(&commitments_path(&data)));
        }
    }

    #[test]
    fn onchain_history_with_cmtdata_backup_still_refuses_init() {
        let tmp = TempDir::new().unwrap();
        let (data, wallet) = data_layout(&tmp, DEFAULT_JM_WALLETNAME);
        fs::write(
            data.join(HISTORY_FILENAME),
            format!("{JM_HEADER}t,,taker,True,2,bb,1,0,x,,onchain\n"),
        )
        .unwrap();
        fs::create_dir_all(data.join(CMTDATA)).unwrap();
        fs::write(data.join(CMTDATA).join("commitments.json.bak"), b"{}").unwrap();
        let called = AtomicUsize::new(0);
        let err = ensure_commitment_history_if_unused(&data, &wallet, |_| {
            called.fetch_add(1, Ordering::SeqCst);
            Ok(())
        })
        .unwrap_err();
        assert_eq!(called.load(Ordering::SeqCst), 0);
        assert!(err.to_string().contains("cmtdata"), "{err}");
    }

    #[test]
    fn onchain_history_never_overwrites_existing_commitments() {
        let tmp = TempDir::new().unwrap();
        let (data, wallet) = data_layout(&tmp, DEFAULT_JM_WALLETNAME);
        fs::write(data.join(HISTORY_FILENAME), JM_HEADER).unwrap();
        fs::create_dir_all(data.join(CMTDATA)).unwrap();
        let body = b"{\"used\": [\"abc\"], \"external\": {}}\n";
        fs::write(commitments_path(&data), body).unwrap();
        let outcome = ensure_commitment_history_if_unused(&data, &wallet, |_| {
            panic!("init must not run when commitments.json exists")
        })
        .unwrap();
        assert_eq!(outcome, CommitmentHistoryInit::AlreadyPresent);
        assert_eq!(fs::read(commitments_path(&data)).unwrap(), body);
    }

    #[test]
    fn jmdat_wallet_filename_alias_is_same_wallet() {
        // Daemon wallet named without suffix, file stored as <name>.jmdat.
        let tmp = TempDir::new().unwrap();
        let data = tmp.path().to_path_buf();
        fs::create_dir_all(data.join(WALLETS)).unwrap();
        fs::write(data.join(WALLETS).join("privacy-wallet.jmdat"), b"wallet").unwrap();
        let wallet = jm_wallet_file(&data, DEFAULT_JM_WALLETNAME);
        assert!(is_unused_jm_data_dir(&data, &wallet, true).is_ok());
        let outcome =
            ensure_commitment_history_if_unused(&data, &wallet, official_init_stub).unwrap();
        assert_eq!(outcome, CommitmentHistoryInit::Initialized);

        // And the reverse spelling.
        let tmp2 = TempDir::new().unwrap();
        let data2 = tmp2.path().to_path_buf();
        fs::create_dir_all(data2.join(WALLETS)).unwrap();
        fs::write(data2.join(WALLETS).join("privacy-wallet"), b"wallet").unwrap();
        let wallet2 = jm_wallet_file(&data2, "privacy-wallet.jmdat");
        assert!(is_unused_jm_data_dir(&data2, &wallet2, true).is_ok());

        // A genuinely different wallet still counts as prior use.
        fs::write(data.join(WALLETS).join("other.jmdat"), b"other").unwrap();
        assert!(is_unused_jm_data_dir(&data, &wallet, true).is_err());
        assert_eq!(
            wallet_file_aliases("privacy-wallet"),
            vec![
                "privacy-wallet".to_string(),
                "privacy-wallet.jmdat".to_string()
            ]
        );
    }

    #[test]
    fn csv_parser_handles_quotes_and_crlf() {
        let rows = parse_csv("a,b,source\r\n\"x,y\",\"q\"\"z\",onchain\r\n").unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[1], vec!["x,y", "q\"z", "onchain"]);
        assert!(parse_csv("a,\"unterminated").is_err());
    }
}

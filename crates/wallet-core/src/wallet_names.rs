//! Wallet file naming for multi-wallet support.
//!
//! Local encrypted wallets live as `<name>.wallet` under the wallets directory.
//! The legacy file `default.wallet` remains valid. JoinMarket daemon wallet
//! names stay separate: the legacy default maps to [`DEFAULT_JM_WALLETNAME`]
//! so existing Signet JM data keeps working; other local names use the same
//! stem as the JM walletname. That stem is therefore reserved as a local
//! name: a wallet literally named `privacy-wallet` would collide with the
//! default wallet's JoinMarket wallet, so it is rejected (case-insensitively).

use std::fs;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::commitment_history::DEFAULT_JM_WALLETNAME;
use crate::gui_api::{GuiError, GuiErrorKind};
use crate::wallet_file::WalletFileHeader;

/// Legacy / first-wallet local name (`default.wallet`).
pub const DEFAULT_WALLET_NAME: &str = "default";

/// Filename extension for local encrypted wallet files.
pub const WALLET_FILE_EXT: &str = "wallet";

const NAME_MIN: usize = 1;
const NAME_MAX: usize = 32;

/// One row in the pre-unlock wallet chooser (secret-free).
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct WalletListEntry {
    pub name: String,
    pub network: Option<String>,
    pub address_type: Option<String>,
    pub mixdepth_count: Option<u32>,
}

/// Normalize and validate a wallet name for filesystem use.
///
/// Rules: 1–32 chars, ASCII letters/digits plus `_` and `-`, must start with
/// alphanumeric, no path separators or dots (blocks traversal and extensions).
pub fn validate_wallet_name(raw: &str) -> Result<String, GuiError> {
    let name = raw.trim();
    if name.len() < NAME_MIN || name.len() > NAME_MAX {
        return Err(GuiError::invalid(
            "Wallet name must be 1–32 characters (letters, numbers, hyphen, underscore).",
        ));
    }
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return Err(GuiError::invalid("Wallet name is required."));
    };
    if !first.is_ascii_alphanumeric() {
        return Err(GuiError::invalid(
            "Wallet name must start with a letter or number.",
        ));
    }
    for c in chars {
        if !(c.is_ascii_alphanumeric() || c == '-' || c == '_') {
            return Err(GuiError::invalid(
                "Wallet name may only use letters, numbers, hyphen, and underscore.",
            ));
        }
    }
    if name.contains("..") || name.contains('/') || name.contains('\\') {
        return Err(GuiError::invalid("Wallet name is not allowed."));
    }
    // Reject Windows device names (con/prn/aux/nul/com0-9/lpt0-9, plus the
    // superscript variants Windows also treats as devices are already
    // excluded by the ASCII charset above).
    let lower = name.to_ascii_lowercase();
    let device = matches!(lower.as_str(), "con" | "prn" | "aux" | "nul")
        || ((lower.starts_with("com") || lower.starts_with("lpt"))
            && lower.len() == 4
            && lower.as_bytes()[3].is_ascii_digit());
    if device {
        return Err(GuiError::invalid("Wallet name is not allowed."));
    }
    // Reserved: this is the JoinMarket walletname of the legacy `default`
    // wallet. Accepting it as a local name would map two distinct local
    // wallets onto one daemon wallet.
    if lower == DEFAULT_JM_WALLETNAME {
        return Err(GuiError::invalid(
            "That wallet name is reserved — choose another name.",
        ));
    }
    Ok(name.to_string())
}

/// Local encrypted file name for a validated wallet name (`default` → `default.wallet`).
pub fn wallet_file_name(name: &str) -> String {
    format!("{name}.{WALLET_FILE_EXT}")
}

/// Absolute path to a named wallet file under `wallet_dir`.
pub fn wallet_path_in(wallet_dir: &Path, name: &str) -> Result<PathBuf, GuiError> {
    let name = validate_wallet_name(name)?;
    let path = wallet_dir.join(wallet_file_name(&name));
    // Defense in depth: resolved path must stay under wallet_dir.
    let parent = path.parent().ok_or_else(|| GuiError::invalid("Wallet name is not allowed."))?;
    if parent != wallet_dir {
        return Err(GuiError::invalid("Wallet name is not allowed."));
    }
    Ok(path)
}

/// JoinMarket daemon walletname for a local wallet name.
///
/// `default` keeps [`DEFAULT_JM_WALLETNAME`] (`privacy-wallet`) for migration.
/// Other names use the local stem so each local wallet maps to its own JM file.
pub fn jm_walletname_for(local_name: &str) -> Result<String, GuiError> {
    let name = validate_wallet_name(local_name)?;
    if name == DEFAULT_WALLET_NAME {
        Ok(DEFAULT_JM_WALLETNAME.to_string())
    } else {
        Ok(name)
    }
}

/// Reject `name` if an existing wallet file differs only by case
/// (`Travel` after `travel`): they collide on case-insensitive filesystems
/// and would map to JoinMarket names differing only by case.
pub fn ensure_no_case_collision(wallet_dir: &Path, name: &str) -> Result<(), GuiError> {
    let name = validate_wallet_name(name)?;
    if !wallet_dir.exists() {
        return Ok(());
    }
    let rd = fs::read_dir(wallet_dir).map_err(|_| {
        GuiError::new(
            GuiErrorKind::Storage,
            "Could not read the wallets folder.",
        )
    })?;
    for entry in rd.flatten() {
        let path = entry.path();
        if path.extension().and_then(|x| x.to_str()) != Some(WALLET_FILE_EXT) {
            continue;
        }
        if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
            if stem != name && stem.eq_ignore_ascii_case(&name) {
                return Err(GuiError::invalid(
                    "A wallet with a name differing only by letter case already exists — choose another name.",
                ));
            }
        }
    }
    Ok(())
}

/// True if `dir` contains at least one `*.wallet` file.
pub fn dir_has_wallet_file(dir: &Path) -> bool {
    let Ok(rd) = fs::read_dir(dir) else {
        return false;
    };
    rd.flatten().any(|e| {
        let path = e.path();
        path.extension().and_then(|x| x.to_str()) == Some(WALLET_FILE_EXT)
            && path.is_file()
    })
}

/// List `*.wallet` files in `wallet_dir` (sorted by name). Peeks public headers.
pub fn list_wallet_entries(wallet_dir: &Path) -> Result<Vec<WalletListEntry>, GuiError> {
    if !wallet_dir.exists() {
        return Ok(Vec::new());
    }
    // Coarse error: never echo filesystem paths / OS error detail to the UI.
    let rd = fs::read_dir(wallet_dir).map_err(|_| {
        GuiError::new(GuiErrorKind::Storage, "Could not read the wallets folder.")
    })?;
    let mut out = Vec::new();
    for entry in rd.flatten() {
        if out.len() >= 256 {
            break;
        }
        let path = entry.path();
        // Do not follow symlinks out of the wallets folder when peeking.
        let is_plain_file = entry
            .file_type()
            .map(|ft| ft.is_file())
            .unwrap_or(false);
        if path.extension().and_then(|x| x.to_str()) != Some(WALLET_FILE_EXT) || !is_plain_file {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        // Skip files whose stem would not round-trip validation (ignore junk).
        let Ok(name) = validate_wallet_name(stem) else {
            continue;
        };
        let (network, address_type, mixdepth_count) = match WalletFileHeader::peek_public(&path) {
            Ok(info) => (
                Some(info.network),
                Some(info.address_type.label().to_string()),
                Some(info.mixdepth_count),
            ),
            Err(_) => (None, None, None),
        };
        out.push(WalletListEntry {
            name,
            network,
            address_type,
            mixdepth_count,
        });
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn validate_accepts_sane_names_and_rejects_traversal() {
        assert_eq!(validate_wallet_name("default").unwrap(), "default");
        assert_eq!(validate_wallet_name(" Travel_1 ").unwrap(), "Travel_1");
        assert!(validate_wallet_name("").is_err());
        assert!(validate_wallet_name("../etc").is_err());
        assert!(validate_wallet_name("a/b").is_err());
        assert!(validate_wallet_name("a\\b").is_err());
        assert!(validate_wallet_name(".hidden").is_err());
        assert!(validate_wallet_name("has space").is_err());
        assert!(validate_wallet_name("a.b").is_err());
        assert!(validate_wallet_name(&"x".repeat(33)).is_err());
    }

    #[test]
    fn jm_mapping_keeps_default_as_privacy_wallet() {
        assert_eq!(jm_walletname_for("default").unwrap(), DEFAULT_JM_WALLETNAME);
        assert_eq!(jm_walletname_for("travel").unwrap(), "travel");
    }

    #[test]
    fn list_finds_default_and_named_wallets() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path();
        assert!(list_wallet_entries(dir).unwrap().is_empty());
        fs::write(dir.join("default.wallet"), b"x").unwrap();
        fs::write(dir.join("travel.wallet"), b"y").unwrap();
        fs::write(dir.join("ignore.txt"), b"z").unwrap();
        fs::write(dir.join("bad..wallet"), b"no").unwrap(); // invalid stem skipped if validate fails
        let list = list_wallet_entries(dir).unwrap();
        let names: Vec<_> = list.iter().map(|e| e.name.as_str()).collect();
        assert!(names.contains(&"default"));
        assert!(names.contains(&"travel"));
        assert!(dir_has_wallet_file(dir));
    }

    #[test]
    fn reserved_and_device_names_rejected() {
        // D7: would collide with the default wallet's JoinMarket name.
        assert!(validate_wallet_name("privacy-wallet").is_err());
        assert!(validate_wallet_name("Privacy-Wallet").is_err());
        assert!(jm_walletname_for("privacy-wallet").is_err());
        // Mapping stays injective over accepted names.
        assert_ne!(
            jm_walletname_for("default").unwrap(),
            jm_walletname_for("travel").unwrap()
        );
        for name in ["con", "PRN", "aux", "nul", "com0", "com2", "com9", "lpt1", "lpt9"] {
            assert!(validate_wallet_name(name).is_err(), "{name}");
        }
        for name in ["com10", "lptx", "console", "privacy-wallet-2"] {
            assert!(validate_wallet_name(name).is_ok(), "{name}");
        }
    }

    #[test]
    fn case_collision_rejected() {
        let tmp = TempDir::new().unwrap();
        fs::write(tmp.path().join("travel.wallet"), b"x").unwrap();
        assert!(ensure_no_case_collision(tmp.path(), "Travel").is_err());
        assert!(ensure_no_case_collision(tmp.path(), "travel").is_ok());
        assert!(ensure_no_case_collision(tmp.path(), "other").is_ok());
    }

    #[test]
    fn wallet_path_stays_under_dir() {
        let tmp = TempDir::new().unwrap();
        let p = wallet_path_in(tmp.path(), "default").unwrap();
        assert_eq!(p, tmp.path().join("default.wallet"));
        assert!(wallet_path_in(tmp.path(), "../x").is_err());
    }
}

//! Encrypted per-wallet coin labels (`<wallet>.labels.enc`).
//!
//! Replaces unencrypted WebView2 `localStorage` coin labels so UTXO outpoints
//! (`txid:vout`) and user-entered privacy labels (e.g. exchange or counterparty
//! names) are never stored in plaintext on disk, are unreadable while the
//! wallet is locked, and are strictly isolated per wallet and network.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use bitcoin::hashes::{sha256, Hash, HashEngine};
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{ChaCha20Poly1305, Nonce};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::error::{Error, Result};
use crate::wallet_file::UnlockedWallet;

const LABELS_FILE_VERSION: u32 = 1;
const NONCE_LEN: usize = 12;
const MAX_LABELS_FILE_BYTES: u64 = 256 * 1024;
const MAX_LABELS: usize = 2000;
const MAX_LABEL_CHARS: usize = 80;

#[derive(Debug, Serialize, Deserialize)]
struct EncryptedLabelsFile {
    version: u32,
    nonce_hex: String,
    ciphertext_hex: String,
}

/// Sidecar path beside `<name>.wallet`: `<name>.labels.enc`.
pub fn labels_path(wallet_path: &Path) -> PathBuf {
    let stem = wallet_path
        .file_stem()
        .unwrap_or_else(|| std::ffi::OsStr::new("wallet"));
    let mut name = stem.to_os_string();
    name.push(".labels.enc");
    wallet_path.with_file_name(name)
}

/// Validate and normalize a `txid:vout` coin key.
pub fn normalize_utxo_key(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let (txid, vout) = trimmed.split_once(':')?;
    if !crate::addresses::is_valid_txid(txid) {
        return None;
    }
    let vout_num: u32 = vout.parse().ok()?;
    Some(format!("{}:{vout_num}", txid.to_ascii_lowercase()))
}

/// Normalize a user label (trim, strip control chars, cap to 80 chars).
pub fn sanitize_label(raw: &str) -> String {
    raw.trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_LABEL_CHARS)
        .collect::<String>()
        .trim()
        .to_string()
}

fn derive_labels_key(wallet: &UnlockedWallet) -> Zeroizing<[u8; 32]> {
    let phrase = wallet.mnemonic.phrase_zeroizing();
    let mut engine = sha256::Hash::engine();
    engine.input(b"velum-coin-labels-key-v1|");
    engine.input(wallet.network.to_string().as_bytes());
    engine.input(b"|");
    engine.input(phrase.as_bytes());
    engine.input(b"|");
    engine.input(wallet.bip39_passphrase_value().as_bytes());
    let digest = sha256::Hash::from_engine(engine);
    Zeroizing::new(digest.to_byte_array())
}

fn labels_aad(wallet: &UnlockedWallet) -> Vec<u8> {
    format!("velum-coin-labels-v1|{}", wallet.network).into_bytes()
}

fn hex_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

fn hex_decode(text: &str) -> Result<Vec<u8>> {
    if text.len() % 2 != 0 {
        return Err(Error::Format);
    }
    let mut out = Vec::with_capacity(text.len() / 2);
    let bytes = text.as_bytes();
    for pair in bytes.chunks_exact(2) {
        let s = std::str::from_utf8(pair).map_err(|_| Error::Format)?;
        let val = u8::from_str_radix(s, 16).map_err(|_| Error::Format)?;
        out.push(val);
    }
    Ok(out)
}

/// Load and decrypt per-wallet coin labels. Returns an empty map if the sidecar
/// does not exist yet.
pub fn load_coin_labels(
    wallet_path: &Path,
    wallet: &UnlockedWallet,
) -> Result<BTreeMap<String, String>> {
    let path = labels_path(wallet_path);
    let meta = match std::fs::symlink_metadata(&path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
        Err(e) => return Err(Error::Io(e)),
    };
    if !meta.file_type().is_file() || meta.len() > MAX_LABELS_FILE_BYTES {
        return Err(Error::Format);
    }
    let mut raw = Vec::new();
    std::fs::File::open(&path)?
        .take(MAX_LABELS_FILE_BYTES + 1)
        .read_to_end(&mut raw)?;
    if raw.len() as u64 > MAX_LABELS_FILE_BYTES {
        return Err(Error::Format);
    }
    let env: EncryptedLabelsFile = serde_json::from_slice(&raw).map_err(|_| Error::Format)?;
    if env.version != LABELS_FILE_VERSION || env.nonce_hex.len() != NONCE_LEN * 2 {
        return Err(Error::Format);
    }
    let nonce_bytes = hex_decode(&env.nonce_hex)?;
    let ciphertext = hex_decode(&env.ciphertext_hex)?;
    let key = derive_labels_key(wallet);
    let cipher = ChaCha20Poly1305::new_from_slice(&*key).map_err(|_| Error::Format)?;
    let aad = labels_aad(wallet);
    let plaintext = Zeroizing::new(
        cipher
            .decrypt(
                Nonce::from_slice(&nonce_bytes),
                Payload {
                    msg: &ciphertext,
                    aad: &aad,
                },
            )
            .map_err(|_| Error::Decryption)?,
    );
    let decoded: BTreeMap<String, String> =
        serde_json::from_slice(&plaintext).map_err(|_| Error::Format)?;
    let mut clean = BTreeMap::new();
    for (k, v) in decoded {
        if clean.len() >= MAX_LABELS {
            break;
        }
        if let Some(norm_k) = normalize_utxo_key(&k) {
            let norm_v = sanitize_label(&v);
            if !norm_v.is_empty() {
                clean.insert(norm_k, norm_v);
            }
        }
    }
    Ok(clean)
}

/// Encrypt and atomically write per-wallet coin labels with owner-only permissions.
pub fn save_coin_labels(
    wallet_path: &Path,
    wallet: &UnlockedWallet,
    labels: &BTreeMap<String, String>,
) -> Result<()> {
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let path = labels_path(wallet_path);
    if let Ok(meta) = std::fs::symlink_metadata(&path) {
        if !meta.file_type().is_file() {
            return Err(Error::Format);
        }
    }
    let mut clean = BTreeMap::new();
    for (k, v) in labels {
        if clean.len() >= MAX_LABELS {
            break;
        }
        if let Some(norm_k) = normalize_utxo_key(k) {
            let norm_v = sanitize_label(v);
            if !norm_v.is_empty() {
                clean.insert(norm_k, norm_v);
            }
        }
    }
    let plaintext = Zeroizing::new(serde_json::to_vec(&clean).map_err(|_| Error::Format)?);
    let mut nonce_bytes = [0u8; NONCE_LEN];
    rand::thread_rng().fill_bytes(&mut nonce_bytes);
    let key = derive_labels_key(wallet);
    let cipher = ChaCha20Poly1305::new_from_slice(&*key).map_err(|_| Error::Format)?;
    let aad = labels_aad(wallet);
    let ciphertext = cipher
        .encrypt(
            Nonce::from_slice(&nonce_bytes),
            Payload {
                msg: &plaintext,
                aad: &aad,
            },
        )
        .map_err(|_| Error::Format)?;
    let env = EncryptedLabelsFile {
        version: LABELS_FILE_VERSION,
        nonce_hex: hex_encode(&nonce_bytes),
        ciphertext_hex: hex_encode(&ciphertext),
    };
    let encoded = serde_json::to_vec(&env).map_err(|_| Error::Format)?;
    if encoded.len() as u64 > MAX_LABELS_FILE_BYTES {
        return Err(Error::Format);
    }

    let name = path
        .file_name()
        .unwrap_or_else(|| std::ffi::OsStr::new("labels.enc"))
        .to_string_lossy()
        .into_owned();
    let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = path.with_file_name(format!(".{name}.tmp-{}-{n}", std::process::id()));
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts.open(&tmp)?;
    let write_res = file.write_all(&encoded).and_then(|_| file.sync_all());
    drop(file);
    if let Err(e) = write_res {
        let _ = std::fs::remove_file(&tmp);
        return Err(Error::Io(e));
    }
    crate::process::restrict_file_permissions(&tmp);
    if let Err(e) = std::fs::rename(&tmp, &path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(Error::Io(e));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::seed::MnemonicLength;
    use bitcoin::Network;
    use tempfile::TempDir;

    fn test_wallet(dir: &Path, name: &str, network: Network) -> (PathBuf, UnlockedWallet) {
        let path = dir.join(name);
        let w = UnlockedWallet::create(
            &path,
            "strong-test-password-123",
            MnemonicLength::Words12,
            network,
            5,
        )
        .unwrap();
        (path, w)
    }

    #[test]
    fn roundtrip_encrypts_outpoints_and_labels() {
        let tmp = TempDir::new().unwrap();
        let (wpath, w) = test_wallet(tmp.path(), "default.wallet", Network::Signet);
        let utxo = format!("{}:0", "a".repeat(64));
        let mut map = BTreeMap::new();
        map.insert(utxo.clone(), "Exchange KYC deposit".into());
        save_coin_labels(&wpath, &w, &map).unwrap();

        let disk = std::fs::read_to_string(labels_path(&wpath)).unwrap();
        assert!(!disk.contains("Exchange KYC deposit"));
        assert!(!disk.contains(&"a".repeat(64)));

        let loaded = load_coin_labels(&wpath, &w).unwrap();
        assert_eq!(loaded.get(&utxo).map(String::as_str), Some("Exchange KYC deposit"));
    }

    #[test]
    fn wrong_wallet_cannot_decrypt_labels() {
        let tmp = TempDir::new().unwrap();
        let (wpath, w1) = test_wallet(tmp.path(), "w1.wallet", Network::Signet);
        let (_wpath2, w2) = test_wallet(tmp.path(), "w2.wallet", Network::Signet);
        let mut map = BTreeMap::new();
        map.insert(format!("{}:1", "b".repeat(64)), "Salary".into());
        save_coin_labels(&wpath, &w1, &map).unwrap();
        assert!(matches!(load_coin_labels(&wpath, &w2), Err(Error::Decryption)));
    }

    #[test]
    fn empty_or_invalid_entries_are_dropped() {
        let tmp = TempDir::new().unwrap();
        let (wpath, w) = test_wallet(tmp.path(), "main.wallet", Network::Bitcoin);
        let mut map = BTreeMap::new();
        map.insert("not-a-utxo".into(), "Ignored".into());
        map.insert(format!("{}:2", "c".repeat(64)), "   ".into());
        save_coin_labels(&wpath, &w, &map).unwrap();
        let loaded = load_coin_labels(&wpath, &w).unwrap();
        assert!(loaded.is_empty());
    }
}

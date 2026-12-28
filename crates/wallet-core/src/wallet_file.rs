//! Encrypted wallet file format.
//!
//! ## Format v2 (current)
//! JSON wrapper, hex fields:
//! - Argon2id KDF over the user password (m=64 MiB, t=3, p=1 for new saves).
//! - ChaCha20-Poly1305 AEAD over the mnemonic entropy, with **associated data**
//!   canonically covering every immutable header field: version, network,
//!   address type, mixdepth count, kdf name, Argon2 parameters, salt, nonce,
//!   BIP-39-passphrase flag, and master fingerprint. Flipping any of them
//!   (e.g. `signet` -> `bitcoin`) without the password fails decryption.
//! - Address indices are the one mutable part: they advance passwordlessly
//!   while the wallet is unlocked, so they cannot sit in the password AEAD's
//!   AAD. Instead they are sealed with a second ChaCha20-Poly1305 whose key is
//!   derived from the mnemonic entropy (available in memory while unlocked,
//!   never on disk). The plaintext index arrays are a cache that must match
//!   the sealed copy exactly on unlock; lowering them to force address reuse
//!   or raising them past the gap limit is detected.
//! - `bip39_passphrase` records only *that* a passphrase is in use, never the
//!   passphrase itself. Unlocking such a file without the passphrase fails
//!   closed instead of silently deriving the passphrase-less wallet.
//!
//! ## Format v1 (legacy, read-only)
//! v1 had no AAD and no sealed indices. Genuine v1 files still decrypt with
//! the correct password (header fields are range-validated first). On a
//! successful v1 unlock the file is transparently re-encrypted as v2
//! (atomic write; if that write fails the v1 file is left untouched and the
//! unlock still succeeds — the upgrade is retried on the next unlock/save).
//! Nothing ever writes v1 again.
//!
//! Malformed files (oversized, bad hex, wrong field lengths, out-of-range
//! KDF parameters or counts) return `Error::Format` before any large
//! allocation or Argon2 work: no panic, no OOM.
//!
//! Private keys never leave the local process and are never written in plaintext.

use std::fs;
use std::io::Write;
use std::path::Path;

use argon2::{Algorithm, Argon2, Params, Version};
use bitcoin::hashes::{sha256, Hash};
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{ChaCha20Poly1305, Nonce};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use zeroize::{Zeroize, Zeroizing};

use crate::address_type::AddressType;
use crate::derivation::master_fingerprint;
use crate::error::{Error, Result};
use crate::mixdepth::DEFAULT_MIXDEPTH_COUNT;
use crate::seed::{MnemonicLength, WalletMnemonic};
use bitcoin::Network;

/// Current format written by every save.
pub const WALLET_FILE_VERSION: u32 = 2;
const LEGACY_FILE_VERSION: u32 = 1;
const SALT_LEN: usize = 16;
const NONCE_LEN: usize = 12;
const KEY_LEN: usize = 32;
/// Hard cap on wallet-file size, checked before reading the file into memory.
const MAX_WALLET_FILE_BYTES: u64 = 64 * 1024;
/// Argon2 parameters for new saves (desktop-appropriate, above OWASP floor).
const ARGON2_M_KIB: u32 = 65_536;
const ARGON2_T: u32 = 3;
const ARGON2_P: u32 = 1;
/// Accepted ranges when *reading* a file (v1 files used 19 MiB / t=2 / p=1).
/// Anything outside is rejected before Argon2 runs, so a crafted file cannot
/// force a huge allocation or minutes of CPU at unlock/list time.
const ARGON2_M_MIN_KIB: u32 = 8 * 1024;
// Tightened read caps (): genuine files use 19-64 MiB / t=2-3 /
// p=1, so a crafted header cannot force GiB-scale Argon2 work per unlock.
const ARGON2_M_MAX_KIB: u32 = 256 * 1024;
const ARGON2_T_MAX: u32 = 6;
const ARGON2_P_MAX: u32 = 4;
const MAX_MIXDEPTH_COUNT: u32 = 20;
/// Indices are BIP-32 non-hardened; anything at/above 2^31 is invalid, and a
/// next-index this far out would hide restored funds past any gap limit.
const MAX_NEXT_INDEX: u32 = 1_000_000;

/// Parameters stored alongside ciphertext (safe to leave on disk).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WalletFileHeader {
    pub version: u32,
    pub network: String,
    pub address_type: AddressType,
    pub mixdepth_count: u32,
    /// Per-mixdepth next unused receive (external chain) index. Plaintext
    /// cache; in v2 it must match the sealed copy (see module docs).
    pub next_receive_index: Vec<u32>,
    /// Per-mixdepth next unused change (internal chain) index.
    #[serde(default)]
    pub next_change_index: Vec<u32>,
    pub kdf: String,
    pub argon2_m_kib: u32,
    pub argon2_t: u32,
    pub argon2_p: u32,
    pub salt_hex: String,
    pub nonce_hex: String,
    pub ciphertext_hex: String,
    /// True when derivation uses a BIP-39 passphrase (never stored itself).
    #[serde(default)]
    pub bip39_passphrase: bool,
    /// BIP-32 master fingerprint (8 hex chars), for recognising the wallet.
    /// Authenticated by the v2 AAD; only trustworthy after a successful unlock.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fingerprint: Option<String>,
    /// Nonce for the sealed-indices AEAD (v2 only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub indices_nonce_hex: Option<String>,
    /// Sealed indices: ChaCha20-Poly1305 over the canonical index arrays,
    /// keyed from the mnemonic entropy (v2 only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub indices_ciphertext_hex: Option<String>,
    /// Wallet birthday height for restore scans (B4), when known. AAD-bound
    /// in v2 when present, so it cannot be raised to hide older coins.
    /// Absent in v1 and in v2 files written before this field existed;
    /// absent means scan from the network floor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub birthday_height: Option<u64>,
}

/// Non-secret metadata from a wallet file (network, address type, mixdepths).
/// Never includes KDF material, ciphertext, or seed data. Header values are
/// unauthenticated until unlock succeeds; they are range-validated here.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WalletPublicInfo {
    pub network: String,
    pub address_type: AddressType,
    pub mixdepth_count: u32,
    /// Format version on disk (1 = legacy, upgraded on next unlock).
    pub version: u32,
    pub bip39_passphrase: bool,
    pub fingerprint: Option<String>,
}

impl WalletFileHeader {
    /// Read public metadata without decrypting the seed.
    pub fn peek_public(path: &Path) -> Result<WalletPublicInfo> {
        let header = read_header(path)?;
        Ok(WalletPublicInfo {
            network: header.network.clone(),
            address_type: header.address_type,
            mixdepth_count: header.mixdepth_count,
            version: header.version,
            bip39_passphrase: header.bip39_passphrase,
            fingerprint: header.fingerprint.clone(),
        })
    }
}

/// Password policy for *new* passwords (create / recover / change / re-encrypt).
///
/// Existing files keep unlocking with whatever password they were created
/// with; this only gates setting a password. At least 12 characters (counted
/// as chars, not bytes), at most 1024 (bridge input limit), and not on a
/// small blocklist of the most common choices / trivial patterns.
pub fn validate_new_password(password: &str) -> Result<()> {
    let chars = password.chars().count();
    if chars < 12 {
        return Err(Error::Config(
            "password must be at least 12 characters".into(),
        ));
    }
    if password.len() > 1024 {
        return Err(Error::Config("password is too long".into()));
    }
    let lower = password.to_ascii_lowercase();
    const BLOCKED: &[&str] = &[
        "password1234",
        "password12345",
        "123456789012",
        "1234567890ab",
        "qwertyuiop12",
        "letmein12345",
        "changeme1234",
        "bitcoin12345",
        "joinmarket12",
        "correcthorse",
    ];
    if BLOCKED.contains(&lower.as_str())
        || lower.chars().all(|c| c == lower.chars().next().unwrap_or(' '))
        || "abcdefghijklmnopqrstuvwxyz0123456789".contains(&lower)
        || "012345678901234567890123456789".contains(&lower)
    {
        return Err(Error::Config(
            "password is too common — choose a longer, less predictable passphrase".into(),
        ));
    }
    Ok(())
}

/// Unlocked wallet state held in memory only.
pub struct UnlockedWallet {
    pub mnemonic: WalletMnemonic,
    pub network: Network,
    pub address_type: AddressType,
    pub mixdepth_count: u32,
    pub next_receive_index: Vec<u32>,
    pub next_change_index: Vec<u32>,
    /// Whether derivation uses a BIP-39 passphrase (flag from the file).
    pub bip39_passphrase: bool,
    /// The passphrase itself, in memory only, never persisted. Empty when
    /// `bip39_passphrase` is false.
    passphrase: Zeroizing<String>,
    /// Format version of the file this wallet was read from / last saved as.
    pub file_version: u32,
    /// Known wallet birthday height (B4); None = scan from network floor.
    pub birthday_height: Option<u64>,
}

impl UnlockedWallet {
    /// In-memory copy for a passwordless tip catch-up scan.
    ///
    /// The live session keeps the original; indices from the copy are merged
    /// back with [`Self::merge_indices_from`] after the scan.
    pub fn snapshot(&self) -> Self {
        Self {
            mnemonic: self.mnemonic.clone(),
            network: self.network,
            address_type: self.address_type,
            mixdepth_count: self.mixdepth_count,
            next_receive_index: self.next_receive_index.clone(),
            next_change_index: self.next_change_index.clone(),
            bip39_passphrase: self.bip39_passphrase,
            passphrase: Zeroizing::new(self.passphrase.to_string()),
            file_version: self.file_version,
            birthday_height: self.birthday_height,
        }
    }

    /// BIP-39 passphrase in use (empty string when none). In-memory only.
    pub fn bip39_passphrase_value(&self) -> &str {
        &self.passphrase
    }

    /// Master fingerprint of this wallet (public identification metadata).
    pub fn fingerprint(&self) -> Result<String> {
        master_fingerprint(&self.seed(), self.network)
    }

    fn fresh(
        mnemonic: WalletMnemonic,
        network: Network,
        mixdepth_count: u32,
        passphrase: &str,
    ) -> Self {
        Self {
            mnemonic,
            network,
            address_type: AddressType::NativeSegwit,
            mixdepth_count,
            next_receive_index: vec![0; mixdepth_count as usize],
            next_change_index: vec![0; mixdepth_count as usize],
            bip39_passphrase: !passphrase.is_empty(),
            passphrase: Zeroizing::new(passphrase.to_string()),
            file_version: WALLET_FILE_VERSION,
            birthday_height: None,
        }
    }

    fn check_mixdepth_count(mixdepth_count: u32) -> Result<()> {
        if mixdepth_count == 0 || mixdepth_count > MAX_MIXDEPTH_COUNT {
            return Err(Error::Config("mixdepth_count out of range".into()));
        }
        Ok(())
    }

    /// Create a brand-new wallet and encrypt it to `path`.
    pub fn create(
        path: &Path,
        password: &str,
        length: MnemonicLength,
        network: Network,
        mixdepth_count: u32,
    ) -> Result<Self> {
        validate_new_password(password)?;
        Self::check_mixdepth_count(mixdepth_count)?;
        let mnemonic = WalletMnemonic::generate(length)?;
        let wallet = Self::fresh(mnemonic, network, mixdepth_count, "");
        wallet.save_encrypted(path, password)?;
        Ok(wallet)
    }

    /// Recover from a BIP-39 phrase and encrypt to `path`.
    pub fn recover(
        path: &Path,
        password: &str,
        phrase: &str,
        network: Network,
        mixdepth_count: u32,
    ) -> Result<Self> {
        Self::recover_with_passphrase(path, password, phrase, "", network, mixdepth_count)
    }

    /// Recover with a BIP-39 passphrase. Only the fact that a passphrase is
    /// used is stored; the passphrase itself must be re-entered at unlock.
    pub fn recover_with_passphrase(
        path: &Path,
        password: &str,
        phrase: &str,
        bip39_passphrase: &str,
        network: Network,
        mixdepth_count: u32,
    ) -> Result<Self> {
        validate_new_password(password)?;
        if bip39_passphrase.len() > 1024 {
            return Err(Error::Config("BIP-39 passphrase is too long".into()));
        }
        Self::check_mixdepth_count(mixdepth_count)?;
        let mnemonic = WalletMnemonic::from_phrase(phrase)?;
        let wallet = Self::fresh(mnemonic, network, mixdepth_count, bip39_passphrase);
        wallet.save_encrypted(path, password)?;
        Ok(wallet)
    }

    /// Unlock an existing encrypted wallet file (no BIP-39 passphrase).
    ///
    /// Fails with [`Error::PassphraseRequired`] for passphrase wallets rather
    /// than deriving the wrong (passphrase-less) wallet.
    pub fn unlock(path: &Path, password: &str) -> Result<Self> {
        Self::unlock_inner(path, password, None)
    }

    /// Unlock, supplying the BIP-39 passphrase (empty for none).
    pub fn unlock_with_passphrase(
        path: &Path,
        password: &str,
        bip39_passphrase: &str,
    ) -> Result<Self> {
        Self::unlock_inner(path, password, Some(bip39_passphrase))
    }

    fn unlock_inner(path: &Path, password: &str, passphrase: Option<&str>) -> Result<Self> {
        if password.len() > 1024 {
            return Err(Error::Decryption);
        }
        let header = read_header(path)?;
        if header.bip39_passphrase && passphrase.map(str::is_empty).unwrap_or(true) {
            // Still run the KDF+AEAD below would leak validity by timing and
            // is wasted work; the flag is plaintext metadata by design.
            return Err(Error::PassphraseRequired);
        }
        let salt = hex_decode_exact(&header.salt_hex, SALT_LEN)?;
        let nonce_bytes = hex_decode_exact(&header.nonce_hex, NONCE_LEN)?;
        let ciphertext = hex_decode(&header.ciphertext_hex)?;
        // Entropy is 16 or 32 bytes; ciphertext is entropy + 16-byte tag.
        if !matches!(ciphertext.len(), 32 | 48) {
            return Err(Error::Format);
        }
        let key = derive_key(
            password.as_bytes(),
            &salt,
            header.argon2_m_kib,
            header.argon2_t,
            header.argon2_p,
        )?;
        let cipher =
            ChaCha20Poly1305::new_from_slice(key.as_ref()).map_err(|_| Error::Decryption)?;
        let nonce = Nonce::from_slice(&nonce_bytes);
        let payload = if header.version == WALLET_FILE_VERSION {
            Payload {
                msg: &ciphertext,
                aad: &header_aad(&header),
            }
        } else {
            // v1: no AAD existed. Header was range-validated in read_header;
            // the file is upgraded to v2 below once the password checks out.
            Payload {
                msg: &ciphertext,
                aad: &[],
            }
        };
        let mut entropy = Zeroizing::new(
            cipher
                .decrypt(nonce, payload)
                .map_err(|_| Error::Decryption)?,
        );
        let mnemonic = WalletMnemonic::from_entropy(&entropy)
            .map_err(|_| Error::Decryption)?;

        let network = parse_network(&header.network)?;
        let n = header.mixdepth_count as usize;
        let mut next_receive_index = header.next_receive_index.clone();
        let mut next_change_index = header.next_change_index.clone();
        next_receive_index.resize(n, 0);
        next_change_index.resize(n, 0);

        if header.version == WALLET_FILE_VERSION {
            // Indices must match their sealed copy, and the fingerprint must
            // match the decrypted seed: a substituted/tampered file fails here
            // even though the header is only AAD-authenticated as a whole.
            let (sealed_receive, sealed_change) =
                unseal_indices(&header, &entropy)?;
            if sealed_receive != next_receive_index || sealed_change != next_change_index {
                return Err(Error::Decryption);
            }
            let wallet = Self {
                mnemonic,
                network,
                address_type: header.address_type,
                mixdepth_count: header.mixdepth_count,
                next_receive_index,
                next_change_index,
                bip39_passphrase: header.bip39_passphrase,
                passphrase: Zeroizing::new(passphrase.unwrap_or("").to_string()),
                file_version: WALLET_FILE_VERSION,
                birthday_height: header.birthday_height,
            };
            if header.birthday_height.map(|h| h > 10_000_000).unwrap_or(false) {
        return Err(Error::Format);
    }
    if let Some(fp) = header.fingerprint.as_deref() {
                if wallet.fingerprint().map(|f| f != fp).unwrap_or(true) {
                    return Err(Error::Decryption);
                }
            }
            entropy.zeroize();
            return Ok(wallet);
        }

        // v1 success: build the wallet, then transparently upgrade to v2.
        // A failed upgrade write must not lock the user out or corrupt the
        // v1 file: atomic_write only renames over it once the new file is
        // complete on disk, so on error the original bytes remain.
        let mut wallet = Self {
            mnemonic,
            network,
            address_type: header.address_type,
            mixdepth_count: header.mixdepth_count,
            next_receive_index,
            next_change_index,
            bip39_passphrase: false,
            passphrase: Zeroizing::new(String::new()),
            file_version: LEGACY_FILE_VERSION,
            birthday_height: None,
        };
        entropy.zeroize();
        match wallet.save_encrypted_unchecked_policy(path, password) {
            Ok(()) => wallet.file_version = WALLET_FILE_VERSION,
            Err(_) => {
                crate::logutil::notice(
                    "wallet-file",
                    "legacy wallet file could not be upgraded in place; it will be retried on the next unlock or save",
                );
            }
        }
        Ok(wallet)
    }

    /// Persist current metadata + encrypted entropy as format v2.
    ///
    /// Enforces the new-password policy: re-encrypting under an empty/weak
    /// password through this public API is refused (existing files still
    /// unlock with their original password; see `unlock`).
    pub fn save_encrypted(&self, path: &Path, password: &str) -> Result<()> {
        validate_new_password(password)?;
        self.save_encrypted_unchecked_policy(path, password)
    }

    /// Save without the new-password policy. Only for the v1->v2 upgrade,
    /// which must re-encrypt under the password the user just proved they
    /// know even if it predates the current policy.
    fn save_encrypted_unchecked_policy(&self, path: &Path, password: &str) -> Result<()> {
        let entropy = self.mnemonic.entropy()?;
        let mut salt = [0u8; SALT_LEN];
        let mut nonce_bytes = [0u8; NONCE_LEN];
        rand::thread_rng().fill_bytes(&mut salt);
        rand::thread_rng().fill_bytes(&mut nonce_bytes);

        // a v2 save must carry the fingerprint, otherwise a
        // wrong BIP-39 passphrase would derive a different seed undetected.
        let fingerprint = Some(self.fingerprint()?);
        let mut receive = self.next_receive_index.clone();
        let mut change = self.next_change_index.clone();
        receive.resize(self.mixdepth_count as usize, 0);
        change.resize(self.mixdepth_count as usize, 0);
        let (indices_nonce_hex, indices_ciphertext_hex) =
            seal_indices(&entropy, &receive, &change)?;
        let mut header = WalletFileHeader {
            version: WALLET_FILE_VERSION,
            network: network_name(self.network).into(),
            address_type: self.address_type,
            mixdepth_count: self.mixdepth_count,
            next_receive_index: receive,
            next_change_index: change,
            kdf: "argon2id".into(),
            argon2_m_kib: ARGON2_M_KIB,
            argon2_t: ARGON2_T,
            argon2_p: ARGON2_P,
            salt_hex: hex_encode(&salt),
            nonce_hex: hex_encode(&nonce_bytes),
            ciphertext_hex: String::new(),
            bip39_passphrase: self.bip39_passphrase,
            fingerprint,
            indices_nonce_hex: Some(indices_nonce_hex),
            indices_ciphertext_hex: Some(indices_ciphertext_hex),
            birthday_height: self.birthday_height,
        };
        let key = derive_key(
            password.as_bytes(),
            &salt,
            ARGON2_M_KIB,
            ARGON2_T,
            ARGON2_P,
        )?;
        let cipher =
            ChaCha20Poly1305::new_from_slice(key.as_ref()).map_err(|_| Error::Encryption)?;
        let nonce = Nonce::from_slice(&nonce_bytes);
        let ciphertext = cipher
            .encrypt(
                nonce,
                Payload {
                    msg: entropy.as_ref(),
                    aad: &header_aad(&header),
                },
            )
            .map_err(|_| Error::Encryption)?;
        header.ciphertext_hex = hex_encode(&ciphertext);
        let json = serde_json::to_string_pretty(&header).map_err(|_| Error::Format)?;
        atomic_write(path, &json)
    }

    /// Change the wallet-file password: verify the old password by decrypting,
    /// then re-encrypt under the new one (policy-checked). The mnemonic,
    /// network, indices and fingerprint are unchanged. Note this rotates the
    /// *local file only*; the JoinMarket daemon wallet has its own password
    /// and no change-password endpoint is exposed by the client yet, so
    /// callers must surface that (see session layer).
    pub fn change_password(
        path: &Path,
        old_password: &str,
        new_password: &str,
        bip39_passphrase: &str,
    ) -> Result<Self> {
        validate_new_password(new_password)?;
        let wallet = Self::unlock_with_passphrase(path, old_password, bip39_passphrase)?;
        wallet.save_encrypted(path, new_password)?;
        Ok(wallet)
    }

    /// Persist only the address indices, without the password.
    ///
    /// The wallet must be unlocked (this is a method on the unlocked wallet):
    /// in v2 the new indices are re-sealed with the entropy-derived key, so a
    /// later unlock can tell genuine index advances from file tampering.
    /// Indices are merged monotonically (never lowered), so a stale in-memory
    /// copy cannot roll back and cause address reuse. A v1 file is left as
    /// v1 here (upgrade needs the password, at unlock); its indices are
    /// still merged monotonically and range-validated.
    pub fn persist_indices(&self, path: &Path) -> Result<()> {
        let mut header = read_header(path)?;
        // Refuse to write indices into a different wallet's file.
        if header.network != network_name(self.network)
            || header.mixdepth_count != self.mixdepth_count
            || header.address_type != self.address_type
        {
            return Err(Error::Format);
        }
        let n = header.mixdepth_count as usize;
        if header.version == WALLET_FILE_VERSION {
            let entropy = self.mnemonic.entropy()?;
            // The sealed copy on disk must be ours before we replace it:
            // otherwise this unlocked wallet is not the file's wallet. The
            // plaintext cache is ignored here — only the sealed indices and
            // this session's indices are trusted, merged monotonically.
            let (mut sealed_receive, mut sealed_change) =
                unseal_indices(&header, &entropy).map_err(|_| Error::Format)?;
            sealed_receive.resize(n, 0);
            sealed_change.resize(n, 0);
            merge_max(&mut sealed_receive, &self.next_receive_index);
            merge_max(&mut sealed_change, &self.next_change_index);
            header.next_receive_index = sealed_receive;
            header.next_change_index = sealed_change;
            let (nonce_hex, ciphertext_hex) = seal_indices(
                &entropy,
                &header.next_receive_index,
                &header.next_change_index,
            )?;
            header.indices_nonce_hex = Some(nonce_hex);
            header.indices_ciphertext_hex = Some(ciphertext_hex);
        } else {
            header.next_receive_index.resize(n, 0);
            header.next_change_index.resize(n, 0);
            merge_max(&mut header.next_receive_index, &self.next_receive_index);
            merge_max(&mut header.next_change_index, &self.next_change_index);
        }
        let json = serde_json::to_string_pretty(&header).map_err(|_| Error::Format)?;
        atomic_write(path, &json)
    }

    /// Adopt any higher indices from `other` (same wallet, e.g. after a sync).
    pub fn merge_indices_from(&mut self, other: &UnlockedWallet) {
        merge_max(&mut self.next_receive_index, &other.next_receive_index);
        merge_max(&mut self.next_change_index, &other.next_change_index);
    }

    /// BIP-39 seed for derivation, using the in-memory passphrase if any.
    pub fn seed(&self) -> Zeroizing<[u8; 64]> {
        self.mnemonic.to_seed(&self.passphrase)
    }

    /// Allocate a fresh receive address for `mixdepth` and persist indices.
    ///
    /// Prefer this over showing a previously used address. See [`crate::hygiene`].
    pub fn allocate_and_persist_receive(
        &mut self,
        path: &Path,
        password: &str,
        mixdepth: crate::mixdepth::Mixdepth,
    ) -> Result<String> {
        // Validate before allocating so a refused password cannot consume an
        // index in memory that was never persisted.
        validate_new_password(password)?;
        let addr = crate::hygiene::allocate_fresh_receive(self, mixdepth)?;
        self.save_encrypted(path, password)?;
        Ok(addr)
    }

    /// Allocate a fresh change address and persist indices without the password.
    pub fn allocate_and_persist_change(
        &mut self,
        path: &Path,
        mixdepth: crate::mixdepth::Mixdepth,
    ) -> Result<crate::hygiene::ChangeAddress> {
        let before = self
            .next_change_index
            .get(mixdepth.0 as usize)
            .copied()
            .unwrap_or(0);
        let addr = crate::hygiene::allocate_fresh_change(self, mixdepth)?;
        if let Err(e) = self.persist_indices(path) {
            if let Some(v) = self.next_change_index.get_mut(mixdepth.0 as usize) {
                *v = before;
            }
            return Err(e);
        }
        Ok(addr)
    }
}

fn merge_max(dst: &mut Vec<u32>, src: &[u32]) {
    for (i, v) in src.iter().enumerate() {
        if i < dst.len() {
            dst[i] = dst[i].max(*v);
        }
    }
}

/// Read and range-validate a wallet file header. Every bound is checked
/// before the caller allocates or runs Argon2, so malformed files are a
/// clean `Error::Format`, never a panic or a huge allocation.
fn read_header(path: &Path) -> Result<WalletFileHeader> {
    let meta = fs::metadata(path)?;
    if !meta.is_file() || meta.len() > MAX_WALLET_FILE_BYTES {
        return Err(Error::Format);
    }
    let raw = fs::read_to_string(path)?;
    if raw.len() as u64 > MAX_WALLET_FILE_BYTES {
        return Err(Error::Format);
    }
    let header: WalletFileHeader = serde_json::from_str(&raw).map_err(|_| Error::Format)?;
    validate_header(&header)?;
    Ok(header)
}

fn validate_header(header: &WalletFileHeader) -> Result<()> {
    if !matches!(header.version, LEGACY_FILE_VERSION | WALLET_FILE_VERSION) {
        return Err(Error::Format);
    }
    if header.kdf != "argon2id" {
        return Err(Error::Format);
    }
    let _ = parse_network(&header.network)?;
    if header.mixdepth_count == 0 || header.mixdepth_count > MAX_MIXDEPTH_COUNT {
        return Err(Error::Format);
    }
    if !(ARGON2_M_MIN_KIB..=ARGON2_M_MAX_KIB).contains(&header.argon2_m_kib)
        || header.argon2_t == 0
        || header.argon2_t > ARGON2_T_MAX
        || header.argon2_p == 0
        || header.argon2_p > ARGON2_P_MAX
    {
        return Err(Error::Format);
    }
    // Hex field shapes (exact lengths checked again at decode time).
    if header.salt_hex.len() != SALT_LEN * 2
        || header.nonce_hex.len() != NONCE_LEN * 2
        || !matches!(header.ciphertext_hex.len(), 64 | 96)
    {
        return Err(Error::Format);
    }
    for indices in [&header.next_receive_index, &header.next_change_index] {
        if indices.len() > MAX_MIXDEPTH_COUNT as usize
            || indices.iter().any(|i| *i > MAX_NEXT_INDEX)
        {
            return Err(Error::Format);
        }
    }
    if let Some(fp) = header.fingerprint.as_deref() {
        if fp.len() != 8 || !fp.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(Error::Format);
        }
    }
    if header.version == LEGACY_FILE_VERSION {
        // genuine v1 files have no passphrase flag, fingerprint,
        // sealed indices or birthday. A tampered v1 flag must not force
        // passphrase entry then silently derive the passphrase-less wallet.
        if header.bip39_passphrase
            || header.fingerprint.is_some()
            || header.indices_nonce_hex.is_some()
            || header.indices_ciphertext_hex.is_some()
            || header.birthday_height.is_some()
        {
            return Err(Error::Format);
        }
    }
    if header.version == WALLET_FILE_VERSION && header.bip39_passphrase && header.fingerprint.is_none() {
        // Without a fingerprint a wrong passphrase is undetectable.
        return Err(Error::Format);
    }
    if header.version == WALLET_FILE_VERSION {
        // v2 must carry the sealed indices; a stripped seal is tampering.
        let (Some(nonce_hex), Some(ct_hex)) = (
            header.indices_nonce_hex.as_deref(),
            header.indices_ciphertext_hex.as_deref(),
        ) else {
            return Err(Error::Format);
        };
        if nonce_hex.len() != NONCE_LEN * 2 || ct_hex.len() > 4096 || ct_hex.len() % 2 != 0 {
            return Err(Error::Format);
        }
    }
    Ok(())
}

/// Canonical AAD for the v2 entropy AEAD: length-prefixed immutable header
/// fields under a domain separator. Indices are excluded by design (they are
/// sealed separately); the ciphertext itself is the AEAD message.
fn header_aad(header: &WalletFileHeader) -> Vec<u8> {
    fn push(out: &mut Vec<u8>, field: &[u8]) {
        out.extend_from_slice(&(field.len() as u32).to_be_bytes());
        out.extend_from_slice(field);
    }
    let mut aad = Vec::with_capacity(256);
    push(&mut aad, b"velum-wallet-file-v2");
    push(&mut aad, &header.version.to_be_bytes());
    push(&mut aad, header.network.as_bytes());
    push(&mut aad, header.address_type.as_str().as_bytes());
    push(&mut aad, &header.mixdepth_count.to_be_bytes());
    push(&mut aad, header.kdf.as_bytes());
    push(&mut aad, &header.argon2_m_kib.to_be_bytes());
    push(&mut aad, &header.argon2_t.to_be_bytes());
    push(&mut aad, &header.argon2_p.to_be_bytes());
    push(&mut aad, header.salt_hex.to_ascii_lowercase().as_bytes());
    push(&mut aad, header.nonce_hex.to_ascii_lowercase().as_bytes());
    push(&mut aad, &[u8::from(header.bip39_passphrase)]);
    push(
        &mut aad,
        header.fingerprint.as_deref().unwrap_or("").as_bytes(),
    );
    // Birthday is appended only when present, so v2 files written before
    // the field existed (absent) keep their original AAD and still unlock;
    // removing or changing a present birthday breaks decryption (B4/D1).
    if let Some(birthday) = header.birthday_height {
        push(&mut aad, b"birthday_height");
        push(&mut aad, &birthday.to_be_bytes());
    }
    aad
}

/// Key for sealing indices, derived from the mnemonic entropy. Only someone
/// who has unlocked the wallet (or holds the phrase) can produce a valid seal.
fn indices_key(entropy: &[u8]) -> Zeroizing<[u8; KEY_LEN]> {
    let mut material = Zeroizing::new(Vec::with_capacity(32 + entropy.len()));
    material.extend_from_slice(b"velum-wallet-indices-v2\0");
    material.extend_from_slice(entropy);
    let hash = sha256::Hash::hash(&material);
    Zeroizing::new(hash.to_byte_array())
}

fn indices_plaintext(receive: &[u32], change: &[u32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(8 + 4 * (receive.len() + change.len()));
    out.extend_from_slice(&(receive.len() as u32).to_be_bytes());
    for i in receive {
        out.extend_from_slice(&i.to_be_bytes());
    }
    out.extend_from_slice(&(change.len() as u32).to_be_bytes());
    for i in change {
        out.extend_from_slice(&i.to_be_bytes());
    }
    out
}

fn seal_indices(
    entropy: &[u8],
    receive: &[u32],
    change: &[u32],
) -> Result<(String, String)> {
    let key = indices_key(entropy);
    let cipher =
        ChaCha20Poly1305::new_from_slice(key.as_ref()).map_err(|_| Error::Encryption)?;
    let mut nonce_bytes = [0u8; NONCE_LEN];
    rand::thread_rng().fill_bytes(&mut nonce_bytes);
    let ciphertext = cipher
        .encrypt(
            Nonce::from_slice(&nonce_bytes),
            Payload {
                msg: &indices_plaintext(receive, change),
                aad: b"velum-wallet-indices-v2",
            },
        )
        .map_err(|_| Error::Encryption)?;
    Ok((hex_encode(&nonce_bytes), hex_encode(&ciphertext)))
}

fn unseal_indices(
    header: &WalletFileHeader,
    entropy: &[u8],
) -> Result<(Vec<u32>, Vec<u32>)> {
    let nonce_hex = header.indices_nonce_hex.as_deref().ok_or(Error::Format)?;
    let ct_hex = header.indices_ciphertext_hex.as_deref().ok_or(Error::Format)?;
    let nonce_bytes = hex_decode_exact(nonce_hex, NONCE_LEN)?;
    let ciphertext = hex_decode(ct_hex)?;
    let key = indices_key(entropy);
    let cipher =
        ChaCha20Poly1305::new_from_slice(key.as_ref()).map_err(|_| Error::Decryption)?;
    let plain = cipher
        .decrypt(
            Nonce::from_slice(&nonce_bytes),
            Payload {
                msg: &ciphertext,
                aad: b"velum-wallet-indices-v2",
            },
        )
        .map_err(|_| Error::Decryption)?;
    // Parse strictly: two length-prefixed u32 arrays, nothing trailing.
    let mut pos = 0usize;
    let read_array = |pos: &mut usize| -> Result<Vec<u32>> {
        let len_bytes: [u8; 4] = plain
            .get(*pos..*pos + 4)
            .and_then(|s| s.try_into().ok())
            .ok_or(Error::Format)?;
        *pos += 4;
        let len = u32::from_be_bytes(len_bytes) as usize;
        if len > MAX_MIXDEPTH_COUNT as usize {
            return Err(Error::Format);
        }
        let mut out = Vec::with_capacity(len);
        for _ in 0..len {
            let b: [u8; 4] = plain
                .get(*pos..*pos + 4)
                .and_then(|s| s.try_into().ok())
                .ok_or(Error::Format)?;
            *pos += 4;
            let v = u32::from_be_bytes(b);
            if v > MAX_NEXT_INDEX {
                return Err(Error::Format);
            }
            out.push(v);
        }
        Ok(out)
    };
    let receive = read_array(&mut pos)?;
    let change = read_array(&mut pos)?;
    if pos != plain.len() {
        return Err(Error::Format);
    }
    Ok((receive, change))
}

/// Write `contents` durably and atomically: unique temp file in the same
/// directory (`create_new`, never following a pre-planted symlink), owner-only
/// permissions set before contents are written on Unix, fsync of the file,
/// rename over the target, then fsync of the directory. One previous
/// generation is kept as `<name>.bak` before the rename so a torn write or
/// bad upgrade never destroys the only copy.
fn atomic_write(path: &Path, contents: &str) -> Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    // Only the Unix directory fsync below needs the parent directory.
    #[cfg(unix)]
    let parent = path.parent().filter(|p| !p.as_os_str().is_empty());
    let file_name = path.file_name().ok_or(Error::Format)?.to_string_lossy();
    // Unique temp name: pid + random suffix, created with create_new.
    let mut tmp = None;
    for _ in 0..16 {
        let mut suffix = [0u8; 8];
        rand::thread_rng().fill_bytes(&mut suffix);
        let candidate = path.with_file_name(format!(
            ".{file_name}.tmp-{}-{}",
            std::process::id(),
            hex_encode(&suffix)
        ));
        let mut opts = fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        match opts.open(&candidate) {
            Ok(file) => {
                tmp = Some((candidate, file));
                break;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(Error::Io(e)),
        }
    }
    let (tmp_path, mut file) = tmp.ok_or(Error::Format)?;
    let write_result = (|| -> Result<()> {
        file.write_all(contents.as_bytes())?;
        file.sync_all()?;
        Ok(())
    })();
    drop(file);
    if let Err(e) = write_result {
        let _ = fs::remove_file(&tmp_path);
        return Err(e);
    }
    crate::process::restrict_file_permissions(&tmp_path);
    // Keep one backup generation of the file being replaced. Written via
    // a unique create_new temp (0600 before contents on Unix) + rename, so
    // a pre-planted .bak symlink is never followed ().
    if path.exists() {
        if let Ok(existing) = fs::read(path) {
            // Never overwrite a good .bak with empty or structurally invalid bytes.
            if !existing.is_empty()
                && serde_json::from_slice::<WalletFileHeader>(&existing).is_ok()
            {
            let bak = path.with_file_name(format!("{file_name}.bak"));
            for _ in 0..16 {
                let mut suffix = [0u8; 8];
                rand::thread_rng().fill_bytes(&mut suffix);
                let bak_tmp = path.with_file_name(format!(
                    ".{file_name}.bak.tmp-{}-{}",
                    std::process::id(),
                    hex_encode(&suffix)
                ));
                let mut opts = fs::OpenOptions::new();
                opts.write(true).create_new(true);
                #[cfg(unix)]
                {
                    use std::os::unix::fs::OpenOptionsExt;
                    opts.mode(0o600);
                }
                match opts.open(&bak_tmp) {
                    Ok(mut f) => {
                        if f.write_all(&existing).is_ok() && f.sync_all().is_ok() {
                            drop(f);
                            crate::process::restrict_file_permissions(&bak_tmp);
                            let _ = fs::rename(&bak_tmp, &bak);
                        } else {
                            drop(f);
                            let _ = fs::remove_file(&bak_tmp);
                        }
                        break;
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                    Err(_) => break,
                }
            }
            }
        }
    }
    if let Err(e) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(Error::Io(e));
    }
    // Fsync the directory so the rename itself survives a crash (Unix;
    // Windows rename durability is handled by the filesystem journal).
    #[cfg(unix)]
    if let Some(dir) = parent {
        if let Ok(d) = fs::File::open(dir) {
            let _ = d.sync_all();
        }
    }
    Ok(())
}

fn derive_key(
    password: &[u8],
    salt: &[u8],
    m_kib: u32,
    t: u32,
    p: u32,
) -> Result<Zeroizing<[u8; KEY_LEN]>> {
    let params = Params::new(m_kib, t, p, Some(KEY_LEN)).map_err(|_| Error::Encryption)?;
    let argon = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    let mut key = Zeroizing::new([0u8; KEY_LEN]);
    argon
        .hash_password_into(password, salt, key.as_mut())
        .map_err(|_| Error::Encryption)?;
    Ok(key)
}

fn network_name(network: Network) -> &'static str {
    match network {
        Network::Bitcoin => "bitcoin",
        Network::Testnet => "testnet",
        Network::Signet => "signet",
        Network::Regtest => "regtest",
        _ => "bitcoin",
    }
}

fn parse_network(name: &str) -> Result<Network> {
    match name {
        "bitcoin" | "mainnet" => Ok(Network::Bitcoin),
        "testnet" => Ok(Network::Testnet),
        "signet" => Ok(Network::Signet),
        "regtest" => Ok(Network::Regtest),
        _ => Err(Error::Format),
    }
}

fn hex_encode(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Byte-wise hex decode: non-ASCII or non-hex input is a clean format error,
/// never a slicing panic.
fn hex_decode(s: &str) -> Result<Vec<u8>> {
    let bytes = s.as_bytes();
    if bytes.len() % 2 != 0 {
        return Err(Error::Format);
    }
    let nibble = |b: u8| -> Result<u8> {
        match b {
            b'0'..=b'9' => Ok(b - b'0'),
            b'a'..=b'f' => Ok(b - b'a' + 10),
            b'A'..=b'F' => Ok(b - b'A' + 10),
            _ => Err(Error::Format),
        }
    };
    let mut out = Vec::with_capacity(bytes.len() / 2);
    for pair in bytes.chunks_exact(2) {
        out.push((nibble(pair[0])? << 4) | nibble(pair[1])?);
    }
    Ok(out)
}

fn hex_decode_exact(s: &str, expected_len: usize) -> Result<Vec<u8>> {
    if s.len() != expected_len * 2 {
        return Err(Error::Format);
    }
    hex_decode(s)
}

/// Default mixdepth count helper for callers.
pub fn default_mixdepth_count() -> u32 {
    DEFAULT_MIXDEPTH_COUNT
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::derivation::first_receive_address;
    use crate::mixdepth::Mixdepth;
    use tempfile::TempDir;


    /// Construct a genuine v1 file exactly as the old code did: Argon2id
    /// 19 MiB/t=2/p=1, ChaCha20-Poly1305 over raw entropy, no AAD, no seal.
    fn write_v1_file(
        path: &Path,
        password: &str,
        phrase: &str,
        network: &str,
        mixdepth_count: u32,
        with_change: bool,
    ) {
        let mnemonic = WalletMnemonic::from_phrase(phrase).unwrap();
        let entropy = mnemonic.entropy().unwrap();
        let salt = [7u8; SALT_LEN];
        let nonce_bytes = [9u8; NONCE_LEN];
        let key = derive_key(password.as_bytes(), &salt, 19_456, 2, 1).unwrap();
        let cipher = ChaCha20Poly1305::new_from_slice(key.as_ref()).unwrap();
        let ciphertext = cipher
            .encrypt(Nonce::from_slice(&nonce_bytes), entropy.as_ref())
            .unwrap();
        let mut v = serde_json::json!({
            "version": 1,
            "network": network,
            "address_type": "native_segwit",
            "mixdepth_count": mixdepth_count,
            "next_receive_index": vec![0; mixdepth_count as usize],
            "kdf": "argon2id",
            "argon2_m_kib": 19_456,
            "argon2_t": 2,
            "argon2_p": 1,
            "salt_hex": hex_encode(&salt),
            "nonce_hex": hex_encode(&nonce_bytes),
            "ciphertext_hex": hex_encode(&ciphertext),
        });
        if with_change {
            v["next_change_index"] = serde_json::json!(vec![0; mixdepth_count as usize]);
        }
        fs::write(path, serde_json::to_string_pretty(&v).unwrap()).unwrap();
    }

    fn edit_json(path: &Path, f: impl FnOnce(&mut serde_json::Value)) {
        let raw = fs::read_to_string(path).unwrap();
        let mut v: serde_json::Value = serde_json::from_str(&raw).unwrap();
        f(&mut v);
        fs::write(path, serde_json::to_string_pretty(&v).unwrap()).unwrap();
    }

    #[test]
    fn create_unlock_roundtrip() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("test.wallet");
        let created = UnlockedWallet::create(
            &path,
            "correct-horse-battery",
            MnemonicLength::Words12,
            Network::Bitcoin,
            5,
        )
        .unwrap();
        let phrase = created.mnemonic.phrase().to_string();
        let addr = first_receive_address(&created.seed(), Network::Bitcoin, Mixdepth(0)).unwrap();

        let unlocked = UnlockedWallet::unlock(&path, "correct-horse-battery").unwrap();
        assert_eq!(unlocked.mnemonic.phrase(), phrase);
        let addr2 = first_receive_address(&unlocked.seed(), Network::Bitcoin, Mixdepth(0)).unwrap();
        assert_eq!(addr, addr2);
        assert!(addr.starts_with("bc1q"));

        // Wrong password must fail without panicking.
        assert!(UnlockedWallet::unlock(&path, "wrong").is_err());

        // File must not contain the plaintext mnemonic.
        let disk = std::fs::read_to_string(&path).unwrap();
        assert!(!disk.contains(&phrase));
    }

    #[test]
    fn recover_from_phrase() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("recovered.wallet");
        let original = WalletMnemonic::generate(MnemonicLength::Words24).unwrap();
        let phrase = original.phrase().to_string();
        let recovered = UnlockedWallet::recover(
            &path,
            "pw-for-tests-only",
            &phrase,
            Network::Signet,
            5,
        )
        .unwrap();
        assert_eq!(recovered.mnemonic.phrase(), phrase);
        assert_eq!(recovered.network, Network::Signet);
    }

    #[test]
    fn persist_indices_is_monotonic_and_passwordless() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("mono.wallet");
        let mut w = UnlockedWallet::create(
            &path, "correct-horse-battery", MnemonicLength::Words12, Network::Bitcoin, 3,
        )
        .unwrap();
        w.next_receive_index[1] = 7;
        w.next_change_index[2] = 4;
        w.persist_indices(&path).unwrap();
        // A stale copy with lower indices must not roll the file back.
        let mut stale = UnlockedWallet::unlock(&path, "correct-horse-battery").unwrap();
        assert_eq!(stale.next_receive_index, vec![0, 7, 0]);
        assert_eq!(stale.next_change_index, vec![0, 0, 4]);
        stale.next_receive_index[1] = 2;
        stale.next_change_index[2] = 1;
        stale.persist_indices(&path).unwrap();
        let again = UnlockedWallet::unlock(&path, "correct-horse-battery").unwrap();
        assert_eq!(again.next_receive_index[1], 7);
        assert_eq!(again.next_change_index[2], 4);
        // The mnemonic still decrypts: ciphertext was untouched.
        assert_eq!(again.mnemonic.phrase(), w.mnemonic.phrase());
    }

    #[test]
    fn legacy_file_without_change_indices_unlocks() {
        // Genuine v1 file (old algorithm, no change-index field) opens and
        // is transparently upgraded to v2.
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("legacy.wallet");
        let phrase = "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";
        write_v1_file(&path, "correct-horse-battery", phrase, "bitcoin", 4, false);
        let u = UnlockedWallet::unlock(&path, "correct-horse-battery").unwrap();
        assert_eq!(u.next_change_index, vec![0; 4]);
        assert_eq!(u.mnemonic.phrase(), phrase);
        assert_eq!(u.file_version, WALLET_FILE_VERSION);
        let raw = fs::read_to_string(&path).unwrap();
        let v: serde_json::Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(v["version"], 2);
        // And the upgraded file unlocks as v2.
        let u2 = UnlockedWallet::unlock(&path, "correct-horse-battery").unwrap();
        assert_eq!(u2.mnemonic.phrase(), phrase);
    }

    #[cfg(unix)]
    #[test]
    fn wallet_file_is_owner_only_and_leaves_no_tmp() {
        use std::os::unix::fs::PermissionsExt;
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("perm.wallet");
        UnlockedWallet::create(
            &path, "correct-horse-battery", MnemonicLength::Words12, Network::Bitcoin, 2,
        )
        .unwrap();
        let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        assert!(!dir.path().join("perm.wallet.tmp").exists());
    }

    #[test]
    fn recover_rejects_bad_mixdepth_count() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("bad.wallet");
        let m = WalletMnemonic::generate(MnemonicLength::Words12).unwrap();
        assert!(UnlockedWallet::recover(&path, "pw", m.phrase(), Network::Bitcoin, 0).is_err());
        assert!(UnlockedWallet::recover(&path, "pw", m.phrase(), Network::Bitcoin, 99).is_err());
    }

    #[test]
    fn allocate_receive_persists_advanced_index() {
        use crate::mixdepth::Mixdepth;
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("idx.wallet");
        let mut w = UnlockedWallet::create(
            &path,
            "correct-horse-battery",
            MnemonicLength::Words12,
            Network::Bitcoin,
            5,
        )
        .unwrap();
        let a1 = w
            .allocate_and_persist_receive(&path, "correct-horse-battery", Mixdepth(0))
            .unwrap();
        assert!(a1.starts_with("bc1q"));
        let unlocked = UnlockedWallet::unlock(&path, "correct-horse-battery").unwrap();
        assert_eq!(unlocked.next_receive_index[0], 1);
        let a2 = crate::hygiene::peek_receive_address(&unlocked, Mixdepth(0)).unwrap();
        assert_ne!(a1, a2);
    }

    #[test]
    fn allocate_and_persist_change_is_passwordless_and_internal() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("c.wallet");
        let mut w = UnlockedWallet::create(
            &path,
            "correct-horse-battery",
            MnemonicLength::Words12,
            Network::Bitcoin,
            5,
        )
        .unwrap();
        let ch = w
            .allocate_and_persist_change(&path, Mixdepth(2))
            .unwrap();
        assert_eq!(ch.mixdepth, 2);
        assert_eq!(ch.index, 0);
        crate::hygiene::check_change_destination(&w, Mixdepth(2), &ch.address).unwrap();
        let unlocked = UnlockedWallet::unlock(&path, "correct-horse-battery").unwrap();
        assert_eq!(unlocked.next_change_index[2], 1);
        assert_eq!(unlocked.next_change_index[0], 0);
    }

    #[test]
    fn peek_public_returns_network_without_secrets() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("t.wallet");
        UnlockedWallet::create(
            &path,
            "unit-test-password",
            MnemonicLength::Words12,
            Network::Regtest,
            5,
        )
        .unwrap();
        let info = WalletFileHeader::peek_public(&path).unwrap();
        assert_eq!(info.network, "regtest");
        assert_eq!(info.mixdepth_count, 5);
        let shown = serde_json::to_string(&info).unwrap();
        assert!(!shown.contains("salt"));
        assert!(!shown.contains("nonce"));
        assert!(!shown.contains("ciphertext"));
        let raw = std::fs::read_to_string(&path).unwrap();
        assert!(raw.contains("ciphertext_hex"));
    }
    #[test]
    fn v1_weak_password_still_unlocks_and_upgrades() {
        // Passwords predating the 12-char policy must not lock the user out.
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("old.wallet");
        let phrase = "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";
        write_v1_file(&path, "hunter2x", phrase, "signet", 5, true);
        let u = UnlockedWallet::unlock(&path, "hunter2x").unwrap();
        assert_eq!(u.network, Network::Signet);
        assert_eq!(u.file_version, WALLET_FILE_VERSION);
        // Upgraded file still opens with the same (weak) password.
        assert!(UnlockedWallet::unlock(&path, "hunter2x").is_ok());
        assert!(UnlockedWallet::unlock(&path, "wrong-password").is_err());
    }

    #[test]
    fn v2_header_tampering_fails_decryption() {
        let dir = TempDir::new().unwrap();
        for (field, value) in [
            ("network", serde_json::json!("bitcoin")),
            ("mixdepth_count", serde_json::json!(3)),
            ("address_type", serde_json::json!("post_quantum_placeholder")),
            ("argon2_t", serde_json::json!(4)),
            ("bip39_passphrase", serde_json::json!(true)),
            ("fingerprint", serde_json::json!("deadbeef")),
        ] {
            let path = dir.path().join(format!("t-{field}.wallet"));
            UnlockedWallet::create(
                &path, "correct-horse-battery", MnemonicLength::Words12, Network::Signet, 5,
            )
            .unwrap();
            edit_json(&path, |v| v[field] = value.clone());
            let err = UnlockedWallet::unlock(&path, "correct-horse-battery")
                .err()
                .expect("tampered header must not unlock");
            assert!(
                matches!(err, Error::Decryption | Error::PassphraseRequired),
                "{field}: {err:?}"
            );
        }
        // Index tampering (lowering to force reuse, or raising) is caught by
        // the sealed indices even though indices are not in the AAD.
        let path = dir.path().join("idx.wallet");
        let mut w = UnlockedWallet::create(
            &path, "correct-horse-battery", MnemonicLength::Words12, Network::Signet, 5,
        )
        .unwrap();
        w.next_receive_index[0] = 3;
        w.persist_indices(&path).unwrap();
        edit_json(&path, |v| v["next_receive_index"][0] = serde_json::json!(0));
        assert!(matches!(
            UnlockedWallet::unlock(&path, "correct-horse-battery"),
            Err(Error::Decryption)
        ));
    }

    #[test]
    fn malformed_files_error_cleanly() {
        let dir = TempDir::new().unwrap();
        let base = dir.path().join("base.wallet");
        UnlockedWallet::create(
            &base, "correct-horse-battery", MnemonicLength::Words12, Network::Signet, 5,
        )
        .unwrap();
        let cases: Vec<(&str, Box<dyn Fn(&mut serde_json::Value)>)> = vec![
            ("nonce-short", Box::new(|v| v["nonce_hex"] = "abcd".into())),
            ("salt-nonhex", Box::new(|v| v["salt_hex"] = "zz".repeat(16).into())),
            ("salt-nonascii", Box::new(|v| v["salt_hex"] = "\u{20ac}".repeat(16).into())),
            ("mixdepth-huge", Box::new(|v| v["mixdepth_count"] = 4_000_000_000u64.into())),
            ("argon-huge", Box::new(|v| v["argon2_m_kib"] = u32::MAX.into())),
            ("argon-t-huge", Box::new(|v| v["argon2_t"] = u32::MAX.into())),
            ("kdf-other", Box::new(|v| v["kdf"] = "scrypt".into())),
            ("version-99", Box::new(|v| v["version"] = 99.into())),
            ("index-huge", Box::new(|v| v["next_receive_index"][0] = u32::MAX.into())),
            ("ct-short", Box::new(|v| v["ciphertext_hex"] = "abcd".into())),
            ("seal-stripped", Box::new(|v| { v.as_object_mut().unwrap().remove("indices_ciphertext_hex"); })),
        ];
        for (name, mutate) in cases {
            let path = dir.path().join(format!("{name}.wallet"));
            fs::copy(&base, &path).unwrap();
            edit_json(&path, |v| mutate(v));
            assert!(
                matches!(
                    UnlockedWallet::unlock(&path, "correct-horse-battery"),
                    Err(Error::Format)
                ),
                "{name} must be a clean format error"
            );
            // Peek must also refuse (or at least not panic) on the same file.
            let _ = WalletFileHeader::peek_public(&path);
        }
        // Oversized junk file: rejected by size before parsing.
        let big = dir.path().join("big.wallet");
        fs::write(&big, vec![b'x'; 200_000]).unwrap();
        assert!(matches!(
            UnlockedWallet::unlock(&big, "correct-horse-battery"),
            Err(Error::Format)
        ));
        assert!(WalletFileHeader::peek_public(&big).is_err());
        // Non-JSON and truncated JSON.
        let junk = dir.path().join("junk.wallet");
        fs::write(&junk, "not json at all").unwrap();
        assert!(UnlockedWallet::unlock(&junk, "correct-horse-battery").is_err());
    }

    #[test]
    fn password_policy_and_save_encrypted_guard() {
        assert!(validate_new_password("short").is_err());
        assert!(validate_new_password("12345678").is_err());
        assert!(validate_new_password("password1234").is_err());
        assert!(validate_new_password("aaaaaaaaaaaa").is_err());
        assert!(validate_new_password("abcdefghijkl").is_err());
        // 12 chars counted as chars, not bytes.
        assert!(validate_new_password("\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}x").is_ok());
        assert!(validate_new_password("correct-horse-battery").is_ok());
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("p.wallet");
        let w = UnlockedWallet::create(
            &path, "correct-horse-battery", MnemonicLength::Words12, Network::Signet, 5,
        )
        .unwrap();
        assert!(w.save_encrypted(&path, "").is_err());
        assert!(w.save_encrypted(&path, "short").is_err());
        // File untouched by the refused saves.
        assert!(UnlockedWallet::unlock(&path, "correct-horse-battery").is_ok());
    }

    #[test]
    fn change_password_rotates_local_file_only() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("c.wallet");
        let w = UnlockedWallet::create(
            &path, "correct-horse-battery", MnemonicLength::Words12, Network::Signet, 5,
        )
        .unwrap();
        let phrase = w.mnemonic.phrase().to_string();
        let fp = w.fingerprint().unwrap();
        assert!(UnlockedWallet::change_password(&path, "wrong-old-password", "new-long-password-1", "").is_err());
        assert!(UnlockedWallet::change_password(&path, "correct-horse-battery", "short", "").is_err());
        UnlockedWallet::change_password(&path, "correct-horse-battery", "new-long-password-1", "").unwrap();
        assert!(UnlockedWallet::unlock(&path, "correct-horse-battery").is_err());
        let u = UnlockedWallet::unlock(&path, "new-long-password-1").unwrap();
        assert_eq!(u.mnemonic.phrase(), phrase);
        assert_eq!(u.fingerprint().unwrap(), fp);
    }

    #[test]
    fn passphrase_wallet_requires_passphrase_and_derives_differently() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("pp.wallet");
        let phrase = "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";
        let w = UnlockedWallet::recover_with_passphrase(
            &path, "correct-horse-battery", phrase, "TREZOR", Network::Bitcoin, 5,
        )
        .unwrap();
        assert!(w.bip39_passphrase);
        let addr_pp = first_receive_address(&w.seed(), Network::Bitcoin, Mixdepth(0)).unwrap();
        // Plain unlock fails closed; wrong passphrase gives a different wallet
        // (BIP-39 has no passphrase checksum) with a different fingerprint,
        // which the AAD/fingerprint check turns into a decryption failure.
        assert!(matches!(
            UnlockedWallet::unlock(&path, "correct-horse-battery"),
            Err(Error::PassphraseRequired)
        ));
        assert!(UnlockedWallet::unlock_with_passphrase(&path, "correct-horse-battery", "wrong").is_err());
        let u = UnlockedWallet::unlock_with_passphrase(&path, "correct-horse-battery", "TREZOR").unwrap();
        assert_eq!(
            first_receive_address(&u.seed(), Network::Bitcoin, Mixdepth(0)).unwrap(),
            addr_pp
        );
        assert_ne!(addr_pp, "bc1qcr8te4kr609gcawutmrza0j4xv80jy8z306fyu");
        // The passphrase itself is nowhere in the file.
        let raw = fs::read_to_string(&path).unwrap();
        assert!(!raw.contains("TREZOR"));
        assert!(raw.contains("\"bip39_passphrase\": true"));
    }

    #[test]
    fn failed_upgrade_leaves_v1_file_untouched() {
        // Read-only directory: unlock succeeds, v1 bytes remain.
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("ro.wallet");
        let phrase = "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";
        write_v1_file(&path, "correct-horse-battery", phrase, "signet", 5, true);
        let before = fs::read(&path).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o500)).unwrap();
            let u = UnlockedWallet::unlock(&path, "correct-horse-battery").unwrap();
            assert_eq!(u.mnemonic.phrase(), phrase);
            fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
            // Either still v1 (upgrade failed) — never a torn/partial file.
            // (Running as root ignores the read-only mode, so the upgrade
            // may legitimately succeed; then the result must be a valid,
            // unlockable v2 file instead.)
            let after = fs::read(&path).unwrap();
            if after != before {
                let u2 = UnlockedWallet::unlock(&path, "correct-horse-battery").unwrap();
                assert_eq!(u2.mnemonic.phrase(), phrase);
            }
        }
        #[cfg(not(unix))]
        {
            let _ = before;
        }
    }

    #[test]
    fn atomic_write_preserves_valid_bak_when_target_is_corrupt_and_leaves_no_tmp() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("default.wallet");
        let bak = dir.path().join("default.wallet.bak");
        let phrase = "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";

        // First save creates default.wallet; second save creates default.wallet.bak.
        let w = UnlockedWallet::recover_with_passphrase(
            &path, "correct-horse-battery", phrase, "", Network::Signet, 5,
        )
        .unwrap();
        w.save_encrypted(&path, "correct-horse-battery").unwrap();
        assert!(bak.exists(), "second save must create .bak");
        let good_bak = fs::read(&bak).unwrap();

        // Corrupt default.wallet on disk (simulating external truncation).
        fs::write(&path, b"{truncated-not-json").unwrap();
        assert!(matches!(
            UnlockedWallet::unlock(&path, "correct-horse-battery"),
            Err(Error::Format)
        ));

        // Saving again must NOT overwrite the valid .bak with the corrupt bytes.
        w.save_encrypted(&path, "correct-horse-battery").unwrap();
        assert_eq!(fs::read(&bak).unwrap(), good_bak, "valid .bak must not be overwritten by corrupt bytes");

        // Freshly written wallet unlocks cleanly, and wrong password gives Decryption (not Format).
        assert!(UnlockedWallet::unlock(&path, "correct-horse-battery").is_ok());
        assert!(matches!(
            UnlockedWallet::unlock(&path, "wrong-password-12345"),
            Err(Error::Decryption)
        ));

        // Zero leftover .tmp files in the wallet directory.
        let leftover: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().contains(".tmp-"))
            .collect();
        assert!(leftover.is_empty(), "no temp files should remain: {leftover:?}");
    }

}

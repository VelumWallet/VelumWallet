//! BIP-39 mnemonic generation and recovery.
//!
//! Private key material stays in process memory only as long as needed and is
//! zeroized on drop. Seeds and mnemonics are never logged.
//!
//! Restore compatibility (explicit): English BIP-39, 12 or 24 words, BIP-84
//! native SegWit, mixdepths 0..count-1. A phrase protected by a BIP-39
//! passphrase opens a *different* wallet without that passphrase; callers must
//! collect it on recover/unlock (see `wallet_file`) rather than silently
//! deriving the passphrase-less wallet. Intermediate `bip39::Mnemonic` values
//! and JS strings cannot be reliably wiped by this crate, so their lifetime is
//! kept as short as possible and every copy we own is `Zeroizing`.

use bip39::{Language, Mnemonic};
use rand::RngCore;
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

use crate::error::{Error, Result};

/// Supported BIP-39 mnemonic lengths for this wallet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MnemonicLength {
    Words12,
    Words24,
}

impl MnemonicLength {
    pub fn word_count(self) -> usize {
        match self {
            Self::Words12 => 12,
            Self::Words24 => 24,
        }
    }

    fn entropy_bytes(self) -> usize {
        match self {
            Self::Words12 => 16,
            Self::Words24 => 32,
        }
    }

}

impl TryFrom<usize> for MnemonicLength {
    type Error = Error;

    fn try_from(value: usize) -> Result<Self> {
        match value {
            12 => Ok(Self::Words12),
            24 => Ok(Self::Words24),
            _ => Err(Error::UnsupportedWordCount),
        }
    }
}

/// BIP-39 mnemonic held in zeroizing memory.
#[derive(Clone, Zeroize, ZeroizeOnDrop)]
pub struct WalletMnemonic {
    phrase: String,
}

impl WalletMnemonic {
    /// Generate a new English mnemonic (12 or 24 words).
    pub fn generate(length: MnemonicLength) -> Result<Self> {
        // Generate from our own zeroizing entropy buffer so no non-zeroizing
        // intermediate entropy copy is created by a helper.
        let mut entropy = Zeroizing::new(vec![0u8; length.entropy_bytes()]);
        rand::thread_rng().fill_bytes(&mut entropy);
        let mnemonic = Mnemonic::from_entropy_in(Language::English, &entropy)
            .map_err(|_| Error::InvalidMnemonic)?;
        let phrase = Zeroizing::new(mnemonic.to_string());
        Ok(Self {
            phrase: phrase.to_string(),
        })
    }

    /// Parse and checksum-verify a recovery phrase.
    pub fn from_phrase(phrase: &str) -> Result<Self> {
        // Bridge input limit: a 24-word phrase is well under this bound.
        if phrase.len() > 512 {
            return Err(Error::InvalidMnemonic);
        }
        let normalized = Zeroizing::new(
            phrase.split_whitespace().collect::<Vec<_>>().join(" "),
        );
        let word_count = normalized.split_whitespace().count();
        let _ = MnemonicLength::try_from(word_count)?;
        let mnemonic = Mnemonic::parse_in(Language::English, &*normalized)
            .map_err(|_| Error::InvalidMnemonic)?;
        let phrase = Zeroizing::new(mnemonic.to_string());
        Ok(Self {
            phrase: phrase.to_string(),
        })
    }

    /// Word count (12 or 24).
    pub fn word_count(&self) -> usize {
        self.phrase.split_whitespace().count()
    }

    /// BIP-39 seed bytes (64) for the optional passphrase (usually empty).
    pub fn to_seed(&self, bip39_passphrase: &str) -> Zeroizing<[u8; 64]> {
        // Already validated at construction; on the (unreachable) parse
        // failure return a zero seed rather than panicking with a wallet open.
        match Mnemonic::parse_in(Language::English, &self.phrase) {
            Ok(mnemonic) => Zeroizing::new(mnemonic.to_seed(bip39_passphrase)),
            Err(_) => Zeroizing::new([0u8; 64]),
        }
    }

    /// Access the phrase. Callers must not log or persist this in plaintext.
    pub fn phrase(&self) -> &str {
        &self.phrase
    }

    /// Entropy bytes for encrypted wallet storage (not the seed).
    pub fn entropy(&self) -> Result<Zeroizing<Vec<u8>>> {
        let mnemonic = Mnemonic::parse_in(Language::English, &self.phrase)
            .map_err(|_| Error::InvalidMnemonic)?;
        Ok(Zeroizing::new(mnemonic.to_entropy()))
    }

    /// Rebuild from stored entropy.
    pub fn from_entropy(entropy: &[u8]) -> Result<Self> {
        // Consistent with from_phrase: only 12/24-word entropy (16/32 bytes).
        // 15/18/21-word entropy from a crafted file is rejected, not opened
        // as a wallet the phrase-restore path could never reproduce.
        if !matches!(entropy.len(), 16 | 32) {
            return Err(Error::InvalidMnemonic);
        }
        let mnemonic =
            Mnemonic::from_entropy_in(Language::English, entropy).map_err(|_| Error::InvalidMnemonic)?;
        let phrase = Zeroizing::new(mnemonic.to_string());
        Ok(Self {
            phrase: phrase.to_string(),
        })
    }

    /// Zeroizing copy of the phrase for the few callers that must hand it to
    /// another component (daemon recover, one-time display). Prefer `phrase()`
    /// borrowing over copying at all.
    pub fn phrase_zeroizing(&self) -> Zeroizing<String> {
        Zeroizing::new(self.phrase.clone())
    }
}

impl std::fmt::Debug for WalletMnemonic {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("WalletMnemonic([redacted])")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generate_and_recover_12() {
        let m = WalletMnemonic::generate(MnemonicLength::Words12).unwrap();
        assert_eq!(m.word_count(), 12);
        let recovered = WalletMnemonic::from_phrase(m.phrase()).unwrap();
        assert_eq!(recovered.phrase(), m.phrase());
        let seed_a = m.to_seed("");
        let seed_b = recovered.to_seed("");
        assert_eq!(&*seed_a, &*seed_b);
    }

    #[test]
    fn generate_24() {
        let m = WalletMnemonic::generate(MnemonicLength::Words24).unwrap();
        assert_eq!(m.word_count(), 24);
    }

    #[test]
    fn rejects_bad_checksum() {
        let bad = "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon aboutx";
        assert!(WalletMnemonic::from_phrase(bad).is_err());
    }

    #[test]
    fn rejects_oversized_phrase_and_non_12_24_entropy() {
        assert!(WalletMnemonic::from_phrase(&"abandon ".repeat(100)).is_err());
        assert!(WalletMnemonic::from_entropy(&[0u8; 20]).is_err());
        assert!(WalletMnemonic::from_entropy(&[0u8; 24]).is_err());
        assert!(WalletMnemonic::from_entropy(&[0u8; 28]).is_err());
        assert!(WalletMnemonic::from_entropy(&[0u8; 16]).is_ok());
    }

    #[test]
    fn passphrase_changes_seed() {
        let m = WalletMnemonic::from_phrase(
            "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about",
        )
        .unwrap();
        assert_ne!(&*m.to_seed(""), &*m.to_seed("TREZOR"));
    }

    #[test]
    fn debug_redacts() {
        let m = WalletMnemonic::generate(MnemonicLength::Words12).unwrap();
        let dbg = format!("{m:?}");
        assert!(dbg.contains("redacted"));
        assert!(!dbg.contains(m.phrase().split_whitespace().next().unwrap()));
    }
}

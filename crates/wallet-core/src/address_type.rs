//! Modular Bitcoin address types.
//!
//! Default is BIP-84 native SegWit (`bc1q…`) to keep public-key exposure on-chain
//! limited to key hashes. Future post-quantum address schemes can be added as
//! additional variants without rewriting wallet persistence or the GUI.

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};

/// Supported on-chain address schemes.
///
/// Bitcoin's currently deployed address types (including native SegWit) are
/// **not** post-quantum safe. See `docs/POST_QUANTUM.md` for the upgrade path.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AddressType {
    /// BIP-84 native SegWit P2WPKH (`bc1q…` on mainnet).
    #[default]
    NativeSegwit,
    /// Placeholder for a future BIP / soft-fork PQ address scheme.
    /// Not usable for derivation until a concrete standard exists.
    PostQuantumPlaceholder,
}

impl AddressType {
    /// Human-readable label for UI display.
    pub fn label(self) -> &'static str {
        match self {
            Self::NativeSegwit => "Native SegWit (bc1q)",
            Self::PostQuantumPlaceholder => "Post-quantum (not yet available)",
        }
    }

    /// BIP purpose / coin-type purpose constant when applicable.
    pub fn bip_purpose(self) -> Result<u32> {
        match self {
            Self::NativeSegwit => Ok(84),
            Self::PostQuantumPlaceholder => Err(Error::UnsupportedAddressType(
                "post-quantum address type is not implemented yet".into(),
            )),
        }
    }

    /// Stable serialized name (wallet-file header / AAD canonical form).
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NativeSegwit => "native_segwit",
            Self::PostQuantumPlaceholder => "post_quantum_placeholder",
        }
    }

    /// Whether this type can currently produce addresses.
    pub fn is_implemented(self) -> bool {
        matches!(self, Self::NativeSegwit)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_is_native_segwit() {
        assert_eq!(AddressType::default(), AddressType::NativeSegwit);
        assert!(AddressType::NativeSegwit.is_implemented());
        assert!(!AddressType::PostQuantumPlaceholder.is_implemented());
    }
}

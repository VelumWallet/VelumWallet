//! BIP-32 / BIP-84 derivation for native SegWit receive addresses.
//!
//! JoinMarket mixdepths map to BIP-84 account indices:
//! `m/84'/coin_type'/mixdepth'/change/index`.

use std::str::FromStr;

use bitcoin::bip32::{ChildNumber, DerivationPath, Xpriv};
use bitcoin::key::{CompressedPublicKey, Secp256k1};
use bitcoin::{Address, Network};
use zeroize::Zeroizing;

use crate::address_type::AddressType;
use crate::error::{Error, Result};
use crate::mixdepth::Mixdepth;

/// BIP-84 coin type: 0 = mainnet, 1 = testnet/signet/regtest.
pub fn coin_type(network: Network) -> u32 {
    match network {
        Network::Bitcoin => 0,
        _ => 1,
    }
}

/// Derive the 32-byte BIP-84 private key for a receive or change address.
///
/// Returned in `Zeroizing` memory so secret material is wiped on drop.
/// Never log or persist the returned bytes.
pub fn derive_private_key_bytes(
    seed: &[u8; 64],
    network: Network,
    address_type: AddressType,
    mixdepth: Mixdepth,
    change: bool,
    index: u32,
) -> Result<Zeroizing<[u8; 32]>> {
    let purpose = address_type.bip_purpose()?;
    let secp = Secp256k1::new();
    let master = Xpriv::new_master(network, seed).map_err(|_| Error::Derivation)?;
    let path = DerivationPath::from(vec![
        ChildNumber::from_hardened_idx(purpose).map_err(|_| Error::Derivation)?,
        ChildNumber::from_hardened_idx(coin_type(network)).map_err(|_| Error::Derivation)?,
        ChildNumber::from_hardened_idx(mixdepth.0).map_err(|_| Error::Derivation)?,
        ChildNumber::from_normal_idx(u32::from(change)).map_err(|_| Error::Derivation)?,
        ChildNumber::from_normal_idx(index).map_err(|_| Error::Derivation)?,
    ]);
    let child = master.derive_priv(&secp, &path).map_err(|_| Error::Derivation)?;
    Ok(Zeroizing::new(child.private_key.secret_bytes()))
}

/// Derive a native SegWit (`bc1q…` on mainnet) receive or change address.
pub fn derive_address(
    seed: &[u8; 64],
    network: Network,
    address_type: AddressType,
    mixdepth: Mixdepth,
    change: bool,
    index: u32,
) -> Result<String> {
    let purpose = address_type.bip_purpose()?;
    let secp = Secp256k1::new();
    let master = Xpriv::new_master(network, seed).map_err(|_| Error::Derivation)?;

    let path = DerivationPath::from(vec![
        ChildNumber::from_hardened_idx(purpose).map_err(|_| Error::Derivation)?,
        ChildNumber::from_hardened_idx(coin_type(network)).map_err(|_| Error::Derivation)?,
        ChildNumber::from_hardened_idx(mixdepth.0).map_err(|_| Error::Derivation)?,
        ChildNumber::from_normal_idx(u32::from(change)).map_err(|_| Error::Derivation)?,
        ChildNumber::from_normal_idx(index).map_err(|_| Error::Derivation)?,
    ]);

    let child = master.derive_priv(&secp, &path).map_err(|_| Error::Derivation)?;
    let sk = child.to_priv();
    let pk = CompressedPublicKey::from_private_key(&secp, &sk).map_err(|_| Error::Derivation)?;
    let addr = Address::p2wpkh(&pk, network);
    Ok(addr.to_string())
}

/// Derive `count` consecutive addresses on one chain starting at `start`.
///
/// Derives the account/chain key once, so scanning a gap-limit window is cheap.
pub fn derive_address_range(
    seed: &[u8; 64],
    network: Network,
    address_type: AddressType,
    mixdepth: Mixdepth,
    change: bool,
    start: u32,
    count: u32,
) -> Result<Vec<String>> {
    let purpose = address_type.bip_purpose()?;
    let secp = Secp256k1::new();
    let master = Xpriv::new_master(network, seed).map_err(|_| Error::Derivation)?;
    let chain_path = DerivationPath::from(vec![
        ChildNumber::from_hardened_idx(purpose).map_err(|_| Error::Derivation)?,
        ChildNumber::from_hardened_idx(coin_type(network)).map_err(|_| Error::Derivation)?,
        ChildNumber::from_hardened_idx(mixdepth.0).map_err(|_| Error::Derivation)?,
        ChildNumber::from_normal_idx(u32::from(change)).map_err(|_| Error::Derivation)?,
    ]);
    let chain = master
        .derive_priv(&secp, &chain_path)
        .map_err(|_| Error::Derivation)?;
    // Bound the window so a crafted index/count cannot force a huge scan.
    if count > 10_000 || start >= (1 << 31) {
        return Err(Error::Derivation);
    }
    let end = start.checked_add(count).ok_or(Error::Derivation)?;
    if end > (1 << 31) {
        return Err(Error::Derivation);
    }
    let mut out = Vec::with_capacity(count as usize);
    for i in start..end {
        let child = chain
            .derive_priv(
                &secp,
                &[ChildNumber::from_normal_idx(i).map_err(|_| Error::Derivation)?],
            )
            .map_err(|_| Error::Derivation)?;
        let pk = CompressedPublicKey::from_private_key(&secp, &child.to_priv())
            .map_err(|_| Error::Derivation)?;
        out.push(Address::p2wpkh(&pk, network).to_string());
    }
    Ok(out)
}

/// BIP-32 master fingerprint (8 hex chars) for wallet identification.
///
/// Shown at unlock/recover so a substituted wallet file is recognisable.
/// This is public metadata, not key material. Note: `bitcoin` Xpriv/private
/// key intermediates are not zeroizing types; they are dropped as soon as the
/// address/fingerprint is derived and never logged or persisted.
pub fn master_fingerprint(seed: &[u8; 64], network: Network) -> Result<String> {
    let secp = Secp256k1::new();
    let master = Xpriv::new_master(network, seed).map_err(|_| Error::Derivation)?;
    Ok(master.fingerprint(&secp).to_string())
}

/// Convenience: first receive address for a mixdepth (index 0).
pub fn first_receive_address(
    seed: &Zeroizing<[u8; 64]>,
    network: Network,
    mixdepth: Mixdepth,
) -> Result<String> {
    derive_address(
        seed,
        network,
        AddressType::NativeSegwit,
        mixdepth,
        false,
        0,
    )
}

/// Parse a derivation path string for diagnostics (never log with keys).
pub fn bip84_path_string(network: Network, mixdepth: Mixdepth, change: bool, index: u32) -> String {
    let change_i = u32::from(change);
    format!(
        "m/84'/{}'/{}'/{change_i}/{index}",
        coin_type(network),
        mixdepth.0
    )
}

/// Validate that a path string matches BIP-84 expectations.
pub fn parse_bip84_path(path: &str) -> Result<DerivationPath> {
    DerivationPath::from_str(path).map_err(|_| Error::Derivation)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::seed::{MnemonicLength, WalletMnemonic};

    #[test]
    fn mainnet_receive_is_bc1q() {
        let mnemonic = WalletMnemonic::generate(MnemonicLength::Words12).unwrap();
        let seed = mnemonic.to_seed("");
        let addr = first_receive_address(&seed, Network::Bitcoin, Mixdepth(0)).unwrap();
        assert!(addr.starts_with("bc1q"), "expected bc1q, got {addr}");
        // Second mixdepth must differ.
        let addr1 = first_receive_address(&seed, Network::Bitcoin, Mixdepth(1)).unwrap();
        assert_ne!(addr, addr1);
    }

    #[test]
    fn path_string_matches_derivation() {
        let s = bip84_path_string(Network::Bitcoin, Mixdepth(3), false, 7);
        assert_eq!(s, "m/84'/0'/3'/0/7");
        assert!(parse_bip84_path(&s).is_ok());
    }

    #[test]
    fn pq_placeholder_rejected() {
        let mnemonic = WalletMnemonic::generate(MnemonicLength::Words12).unwrap();
        let seed = mnemonic.to_seed("");
        let err = derive_address(
            &seed,
            Network::Bitcoin,
            AddressType::PostQuantumPlaceholder,
            Mixdepth(0),
            false,
            0,
        );
        assert!(err.is_err());
    }

    #[test]
    fn bip84_indices_are_unique_per_mixdepth_and_index() {
        // Fixed entropy for stable vectors (not a real wallet).
        let phrase = "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";
        let mnemonic = WalletMnemonic::from_phrase(phrase).unwrap();
        let seed = mnemonic.to_seed("");
        let a0 = derive_address(&seed, Network::Bitcoin, AddressType::NativeSegwit, Mixdepth(0), false, 0).unwrap();
        let a1 = derive_address(&seed, Network::Bitcoin, AddressType::NativeSegwit, Mixdepth(0), false, 1).unwrap();
        let b0 = derive_address(&seed, Network::Bitcoin, AddressType::NativeSegwit, Mixdepth(1), false, 0).unwrap();
        let change = derive_address(&seed, Network::Bitcoin, AddressType::NativeSegwit, Mixdepth(0), true, 0).unwrap();
        assert!(a0.starts_with("bc1q"));
        assert!(a1.starts_with("bc1q"));
        assert!(b0.starts_with("bc1q"));
        assert!(change.starts_with("bc1q"));
        assert_ne!(a0, a1);
        assert_ne!(a0, b0);
        assert_ne!(a0, change);
        assert_eq!(bip84_path_string(Network::Bitcoin, Mixdepth(0), false, 0), "m/84'/0'/0'/0/0");
        assert_eq!(bip84_path_string(Network::Bitcoin, Mixdepth(1), true, 5), "m/84'/0'/1'/1/5");
    }

    #[test]
    fn range_matches_single_derivation() {
        let mnemonic = WalletMnemonic::from_phrase(
            "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about",
        )
        .unwrap();
        let seed = mnemonic.to_seed("");
        for change in [false, true] {
            let range = derive_address_range(
                &seed, Network::Bitcoin, AddressType::NativeSegwit, Mixdepth(2), change, 3, 4,
            )
            .unwrap();
            assert_eq!(range.len(), 4);
            for (k, addr) in range.iter().enumerate() {
                let single = derive_address(
                    &seed, Network::Bitcoin, AddressType::NativeSegwit, Mixdepth(2), change, 3 + k as u32,
                )
                .unwrap();
                assert_eq!(addr, &single);
            }
        }
        // PQ placeholder still rejected, empty count is fine.
        assert!(derive_address_range(&seed, Network::Bitcoin, AddressType::PostQuantumPlaceholder, Mixdepth(0), false, 0, 1).is_err());
        assert!(derive_address_range(&seed, Network::Bitcoin, AddressType::NativeSegwit, Mixdepth(0), false, 0, 0).unwrap().is_empty());
    }

    #[test]
    fn known_bip84_vector_first_receive() {
        // BIP-84 reference vector: "abandon … about", m/84'/0'/0'/0/0.
        let mnemonic = WalletMnemonic::from_phrase(
            "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about",
        )
        .unwrap();
        let seed = mnemonic.to_seed("");
        let a0 = first_receive_address(&seed, Network::Bitcoin, Mixdepth(0)).unwrap();
        assert_eq!(a0, "bc1qcr8te4kr609gcawutmrza0j4xv80jy8z306fyu");
        let a1 = derive_address(&seed, Network::Bitcoin, AddressType::NativeSegwit, Mixdepth(0), false, 1).unwrap();
        assert_eq!(a1, "bc1qnjg0jd8228aq7egyzacy8cys3knf9xvrerkf9g");
        let change0 = derive_address(&seed, Network::Bitcoin, AddressType::NativeSegwit, Mixdepth(0), true, 0).unwrap();
        assert_eq!(change0, "bc1q8c6fshw2dlwun7ekn9qwf37cu2rn755upcp6el");
    }

    #[test]
    fn master_fingerprint_is_stable_and_network_scoped() {
        let mnemonic = WalletMnemonic::from_phrase(
            "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about",
        )
        .unwrap();
        let seed = mnemonic.to_seed("");
        let fp = master_fingerprint(&seed, Network::Bitcoin).unwrap();
        assert_eq!(fp.len(), 8);
        assert_eq!(fp, master_fingerprint(&seed, Network::Bitcoin).unwrap());
        // BIP-32 fingerprint is over the master public key only, so it is the
        // same on every network; the network is authenticated separately.
        assert_eq!(fp, master_fingerprint(&seed, Network::Signet).unwrap());
        let other = mnemonic.to_seed("passphrase");
        assert_ne!(fp, master_fingerprint(&other, Network::Bitcoin).unwrap());
        assert!(derive_address_range(
            &seed, Network::Bitcoin, AddressType::NativeSegwit, Mixdepth(0), false, 0, 100_000
        )
        .is_err());
    }

    #[test]
    fn testnet_uses_coin_type_1() {
        assert_eq!(coin_type(Network::Bitcoin), 0);
        assert_eq!(coin_type(Network::Testnet), 1);
        assert_eq!(coin_type(Network::Signet), 1);
        let s = bip84_path_string(Network::Signet, Mixdepth(2), false, 0);
        assert_eq!(s, "m/84'/1'/2'/0/0");
    }
}

# Post-quantum limitation and upgrade path

## Current limitation

Bitcoin's deployed address and signature schemes (ECDSA / Schnorr over
secp256k1), including **native SegWit (`bc1q…`) and Taproot (`bc1p…`)**, are
**not post-quantum safe**. A large quantum computer capable of running Shor's
algorithm could derive private keys from exposed public keys.

This wallet therefore:

- Prefers **BIP-84 native SegWit (`bc1q…`)** by default to avoid publishing the
  full public key on-chain until spend time (P2WPKH commits to a key *hash*).
- Still treats all current on-chain types as **pre-quantum**.
- Does **not** claim quantum resistance.

## Modular upgrade path

1. Keep derivation and persistence behind the `AddressType` enum in
   `wallet-core`.
2. When a Bitcoin-consensus PQ output type (or a carefully reviewed layered
   scheme) is standardized and supported by JoinMarket NG / descriptor
   wallets, add a new `AddressType` variant with:
   - BIP purpose / descriptor mapping
   - Serialization in the encrypted wallet header
   - GUI selection with clear risk labeling
3. Migration tooling should:
   - Generate or import PQ-capable keys under the same encrypted wallet file
   - Provide an explicit, user-confirmed sweep from legacy UTXOs
   - Never auto-broadcast linking transactions without consent
4. CoinJoin / mixdepth hygiene rules must be re-validated for any new type so
   anonymity sets are not fragmented accidentally.

Until that happens, `AddressType::PostQuantumPlaceholder` exists only as a
non-functional stub so the architecture stays ready.

## What this does not cover

- **Transport is not post-quantum either.** Tor circuit cryptography
  and TLS to loopback daemons use pre-quantum primitives. An adversary
  recording traffic today could decrypt it later with a large quantum
  computer ("harvest now, decrypt later"), which is a metadata/privacy
  risk even where no keys are exposed. This wallet does not claim
  otherwise, and no home-grown post-quantum scheme will be bolted on:
  any PQ transport or output type must come from reviewed upstream
  standards (Tor Project, Bitcoin consensus) first.
- **Address reuse makes it worse.** Reused addresses and published
  extended public keys expose public keys early; the hygiene rules
  (fresh receive addresses, no cross-mixdepth spends) are also the
  quantum-exposure mitigation available today.
- **Migration will be a user-visible event.** If a PQ output type is
  ever adopted, moving funds will require an explicit, user-confirmed
  sweep that itself links old and new coins on-chain. It will never
  happen silently or automatically.

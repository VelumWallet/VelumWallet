# Velum Wallet v0.5.3

> [!IMPORTANT]
> **Open-Source & Self-Custody Notice:** Velum Wallet is free, open-source, non-commercial software provided **"AS IS"** without warranty or liability of any kind. Always verify the PGP signature and SHA-256 checksum below before installing, back up your recovery seed phrase offline, and test with small amounts first. See [License & Disclaimer](../README.md#license--disclaimer) for the full notice.

## Release Artifacts

| File | Size | SHA-256 |
|---|---|---|
| `VelumWallet-0.5.3-c585c47-setup.exe` | `347,403,350` bytes (`~331 MiB`) | `cba3d34c034363c0ff6dbe0aa344f1a8130afa9e8d4c481fa910413668cd073e` |
| `SHA256SUMS` | `102` bytes | Checksum manifest for the installer |
| `SHA256SUMS.asc` | `379` bytes | Detached Ed25519 PGP signature (`652B262562C9FDCF`) |
| `KEYS.asc` | — | Public release signing key (`DD38 3549 DAFA 76D6 8270 16A2 652B 2625 62C9 FDCF`) |

> **Why is the installer ~331 MiB?**
> It is a completely self-contained offline bundle containing **Tor `16.0.3`**, **Neutrino `v1.8.0`**, **JoinMarket NG `0.45.0`**, and Microsoft's offline **WebView2 runtime** (~270 MB) so installation works offline with zero third-party downloads.

---

## Highlights in v0.5.3

- **Bundled Stack:** JoinMarket NG `0.45.0`, Neutrino `v1.8.0`, and Tor `16.0.3` with fail-closed Tor routing and isolated per-network data directories.
- **NSIS Pre-Install Disclaimer:** Clear open-source & self-custody disclaimer screen shown before installation; installs per-user into `Velum Wallet` without requiring administrator privileges.
- **Reliable Send & Immediate Pending History:** Fixed slow-broadcast timeout edge cases (`SEND_OUTCOME_UNKNOWN`) and ensured outgoing transactions appear immediately in **History** as **Pending (0 confirmations)**.
- **Fixed & Max/Sweep Previews:** Both **Mix** and **Send** support live fixed-amount and **Max / sweep** fee previews with worst-case maker-fee disclosure.
- **Privacy Pockets & Guardrails:** Whirlpool-style pocket labels (`Pocket 0 — Deposit / Unmixed`, `Pockets 1–4 — Mixed`), UTXO Freeze/Unfreeze, automatic receiving-address rotation, 1-confirmation incoming Neutrino note, 5-confirmation Mix notice, and Mixed-to-Pocket-0 send warning.
- **Maker & Fidelity Bonds:** Full-width layout with per-CoinJoin (`0.002%` per CoinJoin, not annual) earnings calculator and explicit BIP 65 timelock warnings.
- **Themes & System Tray:** Calm **Light / Copper** default plus **Dark / Copper** and alternate themes; closing the window minimizes to the Windows system tray, and **Quit Velum** cleanly stops all background processes (`privacy-wallet-gui`, `jmwalletd`, `neutrinod`, `tor`).

---

## Quick Verification

### Windows (PowerShell)

```powershell
gpg --import KEYS.asc
gpg --fingerprint 652B262562C9FDCF
# Expected: DD38 3549 DAFA 76D6 8270  16A2 652B 2625 62C9 FDCF

gpg --verify SHA256SUMS.asc SHA256SUMS
(Get-FileHash .\VelumWallet-0.5.3-c585c47-setup.exe -Algorithm SHA256).Hash.ToLower()
# Expected: cba3d34c034363c0ff6dbe0aa344f1a8130afa9e8d4c481fa910413668cd073e
```

### Linux / macOS

```bash
gpg --import KEYS.asc
gpg --verify SHA256SUMS.asc SHA256SUMS
sha256sum -c SHA256SUMS
```

---

## Links

- **Technical Release Paper:** [docs/RELEASE-PAPER-v0.5.3.md](https://github.com/__VELUM_GH_OWNER__/velum-wallet/blob/main/docs/RELEASE-PAPER-v0.5.3.md)
- **Website & Visual Manual:** [velumwallet.com](https://velumwallet.com)
- **PGP Verification Guide:** [velumwallet.com/verify.html](https://velumwallet.com/verify.html)

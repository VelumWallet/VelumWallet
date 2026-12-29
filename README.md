# Velum Wallet

**A veil for your Bitcoin.**

Velum Wallet is a free, open-source, non-commercial privacy-focused Bitcoin desktop wallet for Windows. It combines native **JoinMarket** CoinJoin privacy, a **Neutrino (BIP 157/158)** light client, and bundled **Tor** routing in a beginner-friendly interface — with no full node required, no coordinator server, and **zero Velum operator fees**. It is general-purpose software for protecting ordinary financial privacy and improving Bitcoin fungibility.

> **Beta Release:** Velum Wallet `v0.5.7` is a **beta release** under active development, and we are continuously working on improvements and updates. Please back up your seed phrase and verify the backup, and start with **Signet** or small amounts on Mainnet. Found a bug or have feedback? Please report it on [GitHub Issues](https://github.com/VelumWallet/VelumWallet/issues).

[Core Architecture](#core-architecture--bundled-components) · [Key Features](#key-features) · [Seed Recovery & Moving to Another Wallet](#seed-recovery--moving-to-another-wallet) · [Troubleshooting & Common Errors](#troubleshooting--common-errors) · [Verify Downloads](#verify-gpg-signature--sha-256-checksum) · [Build from Source](#build-from-source)

- **Website & Visual Manual:** [velumwallet.com](https://velumwallet.com)
- **Latest Release:** [`v0.5.7 (Beta)` on GitHub Releases](https://github.com/VelumWallet/VelumWallet/releases/tag/v0.5.7)
- **Release Paper:** [Release Paper v0.5.7 (Beta)](https://github.com/VelumWallet/VelumWallet/releases/tag/v0.5.7)
- **Release Notes:** [Release Notes v0.5.7 (Beta)](https://github.com/VelumWallet/VelumWallet/releases/tag/v0.5.7)
- **PGP Release Key:** [KEYS.asc](KEYS.asc) (`DD38 3549 DAFA 76D6 8270 16A2 652B 2625 62C9 FDCF`, Key ID `652B262562C9FDCF`)

> **Independent Project & Official Channels:**
> Velum Wallet is an independent, non-commercial, open-source Bitcoin-only desktop wallet. It has no exchange, no token, no cloud custody, no mobile app, and no affiliation with any similarly named wallet, exchange, or service. Only trust official links on [velumwallet.com](https://velumwallet.com), our verified Nostr identity (`_@velumwallet.com`), and releases signed with GPG key `652B262562C9FDCF`.

![Velum Wallet 0.5.7 Overview](docs/media/overview.png)

---

## Core Architecture & Bundled Components

Velum installs per-user on Windows 10/11 (no administrator privileges required) and bundles every backend locally so it never fetches runtime binaries from third parties at install time:

| Component | Version | Role |
|---|---|---|
| **JoinMarket NG** | `0.45.0` | Decentralized CoinJoin protocol (Taker, Auto-Mix tumbler, Maker & Fidelity Bonds) |
| **Neutrino (`neutrinod`)** | `v1.8.0` | BIP 157/158 compact block-filter light client — no full node, no trusted xpub server |
| **Tor** | `16.0.3` | All JoinMarket directory traffic, CoinJoin peer messaging, and Neutrino P2P connections routed over Tor |
| **Desktop Shell** | Tauri v2 + Rust | Native Windows GUI with offline WebView2 runtime bundled |

> **Why is the Windows installer ~331 MiB (347 MB)?**
> The installer is a **100% self-contained offline bundle**. It includes Microsoft's offline WebView2 runtime (~270 MB) alongside Tor `16.0.3`, Neutrino `v1.8.0`, and JoinMarket NG `0.45.0`. That makes the initial download larger, but guarantees **zero external downloads at install time** — the installer never contacts Microsoft or any third-party CDN.

---

## Key Features

- **Calm Light / Copper default + Dark / Copper & alternate themes:** Clean beginner-friendly layout with optional Expert coin-control mode.
- **Whirlpool-style privacy pockets (Mixdepths 0–4):** Five isolated pockets keep unmixed deposits (`Pocket 0 — Deposit / Unmixed`) strictly separated from mixed coins (`Pockets 1–4 — Mixed`). Individual UTXOs can be labeled and frozen/unfrozen in the **Coins** tab.
- **Automatic receiving-address rotation & 90-second balance refresh:** Receive displays a fresh Bech32 address after every use, notes that incoming external deposits appear after **1 confirmation** under Neutrino, and refreshes balances automatically every 90 seconds while unlocked.
- **Single Mix & Auto-Mix (Tumbler):**
  - **Auto-Mix is the recommended hands-free choice for most beginners.** It automatically mixes your coins across pockets over time and is the default when you open **Mix**. Use **Single Mix** when you want a quick one-round mix.
  - Clear **5-confirmation** notice before mixing newly received coins.
  - Configurable maker count (**2–20** custom makers, default 4) with live pre-flight fee previews for both fixed amounts and **Max / sweep** mixes — Velum never silently lowers your maker count.
  - **Auto-Mix** schedules randomized multi-hop CoinJoins across pockets over hours or days with one-click Start/Stop.
  - In **Expert Mode**, **Mix → Auto-Mix → Step 1 → Advanced schedule** (under the mixdepth balances) lets you set minimum/maximum makers, the mean wait between hops, minimum transactions per pocket, and maker sessions; click **Create plan preview** again after any change. See the [User Manual](docs/USER_MANUAL.md).
- **Privacy-aware Send & immediate Pending History:**
  - Live fee-rate selection (Economy, Normal, Fast, Custom) and **Max / sweep** preview.
  - Outgoing transactions appear immediately in **History** as **Pending (0 confirmations)** upon broadcast.
  - Built-in privacy warning if you attempt to send mixed coins back into `Pocket 0` (unmixed).
- **Maker & Fidelity Bonds:**
  - Run as a JoinMarket liquidity maker directly from the **Maker** tab (available in **Expert Mode**) to earn maker fees and help others mix.
  - Built-in earnings calculator clarifying that JoinMarket relative maker fees (such as `0.002%`) are **per CoinJoin**, not annual — with realistic annual yield and timelock timeframe expectations (1, 3, 6, or 12 months).
- **Wasabi-style Windows System Tray:** Closing the window with `X` minimizes Velum to the system tray so Auto-Mix or Maker sessions keep running; double-click restores the window, and right-click **Quit Velum** performs a clean shutdown leaving zero background processes (`privacy-wallet-gui`, `jmwalletd`, `neutrinod`, `tor`).

| Privacy Pockets & Coin Control | Auto-Mix Schedule | Maker & Fidelity Bonds |
|---|---|---|
| ![Coins & Pockets](docs/media/coins-pockets.png) | ![Auto-Mix](docs/media/automix-schedule.png) | ![Maker & Fidelity Bonds](docs/media/maker-bonds.png) |

---

## Privacy Protections

- **Isolated Tor connections:** Velum's managed Tor opens two separate local SOCKS5 ports, one for Neutrino and one for JoinMarket NG and its order book watcher. Both use `IsolateSOCKSAuth IsolateDestAddr IsolateDestPort`, separating blockchain syncing from CoinJoin traffic and separating connections by SOCKS credentials, destination address, and destination port. Velum checks both ports and does not fall back to a direct connection if Tor fails. An explicitly selected external Tor client uses the single endpoint you provide, so Velum cannot enforce separate ports there.
- **Send privacy suggestions:** When a custom payment is within 5% or 25,000 sats of the amount Max can spend, Send optionally suggests switching to **Max** to avoid creating a leftover change coin. This only changes the amount; review the preview before confirming. An amber warning also appears when a payment would combine mixed and unmixed coins, or mixed coins and leftover change. These checks run locally on your device.
- **Recovery phrase protection:** Velum recommends writing your recovery phrase on paper. If you copy or cut recovery words, Velum clears the clipboard after 45 seconds, or when you lock the wallet or close the window, but only if the clipboard still contains those words. Copying them again restarts the timer. Copied receiving addresses remain on the clipboard. On supported Windows versions, Velum excludes its window from screen capture while a recovery phrase is displayed and shows a small badge. Windows clipboard history and third-party clipboard managers may retain their own copies.

## Fees, Honestly

- **Velum project fee:** **0 sats (0%)**. No hidden fees, no operator cut, no telemetry, no analytics.
- **Bitcoin network fees:** Paid to Bitcoin miners for on-chain sends and CoinJoins.
- **JoinMarket maker fees (Mix only):** Paid directly to peer makers providing CoinJoin liquidity, disclosed with worst-case bounds before you confirm. When you run **Maker** mode, peer takers pay maker fees to you.

---

## Seed Recovery & Moving to Another Wallet

There are two different things you can do: **move your bitcoin to a new wallet that has its own seed phrase**, or **import your existing Velum seed phrase into another wallet**. Importing the same seed opens the same wallet in a different app; it does not move any coins.

### Easiest way: send each pocket to a new address

If you simply want to move your Bitcoin to a different wallet with its own seed, the easiest and cleanest method is to **send each pocket separately to a freshly generated receive address** in the new wallet. You do not need to share your Velum seed phrase with the other wallet.

1. Create the new wallet, back up its own seed phrase offline, and make sure both wallets are on the same network (Mainnet, or Signet/Testnet).
2. In the new wallet, open **Receive** and copy a freshly generated receive address.
3. In Velum, open **Send**, paste that address, and choose one pocket to send from.
4. Choose **Max** to send that pocket's spendable coins minus the network fee, or enter a fixed amount.
5. Press **Preview send**. Check the full destination address, the source pocket, the amount, and the fee. Then enter your password and press **Confirm Send**.
6. Check that the coins arrive in the new wallet. Repeat for each remaining pocket, **generating a different new receive address every time**.
7. Open **Coins** in Velum to check for anything left behind, such as frozen coins, unconfirmed coins, or leftover change. Keep your original Velum backup until every coin has been moved.

**Never combine multiple pockets into one transaction, and never send several pockets to the same address.** Combining pockets or reusing an address publicly links those coins together. Keeping each pocket separate preserves the privacy you built by mixing. In the new wallet, continue to keep these coins separate when you spend them.

- If a pocket contains both mixed coins and **"Needs care"** leftover change, Velum's **Max** leaves the leftover change behind. Move that leftover coin on its own from the **Coins** screen to yet another fresh address.
- Each transfer pays a Bitcoin network fee. A direct **Send** is recorded on the public blockchain and does not itself add CoinJoin privacy. If you want to mix first, use **Mix**, wait for the mixed coins to confirm, and then move each pocket separately.
- You can leave time between transfers. There is no need to move every pocket at once.

### Importing your Velum 12-word seed into another wallet

Velum uses the standard **BIP-39** seed phrase format and **BIP-84 Native SegWit** addresses. On Mainnet these addresses start with `bc1q`; on Signet and Testnet they start with `tb1q`. Your five privacy pockets are **five separate accounts** derived from the same seed:

| Velum pocket | Mainnet account | Signet / Testnet account |
| --- | --- | --- |
| Pocket 0 | `m/84'/0'/0'` | `m/84'/1'/0'` |
| Pocket 1 | `m/84'/0'/1'` | `m/84'/1'/1'` |
| Pocket 2 | `m/84'/0'/2'` | `m/84'/1'/2'` |
| Pocket 3 | `m/84'/0'/3'` | `m/84'/1'/3'` |
| Pocket 4 | `m/84'/0'/4'` | `m/84'/1'/4'` |

The same accounts apply if you created a 24-word Velum wallet. Velum does not use an optional BIP-39 passphrase. Within each account, receive addresses use chain `/0/` and change addresses use chain `/1/`, for example `m/84'/0'/1'/0/0` for the first receive address of Pocket 1 on Mainnet. Scan both chains.

**Single-account wallets:** Many mobile and basic wallets only scan account `0'` by default, so they will **only show Pocket 0**. Your other pockets are **not lost**; they are simply on accounts `1'` through `4'`. Do not delete your backup. Restore the seed in Velum or in a multi-account wallet to see all of them.

**Multi-account wallets:** **Sparrow Wallet**, **Electrum**, or any **JoinMarket** wallet can recover all five pockets by importing accounts `m/84'/0'/0'` through `m/84'/0'/4'` (use the Signet/Testnet paths above for those networks).

1. Download the other wallet from its official source and verify it. Open it on a computer you trust.
2. Choose to restore from an existing **BIP-39** seed and select **Native SegWit (BIP-84, P2WPKH)**. In Electrum, enable the BIP-39 seed option during import, because Electrum uses its own seed format by default.
3. Enter your seed phrase in order and set the derivation path for the first account, `m/84'/0'/0'`.
4. Add each remaining account as a separate wallet or account, using the same seed and the next path, up to `m/84'/0'/4'`. JoinMarket wallets use these accounts as mixdepths 0–4. Name each one after its pocket so you keep them apart.
5. Wait for the scan to finish and compare the balance of each account with Velum. If a coin is still missing, check the network, make sure change addresses are included, and increase the **gap limit** slightly (for example, from 20 to 40 or 50) before rescanning. The gap limit is how many unused addresses in a row a wallet checks before it stops looking. Velum's default gap limit is 20.

### Fidelity Bonds (Expert Mode)

If you created a **Fidelity Bond**, those timelocked coins (UTXOs) use a **JoinMarket-specific P2WSH timelock script**. Standard BIP-84 wallets such as Sparrow or Electrum cannot spend them and may not display them. The coins are not lost.

1. Keep your original Velum seed phrase, and note the bond's locktime if you have it.
2. Restore that seed in **Velum** or a compatible **JoinMarket** wallet on the correct network, and let it sync.
3. Wait until the bond's locktime expires. Bitcoin's timelock rules can add roughly an hour after the stated unlock time.
4. Use Velum or JoinMarket to spend the unlocked bond to a fresh address, keeping it separate from your other pockets.

### Restore your wallet in Velum

To keep using Velum on a new computer or after reinstalling, choose **Recover from a phrase** (or **Import / recover** in the wallet chooser), select the correct network, choose a wallet birthday earlier than your first received payment, and enter your seed phrase. Velum scans all five pockets automatically.

### Keep your seed phrase safe

> **Always back up your 12-word seed phrase offline and never enter it on any website.** Write the words on paper or metal and store them privately. Only enter them directly into a verified wallet app that you installed yourself. No legitimate website or support person will ever ask for your seed phrase. Anyone who has these words can spend your bitcoin.

---

## What's New in v0.5.7 (Beta)

- **One-click Refresh coins:** When coins run out of JoinMarket CoinJoin (PoDLE) attempts, Velum detects it before mixing and shows a calm **Refresh coins** button right where you are (Mix, Auto-Mix, or Coins). Before you confirm, it shows the estimated Bitcoin network fee, explains why the refresh is needed, and notes that it links those coins together (a Mix would spend them together anyway). Nothing is spent until you confirm with your password.
- **Auto-Mix resumes after Refresh:** If you start Refresh coins from the Auto-Mix screen, Velum shows *"Waiting for confirmations (x of 5), Auto-Mix will continue"* (with a Cancel button) and resumes Auto-Mix on its own once 5 confirmations arrive.
- **Calm Auto-Mix retry status & Try again:** Both Easy and Expert Mode now show live retry attempts (*"Retrying (attempt N of 4)"*, backoff time, *"No funds moved"*, and the previous attempt's plain-language reason). The schedule table column is now clearly labeled **Wait after this step**, and failed plans offer a one-click **Try again** button.
- **Plain-language error fixes:** Blocking errors in Mix, Auto-Mix, and Send explain what happened in one calm sentence with a one-click fix where possible, keeping raw error text tucked under **Technical details**.
- **Expert Mode log export:** **Settings → Diagnostics & Bug Reports** (Expert Mode) adds **Open log folder** and **Export logs for bug report**, exporting a redacted ZIP (addresses, txids, onion hosts, non-local IPs, and user paths removed; never includes wallets, seeds, commitment history, or auth tokens).

## Troubleshooting & Common Errors

See [Troubleshooting & Common Errors in the User Manual](docs/USER_MANUAL.md#troubleshooting--common-errors) or the [website Q&A](https://velumwallet.com/faq.html#errors) for causes and step-by-step fixes.

- **PoDLE commitment failed:** No coins were spent. The proof needs a single coin with at least **5 confirmations**, worth at least **20% of the Mix amount**, with **unused proof retries**. Wait for confirmations, refresh the coin by sending it to a fresh address in the same pocket (or receive a fresh coin) and wait 5 confirmations, or mix from another pocket. See [PoDLE fixes](docs/USER_MANUAL.md#podle-commitment-failed).
- **Not enough makers:** Each maker sets its own minimum (often 0.002–0.003 BTC or more on Mainnet). Adjust the amount, wait, or change the custom maker count in **Settings → Appearance**.
- **Mix failed, timed out, or exceeded a fee cap:** An incomplete CoinJoin spends no coins. Check **History**, wait, and create a new preview before retrying.
- **Slow Tor or Neutrino sync:** The first compact block filter sync over Tor takes the longest. Let it finish; if it stops progressing, check **Settings → Status**.
- **"Needs care" coins and privacy warnings:** Keep leftover change separate from mixed coins, and never combine pockets.
- **⇄ Internal transfer:** A direct move between your own pockets. Use **Mix** when you want CoinJoin privacy.
- **Missing pockets in another wallet:** Import all five accounts, as described in [Seed Recovery & Moving to Another Wallet](#seed-recovery--moving-to-another-wallet).

---

## Verify GPG Signature & SHA-256 Checksum

Always verify both the PGP signature and the SHA-256 checksum before running the installer.

- **Signing Key:** `Velum Wallet Release Signing <releases@velumwallet.com>`
- **Fingerprint:** `DD38 3549 DAFA 76D6 8270 16A2 652B 2625 62C9 FDCF`
- **Key ID:** `652B262562C9FDCF`

Download `VelumWallet-0.5.7-x64-setup.exe` (`347,552,279` bytes, SHA-256 `c0527070e7ff2353520b18f30ffc84f10039822c688609f52a207e251ea783f9`), `VelumWallet-0.5.7-x64-setup.exe.asc`, `SHA256SUMS.txt`, `SHA256SUMS.txt.asc`, and `velum-release-signing-key.asc` from the [GitHub Releases page](https://github.com/VelumWallet/VelumWallet/releases/tag/v0.5.7) into the same folder. The signing key is also in this repository as [KEYS.asc](KEYS.asc).

### Windows (PowerShell)

```powershell
# 1. Import the release signing key (one time) and verify its fingerprint
gpg --import velum-release-signing-key.asc
gpg --fingerprint 652B262562C9FDCF
# Expected: DD38 3549 DAFA 76D6 8270  16A2 652B 2625 62C9 FDCF

# 2. Verify the detached PGP signature on SHA256SUMS.txt
gpg --verify SHA256SUMS.txt.asc SHA256SUMS.txt
# Expected: Good signature from "Velum Wallet Release Signing <releases@velumwallet.com>"

# 3. Verify the installer SHA-256 hash matches SHA256SUMS.txt
(Get-FileHash .\VelumWallet-0.5.7-x64-setup.exe -Algorithm SHA256).Hash.ToLower()
Get-Content .\SHA256SUMS.txt
```

### Linux / macOS

```bash
gpg --import velum-release-signing-key.asc
gpg --fingerprint 652B262562C9FDCF
gpg --verify SHA256SUMS.txt.asc SHA256SUMS.txt
sha256sum -c SHA256SUMS.txt
```

---

## Build from Source

Velum Wallet is built with Rust, Tauri v2, and a static HTML/CSS/JS frontend (no external runtime dependencies).

### Prerequisites (Windows 10/11)

- Rust toolchain (`rustup`, stable MSVC target `x86_64-pc-windows-msvc`)
- Visual Studio Build Tools (C++ workload) and NSIS 3
- Python 3.12+ (for packaging the pinned JoinMarket NG `0.45.0` wheel/venv)
- Pinned release binaries for Tor `16.0.3` and Neutrino `v1.8.0` (verified by SHA-256; see [docs/WINDOWS_INSTALLER.md](docs/WINDOWS_INSTALLER.md))

### Build Commands

```powershell
git clone https://github.com/VelumWallet/VelumWallet.git
cd VelumWallet

# Run Rust workspace tests
cargo test --workspace

# Build the Windows GUI & NSIS installer
cd apps\windows-gui
cargo tauri build --bundles nsis
```

See [docs/WINDOWS_INSTALLER.md](docs/WINDOWS_INSTALLER.md) and [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) for the complete packaging pipeline and pinned component hashes.

---

## Documentation

- [Release Paper v0.5.7 (Beta)](https://github.com/VelumWallet/VelumWallet/releases/tag/v0.5.7) — Architecture, JoinMarket privacy model, threat model & non-goals, Maker economics, and Signet verification evidence
- [Release Notes v0.5.7 (Beta)](https://github.com/VelumWallet/VelumWallet/releases/tag/v0.5.7) — Artifacts, checksums, highlights, and upgrade notes
- [User Manual](docs/USER_MANUAL.md) — Full step-by-step guide
- [Seed Recovery & Moving to Another Wallet](docs/USER_MANUAL.md#seed-recovery--moving-to-another-wallet) — Move funds to a new wallet or import your seed
- [Troubleshooting & Common Errors](docs/USER_MANUAL.md#troubleshooting--common-errors) — Causes and fixes for common messages
- [Architecture](docs/ARCHITECTURE.md) — Component boundaries, IPC, and local backend supervision
- [Backends](docs/BACKENDS.md) — Tor, Neutrino, and JoinMarket NG integration details
- [Windows Installer](docs/WINDOWS_INSTALLER.md) — Offline bundling and per-user NSIS hardening

---

## License & Disclaimer

Velum Wallet is free, open-source, non-commercial software distributed under the MIT License (see [LICENSE](LICENSE)).

> **IMPORTANT DISCLAIMER:**
>
> **Non-commercial open-source software:** Velum Wallet is strictly free, non-commercial, independent open-source software. It is not a company and provides no commercial service. The project collects no fees or commissions and solicits no donations. Bitcoin network fees are paid to miners, and optional JoinMarket maker fees are paid directly between peers.
>
> **Non-custodial local software:** Velum Wallet is a non-custodial desktop interface that runs locally and connects to the decentralized JoinMarket protocol. The project operates no central coordinator and no hosted servers for the wallet. The project and its contributors have no access to or control over users' keys or funds.
>
> **No warranty or liability:** This software is provided "AS IS", without warranty of any kind, express or implied, and without liability of any kind. To the maximum extent permitted by applicable law, the authors, contributors, and copyright holders are not liable for any claim, damages, or loss, including loss of Bitcoin or other funds, arising from or in connection with the software or its use.
>
> **User responsibility:** Users are solely responsible for safeguarding their recovery seed phrase, wallet files, backups, and passwords; for verifying the integrity and authenticity of the software before installing or using it; and for ensuring that their use complies with all applicable local laws and regulations. The software is intended for lawful use to protect ordinary financial privacy and Bitcoin fungibility.
>
> Always test with small amounts first.

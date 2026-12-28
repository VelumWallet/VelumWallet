# Velum Wallet v0.5.3 — Technical Release Paper

- **Version:** `0.5.3` (commit `c585c47`)
- **Platform:** Windows 10 / Windows 11 (`x86_64`, per-user NSIS installer)
- **Repository:** `https://github.com/__VELUM_GH_OWNER__/velum-wallet`
- **Website:** `https://velumwallet.com`
- **Release Signing Key:** `DD38 3549 DAFA 76D6 8270 16A2 652B 2625 62C9 FDCF` (`652B262562C9FDCF`)
- **License:** MIT (free, open-source, non-commercial)

---

## 1. Executive Summary

Velum Wallet brings decentralized **JoinMarket** CoinJoin privacy to Windows desktop users without requiring a full Bitcoin node, a centralized CoinJoin coordinator, or command-line configuration. Every component required to sync the blockchain privately, discover CoinJoin liquidity, and construct collaborative transactions is bundled into a single offline Windows installer:

- **JoinMarket NG `0.45.0`** (`jmwalletd`) for BIP 32/84 HD wallet management, CoinJoin taker/tumbler execution, maker liquidity offers, and BIP 65 timelocked Fidelity Bonds.
- **Neutrino `v1.8.0`** (`neutrinod`) for BIP 157/158 compact block-filter light-client synchronization directly over the Bitcoin P2P network.
- **Tor `16.0.3`** for mandatory network-layer anonymization of JoinMarket directory servers, peer CoinJoin negotiations, and Neutrino P2P connections.
- **Rust + Tauri v2 Desktop GUI** providing a calm, beginner-friendly interface with strict pocket separation, pre-flight fee disclosures, and an optional Expert coin-control mode.

Velum charges **0 sats (0%)** in operator fees and contains **zero** telemetry, analytics, crash-reporting beacons, or third-party network calls.

---

## 2. System Architecture

Velum operates as a locally supervised four-process stack bound exclusively to `127.0.0.1`:

```text
+-------------------------------------------------------------------+
|  Velum Desktop GUI (Tauri v2 / Rust + WebView2, local assets)     |
|  - Window + System Tray lifecycle, strict CSP, no external loads  |
+---------------------------+---------------------------------------+
                            | localhost IPC (Tauri commands)
+---------------------------v---------------------------------------+
|  Rust Supervisor & Wallet Core                                    |
|  - Manages Tor, Neutrino, and JoinMarket NG child processes       |
|  - Enforces per-user ACLs, clean shutdown, and JWT session auth   |
+-----------+---------------------------------------+---------------+
            | localhost REST/RPC                    | localhost SOCKS5
+-----------v-------------------+   +---------------v---------------+
|  JoinMarket NG 0.45.0         |   |  Tor 16.0.3                   |
|  (jmwalletd, local encrypted  |-->|  (SOCKS5 proxy for directory  |
|   wallet & CoinJoin engine)   |   |   servers, peers & Neutrino)  |
+-----------+-------------------+   +---------------+---------------+
            | localhost RPC                         | Tor P2P
+-----------v-------------------+                   |
|  Neutrino v1.8.0 (neutrinod)  |-------------------+
|  (BIP 157/158 compact filters)|
+-------------------------------+
```

### Key Architectural Guarantees

1. **Offline Per-User Installation:** The NSIS installer (`347,403,350` bytes / `~331 MiB`) bundles Microsoft's offline WebView2 runtime alongside Tor, Neutrino, and JoinMarket NG. Installation requires no administrator rights and makes zero network requests.
2. **Fail-Closed Privacy:** If Tor fails to bootstrap or Neutrino is not synced, Velum halts and reports status rather than falling back to clearnet.
3. **Deterministic Clean Teardown:** Closing the main window hides Velum to the Windows system tray (preserving running Auto-Mix or Maker sessions). Selecting **Quit Velum** from the tray stops `jmwalletd`, `neutrinod`, and `tor` cleanly, leaving zero orphaned background processes.

---

## 3. JoinMarket CoinJoin Privacy Model

Unlike coordinator-based CoinJoin wallets where a single server orchestrates rounds (and can censor, log, or charge percentage fees), **JoinMarket** is a decentralized peer-to-peer marketplace:

- **Takers (Mix / Auto-Mix):** Users who want immediate privacy pay small fees to peer **Makers** to join a collaborative transaction. Each equal-output CoinJoin breaks deterministic input-to-output heuristics across the chosen maker set.
- **Makers (Offer & Fidelity Bonds):** Users who keep liquidity online earn small fees per CoinJoin while simultaneously increasing their own anonymity set. Optional **Fidelity Bonds** (BIP 65 timelocked UTXOs) provide Sybil resistance by weighting orderbook selection toward makers with provable time-value opportunity cost.
- **Five Isolated Privacy Pockets (Mixdepths 0–4):**
  - `Pocket 0 — Deposit / Unmixed`: Default destination for external incoming funds.
  - `Pockets 1–4 — Mixed`: Destinations for CoinJoin outputs.
  - Velum strictly prevents accidental cross-pocket input merging in beginner mode and displays an explicit privacy warning if a user attempts to send mixed coins back into `Pocket 0`.
- **No Silent Degradation:** Velum enforces a user-configurable maker count (**2–20**, default 4) and never silently reduces the maker count to force a mix through.

---

## 4. Neutrino (BIP 157/158) + Tor Network Isolation

Traditional light wallets (Electrum, SPV bloom filters) leak a user's entire address set or xpub to third-party indexing servers. Velum eliminates trusted indexers by using **BIP 157/158 compact block filters** via `neutrinod` routed over **Tor `16.0.3`**:

- **Client-Side Filter Matching:** Neutrino downloads compact Golomb-coded filters for each block and checks locally whether any wallet script matches.
- **Full-Block Download on Match:** When a filter matches, Neutrino downloads the entire block from a P2P peer over Tor — the peer never learns which transaction or address inside the block belongs to the wallet.
- **Operational Trade-offs Explained Clearly in UI:**
  - External incoming deposits are detected once confirmed in a block (**1 confirmation**), which Velum explains directly on the Receive screen.
  - Outgoing transactions broadcast by Velum itself appear immediately in **History** as **Pending (0 confirmations)** so the user has instant feedback.
  - Newly received coins require **5 confirmations** before entering a CoinJoin mix to prevent reorg-induced mix failures.

---

## 5. Threat Model & Non-Goals

### What Velum Protects Against

- **Blockchain clustering & heuristic tracking:** Equal-output JoinMarket CoinJoins and strict 5-pocket UTXO isolation resist common-input-ownership and change-address heuristics.
- **Address/xpub surveillance by light-wallet servers:** BIP 157/158 filters + Tor remove third-party xpub servers from the trust model.
- **IP address correlation:** Tor isolates Neutrino P2P peers, JoinMarket directory servers, and CoinJoin counterparties from the user's real IP address.
- **Coordinator censorship or fee extraction:** JoinMarket has no central coordinator; Velum takes 0% fees.

### Explicit Non-Goals & Residual Risks

- **Compromised Host OS:** Velum cannot protect funds or seed phrases on a Windows machine infected with malware, keyloggers, or unauthorized remote access.
- **Physical Coercion or Lost Seed Phrases:** Velum is strictly non-custodial. If you lose your 12/24-word recovery phrase and wallet password, funds are permanently unrecoverable.
- **Post-Mix User Behavior (OPSEC):** Consolidating mixed UTXOs with unmixed coins, reusing addresses, or sending mixed funds back to exchanges can degrade privacy after mixing.
- **Global Passive Adversary:** Tor provides strong practical anonymity but does not defend against a global adversary performing end-to-end traffic timing correlation across the entire internet.

---

## 6. Maker & Fidelity Bonds Economics

JoinMarket maker fees are frequently misunderstood by newcomers who confuse per-transaction relative fees with annual percentage yields. Velum's **Maker** tab includes an interactive earnings calculator designed for complete transparency:

- A relative maker fee such as **`0.002%`** is earned **per CoinJoin transaction**, not per year.
- Annualized earnings depend on: (1) total liquid balance offered, (2) relative or absolute fee set, (3) market demand / fill frequency, and (4) Fidelity Bond lock value & duration (1, 3, 6, or 12 months).
- **Fidelity Bond Warning:** Funds locked in a BIP 65 Fidelity Bond are cryptographically unspendable until the chosen UTC locktime expires — **even with your recovery seed phrase**. Velum requires explicit confirmation before generating a bond address.

---

## 7. Signet Verification Evidence (`v0.5.3`, commit `c585c47`)

Before tagging `v0.5.3`, the exact signed Windows installer (`VelumWallet-0.5.3-c585c47-setup.exe`, SHA-256 `cba3d34c034363c0ff6dbe0aa344f1a8130afa9e8d4c481fa910413668cd073e`) underwent a complete first-time-user audit on a clean Windows Signet installation:

| Area Verified | Result |
|---|---|
| **NSIS Installer & Disclaimer** | Open-source & self-custody disclaimer displayed before install; clean per-user install to `Velum Wallet` |
| **Wallet Recovery & Auth** | Seed recovery restored `4,874,962` sats cleanly; wrong password rejected with clear inline error |
| **Receive & Balance Refresh** | Fresh Bech32 address rotation, 1-confirmation Neutrino note, and 90-second automatic refresh verified |
| **Coins & Privacy Pockets** | Whirlpool-style pocket labels (`Pocket 0 — Deposit / Unmixed`, `Pockets 1–4 — Mixed`) and UTXO Freeze/Unfreeze verified |
| **Orderbook & Mix (Single + Auto-Mix)** | Live Signet orderbook loaded; fixed-amount and Max/sweep fee previews passed; 5-conf notice verified; Auto-Mix Start/Stop ran with zero JWT errors |
| **Live Signet Send & Pending History** | Max/sweep preview passed; live `50,000` sat send broadcast cleanly (Signet tx `0cb6c9e6a1ec48b73eba99afbb75a82b4fdfc104ef0e787b2362962b843bad38`) with immediate Pending (0-conf) entry in History; Mixed-to-Pocket-0 privacy warning verified |
| **Maker & Fidelity Bonds** | Full-width layout and per-CoinJoin earnings calculator verified |
| **Settings, Themes & System Tray** | Custom maker count validation (`2–20`, rejecting `25`) verified; Light/Copper & Dark/Copper contrast verified; `X` hides to tray, double-click restores, **Quit Velum** leaves zero background processes |

*Note: All live end-to-end tests were performed on Bitcoin Signet; Mainnet support uses the same audited codebase and isolated Mainnet Neutrino/JoinMarket data directories.*

---

## 8. Release Signing & Reproducible Build Roadmap

- **Current (`v0.5.3`):** Every release manifest (`SHA256SUMS`) is signed with Ed25519 PGP key `DD38 3549 DAFA 76D6 8270 16A2 652B 2625 62C9 FDCF` (`KEYS.asc` published in both the repository and `velumwallet.com/KEYS.asc`). All upstream binaries (Tor, Neutrino, JoinMarket NG) are version-pinned and SHA-256 verified during packaging.
- **Roadmap:** Deterministic container/CI build recipes and multi-party PGP attestation (Bitcoin Core / Sparrow style) to allow independent builders to reproduce the installer bit-for-bit.

---

## 9. Disclaimer

**Non-commercial open-source software:** Velum Wallet is strictly free, non-commercial, independent open-source software. It is not a company and provides no commercial service. The project collects no fees or commissions and solicits no donations. Bitcoin network fees are paid to miners, and optional JoinMarket maker fees are paid directly between peers.

**Non-custodial local software:** Velum Wallet is a non-custodial desktop interface that runs locally and connects to the decentralized JoinMarket protocol. The project operates no central coordinator and no hosted servers for the wallet. The project and its contributors have no access to or control over users' keys or funds.

**No warranty or liability:** This software is provided "AS IS", without warranty of any kind, express or implied, and without liability of any kind. To the maximum extent permitted by applicable law, the authors, contributors, and copyright holders are not liable for any claim, damages, or loss, including loss of Bitcoin or other funds, arising from or in connection with the software or its use.

**User responsibility:** Users are solely responsible for safeguarding their recovery seed phrase, wallet files, backups, and passwords; for verifying the integrity and authenticity of the software before installing or using it; and for ensuring that their use complies with all applicable local laws and regulations. The software is intended for lawful use to protect ordinary financial privacy and Bitcoin fungibility.

Always test with small amounts before committing significant funds.

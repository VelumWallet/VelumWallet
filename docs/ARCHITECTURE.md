# Architecture

## Goals

Beginner-friendly Windows wallet using JoinMarket NG for CoinJoin coordination
and a Neutrino compact-filter light client so a full Bitcoin Core node is not
required. The eventual UX should feel similar to Wasabi Wallet (simple Mix
button, visual mixdepths, strong hygiene). Mix core logic (CoinJoin request prep + status handling against
`jmwalletd`) and mixdepth hygiene enforcement are implemented in
`wallet-core`. Beginner Mix (taker) is wired through `GuiSession` and the Windows GUI.

## Process model

```
┌─────────────────────────────────────────────┐
│  Windows GUI (Tauri)                        │
│  - create / recover / unlock                │
│  - balance + receive (mixdepth labels)      │
│  - start / health / stop local backends     │
└───────────────┬───────────────┬─────────────┘
                │               │
                ▼               ▼
     ┌────────────────┐  ┌────────────────────┐
     │ neutrino-api   │  │ jmwalletd           │
     │ (BIP157/158)   │  │ JoinMarket NG API  │
     │ loopback HTTPS │  │ /api/v1 (JAM)      │
     │ :8334 typical  │  │ loopback :28183    │
     └────────┬───────┘  └─────────┬──────────┘
              │                    │
              │   JM configured    │
              │   with neutrino    │
              └────────────────────┘
                       │
                       ▼  (Tor by default)
                 Bitcoin P2P / directories
```

- The GUI manages **Neutrino** and **jmwalletd** as local child processes.
- The GUI talks to **jmwalletd** over its local JAM-compatible HTTP API.
- `wallet-core` can also create encrypted BIP-39 wallets locally (BIP-84
  `bc1q…`) for create/recover UX before the daemon is installed.

## Wallet cryptography

| Concern | Choice |
| --- | --- |
| Mnemonic | BIP-39 (12 or 24 English words) via `bip39` |
| Derivation | BIP-32 / BIP-84 native SegWit via `bitcoin` |
| Default address | P2WPKH `bc1q…` (mainnet) |
| Mixdepths | BIP-84 account indices (`m/84'/coin'/mixdepth'/0/i`) |
| Wallet file | Argon2id + ChaCha20-Poly1305 over mnemonic entropy |
| Keys on network | Never — private keys stay local |

## JoinMarket NG API surface targeted

High-level loopback endpoints used by the client (see JoinMarket NG
`jmwalletd` docs/routers):

- `GET /api/v1/session`, `GET /api/v1/getinfo`
- `POST /api/v1/wallet/create`, `/recover`, `/{name}/unlock`
- `GET /api/v1/wallet/{name}/display`
- `GET /api/v1/wallet/{name}/address/new/{mixdepth}`
- `GET /api/v1/wallet/{name}/utxos`
- `POST /api/v1/wallet/{name}/taker/direct-send` (broadcast payment + `txinfo.txid`)
- `POST /api/v1/wallet/{name}/taker/coinjoin` (202 + `run_id`)
- `GET /api/v1/wallet/{name}/taker/status`
- `GET /api/v1/wallet/{name}/taker/stop`

Default daemon bind: `127.0.0.1:28183` (TLS with local self-signed cert unless
`--no-tls` on loopback).

## Neutrino backend

JoinMarket NG expects a local Neutrino HTTP API (commonly `neutrino-api`) with:

```toml
[bitcoin]
backend_type = "neutrino"
neutrino_url = "https://127.0.0.1:8334"
neutrino_tls_cert = "~/.joinmarket-ng/neutrino/tls.cert"
neutrino_auth_token_file = "~/.joinmarket-ng/neutrino/auth_token"
```

Fetch Tor + `neutrinod` with `scripts/fetch-runtimes.*` into gitignored
`runtime/bin` (MIT Neutrino release; Tor Expert Bundle). Prefer the portable
Windows `jmwalletd` runtime under `runtime/jmwalletd-runtime` (separate program;
`jmwalletd`/`jmcore` package metadata is GPL-3.0). `JMWALLETD_BINARY` remains an
optional override. See [BACKENDS.md](BACKENDS.md).

## Connectivity policy

- Connect only when needed (sync / mix / broadcast).
- Application traffic through Tor by default (`TorManager` starts SOCKS on demand).
- Neutrino is launched with `TOR_PROXY`; sync fails closed if Tor is down.
- No permanent background connection when the app is closed (orchestrator shutdown).
- Box-level VPN used by developers is separate from in-app Tor (see
  `OPS-SECURITY.md`).

## Mixdepth hygiene

- Each mixdepth is a labeled privacy boundary (`Mixdepth 0` / `MD0`, …).
- Spending coins from more than one mixdepth in a single transaction is
  **blocked** (`Error::Hygiene` / `HygieneWarning`).
- Receive addresses are fresh BIP-84 `bc1q…` indices; allocation advances
  `next_receive_index` so used addresses are not reused.

## Mix flow (core + GUI)

`mix::prepare_mix` + `MixFlow` talk to JoinMarket NG `jmwalletd` only
(loopback). They select coins within one mixdepth, POST
`/taker/coinjoin`, poll `/taker/status`, then refresh `/display`. No
custom CoinJoin protocol.

The Windows GUI exposes beginner Mix as a **taker** after unlock:
`preview_mix` (fee disclosure) → `start_mix` → `mix_status` / `stop_mix`.
Opt-in Maker (Offer liquidity) is available as a separate per-session action:
`maker_explainer` / `start_maker` / `maker_status` / `stop_maker` — never
auto-starts on unlock or launch. A CoinJoin progress view is still deferred.
Mainnet Mix/Maker are enabled in the Mainnet beta
build (still behind strict daemon-network verification).

## Modularity for address types

`AddressType` is an enum. Today only `NativeSegwit` derives addresses.
`PostQuantumPlaceholder` exists so a future BIP / soft-fork PQ scheme can be
added without rewriting persistence or process management. See
[POST_QUANTUM.md](POST_QUANTUM.md).

## Backend fetch

See [BACKENDS.md](BACKENDS.md).

## Crate layout

- `crates/wallet-core` — seed, derivation, hygiene, mix flow, encrypted file, process managers, JM client
- `apps/windows-gui` — Tauri 2 UI + command layer (read-only Coins view by mixdepth)

## Wallet file format v2 and Mainnet Mix/Maker switch

Wallet files are format **v2**: Argon2id (64 MiB, t=3, p=1) + ChaCha20-Poly1305
over the mnemonic entropy, with the immutable header (version, network,
address type, mixdepth count, KDF name/parameters, salt, nonce,
BIP-39-passphrase flag, master fingerprint) as AEAD associated data. Flipping
the network or any other header field without the password fails decryption.
Address indices advance passwordlessly while unlocked, so they are sealed
separately with a key derived from the mnemonic entropy; the plaintext index
cache must match the sealed copy on unlock. Genuine **v1** files still decrypt
with their original password and are transparently upgraded to v2 on unlock
(atomic write with one `.bak` generation; a failed upgrade leaves the v1 file
untouched and is retried next unlock/save). Malformed files (oversized, bad
hex, out-of-range KDF parameters/counts) are clean format errors, never panics.

New passwords must be at least 12 characters and not a common/blocklisted
choice; existing files keep unlocking with their original password. A BIP-39
passphrase is recorded only as a boolean flag, never stored; unlocking a
passphrase wallet without it fails closed instead of deriving the
passphrase-less wallet. Restore covers English 12/24 words, BIP-84 native
SegWit, mixdepths 0–4.

**Mainnet Mix/Maker switch:** `GuiSession::mix_network_guard` in
`crates/wallet-core/src/gui_session.rs` is the single point that decides
whether Mainnet Mix/Maker are allowed. In the Mainnet beta build it allows
Mix/Maker on Bitcoin mainnet alongside Signet. Send is unaffected (it follows
the wallet network). Restricting Mainnet Mix/Maker again means changing only
that function (and its test). The checklist behind the Mainnet beta:

1. Strict daemon-network verification before Send/Mix/Offer/Sync — implemented
   (`verify_daemon_network`: JM, Neutrino, and orderbook watcher must all be
   configured for exactly the wallet network with network-specific data
   dirs; unknown/missing configuration fails closed).
2. Preview-bound confirmation — implemented server-side for Send and Mix
   (confirm must match the preview snapshot; Mix amount is never re-fit at
   confirm). Maker offer preview binding is implemented in the backend
   (`preview_maker`) and is wired in the UI (preview shown before Confirm).
3. Loopback channel hardening, pinned taker policy, fee-cap disclosure, and
   counterparty minimums reviewed for Mainnet conditions.
4. Runtime verification against a Mainnet-configured `jmwalletd` (fee caps,
   commitment-history/PoDLE behaviour, stop semantics, second-run rejection).
   Signet testing alone does not prove these.

Sessions auto-lock after 15 minutes idle by default (backend-enforced; the
Tauri layer should also call `auto_lock_if_idle` on a timer and on OS
suspend/lock, and clear any displayed seed phrase on lock). Send/Mix/Maker/
Sync are single-flight, and a lock during a broadcast/start reports the true
outcome (txid/run) instead of failure.

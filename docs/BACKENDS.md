# Backends: Tor, Neutrino, JoinMarket NG

This document is the reproducible path to obtain and start the local backends
the GUI manages. Binaries are **not** committed (license clarity + size). Use
`scripts/fetch-runtimes.sh` (Unix) or `scripts/fetch-runtimes.ps1` (Windows)
**only after** the project VPN / proxy is up (`OPS-SECURITY.md`).

## Layout

For the **Windows MSI/NSIS out-of-the-box installer** payload (what must be
bundled, staging script, and install-time paths), see
[`WINDOWS_INSTALLER.md`](WINDOWS_INSTALLER.md).


```
runtime/                 # gitignored
  bin/
    tor -> tor-bundle/…
    neutrinod
  jmwalletd-runtime/     # portable Windows JM (python/Scripts/jmwalletd.exe + jm-orderbook-watcher.exe)
  data/
    tor/
    neutrino/
    jm/                  # app-managed jmwalletd data + config.toml
```

Environment overrides:

| Variable | Purpose |
| --- | --- |
| `PRIVACY_WALLET_RUNTIME` | Override `runtime/` root |
| `TOR_BINARY` | Path to `tor` |
| `NEUTRINO_API_BINARY` | Path to `neutrinod` |
| `JMWALLETD_BINARY` | Path to `jmwalletd` |
| `NEUTRINO_NETWORK` | e.g. `signet` / `mainnet`. Windows GUI sets `signet` at startup when unset |
| `NEUTRINO_NO_AUTH` | `--no-auth` + HTTP health on loopback. Windows GUI sets `1` at startup when unset |
| `NEUTRINO_NO_CLEARNET_BOOTSTRAP` | Force Tor-only Neutrino sync |
| `JMWALLETD_NO_TLS` | Loopback HTTP for jmwalletd |
| `ORDERBOOK_WATCHER_BINARY` | Path to `jm-orderbook-watcher` |

## 1. Tor (required by default)

### Linux note (Tor Expert Bundle)

The Linux Tor Expert Bundle links against `libevent-2.1.so.7`. Install the
distro package (for example `libevent-2.1-7` / `libevent-2.1-7t64`) **or** use
a system `tor` package and point `TOR_BINARY` at it. On Windows the Expert
Bundle ships its own DLLs and does not need this step.

This development Linux image could start `neutrinod` and serve `/v1/status`,
but outbound Bitcoin P2P peer connections stayed at zero (network policy), and
the Expert Bundle `tor` binary failed without `libevent-2.1.so.7`.


1. VPN up, proxies exported.
2. `./scripts/fetch-runtimes.sh --tor` (or PowerShell `-Tor`).
3. App starts Tor on demand with SOCKS `127.0.0.1:9050`, data under
   `runtime/data/tor`. If a system Tor already listens on that port, the app
   **reuses** it and does not kill it on shutdown.
4. Fail closed: sync refuses to proceed when Tor SOCKS is down and
   `tor_required` is true.
5. On window close, the app stops Neutrino / jmwalletd and any Tor process
   **it started**.

License: Tor Expert Bundle is distributed by the Tor Project; fetch at runtime,
do not vendor in git.

## 2. Neutrino (`neutrinod`, MIT)

Source: the m0wer neutrino-api project release
binaries (`neutrinod-*`), checksums in `SHA256SUMS`.

```bash
./scripts/fetch-runtimes.sh --neutrinod
export NEUTRINO_NO_AUTH=1          # loopback HTTP for local health (dev)
export NEUTRINO_NETWORK=signet     # recommended for first live test
```

The orchestrator starts `neutrinod` with:

- `--listen=127.0.0.1:8334`
- `--torproxy=127.0.0.1:9050` and `TOR_PROXY` env
- `--clearnet-initial-sync=true` unless disabled (headers bootstrap)
- `--auto-sync-watched=false` (the v1.8.0 default is `true`; see below)

`neutrinod` v1.8.0 auto-sync is disabled on purpose. The default
`--auto-sync-watched` goroutine is meant to scan only new blocks after a
completed historical rescan, and to start at the chain tip when no scan
has ever finished. The implementation sets `startHeight = last_scanned_tip + 1`
and only falls back to the tip when that value is `<= 0`. When
`last_scanned_tip` is still `0` (rescan metadata is written only when a
scan finishes), this becomes start height `1`: a from-genesis sweep of
every persisted watch as soon as filters report current. That holds the
single rescan slot, so JoinMarket recover cannot start, and a restart
mid-scan starts the same sweep over from height `1`. There is no runtime
API to toggle auto-sync and no supported way to clear a busy slot. Do
not restart `neutrinod` just to change the flag, and do not delete
`rescan_state.db` or `neutrino.db`. Filters and headers still sync with
the flag off.

Sync path:

1. Derive BIP-84 receive addresses locally (keys never leave the machine).
2. `GET /v1/rescan/status` → wait until `in_progress` is false before
   JoinMarket unlock/recover. This remains the safety net if some other
   scan still holds the slot. `force` only starts a new scan when the
   slot is already idle.
3. After recover is ready and the slot is idle, `POST /v1/watch/address`
   for the gap window, then `POST /v1/rescan` from a conservative start
   height: the wallet birthday or first-use height when known, otherwise
   the last completed `last_scanned_tip` (tip catch-up on later
   launches), otherwise the filter tip minus 105120 blocks (the
   `neutrinod` `--prefetchlookback` default, about two years of
   10-minute blocks). Production rescans do not use start height 0.
   Auto-sync stays off; later launches issue these idle tip-catch-up
   rescans instead of enabling auto-sync at runtime.
4. `POST /v1/utxos` → mixdepth-labeled balances.
5. `GET /v1/status` → sync progress in the UI.

JoinMarket NG should point at the same Neutrino URL (see
`config/examples/joinmarket-ng.neutrino.toml`).

## 3. JoinMarket NG `jmwalletd` (separate program; GPL-3.0 package metadata)

`jmwalletd` is **not** merged into the Privacy Wallet GUI binary. Keep it as a
separate JoinMarket NG process. Upstream repo root `LICENSE` text is MIT; package
metadata for `jmwalletd` / `jmcore` declares **GPL-3.0**. Treat the stricter terms
as binding for those packages; ship their license notices and corresponding
source with any bundled runtime.

### Portable Windows runtime (preferred)

Offline-assemble the portable runtime on the Windows build machine (stage tree +
`assemble-jmwalletd-runtime`), then place it where the app can find it.

Portable Scripts must not hardcode `C:\src\...` (or any absolute drive path):
assemble rewrites setuptools shebangs to `#!..\python.exe`, the GUI launches
via `python\python.exe -m jmwalletd.cli` / `-m orderbook_watcher.main`, and stage
fails if an absolute shebang remains.

Use `-m jmwalletd.cli`, not bare `-m jmwalletd`: the upstream `jmwalletd` package
has no `__main__.py` (its console entry point is `jmwalletd.cli:main`), so
`python -m jmwalletd` exits immediately with "No module named
jmwalletd.__main__". As a belt-and-suspenders fallback, assemble also writes
`python\Lib\site-packages\jmwalletd\__main__.py`, which calls
`jmwalletd.cli.main`, so bare `-m jmwalletd` works on freshly assembled runtimes.

The setuptools `Scripts\*.exe` shebang sits after the ~108 KiB distlib launcher
stub, directly before the appended zip, so `rewrite-python-launcher-shebang.py`
locates it anywhere in the file (preferring the shebang right before the
appended zip) instead of only in the first 1 KiB.

```
runtime/                         # gitignored
  jmwalletd-runtime/
    python/
      python.exe
      Scripts/
        jmwalletd.exe            # setuptools entry (shebang rewritten; GUI uses python.exe -m)
      secp256k1.dll              # also copied under Scripts/
    data/                        # optional helper default; app uses runtime/data/jm
    licenses/
    SOURCE.txt
  bin/
    tor …
    neutrinod …
  data/
    tor/
    neutrino/
    jm/                          # app-managed JM data + config.toml (Signet)
```

Resolution order (no env required):

1. `JMWALLETD_BINARY` (optional override)
2. Bundled / relative portable layouts (`runtime/jmwalletd-runtime/…`, beside the GUI exe)
3. Well-known Windows dev path `C:\src\jmwalletd-runtime\python\Scripts\jmwalletd.exe` when present
4. `runtime/bin/jmwalletd(.exe)` or `PATH`

On Sync / backend start the GUI starts Tor → Neutrino → `jmwalletd` (when found)
on loopback only (`127.0.0.1:28183`, `--no-tls` for Signet/dev). It writes a
managed `runtime/data/jm/config.toml` pointing at Tor `127.0.0.1:9050` and
Neutrino `127.0.0.1:8334` on **signet**. Missing binary → Settings status
`not installed` (CoinJoin unavailable); Neutrino sync still works.

The managed `config.toml` always gets `neutrino_url = "http://127.0.0.1:8334"`
for loopback Neutrino. The GUI's Neutrino health client defaults to
`https://127.0.0.1:8334`, and Sync copies that into the jmwalletd config; the
managed writer downgrades a loopback `https://` URL to `http://` (JoinMarket NG
default) every time it rewrites the file, so a stale managed file with the
https loopback URL is corrected on the next start. Non-loopback URLs are kept.

Windows note: JoinMarket NG 0.44.1 `jmcore` calls `os.fchmod` while loading
`config.toml`. That API is Unix-only, so an unpatched portable runtime exits
immediately and Settings shows `start_failed`. The assemble step installs
`scripts/jmwalletd-windows-sitecustomize.py` as `python/sitecustomize.py` so
site-enabled embeddable CPython defines a best-effort `os.fchmod` on Windows.
The same assemble step also installs `scripts/jmwalletd-windows-fcntl.py` as
`python/Lib/site-packages/fcntl.py`, because `jmwalletd.wallet_ops` imports
the POSIX `fcntl` module at load time (CPython on Windows has no `fcntl`).
An already-assembled runtime can receive `sitecustomize.py` in its `python/`
root and `fcntl.py` in `python/Lib/site-packages/` without a rebuild.
The `os.fchmod` shim is a startup compatibility aid only: it swallows
errors, toggles only the NTFS read-only attribute, and chmods by a path
resolved from the handle (a same-user TOCTOU window). It is not access
control; private-file protection rests on the data-directory ACLs.
The assemble step also applies `scripts/patch-jmwalletd-wallet-ops.py`
(creation-height propagation, verified with `--check`) and installs
`scripts/jm-init-commitment-history.py` into the runtime `scripts/`
directory. JoinMarket NG 0.45.0 re-pin prep — including the pinned
`[taker] bare_pubkey_policy = "strict"` decision, shim/API recheck
lists, and the exact pin checklist — is in `docs/REPIN_0.45.0.md`;
this build is now pinned at 0.45.0 (Windows assemble and Signet matrix
pending).


Optional overrides:

```bash
export JMWALLETD_BINARY="C:\\src\\jmwalletd-runtime\\python\\Scripts\\jmwalletd.exe"
export JMWALLETD_NO_TLS=1   # loopback plain HTTP (default for app-managed Signet)
```

### Manual / upstream install (optional)

An official JoinMarket NG install over VPN is still valid if you point
`JMWALLETD_BINARY` at that `jmwalletd`. Prefer the portable runtime for the
Windows out-of-the-box wallet.

Wire `[bitcoin] backend_type = "neutrino"` and `[tor]` as in
`config/examples/joinmarket-ng.neutrino.toml`. The GUI may recover/unlock the
same BIP-39 wallet into jmwalletd on loopback during Sync (password entered in
the UI; seed is not logged).

Flatpak (`org.joinmarketng.JamNG-…flatpak`) is an alternative packaged path on
Linux that bundles Neutrino + Tor + JAM; the Velum Wallet GUI still expects
loopback Neutrino/`jmwalletd` endpoints.

## 4. Orderbook watcher (`jm-orderbook-watcher`)

Bundled into the same portable Windows JoinMarket runtime as `jmwalletd`
(`python/Scripts/jm-orderbook-watcher.exe`). End users do not install it
separately.

Privacy / process rules:

- Starts **only after Tor SOCKS is up** (same orchestrator as Neutrino / JM).
- Binds **loopback only** (`127.0.0.1:8000`). Not a Windows system service.
- Stops when the wallet closes / backends shut down.
- The GUI Mix panel reads the book via localhost (`/orderbook.json` or the
  jmwalletd `/api/v1/obwatch/` proxy). No public order-book endpoints.
- Fail closed for the summary: if the watcher or Tor is down, the Mix panel
  shows an explicit unavailable / empty state and **never invents offers**.
- Confirm Mix behaviour is unchanged: the product default stays **4** makers
  and is not silently reduced when the book is thin.

Managed `runtime/data/jm/config.toml` includes:

```toml
[orderbook_watcher]
http_host = "127.0.0.1"
http_port = 8000
```

Offline assemble (`assemble-jmwalletd-runtime.ps1`) installs the
`orderbook_watcher` package from the staged JoinMarket NG source alongside
`jmwalletd`. On Windows it also applies a small signal-handler patch so the
watcher can start under ProactorEventLoop.

## Startup order

1. Tor SOCKS ready  
2. Neutrino with `TOR_PROXY`  
3. Portable `jmwalletd` when the binary resolves (Signet loopback)  
4. Portable `jm-orderbook-watcher` when present (loopback `127.0.0.1:8000`, after Tor)  
5. Watch addresses / display balances  
6. On exit: stop orderbook watcher → JM → Neutrino → Tor (if started by the app)

## Process supervision

Tor and Neutrino are owned by `TorManager` / `NeutrinoBackend` (`wallet-core`):

- **Fail closed.** Tor required + no SOCKS ⇒ no network action, no clearnet
  fallback. Neutrino is only launched with `TOR_PROXY` / `--torproxy`.
- **Restart with backoff.** A failed start is retried with exponential backoff
  up to a restart limit; after that the component reports `failed` until the
  user retries (`reset_failures`). Permanent errors (missing binary, port held
  by something else) are not retried.
- **Port guard.** A foreign listener on the Neutrino API port is never adopted;
  the start is refused with a clear error (unless `allow_external` is set).
- **Stale PIDs.** Each child writes a PID file. On next start a leftover PID is
  reaped only after its identity matches the expected program; a recycled PID
  is never signalled.
- **Clean shutdown.** SIGTERM, a grace period, then kill; children are also
  kill-on-drop so a crashed UI does not orphan them.
- **Logs.** Child output is size-rotated, `Debug` output of config/token types
  is redacted, and status/error text carries no secrets or file contents.
- **UI status.** `backend_status` returns per-component state, restart
  counters, a classified failure and a one-line `summary`, plus `fail_closed`.

## What is / is not live-tested on the Linux build agent

See the latest development report. Unit tests cover client parsing against a
mock Neutrino HTTP API, and process supervision (start, health, restart
backoff, stale PID, port guard, graceful stop, drop) against fake `tor` /
`neutrinod` stand-in scripts on Unix. Full mainnet sync and Windows WebView2 packaging are
validated on operator machines with the fetched runtimes.

## Daemon network verification (fail closed)

Before Send, Mix, Offer (Maker), and Sync, the session verifies that
JoinMarket, Neutrino, and the orderbook watcher are all configured for
exactly the unlocked wallet's network, with the network-specific data
directories (Signet keeps the legacy `jm` / `neutrino` dirs; other networks
use `jm-<network>` / `neutrino-<network>`). Missing or unknown configuration
is treated as a mismatch and the operation is refused before any daemon POST.
Alignment happens through Sync (`ensure_wallet_network`); verification is a
separate strict check, so a daemon left on Signet can never receive a Mainnet
CoinJoin/direct-send, and vice versa. Mix/Maker are enabled on Mainnet in the
Mainnet beta build via the single `mix_network_guard` switch (see
ARCHITECTURE.md), still subject to the strict daemon-network check; Signet Mix/Maker and wallet-network Send work when the
backends are aligned and ready.

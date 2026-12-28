# Windows out-of-the-box installer

Anonymous engineering notes. No personal identifiers.

This document describes what the **NSIS** installer must ship so a clean
Windows machine can run Velum Wallet without a hand-assembled runtime
layout, and the release gates that apply before any build is handed to
another person.

## Release gates (all must hold before distribution)

An unsigned, self-signed, or hash-unpublished installer is for internal
testing only. Never present one as a wallet download: a trojaned
installer is the main threat to a wallet's users, and training users to
click through SmartScreen warnings destroys the one signal they have.

1. **Authenticode signing.** Sign the GUI exe and the NSIS installer
   (with an RFC 3161 timestamp) using a certificate whose publisher
   name users can recognize. Configure it in `tauri.conf.json`
   (`bundle.windows.certificateThumbprint` or `signCommand`, with
   `digestAlgorithm: "sha256"`). Verify with `signtool verify /pa` on
   both artifacts. The stage script warns loudly when no signing is
   configured, but only a human can supply the certificate.
2. **Published signed hashes.** Publish SHA-256 of the installer and of
   `PAYLOAD-MANIFEST.sha256` (below), signed with the project release
   key, through a channel independent of the download itself.
3. **No clearnet at install time.** `tauri.conf.json` must set
   `bundle.windows.webviewInstallMode` to `offlineInstaller` (preferred:
   the full WebView2 runtime installer is bundled, so a clean machine
   needs no network) or `embedBootstrapper`. The Tauri default,
   `downloadBootstrapper`, fetches WebView2 from Microsoft during
   install — a clearnet connection (IP address + timing) from a
   Tor-only privacy product, and a hard failure offline. The stage
   script's `-Build` mode refuses to build without this setting.
   Verify on a clean VM with network capture: install makes **no**
   non-Tor egress.
4. **No MSI target** until wallet/runtime data paths move out of the
   install tree (see "Writable data" below). The stage script's
   `-Build` mode refuses while `msi` is in `bundle.targets`.
5. **Supply-chain gate green:** `scripts/check-supply-chain.ps1`
   (cargo audit + cargo deny, `--locked`, pinned toolchain) and a
   reviewed `PAYLOAD-MANIFEST.sha256`.

## What the GUI expects at runtime

### Runtime root

Resolved by `wallet_core::runtime_root()` (order):

1. `PRIVACY_WALLET_RUNTIME` (optional override)
2. Packaged layouts beside the GUI exe:
   - `<exe_dir>/runtime/`
   - `<exe_dir>/resources/runtime/` (Tauri `$RESOURCE/runtime` on Windows)
3. Dev: `<cwd>/runtime` or `<workspace>/runtime`

The Windows GUI also sets `PRIVACY_WALLET_RUNTIME` at startup when it finds a
staged tree under the Tauri resource directory.

### Binaries (required for OOB Sync + CoinJoin)

| Component | Path under runtime root | Notes |
| --- | --- | --- |
| Neutrino | `bin/neutrinod.exe` | From `scripts/fetch-runtimes.ps1`, hash-verified against the repo pin before staging |
| Tor | `bin/tor.exe` **and** `bin/tor-bundle/tor/` (DLLs) | Tor Expert Bundle, signature/checksum-verified before staging |
| JoinMarket | `jmwalletd-runtime/python/python.exe -m jmwalletd.cli` (Scripts entry kept, shebang rewritten; assemble also adds a `jmwalletd/__main__.py` shim so bare `-m jmwalletd` works) | Portable embeddable CPython tree, assembled offline from pinned inputs |
| Orderbook | `jmwalletd-runtime/python/python.exe -m orderbook_watcher.main` | Same portable tree; required for Mix book |
| Payload manifest | `PAYLOAD-MANIFEST.sha256` | SHA-256 of every staged payload file, written by the stage script |

Env overrides still work: `TOR_BINARY`, `NEUTRINO_API_BINARY`,
`JMWALLETD_BINARY`, `ORDERBOOK_WATCHER_BINARY`. They point the wallet at
arbitrary executables; treat them as operator-only debugging knobs,
never as something support asks a user to set.

### Writable data (created at first run — never baked into the installer)

| Path | Purpose |
| --- | --- |
| `<runtime>/data/tor/` | Tor data directory |
| `<runtime>/data/neutrino/` | Neutrino chain / filter state |
| `<runtime>/data/jm/` | Managed `config.toml` + JM data |
| `<exe_dir>/data/wallets/` | Encrypted `*.wallet` files (packaged install) |

NSIS `installMode` is **`currentUser`**, so the install dir is under
`%LOCALAPPDATA%` and remains writable for wallet files and runtime data.

Known residual risk, accepted only for the beta: the code tree (GUI
exe, Tor/Neutrino binaries, embeddable Python + `site-packages`) lives
in that same user-writable directory and is executed at every launch.
Any process running as the user can patch a `.py` file and wait for the
next unlock. Mitigations in place: `PAYLOAD-MANIFEST.sha256` ships in
the payload for verification, the installer tightens ACLs on the data
directories, and release builds are Authenticode-signed. The durable
fix — per-machine install for code with data under `%LOCALAPPDATA%`
only, plus a startup hash check of the runtime tree against the signed
manifest — is required before a mainnet release. Until then, do not
ship the per-machine MSI either: it installs under `Program Files`,
where the data paths above are not writable by a standard user, so it
either fails at first run or tempts running the wallet elevated (never
do that).

### Product name vs. install folder (Velum Wallet rename)

The user-facing product name is **Velum Wallet** (`productName` in
`apps/windows-gui/src-tauri/tauri.conf.json`: installer title, Add/Remove
Programs entry, Start Menu / desktop shortcut names).

The on-disk per-user install folder deliberately stays
**`%LOCALAPPDATA%\Privacy Wallet`**, so existing wallets in
`%LOCALAPPDATA%\Privacy Wallet\data\wallets` are not orphaned:

- NSIS: `apps/windows-gui/src-tauri/windows/installer-hooks.nsh`
  (`bundle.windows.nsis.installerHooks`) rewrites the default
  `$LOCALAPPDATA\Velum Wallet` directory to `$LOCALAPPDATA\Privacy Wallet`
  from a GUI-startup function named by `MUI_CUSTOMFUNCTION_GUIINIT`
  (Modern UI 2 calls it from its own `.onGUIInit`, before the first
  installer page) and in `NSIS_HOOK_PREINSTALL` (silent installs). The
  hook file must not define `Function .onGUIInit` itself: Modern UI 2
  already defines it, and a duplicate makes makensis abort. A different
  folder chosen by the user or passed with `/D=` is kept.
- App fallback: `wallet_core::runtime_paths::resolve_wallet_dir` also checks
  a sibling `Privacy Wallet\data\wallets` and
  `%LOCALAPPDATA%\Privacy Wallet\data\wallets` when no wallet file is found
  beside the exe, so a GUI that ended up in a `Velum Wallet` folder still
  opens the old wallets.
- Internal names are unchanged: exe `privacy-wallet-gui.exe`, bundle
  identifier `app.privacywallet.desktop`, env vars `PRIVACY_WALLET_*`.

Caveat: the NSIS Add/Remove Programs key and previous-install detection use
the product name, so the Velum-named installer does not treat an existing
"Privacy Wallet" entry as a previous install. Uninstalling the old entry
removes its exe/resources/uninstaller but not `data\wallets` (see
Uninstall below), so the wallets stay in the kept folder.

### Install / upgrade / uninstall behaviour (installer-hooks.nsh)

- **Running backends:** preinstall (upgrade) and preuninstall stop the
  GUI, Tor, Neutrino, Python/JM, and orderbook processes whose
  executables live under `$INSTDIR` — path-scoped, so a Tor Browser
  `tor.exe` elsewhere is never touched. If they cannot be stopped, an
  interactive run asks before continuing and a silent run aborts,
  rather than half-upgrading over locked files or orphaning daemons
  that hold the JM wallet session.
- **Data ACLs:** postinstall creates `data\wallets` and
  `resources\runtime\data` and tightens their ACLs to the current user
  (plus SYSTEM/Administrators) with `icacls`. The Python runtime's
  `os.fchmod` shim does not set ACLs and is not access control.
- **Uninstall never silently deletes wallets.** Interactive uninstall
  asks "Also delete your Velum Wallet data?", defaulting to **No**,
  with an irreversibility warning. Silent uninstall always keeps the
  data unless the operator explicitly passes `/DELETEWALLETDATA`.
  When data is kept, the leftover paths
  (`$INSTDIR\data\wallets`, `$INSTDIR\resources\runtime\data`) are
  shown to the user and printed in the installer log, so nobody
  uninstalls believing their keys are gone while encrypted wallets and
  Tor/JM metadata remain on a machine they may sell or share.

### Process / product rules (unchanged)

- Startup: Tor → Neutrino → `jmwalletd` → orderbook watcher (loopback only)
- Maker **Offer** never auto-starts
- Mix Confirm default remains **4** makers
- **Mainnet Mix is enabled for the Mainnet Beta** behind strict daemon-network verification; `mix_network_guard` remains the single switch that can restrict networks again in one place. Beta guidance: practice on Signet first, start with small amounts

## Staging folder (gitignored binaries)

Source of truth for the installer payload:

```
apps/windows-gui/src-tauri/bundled-runtime/   # README tracked; binaries ignored
```

`tauri.conf.json` maps:

```json
"bundle": {
  "resources": {
    "bundled-runtime/": "runtime/"
  }
}
```

So a staged `bundled-runtime/bin/tor.exe` lands as
`$RESOURCE/runtime/bin/tor.exe` inside the installer.

Staging is fail-closed (`scripts/stage-windows-installer-runtime.ps1`):

- The previous payload is deleted first (only the tracked `README.md`
  survives), so stale binaries — or a previously staged JM runtime
  under a later `-SkipJm` run — can never ride along.
- The JM runtime is copied from an **allowlist** (`python\`,
  `licenses\`, `SOURCE.txt`, `ASSEMBLE-MANIFEST.txt`). A non-empty
  `data\` (the runtime was smoke-run and may hold JM wallet files,
  config, commitment history, logs) aborts staging; unknown top-level
  entries abort; the manual `start-*.cmd` debug helpers are excluded;
  `__pycache__`/`*.pyc` are excluded; any `*.wallet`, and
  `config.toml`/`*.log` outside `python\Lib\`, aborts. Symlinks and
  junctions anywhere in the sources abort.
- `bin\tor.exe` must hash-match `tor-bundle\tor\tor.exe` (likewise the
  neutrino alias), so a mixed or stale fetch cannot ship.
- `PAYLOAD-MANIFEST.sha256` is written into the payload covering every
  staged file; its digest is printed for review and signing.

## Offline JM assemble (pinned inputs)

`scripts/assemble-jmwalletd-runtime.ps1` runs offline and refuses
unverified inputs: the stage `SHA256SUMS` is mandatory, a repo-pinned
manifest (`scripts/assemble-inputs.sha256`, created per
`assemble-inputs.sha256.example` from upstream-verified hashes) must
match it exactly, every input file must be listed and hash-verified
before anything is extracted or executed (including `get-pip.py`), and
pip installs use `--no-index --require-hashes` with exact pins. There
are no unpinned "extra" installs and no source distributions in
`wheels\`. Assembling over a runtime whose `data\` is non-empty is
refused.

## How to build an internal OOB installer (Windows only)

Cross-compiling the WebView2 GUI / NSIS from Linux is **not** supported
here (needs Windows SDK + WebView2). Build on the Windows build machine.

```powershell
# 0) VPN / proxy for any downloads (OPS-SECURITY.md). The fetch scripts
#    refuse to run without a proxy; never download runtimes clearnet.
$env:HTTPS_PROXY = "http://127.0.0.1:8080"
$env:HTTP_PROXY  = "http://127.0.0.1:8080"
$env:ALL_PROXY   = "socks5h://127.0.0.1:9050"

# 1) Fetch Tor + Neutrino into repo\runtime\bin (gitignored).
#    Verify the downloads against the repo-pinned hashes/signatures;
#    a checksum fetched from the same origin as the binary is not
#    verification.
.\scripts\fetch-runtimes.ps1 -All

# 2) Assemble the portable JM runtime offline from pinned inputs
#    (unset the proxy variables first; assemble refuses to run with
#    them set), or point -JmRuntimeDir at a freshly assembled tree.
#    .\scripts\assemble-jmwalletd-runtime.ps1 `
#        -ExpectedPinnedInputsSha256 <digest recorded in the repo>

# 3) Supply-chain gate, then stage into Tauri resources
.\scripts\check-supply-chain.ps1
.\scripts\stage-windows-installer-runtime.ps1
# optional, with the WebView2/no-MSI gates enforced:
# .\scripts\stage-windows-installer-runtime.ps1 -Build

# 4) Or build separately from the GUI crate (locked, pinned toolchain)
cd apps\windows-gui
cargo tauri build -- --locked
```

Artifacts:

```
apps/windows-gui/src-tauri/target/release/bundle/nsis/
```

## Verification checklist (Windows VM, before any distribution)

1. `signtool verify /pa` on the GUI exe and the NSIS installer;
   SmartScreen shows the publisher name.
2. Install on a clean profile with network capture: **no** clearnet
   egress during install (WebView2 included) or first launch before Tor.
3. Stage with a canary file in `jmwalletd-runtime\data\`: staging must
   abort and the canary must not appear under `bundled-runtime\`.
   Stage with JM, re-stage `-SkipJm`: payload has no `jmwalletd-runtime`.
4. Remove/rename the stage `SHA256SUMS`, then swap one wheel for a
   same-name different build: assemble must refuse both times.
5. Install, create a practice-network wallet, uninstall both ways
   (keep data / delete data / silent / silent + `/DELETEWALLETDATA`):
   check `%LOCALAPPDATA%\Privacy Wallet` contents and Task Manager for
   orphaned `tor.exe`/`python.exe`/`neutrinod.exe`.
6. Upgrade over a running install: backends are stopped, no locked-file
   partial install.
7. Smoke-test sync and Mix on a practice network with test coins only.
8. Record installer + payload-manifest SHA-256 in the signed release
   notes.

## Related docs

- `docs/BACKENDS.md` — backend fetch, assemble, supervision
- `apps/windows-gui/README.md` — GUI build / run
- `OPS-SECURITY.md` — VPN before network, release signing rules


## Legacy identifiers ()

Velum Wallet was renamed from an earlier working name. Some legacy
identifiers remain deliberately; this register says which are
migration-frozen (renaming them would orphan existing wallets, data,
or installs) and which are free to rename in a future cleanup. None
contains personal data, but together they are a consistent pre-rename
fingerprint, so new code must use Velum naming and never add new
legacy identifiers.

Migration-frozen — do not rename without a migration that finds and
moves existing user data:

| Identifier | Why frozen |
|---|---|
| Install/data directory `%LOCALAPPDATA%\Privacy Wallet` | Existing wallets live under its `data\wallets`; renaming orphans them |
| Tauri bundle identifier `app.privacywallet.desktop` | Windows treats a changed identifier as a different app (upgrade/uninstall breakage) |
| JoinMarket wallet-name fallback `privacy-wallet` and the reserved wallet name | Existing JM data directories are keyed by it |
| Managed-config marker text in `config.toml` | Existing managed configs are recognised by it; a foreign config is refused |
| `PRIVACY_WALLET_*` environment variable names | Operator scripts and shortcuts may set them |
| localStorage keys `privacyWallet.*` | Renaming resets saved UI preferences (low impact, but a visible regression) |

Free to rename (no user data keyed by them; rename opportunistically
with tests updated in the same change):

| Identifier | Note |
|---|---|
| Crate/binary name `privacy-wallet-gui` / `privacy-wallet-gui.exe` | Installer hooks and docs reference it; rename is a coordinated build change, not a data migration |
| Log line prefix and patch marker comments in shims | Cosmetic; keep marker strings stable within a release so patch `--check` stays idempotent |
| Test fixture paths mentioning the old name | Test-only; must never contain real user paths |

Any rename of a frozen identifier needs: a migration that detects the
old location, moves or adopts the data, and is verified by an
upgrade-in-place test over a pre-rename install before release.

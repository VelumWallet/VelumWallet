# Windows GUI (Tauri 2 + WebView2)

Native Windows desktop shell for Velum Wallet.

## What works

- Create / recover / unlock encrypted BIP-39 wallets (BIP-84 `bc1q…`)
- First-run and locked screens are separate from the unlocked wallet home
- The visible network always follows the unlocked (or stored) wallet
- **Sync** button: start Tor (fail closed) → Neutrino → watch receive addresses → UTXO balances with mixdepth labels
- Auto-starts portable local `jmwalletd` for the wallet's network when the runtime is present
- Stop backends on window close (Tor only if this app started it)
- **Coins** screen (read-only): per-mixdepth coin lists, hygiene report, backend
  fail-closed status, dry-run spend check (cross-mixdepth blocks), fresh receive
  address per mixdepth. Empty mixdepths stay visible. No spend broadcast from Coins (use Wallet → Send or Mix).
- **Mix** (Wallet home, primary action): JoinMarket **taker** CoinJoin via local
  `jmwalletd`. Preview shows maker-fee disclosure (fees paid to makers; project
  fee is 0). Password is requested only to start Mix and is not stored for
  auto-start. Mainnet Mix is enabled in the Mainnet beta build. No CoinJoin progress view yet.
  Send can broadcast a direct payment after confirm (JoinMarket `taker/direct-send`).

## Prerequisites (Windows)

1. **Rust** — the exact toolchain pinned in `rust-toolchain.toml` at the repo
   root (rustup installs it on first use; fetch it through the approved
   VPN/proxy). Do not float on `stable` for release builds.
2. **WebView2** Evergreen Runtime for development (usually preinstalled on Win10/11).
   The distributable installer must bundle the WebView2 **offline installer**
   (`webviewInstallMode: offlineInstaller` in `tauri.conf.json`) so installing
   never downloads anything over clearnet — see `docs/WINDOWS_INSTALLER.md`.
3. **MSVC Build Tools** / Visual Studio C++ workload (for `tauri` native build)  
4. **Tauri CLI 2** (only required for `tauri dev` / installers): `cargo install tauri-cli --version "^2"`  
5. Optional Node.js — **not required** for `cargo build` / `cargo run` (the vanilla `ui/` tree is embedded). Node is used by `tauri dev` (`beforeDevCommand`) and for the Linux UI unit tests.  
6. Project VPN / proxy for crate downloads (`OPS-SECURITY.md`)  
7. Runtimes: see [docs/BACKENDS.md](../../docs/BACKENDS.md)

```powershell
$env:HTTPS_PROXY = "http://127.0.0.1:8080"
$env:HTTP_PROXY  = "http://127.0.0.1:8080"
$env:ALL_PROXY   = "socks5h://127.0.0.1:9050"
.\scripts\fetch-runtimes.ps1 -All
# Verify the downloads against the repo-pinned hashes/signatures before
# staging; a same-origin checksum is not verification.
```

Do **not** set `NEUTRINO_NO_AUTH` or force `NEUTRINO_NETWORK` for a
wallet holding real funds: no-auth plain HTTP exposes the Neutrino API
to every local process, and the network must follow the wallet. Those
variables exist only for disposable practice-network development with
test coins.

## Build & run on Windows

The GUI crate enables the `custom-protocol` Cargo feature **by default**. That
makes a normal desktop build embed `apps/windows-gui/ui` (`frontendDist`) so
`cargo build` / `cargo run` do **not** need a Node static server on
`http://127.0.0.1:1430`.

From the repository root:

```powershell
cargo test -p wallet-core
cargo build -p privacy-wallet-gui
cargo run -p privacy-wallet-gui
```

Do not pass `--no-default-features` unless you are intentionally in
`tauri dev` (see below). `icons/icon.ico` is required on Windows (bundled
alongside `icons/icon.png`).

### `tauri dev` (live UI reload)

`tauri dev` disables `custom-protocol` and loads `devUrl`
(`http://127.0.0.1:1430`). `beforeDevCommand` starts
`apps/windows-gui/scripts/serve-ui.js` so you do not have to serve the folder
by hand. You can also start that server yourself:

```powershell
node apps/windows-gui/scripts/serve-ui.js
cargo tauri dev
```

Installer bundle (NSIS) for an out-of-the-box Windows build:

1. Fetch Tor + Neutrino (VPN/proxy for downloads, verify pinned hashes)
   and assemble the portable JM runtime offline from pinned inputs.
2. `.\scripts\check-supply-chain.ps1`, then
   `.\scripts\stage-windows-installer-runtime.ps1` (from repo root).
   Staging refuses a JM runtime whose `data\` is non-empty and writes
   `PAYLOAD-MANIFEST.sha256` for review/signing.
3. `cargo tauri build -- --locked` from this folder (or pass `-Build`
   to the stage script, which also enforces the WebView2
   offline-installer and no-MSI gates).

Unsigned builds are internal-only. Uninstall never silently deletes
wallets: it asks (default keep), and silent uninstall keeps data
unless `/DELETEWALLETDATA` is passed explicitly.

See [`docs/WINDOWS_INSTALLER.md`](../../docs/WINDOWS_INSTALLER.md). Artifacts land under
`apps/windows-gui/src-tauri/target/release/bundle/` (gitignored). Cross-builds from
Linux are not supported (WebView2 / Windows SDK).

## Linux development

- `cargo test --locked -p wallet-core` works.
- Full GUI link needs WebKitGTK / pkg-config (`libwebkit2gtk`, etc.); without
  them **`privacy-wallet-gui` does not link on a plain Linux box**.
- **Cross-compiling a Windows WebView2 app from Linux** is not supported out of
  the box: Tauri needs the Windows SDK, WebView2 headers, and a Windows linker
  toolchain. Cross targets such as `x86_64-pc-windows-gnu` still fail for the
  `webview2-com` / resource pipeline without a Windows sysroot. A probe of
  `cargo check -p privacy-wallet-gui --target x86_64-pc-windows-gnu` on Linux
  fails immediately: `x86_64-w64-mingw32-gcc` is not installed,
  and even with MinGW the WebView2 / `webview2-com` pipeline still expects
  Windows SDK pieces. **Build on Windows** for native
  artifacts.

### What is verified without building the GUI

All command behavior lives in `wallet_core::GuiSession` (`gui_session.rs`,
`gui_api.rs`) and is covered by `cargo test -p wallet-core`, including a check
that the session and its async commands are `Send`/`Sync` as Tauri requires,
plus an end-to-end Coins-screen flow test (list → cross-mixdepth dry-run block →
hygiene / gap warnings) that does not need Tauri.
`src-tauri/src/lib.rs` contains only one-line forwards.

The Coins view helpers in `ui/coins-view.js` and the first-run / network
helpers in `ui/setup-view.js` are pure (no DOM / no Tauri) and are covered by
Node's built-in test runner:

```bash
node --test apps/windows-gui/ui/test/*.test.mjs
```

The real `tauri` build and the generated command glue are **not** verified on
this Linux box (WebKitGTK / pkg-config missing) and must be built once on Windows.

## Environment

| Variable | Meaning |
| --- | --- |
| `NEUTRINO_API_BINARY` / `TOR_BINARY` / `JMWALLETD_BINARY` | Override runtime binaries |
| `NEUTRINO_NO_AUTH` | Loopback HTTP Neutrino, **practice-network dev only** — never with real funds |
| `NEUTRINO_NETWORK` | Must match the wallet's network; do not force it for real-funds wallets |
| `JMWALLETD_NO_TLS` | Loopback HTTP jmwalletd |
| `PRIVACY_WALLET_RUNTIME` | Override `runtime/` directory |

## UI flow

1. **First run** (no wallet file): choose a network (no silent Mainnet default),
   set a password (rules are shown up front), then **Create a new wallet** or
   switch to **Recover from a phrase**. Bitcoin mainnet requires an explicit
   confirmation. The recovery phrase is shown once after create.
2. **Locked** (a wallet file exists): unlock with the password. The header
   shows the network stored in the wallet file. Create is not offered on top of
   an existing wallet; recover is a separate, confirmed replace path.
3. **Unlocked**: the setup form is hidden. Balance, receive addresses, mixdepth
   overview, Sync, and hygiene sit above the fold. The header network badge
   always matches the unlocked wallet. **Coins** stays selection + dry-run
   selection only). **Lock** returns to the unlock screen.
4. Close the window to stop backends.

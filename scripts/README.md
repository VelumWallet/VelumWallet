# Scripts

Helper scripts for runtime fetch, offline Windows runtime assemble,
installer staging, supply-chain checks, and JoinMarket Windows shims.
All network access goes through the approved VPN/proxy
(`OPS-SECURITY.md`); the fetch scripts refuse to run without one, and
the offline assemble refuses to run with proxy variables set.

## Supply chain

- `fetch-runtimes.sh` / `fetch-runtimes.ps1` — download Tor + Neutrino.
  Downloads verify against in-tree pinned hashes; the pins are
  plugged from the signed upstream releases (Tor 16.0.3, Neutrino
  v1.8.0; `docs/REPIN_0.45.0.md`). An unpinned or `PLACEHOLDER` slot
  still fails closed. Operator env
  hashes/versions are break-glass only (`VELUM_BREAK_GLASS=1`, loud
  warning) and never silently override a real pin. Redirects cannot
  downgrade (`--proto-redir '=https'`), proxy credentials stay out of
  argv (curl stdin config), version strings are allowlisted, and Tor
  archives are entry-validated before extraction with geoip/transport
  siblings copied and hashed into `runtime/bin/SHA256SUMS`.
- `assemble-jmwalletd-runtime.ps1` — offline-assemble the portable
  jmwalletd runtime. Fail-closed: stage `SHA256SUMS` is mandatory, the
  repo-pinned `assemble-inputs.sha256` must match it exactly, every
  input (Python zip, `get-pip.py`, wheels, source zips, CMake, licenses,
  shim scripts) is hash-verified before extraction or execution, and
  pip installs are `--no-index --require-hashes` with exact pins from
  `wheels/requirements-runtime.txt` + `requirements-tooling.txt`.
  See `assemble-inputs.sha256.example` for creating the pin file from
  upstream-verified hashes. Never invent a hash or generate pins from
  the payload being verified. The committed `assemble-inputs.sha256`
  is plugged with verified hashes for the JoinMarket NG 0.45.0 input
  set; any `PLACEHOLDER` slot fails closed; `-Release` makes `-ExpectedPinnedInputsSha256`
  mandatory, archive names/top-level dirs match exactly (no substring
  matching), extraction dirs are fresh and empty, and recursive
  deletes refuse nested reparse points. JoinMarket NG 0.45.0 is the default pin;
  `-UseJm045Prep` selects the same verified 0.45.0 pin
  (`docs/REPIN_0.45.0.md`).
- `stage-windows-installer-runtime.ps1` — stage the installer payload.
  Deletes the previous payload first, verifies `bin\` against the
  fetch `SHA256SUMS`, parses `ASSEMBLE-MANIFEST.txt`/`SOURCE.txt` for
  the expected JM version/commit, copies the JM runtime from an
  allowlist, refuses a non-empty JM `data\` and any wallet-material
  shape anywhere in the payload (`.jmdat`, `cmtdata/commitments.json`,
  `history.csv`, `auth_token`, TLS cert/key, `*.pem`/`*.key`,
  `ignored_makers.txt`, `config.toml`, `*.log`, Tor state, `*.wallet`,
  seed/mnemonic data files — no `python\Lib` exemption), stages
  `SHA256SUMS` for the runtime integrity check, and writes
  `PAYLOAD-MANIFEST.sha256` covering every payload file including
  `python\` + site-packages and nested `README.md` files. The shebang
  check parses launcher bytes without executing staged Python.
  `-Build` additionally refuses a clearnet-downloading WebView2 mode
  or an MSI target, requires the approved proxy or `-OfflineBuild`,
  runs the supply-chain gate, and refuses an unsigned build without
  the explicit `-AllowUnsignedBuild` acknowledgement.
- `check-supply-chain.sh` / `check-supply-chain.ps1` — Rust gate:
  pinned toolchain, registry-only lockfile, `cargo audit` (policy in
  `config/audit.toml`, passed as flags) + `cargo deny --config
  config/deny.toml` (licences/bans/sources/advisories),
  duplicate-version review. Fails closed when the tools are missing;
  tool versions are pinned in the scripts once plugged and enforced
  thereafter. Offline mode sets `CARGO_NET_OFFLINE=true` and
  `cargo audit --no-fetch`; online mode mirrors the proxy into every
  spelling cargo/git read and forces git-CLI fetching so `socks5h://`
  is honoured. Run before release builds and on lockfile changes.

## Windows shims

- `jmwalletd-windows-sitecustomize.py` — `os.fchmod` stand-in installed
  as `python/sitecustomize.py`. It does **not** set NTFS ACLs; the
  installer does that for data directories.
- `jmwalletd-windows-fcntl.py` — `fcntl.flock` stand-in installed as
  `Lib/site-packages/fcntl.py`.
- `patch-orderbook-watcher-windows.py` — signal-handler patch for the
  watcher; refuses symlinked/ambiguous targets, writes atomically.
- `patch-jmwalletd-wallet-ops.py` — creation-height patch for
  `jmwalletd/wallet_ops.py`, wired into assemble (pinned, applied,
  `--check` verified); anchors fail closed on upstream drift.
- `rewrite-python-launcher-shebang.py` — portable Scripts must not
  hardcode an assemble-machine path: rewrites setuptools `Scripts/*.exe`
  shebangs to `#!..\python.exe` during assemble; staging fails if any
  non-portable shebang remains. The GUI prefers `python\python.exe -m …`
  so installs never depend on the assemble-machine path.
- `jm-init-commitment-history.py` — initialize a missing, empty JM
  commitment history via JoinMarket's own function. Refuses symlinked
  or missing data dirs and never overwrites existing history. Run with
  the runtime interpreter and `-P` so a stray package in the working
  directory cannot shadow the runtime's.

## Tests

```bash
python3 -m unittest discover -s scripts -p 'test_*.py'
```

Covers the shim/patcher/shebang/commitment-history guards and static
regression checks for the PowerShell/NSIS fail-closed gates (which
additionally need the Windows VM verification in
`docs/WINDOWS_INSTALLER.md`).

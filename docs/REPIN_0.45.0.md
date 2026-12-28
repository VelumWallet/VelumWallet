# JoinMarket NG 0.45.0 re-pin: pinned values and remaining verification

Status: **JoinMarket NG 0.45.0 is now the active pin for Velum 0.5.1**
(assemble default, `-UseJm045Prep` compatibility switch, and the stage
gate all expect 0.45.0). All pins below were verified from upstream
downloads obtained through the approved VPN route. **The Windows
assemble, installer build, and the Signet matrix at the end of this
document are still pending**; 0.5.1 must not be released until they
pass. The checklist below is kept as the record of what was plugged
and how.

## Plugged values (verified)

### JoinMarket NG 0.45.0

| Value | Plugged | Verification |
|---|---|---|
| Commit | `40744ec23b2adfffabb811b81e2c7e483dffede3` | Tag `0.45.0` is a lightweight tag pointing directly at this commit (upstream git ref API); commit signature reported valid; commit message `release: 0.45.0` |
| Source archive filename | `joinmarket-ng-40744ec23b2adfffabb811b81e2c7e483dffede3.zip` | Commit archive URL `archive/<commit>.zip` |
| Source archive SHA-256 | `0d4135bfb9ac39caeb3dc12909b0d93278066e157c295626869514712685fe1a` | Two independent downloads agreed; zip comment is the commit SHA. The tag archive (`joinmarket-ng-0.45.0/`) has identical file contents, only the top-level directory name differs. GitHub publishes no signed checksum for source zipballs, and the upstream `signatures/` tree in the 0.45.0 source has no 0.45.0 entry, so this is checksum agreement, not a publisher signature |
| Archive top-level directory | `joinmarket-ng-40744ec23b2adfffabb811b81e2c7e483dffede3` | Archive listing |
| Pretend version | `0.45.0` | Every package `pyproject.toml` in the archive declares `version = "0.45.0"` |
| Stage gate | `$ExpectedJmVersion = '0.45.0'`, `$ExpectedJmCommit` = commit above | Matches assemble |
| Wheels | Unchanged from the 0.44.1 stage set (73 wheels, cp311 / win_amd64 / abi3 / py3-none-any) | All `pyproject.toml` dependency lists are identical between 0.44.1 and 0.45.0; every staged wheel matches its PyPI JSON digest (python-bitcointx 2.2.0 matches the upstream GitHub release asset pinned by JoinMarket NG). Upstream lock files moved some transitive versions; the staged set satisfies every declared requirement |
| Requirements | `wheels/requirements-runtime.txt` (67 pins) and new `wheels/requirements-tooling.txt` (pip, setuptools, wheel, setuptools-scm, packaging, vcs-versioning) | Exact `==` pins with `--hash=sha256:` |

`scripts/assemble-inputs.sha256` is fully plugged (97 entries, no
`PLACEHOLDER`). Its own SHA-256, to pass as
`-ExpectedPinnedInputsSha256`:

```
65bc8e4bc41d79f47a6e367ab88a63182462c9141cb928ff2134fb6278fb4b2d
```

### Tor / Neutrino

| Asset | SHA-256 | Verification |
|---|---|---|
| `neutrinod-windows-amd64.exe` v1.8.0 | `978c0081abb0388c73c6d7edfafbe1a8abbc1a4b1f5a40a651b37b5cb1de0fb1` | Release `SHA256SUMS` good signature from the upstream release key; download and cached Windows copy match |
| `tor-expert-bundle-windows-x86_64-16.0.3.tar.gz` | `b70cabe2b93b5b1fd144466e42afaabe7a1a470228912657b3b5776e9cb7a9f1` | `sha256sums-signed-build.txt` and the bundle `.asc`, good signatures from the Tor Browser Developers signing key `EF6E 286D DA85 EA2A 4BA7 DE68 4E2C 6E87 9329 8290`; download and cached copy match |
| Neutrino linux-amd64 / linux-arm64 / darwin-amd64 / darwin-arm64 | `eee77deed06e5a69ccbcd204703aae10701e20be6e208fab2a4112f82e53bde7` / `4f0746265a06ac23d6c4c6aeccd523283362bb88bdafbc5c2b1794a14fe1be27` / `360794bef997b620e31868eec6615c0207641375a3754bdbfdc7f4260aa2516b` / `c65bb68d99830f6f8d2989755098cb33b1a636ff7b582a75df65946c6a2a93f9` | Same signed `SHA256SUMS`; downloads match |
| Tor linux-x86_64 / linux-aarch64 / macos-x86_64 / macos-aarch64 | `a3fae0d3c263b81ba09e3446bd2af92bc9f8f6edf5bd8f16ab666c6140dc29f7` / `4252a9635fa7c9ab65bb26568364f76adaf0b7f23a1e60448c2d855afdd3f57b` / `57b86966733bc1abf7f2aedaad95a94f4dd79517bdadf9028260f2ac97204a8a` / `0afc78ae11288edd5e5cbb6f3ca45ede0505f275aabd95ccccd620630ee59e28` | Same signed checksum file; downloads match |

Note: `dist.torproject.org/torbrowser/16.0.3/` now returns 404 (newer
Tor Browser releases replaced it); the same signed files are served
from `archive.torproject.org/tor-package-archive/torbrowser/16.0.3/`.
The fetch scripts still point at `dist.torproject.org`. If the Windows
build machine already has verified `runtime/bin` Tor files, no fetch is
needed; otherwise fetch Tor from the archive URL or reuse the cached
bundle after checking it against the pinned hash above.

### Rechecks against the 0.45.0 source

- Config template: same 191 section/key pairs as 0.44.1, no added,
  removed, or renamed keys, no changed defaults. `bare_pubkey_policy`
  existed in 0.44.1 with values `direct`/`reject`/`allow`; 0.45.0 adds
  the `strict` value (default stays `direct`).
- `[taker] bare_pubkey_policy = "strict"` is now written by
  `mix::PinnedTakerPolicy::config_lines` into the managed config and
  required by `verify_config_text` (missing, different, or misplaced
  values fail closed), on Signet and Mainnet.
- `patch-jmwalletd-wallet-ops.py`: applies to 0.45.0 `wallet_ops.py`
  (both anchors exactly once) and `--check` passes. Upstream did not
  add creation-height propagation, so the shim stays.
- `patch-orderbook-watcher-windows.py`: `main.py` unchanged; patch
  applies.
- `jmwalletd-windows-fcntl.py`: existing `fcntl` call sites unchanged.
  The new PoDLE sidecar lock in 0.45.0 uses `msvcrt` on Windows and
  imports `fcntl` only off Windows.
- `jmwalletd-windows-sitecustomize.py`: upstream still calls
  `os.fchmod`.
- `jm-init-commitment-history.py`: `taker.podle_manager.initialize_commitment_history(data_dir)`
  signature unchanged.
- Console launchers `jmwalletd` and `jm-orderbook-watcher` unchanged.
- jmwalletd source changes are limited to `wallet_ops.py` (Neutrino
  fidelity-bond discovery moved to the explicit rescan), the
  `rescanblockchain` route (Neutrino rescan support; `rescan_progress`
  may be null), and `state.py`. Velum does not call
  `rescanblockchain`; recovery scanning uses `[wallet]
  scan_start_height`. Tumbler/API behaviour still needs the Signet
  matrix.

## Exact pin checklist (every value the operator must supply)

### JoinMarket NG 0.45.0

| Value | Plug into | How to verify |
|---|---|---|
| Upstream commit SHA (full 40 hex) | `scripts/assemble-jmwalletd-runtime.ps1:73` `$Jm045Commit`; `scripts/stage-windows-installer-runtime.ps1` `$ExpectedJmCommit` (change together) | Upstream release tag/commit page, cross-checked against the archive contents |
| Source archive filename (exact) | `scripts/assemble-jmwalletd-runtime.ps1:75` `$Jm045SourceZip` | The downloaded file's exact name; assemble matches it exactly, no substring matching |
| Source archive SHA-256 | `scripts/assemble-inputs.sha256` `source/…` line (replace the 0.44.1 line) | Upstream signed checksum/signature where provided; otherwise two independent downloads through the approved route agreeing |
| Archive internal top-level directory (exact) | `scripts/assemble-jmwalletd-runtime.ps1:76` `$Jm045SourceTopDir` | List the archive; assemble refuses any other top-level layout |
| Pretend version (`SETUPTOOLS_SCM_PRETEND_VERSION[_FOR_JMWALLETD]`) | `scripts/assemble-jmwalletd-runtime.ps1:74` `$Jm045PretendVersion` (expected `0.45.0`, confirm against upstream version metadata) | Upstream package metadata in the source archive |
| Expected JM version in stage gate | `scripts/stage-windows-installer-runtime.ps1` `$ExpectedJmVersion` → `0.45.0` | Must equal `$Jm045Version` in assemble |
| Every changed wheel filename + SHA-256 | `scripts/assemble-inputs.sha256` `wheels/…` lines, one per `.whl`; hashed `requirements-runtime.txt` / `requirements-tooling.txt` in the stage tree | Publisher hashes (PyPI) verified through the approved route; requirements files carry exact `==` pins with `--hash=sha256:` |
| Required-package versions if upstream changed them | `scripts/assemble-jmwalletd-runtime.ps1` `Assert-RequirementsHashed` calls | New tree's dependency metadata |

Then assemble with `-UseJm045Prep -Release
-ExpectedPinnedInputsSha256 <digest of the plugged
assemble-inputs.sha256>`. The expected digest is mandatory for a
release assemble.

### Tor / Neutrino (SCRIPT-01)

| Value | Plug into |
|---|---|
| Neutrino Windows asset SHA-256 (`neutrinod-windows-amd64.exe`, pinned version `v1.8.0` unless deliberately bumped) | `scripts/fetch-runtimes.ps1:30` `$PinnedNeutrinoSha256` |
| Tor Expert Bundle Windows SHA-256 (`tor-expert-bundle-windows-x86_64-<version>.tar.gz`, pinned version `16.0.3` unless deliberately bumped) | `scripts/fetch-runtimes.ps1:31` `$PinnedTorSha256` |
| Neutrino linux-amd64 / linux-arm64 / darwin-amd64 / darwin-arm64 SHA-256 | `scripts/fetch-runtimes.sh:40-43` |
| Tor linux-x86_64 / linux-aarch64 / macos-x86_64 / macos-aarch64 SHA-256 | `scripts/fetch-runtimes.sh:44-47` |

Verify each against the signed upstream release (Tor Project signed
checksum file; Neutrino release checksums/signatures), never against a
checksum fetched from the same origin alone. Until plugged, fetch
fails closed; operator env hashes/versions are break-glass only
(`VELUM_BREAK_GLASS=1`, loud warning, never a silent override of a
real pin, and a version env var that differs from the pinned version
cannot bypass it silently).

### Assemble inputs (SCRIPT-05)

Plug every `PLACEHOLDER` line in `scripts/assemble-inputs.sha256`
(lines 23 onwards): CPython embeddable zip, `get-pip.py`, both
requirements files, every wheel, the JM source zip, the secp256k1
source zip (exact name `secp256k1-<commit>.zip` matching
`$SecpSourceZip`), the CMake zip, every license file, and every
`scripts/*.py`. Record the finished file's own SHA-256 in the release
checklist.

### Supply-chain tools (SCRIPT-07)

Plug the reviewed tool versions into
`scripts/check-supply-chain.sh:27-28` and the matching
`$PinnedCargoAuditVersion` / `$PinnedCargoDenyVersion` in
`scripts/check-supply-chain.ps1`. Until plugged, the gate records the
actual versions with a loud warning; once plugged, a different
installed version fails the gate. Policy lives in `config/deny.toml`
(licences/bans/sources/advisories) and `config/audit.toml`; the gate
passes both explicitly, mirrors the proxy into every spelling
cargo/git read, forces git-CLI fetching so a `socks5h://` proxy is
honoured, and sets `CARGO_NET_OFFLINE=true` plus `cargo audit
--no-fetch` in offline mode.

## bare_pubkey_policy decision

Pinned value: **`[taker] bare_pubkey_policy = "strict"`** — in
`config/examples/joinmarket-ng.neutrino.toml` (manual/operator runs)
and to be wired into the GUI managed config (`PinnedTakerPolicy`
config lines + `verify_config_text`, Rust-owned) so the
daemon can never silently adopt a different upstream default.

Justification: `strict` skips makers advertising bare pubkeys (legacy
script types that weaken CoinJoin privacy). The cost is liquidity —
on a thin book fewer makers are usable, and Mix preview shows that
honestly and blocks confirmation rather than silently reducing the
maker count. A failed or delayed Mix is visible and retryable; a
privacy downgrade from mixing with a legacy maker is silent and
irreversible. For a beginner-first wallet that asymmetry decides it:
strict, with the usable-maker count disclosed in preview. Revisit
only with order-book data showing strict makes mainnet Mix routinely
impossible, and then as an explicit Expert-visible policy change,
never a silent default flip.

Note: `bare_pubkey_policy` is a 0.45.0 key. A 0.44.1 daemon may warn
about the unknown key in the example config; do not remove the pin to
silence that on a 0.45.0 runtime.

## Config template diff checklist

Diff the upstream 0.45.0 config template against the managed config
and the example config, key by key:

- [x] Every new key: pin it, or consciously accept the upstream
      default in writing here.
- [x] Every changed default: same.
- [x] Every removed/renamed key: remove from managed/example config
      (unknown-key warnings on upgrade-in-place are a failure).
- [x] `[taker] bare_pubkey_policy = "strict"` present and verified.
- [x] `[wallet] scan_start_height` override semantics unchanged
      (recovery scan window; never applied to another wallet).
- [x] Neutrino backend keys, Tor SOCKS/control keys, orderbook
      watcher loopback keys unchanged in name and meaning.
- [ ] Managed-config marker and foreign-config refusal still hold.

## Shim anchor recheck list

Each shim/patch must be rechecked against the 0.45.0 source; anchors
fail closed on drift by design:

- [x] `patch-orderbook-watcher-windows.py`: signal-handler anchor
      still exactly one match; watcher still needs the patch.
- [x] `patch-jmwalletd-wallet-ops.py`: create/recover anchors exactly
      one match each — or upstream fixed creation-height/rescan, in
      which case delete the shim and its assemble wiring deliberately
      (do not carry an orphaned patch across the bump).
- [x] `jmwalletd-windows-fcntl.py`: upstream still imports `fcntl`;
      locking call sites (PoDLE/history) unchanged; mandatory
      whole-file LockFileEx semantics still acceptable (see the
      shim's semantics note).
- [x] `jmwalletd-windows-sitecustomize.py`: upstream still calls
      `os.fchmod`; if not, remove the shim deliberately.
- [x] `jm-init-commitment-history.py`:
      `taker.podle_manager.initialize_commitment_history` import and
      `generated_wallets_only=False` semantics unchanged (the script
      now fails closed instead of falling back with different
      semantics).
- [x] `rewrite-python-launcher-shebang.py`: console launchers still
      produced for `jmwalletd` and `jm-orderbook-watcher`.

## API-shape recheck list

- [ ] Daemon endpoints/fields: session network, wallet
      create/unlock/recover, coinjoin (Mix), maker offer/stop,
      tumbler plan/status (Auto-Mix), error formats.
- [ ] Tumbler highest-mixdepth fix and unstarted-plan regeneration
      interact correctly with Velum's already-allocated Auto-Mix
      destination (fresh own-wallet address, never user-typed):
      top-two-pockets-funded + pocket-0-empty regression, and
      pre-upgrade unstarted plan regenerates with destination intact.
- [ ] Orderbook watcher JSON/MOTD/retention/refresh shape.
- [ ] Wrong-network destination rejection present (defence in depth;
      Velum's own daemon-network verification stays authoritative).
- [ ] Destination-address and other privacy logging fixes present;
      grep proc-logs/JM logs after a Signet Mix for the destination.
- [ ] Neutrino rescan-from-height vs `[wallet] scan_start_height`
      and the wallet-ops creation-height patch: no duplication or
      conflict.

## Data-compatibility notes

Upgrade in place over a 0.44.1 data directory and verify: JM wallet
file opens, `commitments.json` (PoDLE) is honoured, `history.csv`
parses, on-disk tumbler plan survives or regenerates safely, fidelity
bonds are discovered, Neutrino datadir is reused or rescans from the
correct height, managed config regenerates with the pinned
`bare_pubkey_policy` and no unknown-key warnings. Document downgrade
behaviour (0.45.0 data dir opened by a 0.44.1 runtime) before release;
if downgrade is unsafe, say so in the release notes. Existing Velum
v1/v2 `.wallet` files are unaffected by the JM re-pin and must keep
opening cleanly.

## Runtime integrity manifest format (SCRIPT-02)

Staging writes, and the runtime must verify:

- `bundled-runtime/SHA256SUMS` and `bundled-runtime/bin/SHA256SUMS`
  (identical): one `<sha256><two spaces><path>` line per `bin/` file,
  path relative to `bundled-runtime/` with forward slashes
  (e.g. `bin/neutrinod.exe`, `bin/tor-bundle/tor/tor.exe`, geoip and
  transport siblings included). This matches the existing
  `runtime_paths::verify_binary_integrity` line format.
- `bundled-runtime/PAYLOAD-MANIFEST.sha256`: same line format, path
  relative to `bundled-runtime/`, covering **every** staged payload
  file — `python/` including `Lib/site-packages`, nested `README.md`
  files, `licenses/`, `scripts/jm-init-commitment-history.py`,
  `SOURCE.txt`, `ASSEMBLE-MANIFEST.txt`, and `SHA256SUMS` itself —
  excluding only `PAYLOAD-MANIFEST.sha256` (a file cannot hash
  itself).

Runtime wiring still needed (Rust-owned): verify
`PAYLOAD-MANIFEST.sha256` at startup before executing `python.exe` or
any site-packages code, refuse on any missing/extra/mismatched file,
and strengthen/remove the (path, len, mtime-seconds) hash cache so a
same-length, mtime-restored replacement cannot reuse a cached hash.
Stage already verifies `bin/` against the fetch `SHA256SUMS` and
parses `ASSEMBLE-MANIFEST.txt`/`SOURCE.txt` for the expected JM
version/commit, so a swapped binary or stale runtime fails at stage
time; the startup check closes the post-install tampering gap.

## Minimum Signet matrix

Fresh assemble from pinned inputs (`-Release` with expected digest),
stage, payload-manifest review, clean-profile install with no
clearnet egress (WebView2 included); create wallet
(creation-height/rescan), recover from seed (rescan height, fidelity
bond discovery), unlock/lock, wrong-network daemon refusal for
Send/Mix/Offer/Sync; single Mix including script-type mismatch, with
log grep for the destination address; Maker offer/stop; Order Book
browse; Auto-Mix create/start/stop/delete plus the
top-two-pockets-funded regression and unstarted-plan regeneration;
PoDLE concurrent-taker attempt and restart-and-retry;
commitment-history init on imported seed; Send (incl. RBF), receive,
activity, Coins, notifications, tray, sleep prevention;
upgrade-in-place over a 0.44.1 Signet data dir; full Rust + UI +
script suites and the supply-chain gate.

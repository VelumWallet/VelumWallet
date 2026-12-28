# Staged Windows installer runtime (gitignored binaries)

Place the **out-of-the-box** backend tree here before `cargo tauri build`.
Tauri maps this folder into the installer as `$RESOURCE/runtime/…`.

Binaries are **not** committed. Stage them on the Windows build machine
(with the project VPN/proxy for downloads, verified against repo-pinned
hashes/signatures) via:

```powershell
.\scripts\stage-windows-installer-runtime.ps1
.\scripts\stage-windows-installer-runtime.ps1 -Build
```

Staging is fail-closed: the previous payload is deleted first (only this
README survives, so stale binaries and `-SkipJm` leftovers cannot ship),
the JoinMarket runtime is copied from an allowlist only, and a JM
runtime whose `data\` is non-empty — i.e. one that was smoke-run and may
hold wallet files, config, commitment history, or logs — is refused.
Never hand-copy files into this folder; if it is not produced by the
stage script, it does not ship.

## Expected layout (after staging)

```
bundled-runtime/
  README.md                  # this file (tracked)
  PAYLOAD-MANIFEST.sha256    # SHA-256 of every payload file (review/sign)
  bin/
    neutrinod.exe            # from fetch-runtimes.ps1, pin-verified
    neutrino-api.exe         # optional alias copy (hash-matches neutrinod)
    tor.exe                  # from Tor Expert Bundle (hash-matches bundle)
    tor-bundle/              # full Expert Bundle tor/ tree (DLLs)
      tor/
        tor.exe
        *.dll
  jmwalletd-runtime/         # portable JoinMarket NG (offline assemble)
    python/
      python.exe
      Scripts/
        jmwalletd.exe
        jm-orderbook-watcher.exe
      secp256k1.dll
      …
    licenses/
    SOURCE.txt
    ASSEMBLE-MANIFEST.txt    # offline-assemble provenance
```

Writable app data (`runtime/data/…`, wallets) is **not** staged here and
must never be: the GUI creates it under the install / working runtime
root at first run, and the stage script aborts if it finds any in the
sources. The manual `start-*.cmd` debug helpers are likewise excluded.

See `docs/WINDOWS_INSTALLER.md` for the release gates (WebView2 offline
installer, Authenticode signing, signed hashes, no MSI).

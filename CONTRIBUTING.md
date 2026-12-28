# Contributing

This project is unpublished. Do not add a Git remote, open a public issue
tracker, or push anywhere until an unlinkable publishing identity exists. See
[OPS-SECURITY.md](OPS-SECURITY.md).

## Commit identity

Every commit must be authored as:

    Privacy Dev <privacy-dev@localhost>

Configure this in the local repository only:

    git config --local user.name "Privacy Dev"
    git config --local user.email "privacy-dev@localhost"

Do not set or change a global Git identity for this project, especially on a
shared machine.

Verify before you commit:

    git config --local --get user.name
    git config --local --get user.email

Verify after you commit:

    git log --format="%h %an <%ae> %s" -1
    git remote -v

The author must match the identity above, and there must be no remote until
publication is explicitly authorized.

## What not to include

No real names, personal locations, previous usernames, personal email
addresses, or other linking information may appear in code, comments, commits,
documentation, or any other file. Do not mix this work with other identities,
wallets, or funds.

Machine-specific VPN commands belong in the untracked file
`OPS-SECURITY.local.md`.

## Supply chain

- Dependencies are registry-only; `Cargo.lock` is committed and release
  builds use `--locked` with the exact toolchain pinned in
  `rust-toolchain.toml` (never floating `stable`). Bump the toolchain
  pin in its own reviewed change with the full test suite re-run.
- Run `scripts/check-supply-chain.sh` (Windows:
  `scripts/check-supply-chain.ps1`) before any release build and on
  every lockfile change. It fails closed if `cargo-audit`/`cargo-deny`
  are missing. Advisory/license waivers need a written justification
  and an expiry date in `.cargo/audit.toml` / `deny.toml`, reviewed
  like code; never silence a finding by skipping the gate.
- New or updated binary inputs (Tor, Neutrino, Python, wheels,
  JoinMarket/secp256k1/CMake archives) are pinned by hash in the repo
  after verification against the upstream publisher — see
  `scripts/assemble-inputs.sha256.example`. A hash computed from an
  unverified download pins the download, not the publisher. Never
  invent a hash, and never generate a pin file from the payload it is
  meant to verify.
- Python installs in the offline assemble are `--require-hashes` with
  exact pins; there are no unpinned "extra" packages.
- Installer builds follow `docs/WINDOWS_INSTALLER.md`: WebView2 from
  the bundled offline installer (no clearnet download at install
  time), no MSI target until data paths leave the install tree, and
  Authenticode signing plus published signed hashes before anything is
  distributed. Unsigned builds are internal-only.

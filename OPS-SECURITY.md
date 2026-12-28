# Operational Security

This project is intended to be published later under an identity as unlinkable
as reasonably possible. These rules apply to every contributor and every
working copy.

## Network

- All network activity related to this project — package downloads,
  documentation lookups, Git remotes, crate registries, CI, or any other
  external communication — must go through an approved VPN or equivalent
  proxy tunnel.
- Do not make direct (non-proxied) network requests for project work.
- Confirm the tunnel is up, and that project traffic exits through it, before
  any network use. A leak check may compare a direct request only to confirm
  the host address is not the tunnel address. Do not use direct access for
  project work.
- Machine-specific VPN or proxy commands, ports, and URLs belong in an
  untracked local file (`OPS-SECURITY.local.md`), never in this document or
  any other tracked file.

## Identity and metadata

Never include any of the following in this tree — source, comments, commits,
documentation, licenses, issue templates, CI configuration, or release
artifacts:

- Real names, personal email addresses, phone numbers, or postal addresses
- Personal locations, employers, or other biographical details
- Previous usernames, account handles, or links to other identities
- Wallet seeds, descriptors, extended keys, addresses tied to other wallets,
  or operational material from other projects
- VPN account numbers, device keys, relay inventories, exit IP addresses, or
  other tunnel secrets
- Host-specific paths, machine names, or infrastructure belonging to other work

## Git author identity

All commits in this repository must use a neutral, project-local author:

    Privacy Dev <privacy-dev@localhost>

Set this in the repository's local config only. Never set it as a global Git
identity, especially on a shared machine:

    git config --local user.name "Privacy Dev"
    git config --local user.email "privacy-dev@localhost"

Verify before every commit:

    git config --local --get user.name
    git config --local --get user.email

Verify after committing:

    git log --format="%an <%ae>" -1
    git status
    git remote -v

The author must match the identity above. `git remote -v` must be empty until
an unlinkable publishing identity exists.

If a commit is created with the wrong author, amend it only if it has never
been published and you are certain no other work is lost. Do not rewrite
published history.

## Remotes and publishing

- Do not add a Git remote, push, or create a hosted repository (public or
  private) until a dedicated, unlinkable publishing identity is ready.
- That identity must not reuse personal accounts, previous usernames, or any
  service login that can be correlated with other work.
- Until then, this repository stays local only.

## Funds and operational isolation

- Do not mix this wallet's development keys, test funds, or eventual
  user-facing material with any other identity, wallet, or exchange account.
- Do not copy or reference seeds, keys, or operational notes from other
  wallets or projects.
- Treat development and test wallets as completely separate from any personal
  funds.

## Review habit

Before committing, scan the diff for accidental identifiers, absolute paths,
environment details, and untracked files that should stay local. Keep
`OPS-SECURITY.local.md` gitignored.

## Supply chain and releases

- Download Tor, Neutrino, Python, wheels, crates, and toolchains only
  through the approved tunnel, and verify each against the upstream
  publisher (signature or signed checksum file) before recording its
  hash as a repo pin. A checksum fetched from the same origin as the
  binary detects corruption, not compromise.
- The installer must never make a clearnet connection: WebView2 ships
  via the bundled offline installer, and install/first-launch egress
  is verified with network capture before distribution.
- Nothing is distributed unsigned. A distributable build is
  Authenticode-signed (exe + installer, timestamped) with SHA-256
  hashes of the installer and payload manifest published, signed,
  through a channel independent of the download.
- Build machines hold no wallet material in staging trees: assemble
  and stage scripts refuse non-empty runtime `data/` directories, and
  operators must not smoke-run a runtime that will later be staged.
- No telemetry, crash reporting, or update checks that phone home.
  Any future network feature is Tor-routed, opt-in, and documented
  before it ships.

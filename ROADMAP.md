# Velum Wallet Roadmap

Velum Wallet is a free, open-source, community-driven Bitcoin wallet for
Windows with built-in JoinMarket CoinJoin privacy. This roadmap shows
where the project is, what is being worked on next, and the longer-term
direction the community is invited to help shape.

**How to read this page:** items under **Now** describe the current
release. Items under **Next** are the active hardening focus. Items
under **Later** are future, aspirational milestones — they are
directions, not promises, and **no dates are promised for anything on
this page**. Priorities can change as beta feedback, security review,
and contributor capacity come in. Safety work always jumps the queue:
if a privacy or funds-safety issue is found, fixing it comes before any
feature below.

For how to use the current release, see the
[User Manual](docs/USER_MANUAL.md). For what is in the current beta, see
the [Beta Release Notes](docs/RELEASE_NOTES_BETA.md).

---

## Now — Mainnet Beta

The current build is a **Mainnet Beta**: real bitcoin works, and so does
free practice. The goal of this phase is careful real-world testing with
small amounts while the beginner experience is polished.

Available today:

- **Windows app** with everything bundled — Tor, Neutrino light client,
  and JoinMarket start automatically; no separate installs and no
  clearnet download at install time.
- **Create and recover wallets** with English 12- or 24-word recovery
  phrases, native SegWit addresses, and five Privacy Pockets (0–4).
  Multiple named wallets per device, with a wallet chooser at launch.
- **Networks:** Bitcoin mainnet (real funds) plus Signet and Testnet
  practice networks and Regtest for local testing. There is no default
  network — you choose deliberately, and mainnet asks for an explicit
  confirmation.
- **Mix (JoinMarket CoinJoin taker)** on mainnet and practice networks:
  maker count 2–20 (default 4, never silently reduced), maker-fee
  disclosure with worst-case caps before you confirm, live order-book
  summary in the Mix preview, and mixed coins landing in the next
  pocket.
- **Offer (Maker mode, Expert):** opt-in per session, never auto-starts,
  with safe default fees and explicit acknowledgement for custom
  settings.
- **Send with preview-bound confirmation** from a single pocket, in sats
  or BTC, including Max (sweep), estimated change, dust handling, and
  Expert coin control from the Coins screen.
- **Easy and Expert modes**, dark/light theme, Copper/Teal design
  styles.
- **Safety core:** Tor fail-closed with clearnet initial sync forced
  off, strict daemon-network verification before Sync/Send/Mix/Offer,
  pocket isolation (cross-pocket merges blocked; Easy mode also blocks
  leftover-plus-cleaner merges), confirm-matches-preview for Send, Mix,
  and Offer, encrypted wallet file (Argon2id + ChaCha20-Poly1305, format
  v2 with authenticated header; v1 files upgrade automatically),
  15-minute idle auto-lock, and zero telemetry.

Beta guidance that applies throughout this phase: **practice on Signet
first, back up your phrase offline, and start with small mainnet
amounts you can afford to lose.**

## Next — Hardening and release trust

The next phase is about making the beta boringly reliable and making
every download easy to verify. Planned work includes:

- **Signed releases as the norm:** Authenticode-signed installer and
  app executable with timestamps, so Windows shows a recognizable
  publisher instead of an unknown-publisher warning.
- **Published, signed hashes:** SHA-256 hashes of the installer (and the
  bundled payload manifest) published with each release through a
  channel independent of the download itself, with simple verification
  instructions for non-technical users.
- **Installer verification:** continued clean-machine testing that
  install and first launch make no clearnet connections, upgrades stop
  running backends safely, and uninstall never deletes wallet data
  without an explicit, default-No choice.
- **Reproducible builds as a goal:** pinned toolchain and locked
  dependencies already apply; the aim is to move toward builds that
  independent contributors can reproduce and compare, so "the download
  matches the source" becomes checkable rather than a matter of trust.
- **Runtime integrity checks:** verifying the bundled Tor / Neutrino /
  JoinMarket runtime against its signed payload manifest at startup,
  and moving code and data locations apart so the executed code tree is
  not user-writable.
- **CoinJoin experience:** a clearer step-by-step Mix progress view
  (today Mix status is idle / running / complete / failed), better
  explanations when a Mix cannot find enough usable makers, and
  continued fee-cap and counterparty-policy review under mainnet
  conditions.
- **Recovery and backup drills:** guided backup verification after
  wallet creation and clearer restore-compatibility messaging, so
  beginners can prove their phrase backup works before funding a wallet.
- **Accessibility and polish:** keyboard navigation, contrast, and
  layout checks across window sizes in both modes and both design
  styles.
- **Documentation:** keeping the pictured User Manual in step with every
  release, plus translations of the beginner guide as contributors
  offer them.

## Later — Community and power-user milestones

These are longer-term directions the community has asked about in
privacy-wallet design generally. They are **aspirational**: each needs
design, review, and contributor time, and none is promised for a
particular release.

- **More platforms:** macOS and Linux builds first, with mobile
  considered only if it can be done without weakening the Tor and
  key-storage model.
- **Hardware signing:** support for signing with a hardware device so
  keys can stay off the PC entirely, if it can be integrated with
  JoinMarket pocket hygiene without confusing beginners.
- **Scheduled and repeated mixing:** optional, carefully explained
  automation (for example, mixing through several pockets over time)
  with the same fee disclosure and never-auto-reduce rules as manual
  Mix.
- **Richer coin control:** coin and transaction labels, an in-app freeze
  control (unfreeze already exists), custom network-fee-rate selection,
  and fee-bumping guidance for stuck transactions.
- **Watch-only and descriptor import/export:** view balances without
  spending keys on the device, and interoperate with other descriptor
  wallets where pocket separation can be preserved.
- **Own-node options:** optional connection to your own Bitcoin node
  (still Tor-routed) for users who run one, alongside the Neutrino
  light client.
- **Maker quality of life:** clearer earnings and offer history,
  scheduled offering windows, and better guidance on staying online
  safely.
- **Post-quantum readiness:** the address-type architecture already has
  a placeholder for a future standardized post-quantum output type.
  Velum makes no quantum-resistance claim today; any migration would be
  explicit and user-confirmed, never silent. See
  [Post-Quantum Notes](docs/POST_QUANTUM.md).

Explicitly **not** planned: accounts, custody, built-in exchanges,
advertising, analytics, or any project fee taken from your transactions.
Velum charges zero fees and intends to stay that way. It is a strictly
non-commercial project, and community contributions consist of code,
documentation, translations, and testing.

## How the community can influence this roadmap

Velum is community-driven, and the roadmap is meant to be argued with —
constructively and in the open:

- **Test the beta and report what happened.** Signet practice reports
  and small-amount mainnet reports are both valuable. Say which network,
  which mode (Easy/Expert), what you pressed, what you expected, and
  what you saw. Screenshots with practice-network data are ideal.
  **Never** include a recovery phrase, private key, password, or
  personal information in a report.
- **Report beginner confusion.** If a screen, word, or warning confused
  you, that is a bug in the experience even if the code worked. These
  reports directly shape the "Next" list.
- **Propose and discuss features.** Explain the problem first, then the
  feature. Privacy and safety trade-offs should be spelled out — a
  feature that weakens pocket isolation or Tor fail-closed behavior
  needs an exceptionally strong case.
- **Contribute code, docs, or translations.** See
  [CONTRIBUTING.md](CONTRIBUTING.md). Small, well-tested changes and
  documentation fixes are the fastest way in.
- **Review the safety claims.** The privacy and security guarantees in
  the [README](README.md) and [User Manual](docs/USER_MANUAL.md) are
  written to be checked against the source. If you find a gap between
  the words and the code, that report is a top priority.

Priorities are set by a simple order: **funds safety first, privacy
correctness second, beginner clarity third, features last.** If you
disagree with an ordering on this page, say so — with reasons — and help
make the better case.

---

*This roadmap describes intentions, not guarantees. The current
release's actual behavior is described in the
[Beta Release Notes](docs/RELEASE_NOTES_BETA.md) and the
[User Manual](docs/USER_MANUAL.md); if this page and the app ever
disagree, believe the app and tell us.*

# Velum Wallet — Mainnet Beta Release Notes

Welcome to the first **Mainnet Beta** of Velum Wallet: a free,
open-source, community-driven Bitcoin wallet for Windows with built-in
JoinMarket CoinJoin privacy, Tor routing, and a Neutrino light client.

This release is for careful early adopters. It can hold and mix real
bitcoin, and it is also still beta software. Please read the safety
guidance below before funding a mainnet wallet, and keep the pictured
[User Manual](USER_MANUAL.md) nearby for your first sessions.

> [!WARNING]
> **Start with small amounts.** Practice first with a free Signet
> wallet inside the app. On mainnet, begin with an amount you can afford
> to lose, complete a full cycle — receive, Mix, send — and only then
> consider larger amounts. Back up your recovery phrase offline before
> you receive anything you care about. There is no account recovery and
> nobody who can restore your coins if the phrase is lost.

## What's new in 0.5.1

0.5.1 is a fix release over 0.5.0. User-visible behaviour:

- **Auto-lock deferral is bounded, not indefinite.** The 15-minute idle
  auto-lock is deferred while a Mix, Auto-Mix, Maker offer, Send, or
  startup sync is actively running, so a CoinJoin is not interrupted
  mid-round. Deferral is not a promise to stay unlocked forever: if an
  operation stalls or its outcome is unknown, lock manually and check
  Coins/History after unlocking rather than assuming work is still
  safely in progress.
- **Tray behaviour (unchanged in 0.5.1).** Closing the window hides
  Velum to the system tray; the exit path is the tray menu or
  Settings → Quit Velum. 0.5.1 does not change the tray/quit lifecycle,
  so do not treat closing the window as quitting, and verify Velum has
  actually exited (tray icon gone) when you need it fully stopped.
- **Fidelity bond sweep to an external address.** An expired bond can
  be swept to an address you specify, as well as back into a fresh
  address in Pocket 1 or higher of your own wallet (Pocket 0 is not
  offered for internal sweeps). The external address is validated for
  this wallet's network, confirmed in a dialog that names it, and the
  success message shows the destination the backend actually used —
  if that ever differs from what you entered, Velum warns instead of
  claiming success. Blank (your own fresh address) remains safest.
- **Maker returns calculator.** The Maker tab estimates fee earnings
  from your liquid balance, fee setting, and assumed activity, and
  shows the bond selection boost from lock duration. The earnings
  figures do **not** scale with bond size or lock length — the model
  assumes the chosen activity is already achieved — and an economics
  warning compares estimated annual earnings with the coins committed.
- **Coins pocket shading.** Each pocket (0–4) has its own distinct
  tint and left rail on the Coins screen and dashboard, so pockets are
  distinguishable at a glance. Shading identifies the pocket; it is
  not a care/privacy rating — cleaner vs "Needs care" is shown by the
  per-coin and pocket status labels.
- **Send Max is the only sweep.** Typing an amount can never silently
  become a sweep; Max explicitly sends the spendable coins minus the
  network fee, leaving "Needs care" leftovers behind when cleaner
  coins are present.
- **Supply-chain hardening.** Runtime fetch/assemble/stage gates fail
  closed on unplugged hash pins, the installer payload manifest covers
  every staged file including the Python runtime, and staging refuses
  wallet-material shapes anywhere in the payload. JoinMarket NG is
  pinned at 0.45.0 (commit `40744ec23b2adfffabb811b81e2c7e483dffede3`)
  with verified Tor 16.0.3 and Neutrino v1.8.0 hashes
  (docs/REPIN_0.45.0.md). The managed daemon config now pins
  `[taker] bare_pubkey_policy = "strict"`. The Windows assemble,
  installer build, and Signet matrix for 0.45.0 are still pending.
- **Mainnet Mix guard state (factual):** Mix and Offer are enabled on
  Bitcoin mainnet in this build, behind strict daemon-network
  verification, with `mix_network_guard` as the single switch that
  can restrict networks again. Practice on Signet first and start
  small, as below.

## Highlights

- **Beginner-first Windows wallet.** A calm Wallet screen with balance,
  **Mix / Receive / Send** (plus **Offer** in Expert mode), your five
  Privacy Pockets, an approximate Privacy progress bar (published weights, never an anonymity guarantee), and recent
  activity. Easy mode guides and protects; Expert mode adds coin
  control, the order book, and Maker controls over the same wallet.
- **JoinMarket CoinJoin built in.** Mix as a taker with 2–20 makers
  (default 4). Maker fees are disclosed before you confirm, including a
  worst-case figure at the wallet's pinned fee caps, and the maker count
  is never silently reduced when the order book is thin. Mixed coins
  arrive in the next pocket; leftover change stays behind, clearly
  marked "Needs care".
- **Offer (Maker) mode for Expert users.** Opt-in per session, never
  auto-starts. Earn maker fees while your coins stay under your control,
  with safe defaults (relative fee 0.00002, minimum size 100,000 sats,
  zero transaction-fee contribution) and an explicit acknowledgement if
  you customize them. Zero-fee offers are refused.
- **Tor + Neutrino, no full node.** Connections route through Tor and
  fail closed — if Tor or the blockchain connection fails, the wallet
  stops instead of connecting in the clear. Neutrino compact filters
  keep sync light, and its clearnet initial sync is forced off.
- **Signet practice and mainnet in one app.** Create separate named
  wallets for Signet/Testnet practice, Regtest local testing, and
  Bitcoin mainnet. There is no default network, and choosing mainnet
  requires an explicit "real funds" confirmation, so practice and real
  wallets are hard to confuse.
- **Zero project fees.** Velum takes nothing from your transactions —
  the project/operator fee in the app is always 0 sats. You still pay
  Bitcoin network fees, and Mix also pays JoinMarket maker fees to the
  makers in your CoinJoin. Both are disclosed before you confirm.
- **Everything bundled.** The per-user Windows installer includes Tor,
  Neutrino, JoinMarket, and the order-book watcher, plus an offline
  WebView2 runtime, so installation needs no clearnet download. Services
  start automatically in the right order after unlock.
- **Installer size: about 330 MB.** The bundled offline WebView2
  runtime installer accounts for about 270 MB of that; the rest is the
  wallet app, Tor, Neutrino, and JoinMarket. The larger download is the
  price of an install that works completely offline and never contacts
  Microsoft to fetch the WebView2 runtime.

## Signet and Mainnet in this beta

- **Signet (recommended first):** a practice network with worthless test
  coins. Every feature — create, receive, Mix, Offer, send, recover —
  can be rehearsed end to end. Testnet is also available as a practice
  network, and Regtest for local testing.
- **Bitcoin mainnet (beta):** **Mix and Offer are enabled on mainnet in
  this build**, alongside normal sending. They run behind the same
  protections as on Signet: strict daemon-network verification,
  preview-bound confirmation, maker-fee disclosure, and Tor fail-closed.
  Coins need 5 confirmations before they can be mixed.
- **Network isolation is strict.** Before Sync, Send, Mix, or Offer, the
  wallet verifies that JoinMarket, Neutrino, and the order-book watcher
  are all configured for exactly your unlocked wallet's network, with
  network-specific data directories. Missing or mismatched configuration
  refuses the operation — a daemon left on Signet can never serve a
  mainnet CoinJoin or payment, and vice versa. Alignment happens through
  Sync.
- **If the order book cannot be read on mainnet,** Mix confirmation is
  blocked rather than proceeding blind (an Expert override exists and is
  clearly labeled). The wallet never invents offers to fill an empty
  book.

## Security and privacy hardening in this release

This beta follows a full security and bug-fix pass over the wallet core
and interface. User-visible results include:

- **Encrypted wallet file format v2.** Argon2id key derivation
  (64 MiB, 3 passes) with ChaCha20-Poly1305 authenticated encryption.
  The wallet header — network, address type, pocket count, KDF
  parameters, and related fields — is bound into the encryption as
  associated data, so tampering with it without the password breaks
  decryption. Existing v1 wallet files still unlock with their original
  password and are transparently upgraded to v2.
- **Stronger password policy for new wallets.** At least 12 characters,
  with common and trivial passwords refused. Existing wallets keep
  unlocking with the password they were created with.
- **Confirm matches execution.** Send, Mix, and Offer confirmations are
  bound server-side to the exact preview you approved — destination,
  amount (a typed amount can never silently become a sweep; Max is the
  only sweep path), pocket, selected coins, and maker count. Change
  anything after previewing and you must preview again.
- **Pocket isolation enforcement.** Cross-pocket merges are blocked.
  Easy mode also blocks combining leftover "Needs care" change with
  cleaner coins; Expert mode requires an explicit privacy
  acknowledgement for combinations that can weaken privacy.
- **Tor fail-closed everywhere.** No clearnet fallback for sync, Mix,
  Offer, or broadcast; Neutrino only runs through the Tor proxy, with
  clearnet initial sync forced off and a foreign process on the Neutrino
  port refused rather than adopted.
- **Auto-lock and secret hygiene.** The wallet locks after 15 minutes
  idle (deferred, within bounds, while a Mix, Offer, Send, or startup
  sync is actively running — see the bounded-deferral note above),
  displayed recovery phrases hide themselves (2 minutes after
  creation, 1 minute when revealed from Settings), and passwords and
  phrases are cleared from the screen on lock.
- **Single-flight operations.** Send, Mix, Offer, and Sync cannot run
  over each other in unsafe combinations, and locking during a broadcast
  reports the true outcome instead of pretending it failed.
- **No telemetry.** No analytics, crash reporting, or update checks. The
  only network traffic is Tor-routed Bitcoin/JoinMarket traffic and
  loopback communication between the wallet's own local components.

## Known beta notes and limitations

Please know these before you rely on the wallet:

- **Windows only.** No macOS, Linux, Android, or iOS build yet.
- **Beta means beta.** Bugs are possible, including in areas that move
  money. Small amounts, a verified phrase backup, and a completed
  Signet rehearsal are the mitigations.
- **No hardware wallet, multisig, or Lightning.** Keys live encrypted on
  your PC. Anyone with your unlocked wallet or your recovery phrase can
  spend — protect the PC, lock the wallet, and guard the phrase.
- **Recovery scope:** English 12- or 24-word phrases, native SegWit
  addresses, pockets 0–4. A phrase protected by an extra BIP-39
  passphrase opens a *different, empty* wallet in this app because there
  is no passphrase entry field yet — do not fund such a recovery
  expecting your passphrase wallet's coins, and do not add a passphrase
  to a Velum phrase elsewhere without understanding this.
- **No custom network-fee-rate control.** The network fee is set when a
  transaction is built; previews disclose the fee information available
  before broadcast, estimated change, and dust handling. During busy
  network periods, confirmation can take a while.
- **Coin control is Expert and partial:** per-coin selection, whole-coin
  sends, privacy check, and spend-together check are available; coin
  labels and an in-app freeze button are not (frozen coins can be
  unfrozen). Cross-pocket merges stay blocked in every mode.
- **Mix feedback is simple:** idle / running / complete / failed /
  cancelled with status checks and Stop, rather than a step-by-step
  CoinJoin progress view. A Mix also needs enough usable makers online;
  when the book is thin the wallet waits or refuses rather than lowering
  your maker count.
- **Maker mode needs you online.** While offering, the wallet and PC
  must stay running and unlocked (auto-lock is deferred while offering).
  Offer never auto-starts after unlock or restart; you start it each
  session on purpose.
- **Runtime verification is operator-pinned.** The bundled Tor,
  Neutrino, and JoinMarket runtime inputs are pinned by hash and the
  payload carries a SHA-256 manifest, but a startup self-check of the
  whole runtime tree and code/data directory separation are still
  hardening goals (see the [Roadmap](../ROADMAP.md)). Install only from
  the official release, verify the hash below, and keep your Windows
  account itself secure.
- **Clipboard history can retain copied addresses.** Copied receiving
  addresses remain on the clipboard. Copied recovery words are cleared
  after 45 seconds, or when the wallet is locked or closed, if the
  clipboard still holds them. Windows clipboard history / cloud clipboard (Win+V) and
  third-party clipboard managers may keep their own copy that Velum
  cannot erase. Turn clipboard history off, or clear it after copying
  addresses or transaction ids you consider sensitive.
- **Balances are shown in BTC and sats.** The wallet does not fetch a
  fiat price (that would be a privacy-leaking network call), so there is
  no dollar/euro figure to misread.

## Upgrading and backup advice

- **Back up before you upgrade.** Write your recovery phrase down
  offline (paper or metal, never a photo or cloud note) and confirm you
  can read it. The phrase alone restores the wallet; the password only
  protects the file on this device.
- **Upgrades keep your wallets.** The installer stops running wallet
  backends before upgrading and keeps your encrypted wallet files.
  Uninstalling asks before deleting data and defaults to **No**; silent
  uninstall keeps data unless explicitly told otherwise. If you ever
  sell or give away the PC, remember kept data includes encrypted
  wallets and Tor/JoinMarket metadata.
- **Wallet files** live under your per-user install folder's
  `data\wallets` directory (the folder keeps the legacy name
  `Privacy Wallet` under `%LOCALAPPDATA%` so earlier wallets are not
  orphaned). Copying a `.wallet` file is not a substitute for the phrase
  backup — you still need its password — but a copy plus password plus
  phrase is belt and braces.
- **After upgrading,** unlock, let Sync finish, and check balances and
  pocket contents against what you expect before sending or mixing.
  Older v1 wallet files upgrade to the v2 format automatically on
  unlock.
- **Never** enter your phrase into a website, send it to support, or
  store it in email, chat, photos, or cloud storage. Velum will never
  ask for it.

## Verify your download (GPG signature & SHA-256)

Every release hash list is signed with the Velum Wallet release
signing key. Verify the signature first, then the hash: the signature
proves the hash list is genuine and unaltered, and the hash proves
your installer matches it byte for byte.

```text
Name:        Velum Wallet Release Signing <releases@velumwallet.com>
Key ID:      652B262562C9FDCF
Fingerprint: DD38 3549 DAFA 76D6 8270 16A2 652B 2625 62C9 FDCF
Expires:     2028-12-19
```

The public key is published as `KEYS.asc` in the project repository
and at `https://velumwallet.com/KEYS.asc`. Cross-check the
fingerprint from both sources before trusting it; if any group of
four characters differs, stop — it is a different key.

With the installer, `SHA256SUMS.asc`, and `KEYS.asc` in one folder:

- **Windows** (Gpg4win + PowerShell):

  ```powershell
  gpg --import KEYS.asc
  gpg --fingerprint releases@velumwallet.com
  gpg --verify SHA256SUMS.asc
  Get-FileHash .\Velum-Wallet-Setup-<version>.exe -Algorithm SHA256
  ```

- **macOS** (GnuPG via `brew install gnupg` or GPG Suite):

  ```bash
  gpg --import KEYS.asc
  gpg --fingerprint releases@velumwallet.com
  gpg --verify SHA256SUMS.asc
  shasum -a 256 -c SHA256SUMS
  ```

- **Linux**:

  ```bash
  gpg --import KEYS.asc
  gpg --fingerprint releases@velumwallet.com
  gpg --verify SHA256SUMS.asc
  sha256sum -c SHA256SUMS
  ```

(If a release ships a detached signature, use
`gpg --verify SHA256SUMS.asc SHA256SUMS`. If the hashes are inside
the clearsigned `SHA256SUMS.asc`, compare your installer's hash with
the signed value by eye.)

Look for **"Good signature"** from
`Velum Wallet Release Signing <releases@velumwallet.com>`. A warning
that the key "is not certified with a trusted signature" is normal;
your protection is the fingerprint cross-check. Then confirm the
installer hash matches the signed list (`OK` from
`sha256sum`/`shasum`, or an identical `Get-FileHash` value). If
either check fails, do not run the installer: delete it, re-download
from the official release page, and re-verify; if it still fails,
report it through the project's published contact route.


> [!IMPORTANT]
> **Placeholder — to be completed at release time.** The hash block
> below must be filled in with the real SHA-256 of the published
> installer (and payload manifest) before this release is announced.
> Do not install a build whose hash does not match the value published
> through the project's official release channel, independent of the
> download itself.

```text
<!-- PLACEHOLDER: fill in at release -->
File:    Velum-Wallet-Setup-<version>.exe
SHA-256: <64-hex-character SHA-256 of the installer>
Payload manifest SHA-256: <64-hex-character SHA-256 of PAYLOAD-MANIFEST.sha256>
```

To check the file you downloaded on Windows:

1. Open **PowerShell** in the folder containing the installer.
2. Run:

   ```powershell
   Get-FileHash .\Velum-Wallet-Setup-<version>.exe -Algorithm SHA256
   ```

   Or, in **Command Prompt**:

   ```bat
   certutil -hashfile Velum-Wallet-Setup-<version>.exe SHA256
   ```

3. Compare the printed hash with the published value character by
   character (letter case does not matter). If it differs at all, do
   not run the installer — delete it and download again from the
   official release page. A matching hash proves the file is the one
   that was published; it does not by itself prove the publisher is
   trustworthy, which is why the hash must come from the official
   channel rather than from wherever the file was found.
4. When Windows shows a publisher prompt for the installer, check that
   the publisher is the one named in the official release announcement.
   An unexpected "unknown publisher" warning is a reason to stop and
   re-verify, not to click through.

## Getting help and reporting problems

- Start with the [User Manual](USER_MANUAL.md), especially
  Troubleshooting & FAQ.
- Report bugs with: network (Signet/mainnet), mode (Easy/Expert), what
  you pressed, what you expected, what happened, and any error text.
  Practice-network screenshots are perfect. **Never** include a recovery
  phrase, password, private key, or personal information.
- Security-sensitive reports should be made privately through the
  project's published security contact route rather than in public, and
  still never need your phrase.

Thank you for testing carefully and for helping build a private Bitcoin
wallet that beginners can actually use.

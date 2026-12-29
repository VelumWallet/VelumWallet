# Velum Wallet User Manual

**A pictured A–Z guide to private Bitcoin with Velum Wallet — for complete beginners first, with Expert depth where it matters.**

Velum Wallet is a free, open-source Bitcoin wallet for Windows with built-in JoinMarket CoinJoin privacy. This manual takes you from "what is any of this?" to confidently receiving, mixing, and sending bitcoin while keeping your financial privacy intact. No prior Bitcoin experience is assumed. Where Expert mode adds controls, they are explained in clearly marked Expert sections you can skip until you want them.

> [!WARNING]
> **Mainnet Beta — start small.** Velum can hold real bitcoin, and Mix
> and Offer work on Bitcoin mainnet in this beta. Practice first with a
> free Signet wallet (Chapter 5), back up your recovery phrase offline
> (Chapter 6), and begin on mainnet with an amount you can afford to
> lose. Screenshots in this manual use practice-network example data —
> never real coins, real phrases, or real addresses.

> [!CAUTION]
> **The one rule that overrides everything else in this manual:** nobody
> legitimate will ever ask for your recovery phrase. Not support, not a
> website, not a "verification" step, not this project. Anyone who has
> those words can spend your wallet. If anyone asks, it is theft —
> stop, close the conversation, and keep your words to yourself.

[Seed Recovery & Moving to Another Wallet](#seed-recovery--moving-to-another-wallet) · [Troubleshooting & Common Errors](#troubleshooting--common-errors)

## Contents

1. [What Velum Wallet is](#1-what-velum-wallet-is)
2. [Key ideas in plain English](#2-key-ideas-in-plain-english)
3. [Install and verify your download](#3-install-and-verify-your-download)
4. [First launch](#4-first-launch)
5. [Create your wallet, step by step](#5-create-your-wallet-step-by-step)
6. [Back up your recovery phrase](#6-back-up-your-recovery-phrase)
7. [Restore or recover a wallet](#7-restore-or-recover-a-wallet)
   - [Seed Recovery & Moving to Another Wallet](#seed-recovery--moving-to-another-wallet)
8. [The wallet chooser and multiple wallets](#8-the-wallet-chooser-and-multiple-wallets)
9. [Unlock, lock, and auto-lock](#9-unlock-lock-and-auto-lock)
10. [Tour of the dashboard](#10-tour-of-the-dashboard)
11. [Privacy Pockets 0–4](#11-privacy-pockets-04)
12. [Receive bitcoin safely](#12-receive-bitcoin-safely)
13. [Send bitcoin (Easy mode)](#13-send-bitcoin-easy-mode)
14. [Expert send and Coin Control](#14-expert-send-and-coin-control)
15. [Mix: CoinJoin with JoinMarket](#15-mix-coinjoin-with-joinmarket)
16. [Offer: Maker mode (Expert)](#16-offer-maker-mode-expert)
17. [The order book (Expert)](#17-the-order-book-expert)
18. [Activity history](#18-activity-history)
19. [Safety and privacy features explained](#19-safety-and-privacy-features-explained)
20. [Settings A–Z: complete reference](#20-settings-az-complete-reference)
21. [Best-practice checklists](#21-best-practice-checklists)
22. [Troubleshooting and FAQ](#22-troubleshooting-and-faq)
    - [Troubleshooting & Common Errors](#troubleshooting--common-errors)
23. [Glossary A–Z](#23-glossary-az)
24. [Building Velum Wallet From Source](#24-building-velum-wallet-from-source)

---

## 1. What Velum Wallet is

Velum Wallet is a Bitcoin wallet that runs on your own Windows PC. It holds your keys, shows your balance, and lets you receive, send, and — its special purpose — **mix** bitcoin for privacy using the JoinMarket CoinJoin protocol.

Three commitments shape everything in the app:

- **Free and open source, zero project fees.** Velum is a community project. The wallet takes no cut of your transactions; the project/operator fee shown in the app is always 0 sats. (Bitcoin network fees and JoinMarket maker fees still exist — Chapter 15 explains them honestly.)
- **Your keys, your device.** There is no account, no sign-up, and no company server holding your coins. Your recovery phrase is generated on your PC, encrypted with your password, and never uploaded.
- **Privacy by default, beginner-safe.** Connections go through Tor and fail closed rather than leaking. Coins live in five separated Privacy Pockets. Easy mode blocks the mistakes that most often undo CoinJoin privacy, while Expert mode opens the full control panel.

What Velum is **not**, in this beta:

- Not a bank or exchange. You cannot buy bitcoin inside Velum, and nobody can freeze, reverse, or recover your coins for you.
- Not a phone app. Windows only for now.
- Not a hardware wallet, multisig wallet, or Lightning wallet. Keys live, encrypted, on your PC (see Chapter 19 for what protects them).
- Not magic invisibility. CoinJoin greatly improves privacy when used with the habits in this manual; it does not erase amounts, timing, or what you tell the person you pay.

### Easy mode and Expert mode

Velum has two faces over the **same wallet and keys**:

| | Easy mode (default) | Expert mode |
| --- | --- | --- |
| Who it is for | Beginners and everyday use | Experienced privacy users |
| Pocket naming | "Privacy Pocket 0–4" | "Mixdepth 0–4" (MD0–MD4) |
| Action row | Mix, Receive, Send | Mix, Receive, Send, **Offer** |
| Unsafe coin merges | Blocked outright | Cross-pocket still blocked; other risky combinations need an explicit acknowledgement |
| Coins screen | Guided, plain-English care labels | Full coin detail, Privacy check, Spend-together check |
| Order book | Hidden | Live maker offers table |
| Maker settings | Safe defaults only | Custom fee / minimum-size fields |
| Mix maker count | Set in Settings | Set in Settings, adjustable per Mix |

Switch any time in **Settings → Mode**. Nothing about your coins changes; only how much control and detail you see. This manual assumes Easy mode unless a section says Expert.

---

## 2. Key ideas in plain English

You only need seven ideas to use Velum well. Each is explained here in a paragraph; the glossary (Chapter 23) collects every term.

### Bitcoin and sats

Bitcoin (BTC) is digital money that moves on a public ledger called the **blockchain** — a shared record of every transaction, copied on thousands of computers. The smallest unit is a **satoshi**, or **sat**: 100,000,000 sats = 1 BTC. Velum shows balances in BTC and amounts in sats or BTC, because privacy work is often done in round sat amounts. Transactions are **irreversible**: once confirmed, a payment cannot be pulled back by you, by Velum, or by anyone. That finality is why previews and address checks matter.

### Wallet, keys, and addresses

A "wallet" does not contain coins the way a leather wallet contains cash. Coins live on the blockchain. Your wallet holds **private keys** — secret numbers that prove coins are yours and authorize spending them. From a key the wallet derives **addresses** (on mainnet they start `bc1q…`; on practice networks `tb1q…`) that you share to receive payments. An address is like a mailbox slot: anyone can put coins in, only your key can take them out. Sharing an address is safe; sharing a key or recovery phrase is total loss of control.

### Recovery phrase (seed phrase)

When you create a wallet, Velum shows you 12 or 24 ordinary English words — your **recovery phrase**. Those words encode the master secret from which every key and address in the wallet is derived. With the phrase, the wallet can be rebuilt on any device. Without it, a lost or broken PC means lost coins. The phrase *is* the wallet, in word form: guard it like cash, back it up offline (Chapter 6), and never type it into a website or send it to anyone.

Your **password** is different: it encrypts the wallet file on this PC so someone who copies the file cannot open it without guessing the password. Password protects the file; phrase protects the coins themselves. Chapter 19 compares them in detail.

### Confirmations

When a transaction is included in a block, it has **1 confirmation**. Each new block adds one. More confirmations = harder to reverse = safer to treat as final. Small payments are often accepted at 1 confirmation; larger ones wait for more (6 is a traditional comfort level). Velum needs coins to have **5 confirmations before they can be mixed**, and unconfirmed coins cannot be spent. Blocks arrive roughly every 10 minutes on mainnet, so patience is part of the design.

### Tor

**Tor** is a network that routes your internet traffic through several relays so observers cannot easily see where a connection came from. Velum routes its Bitcoin and JoinMarket traffic through Tor by default and **fails closed**: if Tor is not working, the wallet stops instead of connecting directly and exposing your IP address. You do not need to install or configure Tor separately; Velum bundles and manages it.

### Neutrino (light client)

Running a full Bitcoin node means downloading hundreds of gigabytes. Velum instead uses **Neutrino**, a light-client protocol based on compact block filters: your PC downloads small summaries of each block and checks locally whether any of your addresses were paid, without telling a server which addresses are yours. You get private sync without the full chain. The trade-off versus your own node is explained honestly in Chapter 19.

### CoinJoin and JoinMarket

Because the blockchain is public, a plain payment can be followed from address to address. **CoinJoin** reduces that linkability to protect ordinary financial privacy: several people combine their coins into one shared transaction with several equal-sized outputs. An outside observer sees coins go in and coins come out, but cannot tell which output belongs to which person. **JoinMarket** is the marketplace that organizes this: people who want to mix (**takers**) pay a small fee to people who offer their coins for mixing (**makers**). In Velum, **Mix** makes you a taker; **Offer** (Expert) makes you a maker. Chapter 15 walks through a Mix in detail.

### Privacy Pockets

JoinMarket wallets divide coins into **mixdepths**; Velum calls them **Privacy Pockets 0–4** in Easy mode. Think of five separate purses. New coins usually arrive in Pocket 0. When you Mix, coins move to the next pocket, cleaner than before. You spend from one pocket at a time, and coins from different pockets are never merged — merging would publicly link them and undo the mixing. Chapter 11 is devoted to pockets, because they are the heart of using Velum well.

### Practice networks: Signet, Testnet, Regtest

Bitcoin has parallel practice networks with worthless test coins: **Signet** and **Testnet** are public practice networks (Signet is the recommended rehearsal space), and **Regtest** is a local testing network for developers. Practice coins cannot be turned into real bitcoin, and addresses differ (`tb1q…` instead of `bc1q…`) so networks are hard to confuse. Velum makes you choose a network deliberately for every wallet — there is no default — and asks for explicit confirmation before creating or recovering a mainnet wallet.

---

## 3. Install and verify your download

### What you need

- A Windows PC you control, with a user account only you use if possible. Velum installs per-user (no administrator rights needed) and bundles Tor, Neutrino, JoinMarket, and its display runtime — no separate downloads during installation, and no clearnet connection at install time.
- **Installer size: about 330 MB.** The installer is larger than you might expect because it bundles Microsoft's offline WebView2 runtime installer (about 270 MB), plus Tor, Neutrino, and JoinMarket. That is what lets installation work completely offline without ever contacting Microsoft to download anything. Windows 11 and most up-to-date Windows 10 PCs already have WebView2 installed, so the bundled copy is only used if it is missing.
- A few minutes of patience on first sync, and a pen and paper (or a metal backup plate) ready for your recovery phrase.

> [!TIP]
> Install Velum only on a computer you trust. Malware on the PC can see
> your screen and keystrokes, and no wallet can protect coins on a
> compromised machine. Keep Windows and your browser updated, and use a
> screen lock.

### Step 1: Download only from the official release

Get the installer from the project's official release page, linked from the project repository. Never install a "Velum Wallet" from an ad, a search-result lookalike, a chat message, or a file-sharing site. A fake wallet installer is the classic way beginners lose coins before they start.

### Step 2: Verify the SHA-256 hash

Every release publishes a **SHA-256 hash** — a fingerprint of the installer file — in its release notes (see [Beta Release Notes](RELEASE_NOTES_BETA.md)). Before running the installer, check that your downloaded file matches:

1. Open the folder containing the installer.
2. Open **PowerShell** there (right-click the folder background, or open PowerShell and `cd` to the folder).
3. Run, using the exact installer filename you downloaded:

   ```powershell
   Get-FileHash .\Velum-Wallet-Setup-<version>.exe -Algorithm SHA256
   ```

   In **Command Prompt**, the equivalent is:

   ```bat
   certutil -hashfile Velum-Wallet-Setup-<version>.exe SHA256
   ```

4. Compare the printed hash with the published one character by character (upper/lowercase does not matter). **If it differs at all, do not run the file.** Delete it and download again from the official release page.

A matching hash proves the file is byte-for-byte the published one. It does not prove the publisher is honest — which is why the hash must come from the official release notes, not from the same place an unofficial copy was found.


### Verifying Your Installer (GPG Signature & SHA-256)

The hash check above answers "is this the file that was published?"
The **GPG signature** check answers the stronger question: "was that
published hash really signed by the Velum Wallet release key, and has
it been altered since?" Together they are the two-minute habit that
protects you from a fake or tampered installer. You only do this
once per download, before running the installer.

Every release publishes a signed hash list, `SHA256SUMS.asc`,
alongside the installer. The signature is made with this key:

```text
Name:        Velum Wallet Release Signing <releases@velumwallet.com>
Key ID:      652B262562C9FDCF
Fingerprint: DD38 3549 DAFA 76D6 8270 16A2 652B 2625 62C9 FDCF
Expires:     2028-12-19
```

The public key is in `KEYS.asc` in the project repository, and also
at `https://velumwallet.com/KEYS.asc`. **Compare the fingerprint from
both places** and check every group of four characters matches the
one printed here. If any group differs, it is a different key — stop
and do not use it.

**On Windows:**

1. Install **Gpg4win** if you do not have it; it provides the `gpg`
   command. Save the installer, `SHA256SUMS.asc`, and `KEYS.asc` in
   one folder.
2. Open **PowerShell** in that folder and run:

   ```powershell
   gpg --import KEYS.asc
   gpg --fingerprint releases@velumwallet.com
   ```

   Confirm the printed fingerprint is exactly
   `DD38 3549 DAFA 76D6 8270 16A2 652B 2625 62C9 FDCF`.
3. Verify the signed hash list:

   ```powershell
   gpg --verify SHA256SUMS.asc
   ```

   (If the release ships a detached signature instead, use
   `gpg --verify SHA256SUMS.asc SHA256SUMS`.)
4. Look for the words **"Good signature"** naming
   `Velum Wallet Release Signing <releases@velumwallet.com>`. That
   means the hash list is genuine and unchanged. A warning that the
   key "is not certified with a trusted signature" is normal — it
   only means you have not marked the key as trusted in GPG; your
   protection is the fingerprint comparison you just did.
5. Now hash the installer and compare with the signed list:

   ```powershell
   Get-FileHash .\Velum-Wallet-Setup-<version>.exe -Algorithm SHA256
   ```

   The values must match character by character (letter case does
   not matter). Only then run the installer.

**On macOS** (with GnuPG installed, for example via
`brew install gnupg` or GPG Suite), in Terminal:

```bash
gpg --import KEYS.asc
gpg --fingerprint releases@velumwallet.com
gpg --verify SHA256SUMS.asc
shasum -a 256 -c SHA256SUMS
```

**On Linux**, in a terminal:

```bash
gpg --import KEYS.asc
gpg --fingerprint releases@velumwallet.com
gpg --verify SHA256SUMS.asc
sha256sum -c SHA256SUMS
```

On both, check the fingerprint first, look for "Good signature", and
confirm the hash tool reports `OK` for the installer. If the hashes
are inside the clearsigned `SHA256SUMS.asc` itself, open it, hash the
installer (`shasum -a 256 <file>` or `sha256sum <file>`), and compare
by eye.

> [!CAUTION]
> **If any check fails, do not run the installer.** A bad signature,
> a fingerprint that does not match, or a hash that differs at all
> means the file is not proven genuine. Delete it, download again
> from the official release page only, and re-verify. If a fresh
> download still fails, or the fingerprint in the repository and on
> the website disagree, stop and report it through the project's
> published contact route. Verification never requires your recovery
> phrase or password — anyone asking for them is stealing.

### Step 3: Run the installer

1. Double-click the verified installer.
2. If Windows shows a publisher prompt, confirm the publisher matches the name in the official release announcement. An unexpected "unknown publisher" warning is a reason to stop and re-verify, not a hurdle to click through.
3. Accept the default per-user install location unless you have a reason not to. (The install folder deliberately keeps the legacy name `Privacy Wallet` under `%LOCALAPPDATA%`, so wallets from earlier builds are found automatically. Your encrypted wallet files live in its `data\wallets` folder.)
4. Finish the installer and launch **Velum Wallet** from the Start menu or desktop shortcut.

### Upgrading and uninstalling

- **Upgrading** keeps your wallets. The installer stops running Velum backends first, then replaces the program. Back up your phrase before upgrading anyway (Chapter 6), and after upgrading let Sync finish and check your balances before sending or mixing.
- **Uninstalling** asks whether to also delete your Velum data and defaults to **No**. Keeping data means encrypted wallets and Tor/JoinMarket metadata remain on the PC — right for reinstalling, wrong for a PC you are about to sell. If you are retiring the machine, choose deletion (or wipe the disk) and rely on your phrase backup elsewhere.

---

## 4. First launch

The first time Velum opens, there are no wallets yet, so you see the setup screen: the Velum name, a short promise ("A private Bitcoin wallet. Connections go through Tor by default."), three reassurances — keys stay on this device, Tor by default, CoinJoin mixing — and two tabs: **Create a new wallet** and **Recover from a phrase**.

![Setup screen: create a new wallet or recover from a phrase](manual/images/01-setup-create.png)

*Figure 1 — First launch. Create a new wallet (shown) or recover an existing phrase. Note the deliberate network choice: there is no default.*

Nothing has left your device at this point, and nothing will: creating a wallet is a purely local act. Network services (Tor, Neutrino, JoinMarket) start after you create or unlock a wallet, because they need to know which network your wallet is on.

If you already have wallets on this device, first launch instead shows the **wallet chooser** (Chapter 8). If you picked a wallet earlier and locked it, you see the **unlock screen** (Chapter 9).

> [!NOTE]
> Velum never asks you to create an account, enter an email address, or
> agree to marketing. If a "Velum" window ever asks for those, you are
> not looking at Velum.

---

## 5. Create your wallet, step by step

**Recommended first wallet: Signet practice.** You will repeat these exact steps later for mainnet, so learn them where mistakes are free.

On the setup screen, stay on the **Create a new wallet** tab and fill in four things:

### 5.1 Wallet name

- Type a short name, or leave it blank to use `default`.
- Rules: 1–32 characters; letters, numbers, hyphen, and underscore; must start with a letter or number. (A few names are refused because Windows or JoinMarket reserves them — if yours is refused, pick another.)
- The name is only a label on this device; it is not published anywhere and has nothing to do with your addresses. Something like `practice` for Signet and `main` for mainnet keeps things clear. Avoid putting personal information in the name — it is visible on the chooser screen to anyone who opens the app.

### 5.2 Network — choose deliberately

There is **no default network**. You must pick one:

| Choice | What it is | Coins |
| --- | --- | --- |
| **Signet — practice network** | Public rehearsal network; recommended first wallet | Worthless test coins |
| **Testnet — practice network** | Older public practice network | Worthless test coins |
| **Regtest — local testing** | Private local network for developers | Worthless, self-made |
| **Bitcoin mainnet — real funds** | The real Bitcoin network | Real bitcoin |

Choosing mainnet reveals a confirmation checkbox: *"I understand this uses real bitcoin on Bitcoin mainnet."* You must tick it to proceed. That friction is intentional — real-money wallets should never be created by accident or by default.

> [!IMPORTANT]
> A wallet belongs to one network forever. A Signet wallet can never
> hold mainnet coins and vice versa. That is a feature: practice and
> real money stay in separate wallets with separate phrases. Create a
> fresh wallet (and fresh phrase) for mainnet rather than trying to
> "convert" a practice one.

### 5.3 Password

- **At least 12 characters.** A short phrase you can remember works well — several unrelated words beat a clever short password.
- Common and trivial passwords are refused (for example well-known passwords, or one repeated character). Do not reuse a password from another account: anyone who copies your wallet file can try to guess its password offline, at their leisure, so uniqueness and length are your protection.
- The password encrypts the wallet file on this device. You will enter it to unlock, and again to confirm Sync, Send, Mix, and Offer actions. It is not stored by the app.

Write the password down somewhere safe if there is any chance of forgetting it — but **not** on the same paper as the recovery phrase. If you forget the password, the phrase can still recover the wallet (Chapter 7); if you lose both, the coins are gone.

### 5.4 Recovery phrase length: 12 or 24 words

- **12 words** (the default) is plenty of security for most people and easier to write and check accurately.
- **24 words** doubles the writing and checking effort for a larger safety margin that matters mostly against theoretical attacks. Choose it if you prefer belt-and-braces and will back it up carefully.

Either is a standard English BIP-39 phrase. What matters far more than 12 vs 24 is that the backup is accurate, offline, and private (Chapter 6).

### 5.5 Create, then write the phrase down

Press **Create wallet**. Velum generates the wallet locally and shows your recovery phrase **once**, with the heading *"Write this recovery phrase down now."* It hides itself automatically after **2 minutes** (sooner if you lock), and an **I've written it down** button dismisses it when you are finished.

1. Make sure nobody can see your screen. Close curtains, move away from cameras and other people.
2. Write every word **in order**, numbered, checking spelling as you go. The words come from a fixed English word list; similar-looking words exist, so copy letter by letter.
3. Read your paper back against the screen, word by word, before pressing **I've written it down**.
4. Never photograph, screenshot, print to a shared printer, email, or type the phrase into any other app or website. Paper (or metal) only.

After creation, Velum starts Tor, Neutrino, and JoinMarket for your wallet's network ("Preparing wallet — Starting Tor, Neutrino, and JoinMarket") and opens the dashboard when services are ready and the first sync completes. First sync can take a while; later launches are faster. If startup fails, a retry form asks for your wallet password to try again — see Troubleshooting (Chapter 22) before assuming the worst.

> [!TIP]
> Verify your backup while the stakes are zero: after creating a
> practice wallet, lock it, then use **Recover from a phrase** under a
> different wallet name and confirm the recovered wallet shows the same
> balance and addresses. Doing this once on Signet teaches the recovery
> flow and proves your handwriting is readable. Chapter 7 has the steps.

---

## 6. Back up your recovery phrase

Your recovery phrase is the master key to the wallet. The encrypted file on your PC, the password, and the app itself are all replaceable; the phrase is not. Treat backup as part of creating the wallet, not an optional extra.

### Do

- **Write it on paper** with a pen, numbered, in order, legibly. Or stamp/engrave it on a metal backup plate if you want fire and water resistance for a mainnet wallet holding meaningful value.
- **Make two copies** and store them in two different safe places (for example a home safe and a sealed envelope with a trusted person or in a safe-deposit box), so one fire or flood cannot take both.
- **Check the copy** against the screen before dismissing the phrase, and re-check it after any restore drill. You can view the phrase again later in **Settings → Recovery phrase** by entering your wallet password; it shows for 1 minute or until you press **Hide**. Use that only in private, and only when needed.
- **Plan for inheritance and incapacity** if the wallet holds real value: a sealed backup with instructions a trusted person can follow ("install Velum, choose Recover, enter these words, choose Bitcoin mainnet") is kinder than a mystery envelope.
- **Rehearse recovery on Signet** (Chapter 5 tip) so the first time you recover is not during a real emergency.

### Never

- **Never store it digitally:** no photos, screenshots, notes apps, email, chat messages, cloud drives, or password managers synced to the cloud. Anything digital can be copied silently by malware or a breached account, and you would never know.
- **Never share it:** not with support, not with a "helper" in a chat, not with a website claiming to verify or upgrade your wallet. There are no exceptions.
- **Never type it anywhere except Velum's own Recover form** (or another wallet you deliberately chose and verified, during a real recovery).
- **Never keep the only copy with the PC** it protects, in the same bag or drawer, where one theft takes both.
- **Never add extra words or a passphrase casually.** Velum's recover form has no BIP-39 passphrase field; a phrase-plus-passphrase wallet created elsewhere opens as a different, empty wallet here (Chapter 7). Keep it simple: the words exactly as shown.

> [!WARNING]
> If you ever suspect your phrase was seen, photographed, or typed into
> the wrong place, treat the wallet as compromised: create a brand-new
> wallet (new phrase), and move the coins to it promptly — ideally
> through a Mix so the move does not link old and new. Do not wait to
> see whether anything happens.

### Password backup

Keep the wallet password recorded separately from the phrase (a password manager is fine for the password; it is not fine for the phrase). Forgotten password + intact phrase = recoverable. Forgotten password + lost phrase = gone. Chapter 22 has the decision tree.

---

## 7. Restore or recover a wallet

Recovering rebuilds a wallet from its recovery phrase — after a lost PC, a forgotten password, a reinstall, or as a backup drill. The coins were never "in" the old PC; they are on the blockchain, and the phrase re-derives the keys that control them.

### Before you start

- Have the phrase in front of you, in order, in a private place.
- Know which **network** the phrase belongs to (Signet practice vs Bitcoin mainnet). Recovering a mainnet phrase as Signet (or the reverse) shows an empty wallet — alarming but harmless; recover again with the right network.
- Understand the **restore scope**: Velum restores English 12- or 24-word phrases, native SegWit addresses (`bc1q…` / `tb1q…`), and Privacy Pockets 0–4. Phrases in other languages or lengths, other address types, funds beyond Pocket 4, and BIP-39-passphrase wallets (no passphrase field in this version) are not scanned. A Velum-created phrase always fits this scope.

### Steps

1. From the setup screen choose the **Recover from a phrase** tab, or from the wallet chooser choose **Import / recover**. (On the unlock screen, recovery hides under **Recover or replace this wallet → Open recover form**, because it can replace the existing file.)
2. **Wallet name:** pick a name for the restored wallet on this device (same rules as creation). If a wallet with that name already exists, a **Replace** confirmation appears: *"Replace the wallet file with this name on this device. This cannot be undone from the app."* Tick it only if you truly mean to overwrite that file. When in doubt, recover under a new name and compare balances first.
3. **Network:** choose the network the phrase was created on. Mainnet again requires the real-funds confirmation checkbox.
4. **When did you first use this wallet?** (wallet birthday) Choose **Last 7 days**, **Last 30 days**, **Last 6 months** (the default), a **custom date or block height**, or **Full history (slowest)**. Pick a time *before* you first received bitcoin in this wallet: choosing too late can hide older coins, while choosing earlier only makes the first scan longer. Full history scans back to the start of the network and can take many hours on Signet, or days on Mainnet, over Tor. If you later find older coins are missing, **Settings → Rescan older history** scans further back — it only ever widens the window, never narrows it.
5. **New password for this device:** set a fresh password (12+ characters, same rules as creation). It does not need to match the old device's password — the phrase is what matters.
6. **Recovery phrase:** type the 12 or 24 words in order, separated by spaces. Take your time; the form clears the phrase from the screen after recovery whether it succeeds or fails, so it does not linger.
7. Press **Recover wallet**. While the history scan runs, the sync card shows live progress — percent, current block, and estimated time left when known — so a long scan never looks stuck. Velum rebuilds the wallet, starts its services, and syncs: it scans the receive and change addresses of all five pockets to find your coins and history. A restored wallet with history can take longer to sync than a new one. Let it finish before concluding a balance is missing (see Chapter 22 if it stays at zero).

### After recovering

- Check the total balance, pocket contents, and recent activity against what you expect.
- If this was a drill, you now have two copies of the same wallet on one device. That is fine, but remember both are controlled by the same phrase; deleting one file does not "close" the wallet.
- If you recovered because the old device or phrase may be compromised, do not keep using the recovered wallet: create a fresh wallet and move the coins (Chapter 6 warning).

> [!CAUTION]
> Recovery is the moment scammers dream about. Only ever type your
> phrase into the Velum app you installed and verified yourself. A
> website, chat, or "support agent" asking for the words to "restore",
> "sync", or "validate" your wallet is stealing it.

---

## Seed Recovery & Moving to Another Wallet

There are two different things you can do: **move your bitcoin to a new wallet that has its own seed phrase**, or **import your existing Velum seed phrase into another wallet**. Importing the same seed opens the same wallet in a different app; it does not move any coins.

### Easiest way: send each pocket to a new address

If you simply want to move your Bitcoin to a different wallet with its own seed, the easiest and cleanest method is to **send each pocket separately to a freshly generated receive address** in the new wallet. You do not need to share your Velum seed phrase with the other wallet.

1. Create the new wallet, back up its own seed phrase offline, and make sure both wallets are on the same network (Mainnet, or Signet/Testnet).
2. In the new wallet, open **Receive** and copy a freshly generated receive address.
3. In Velum, open **Send**, paste that address, and choose one pocket to send from.
4. Choose **Max** to send that pocket's spendable coins minus the network fee, or enter a fixed amount.
5. Press **Preview send**. Check the full destination address, the source pocket, the amount, and the fee. Then enter your password and press **Confirm Send**.
6. Check that the coins arrive in the new wallet. Repeat for each remaining pocket, **generating a different new receive address every time**.
7. Open **Coins** in Velum to check for anything left behind, such as frozen coins, unconfirmed coins, or leftover change. Keep your original Velum backup until every coin has been moved.

**Never combine multiple pockets into one transaction, and never send several pockets to the same address.** Combining pockets or reusing an address publicly links those coins together. Keeping each pocket separate preserves the privacy you built by mixing. In the new wallet, continue to keep these coins separate when you spend them.

- If a pocket contains both mixed coins and **"Needs care"** leftover change, Velum's **Max** leaves the leftover change behind. Move that leftover coin on its own from the **Coins** screen to yet another fresh address.
- Each transfer pays a Bitcoin network fee. A direct **Send** is recorded on the public blockchain and does not itself add CoinJoin privacy. If you want to mix first, use **Mix**, wait for the mixed coins to confirm, and then move each pocket separately.
- You can leave time between transfers. There is no need to move every pocket at once.

### Importing your Velum 12-word seed into another wallet

Velum uses the standard **BIP-39** seed phrase format and **BIP-84 Native SegWit** addresses. On Mainnet these addresses start with `bc1q`; on Signet and Testnet they start with `tb1q`. Your five privacy pockets are **five separate accounts** derived from the same seed:

| Velum pocket | Mainnet account | Signet / Testnet account |
| --- | --- | --- |
| Pocket 0 | `m/84'/0'/0'` | `m/84'/1'/0'` |
| Pocket 1 | `m/84'/0'/1'` | `m/84'/1'/1'` |
| Pocket 2 | `m/84'/0'/2'` | `m/84'/1'/2'` |
| Pocket 3 | `m/84'/0'/3'` | `m/84'/1'/3'` |
| Pocket 4 | `m/84'/0'/4'` | `m/84'/1'/4'` |

The same accounts apply if you created a 24-word Velum wallet. Velum does not use an optional BIP-39 passphrase. Within each account, receive addresses use chain `/0/` and change addresses use chain `/1/`, for example `m/84'/0'/1'/0/0` for the first receive address of Pocket 1 on Mainnet. Scan both chains.

**Single-account wallets:** Many mobile and basic wallets only scan account `0'` by default, so they will **only show Pocket 0**. Your other pockets are **not lost**; they are simply on accounts `1'` through `4'`. Do not delete your backup. Restore the seed in Velum or in a multi-account wallet to see all of them.

**Multi-account wallets:** **Sparrow Wallet**, **Electrum**, or any **JoinMarket** wallet can recover all five pockets by importing accounts `m/84'/0'/0'` through `m/84'/0'/4'` (use the Signet/Testnet paths above for those networks).

1. Download the other wallet from its official source and verify it. Open it on a computer you trust.
2. Choose to restore from an existing **BIP-39** seed and select **Native SegWit (BIP-84, P2WPKH)**. In Electrum, enable the BIP-39 seed option during import, because Electrum uses its own seed format by default.
3. Enter your seed phrase in order and set the derivation path for the first account, `m/84'/0'/0'`.
4. Add each remaining account as a separate wallet or account, using the same seed and the next path, up to `m/84'/0'/4'`. JoinMarket wallets use these accounts as mixdepths 0–4. Name each one after its pocket so you keep them apart.
5. Wait for the scan to finish and compare the balance of each account with Velum. If a coin is still missing, check the network, make sure change addresses are included, and increase the **gap limit** slightly (for example, from 20 to 40 or 50) before rescanning. The gap limit is how many unused addresses in a row a wallet checks before it stops looking. Velum's default gap limit is 20.

### Fidelity Bonds (Expert Mode)

If you created a **Fidelity Bond**, those timelocked coins (UTXOs) use a **JoinMarket-specific P2WSH timelock script**. Standard BIP-84 wallets such as Sparrow or Electrum cannot spend them and may not display them. The coins are not lost.

1. Keep your original Velum seed phrase, and note the bond's locktime if you have it.
2. Restore that seed in **Velum** or a compatible **JoinMarket** wallet on the correct network, and let it sync.
3. Wait until the bond's locktime expires. Bitcoin's timelock rules can add roughly an hour after the stated unlock time.
4. Use Velum or JoinMarket to spend the unlocked bond to a fresh address, keeping it separate from your other pockets.

### Restore your wallet in Velum

To keep using Velum on a new computer or after reinstalling, choose **Recover from a phrase** (or **Import / recover** in the wallet chooser), select the correct network, choose a wallet birthday earlier than your first received payment, and enter your seed phrase. Velum scans all five pockets automatically.

### Keep your seed phrase safe

> **Always back up your 12-word seed phrase offline and never enter it on any website.** Write the words on paper or metal and store them privately. Only enter them directly into a verified wallet app that you installed yourself. No legitimate website or support person will ever ask for your seed phrase. Anyone who has these words can spend your bitcoin.

---

## 8. The wallet chooser and multiple wallets

Once at least one wallet exists on the device, Velum opens on the **wallet chooser**: *"Choose a wallet — Pick a wallet on this device, or create / import another. Nothing leaves this device."* Each wallet is listed with its name and network (for example `practice · Signet`, `main · Bitcoin mainnet`), so practice and real wallets are visually distinct before you unlock anything.

From the chooser you can:

- **Click a wallet** to go to its unlock screen.
- **Create new wallet** to add another (Chapter 5).
- **Import / recover** to restore from a phrase (Chapter 7).

![Unlock screen for a chosen wallet](manual/images/02-unlock.png)

*Figure 2 — Unlocking the chosen wallet. The headline names the wallet and its network; "← All wallets" returns to the chooser.*

Good reasons to keep multiple wallets:

- **Practice vs real:** a Signet wallet for rehearsal and experiments, a mainnet wallet for actual coins. Separate phrases, separate risk.
- **Separation of purposes:** for example a spending wallet and a longer-term savings wallet, so a compromise or mistake in one does not endanger the other. (Each needs its own phrase backup.)
- **Testing recovery:** a recovered copy under a second name during a backup drill.

Rules to remember:

- Only one wallet is unlocked at a time. Lock the current wallet before opening another; the chooser is also how you switch.
- Wallet names must be unique on the device, including differing only by letter case (`Travel` after `travel` is refused, because Windows file names are case-insensitive).
- Deleting a wallet *file* does not delete the coins or the phrase. Anyone with the phrase can still recover the wallet. Conversely, keeping the file without the phrase or password protects nothing you can use.

---

## 9. Unlock, lock, and auto-lock

### Unlocking

Select your wallet, enter its password, and press **Unlock**. The headline confirms which wallet and network you are opening — glance at it every time, especially if you keep both practice and mainnet wallets. A wrong password simply fails; there is no lockout counter that destroys the wallet, but also no hint system and no reset. If the password is truly forgotten, recover from the phrase instead (Chapter 7).

After unlocking, Velum shows a brief **"Preparing wallet"** stage while Tor, Neutrino, and JoinMarket start and the first sync runs. The wallet opens for Mix and spending only when those services are ready, so balances and CoinJoin are trustworthy. If startup fails, the screen offers a password retry; Chapter 22 covers the common causes.

### Locking manually

Press the **lock icon** in the top bar whenever you step away. Locking:

- drops the unlocked wallet from memory and returns to the chooser,
- clears any displayed recovery phrase and every password field,
- releases the JoinMarket session (if that release fails, Velum says so rather than pretending — close the app or lock again to retry).

Locking does not stop a transaction already broadcast, and it does not need the password. When in doubt, lock.

### Auto-lock

If you forget, Velum locks itself after **15 minutes of inactivity**. Details that matter:

- The timer is enforced by the wallet core, not just the screen, and the duration is fixed in this version — there is no setting to change or disable it. That is deliberate: an unlocked wallet on an unattended PC is an open purse.
- Auto-lock deferral is **bounded, not indefinite**: it is deferred while a Mix, Auto-Mix, Offer, Send, or startup sync is actively running, so a CoinJoin is not killed mid-round. That is not a promise to stay unlocked forever — if an operation stalls or its outcome is unknown, lock manually and check Coins/History after unlocking instead of assuming work is still safely in progress. While a Maker offer is genuinely offering, the wallet stays unlocked — see Chapter 16 for the safety implications.
- After auto-lock you simply unlock again with the password. Nothing is lost; coins, pockets, and history are as you left them.

> [!TIP]
> Auto-lock is a safety net, not a habit. Lock manually when you leave
> the PC, and use your Windows screen lock as well. The two together
> mean a passer-by gets neither your desktop nor your wallet.

---

## 10. Tour of the dashboard

The unlocked app has a sidebar (**Wallet**, **Coins**, **Orderbook** in Expert mode, **Settings**), a top bar showing the wallet's network, an **Easy/Expert** mode chip, a lock button, and a settings shortcut. The sidebar footer reads **"Privacy Mode Active"** — a reminder that Tor routing and pocket rules are in force.

### Easy mode dashboard

![Dashboard in Easy mode](manual/images/03-dashboard-beginner.png)

*Figure 3 — Wallet screen, Easy mode: total balance with sync pill and hide-balance eye, the Mix / Receive / Send row, Privacy progress bar, Privacy Pockets, and recent activity.*

From top to bottom:

- **Total balance** in BTC, with **Available** beneath it (confirmed, spendable coins; unconfirmed or frozen coins count toward the total but not toward Available). Balances are in BTC/sats only — Velum does not fetch a fiat price, because that network call would leak information.
- **Sync pill** (**Synced / Syncing / Starting**). Click it to refresh from the chain; hover for detail. Do not trust a balance for a big decision until it says Synced.
- **Hide-balance eye.** Click to mask amounts (`•••••••• BTC`) when someone might see your screen; click again to show. Purely visual.
- **Action row: Mix, Receive, Send.** Equal, always in that order. - **Mix** — CoinJoin for privacy (Chapter 15). - **Receive** — fresh address with QR code (Chapter 12). - **Send** — payment from one pocket (Chapter 13).
- **Privacy progress.** A slim segmented bar with an approximate percentage (shown with a `~`, for example `~51%`) and a one-sentence next step. It estimates how much of your confirmed bitcoin sits in mixed pockets versus unmixed or leftover coins — see "Privacy progress" in Chapter 11 for exactly how it is calculated and what it does not promise. Read it after every sync; it tells you the next sensible step.
- **Privacy pockets list.** All five pockets with balances and care badges (Empty / Cleaner / Caution / Needs care / Unconfirmed), and an **Open details** button to the Coins screen (Chapter 11).
- **Recent activity.** Your latest receives, sends, and mixes with pocket, amount, and confirmation status (Chapter 18). The full list also lives at the bottom of Settings.

### Expert mode dashboard

![Dashboard in Expert mode](manual/images/04-dashboard-expert.png)

*Figure 4 — Wallet screen, Expert mode: the same layout plus the Offer action, mixdepth naming, and denser detail.*

Expert mode keeps the same skeleton and adds:

- A fourth action, **Offer** (Maker mode, Chapter 16).
- "Mixdepth" naming (MD0–MD4) instead of "Privacy Pocket", with technical notes on coins.
- The **Orderbook** sidebar tab (Chapter 17).
- The **Maker** sidebar tab for Maker & Fidelity Bonds (Chapter 16). In Easy mode the Maker tab is hidden; switching from Expert to Easy while it is open returns you to the Wallet screen.
- Denser controls in Send (coin selection acknowledgement), Mix (per-Mix maker count), Offer (custom fee fields), and Coins (Privacy check, Spend-together check, derivation paths).

If Expert ever feels like too much, switch back to Easy in Settings. Your coins do not care which mode you view them in.

---

## 11. Privacy Pockets 0–4

Privacy Pockets are the idea that makes Velum's privacy work. This chapter is worth reading twice.

### The idea

Imagine five separate purses labeled 0, 1, 2, 3, 4. Coins you receive from the outside world go into a pocket (usually Pocket 0). When you **Mix** coins from a pocket, the mixed coins land in the **next** pocket (0 → 1 → 2 → 3 → 4 → back to 0). Each Mix reduces the linkability of your transactions, and the pocket number is a rough diary of how many times coins have been through that process.

The golden rule: **pockets never merge.** Spending coins from Pocket 1 and Pocket 3 in one transaction would publicly announce "these coins belong to the same person," linking their histories and undoing the separation mixing created. Velum enforces this in code: cross-pocket merges are blocked in both Easy and Expert mode, with no override.

```text
   Receive                Mix                 Mix                 Mix
  ─────────►  ┌────────┐ ─────► ┌────────┐ ─────► ┌────────┐ ─────► ┌────────┐
              │Pocket 0│        │Pocket 1│        │Pocket 2│        │Pocket 3│
              │unmixed │        │ mixed  │        │ mixed  │        │ mixed  │
              └────────┘        └────────┘        └────────┘        └────────┘
                   │                 │                 │                 │
                   └──── Spend from ONE pocket at a time ──────────────┘
                         Change returns to the SAME pocket.
                         Leftover Mix change stays in the SOURCE pocket,
                         marked "Needs care" — never merge it with
                         cleaner coins.
              Pocket 4 mixes back into Pocket 0.
```

### Care labels: Cleaner, Caution, Needs care

Not all coins in a pocket are equal. Velum labels them so you do not have to guess:

| Label | Meaning | What to do |
| --- | --- | --- |
| **Cleaner** | Post-mix or otherwise well-separated coin | Spend or mix normally, within its pocket |
| **Caution** | Something deserves a look (for example an address-reuse flag) | Read the note; prefer mixing before spending |
| **Needs care** | Leftover change from a Mix or send — the part that did not go through the CoinJoin, so it remains linkable to before | Mix it again on its own, or spend it alone. **Never combine it with cleaner coins** — Easy mode blocks this; Expert mode demands an explicit acknowledgement |
| **Unconfirmed** | Not yet in a block (or too few confirmations) | Wait. Unconfirmed coins cannot be spent; Mix needs 5 confirmations |
| **Empty** | No coins in this pocket | Nothing to do |

Why leftovers need care: when you mix part of a pocket's balance, the CoinJoin output goes to the next pocket, but the change comes back to the source pocket. That change is mathematically tied to your pre-mix coins. Spending it together with cleaner coins would hand an observer the link the Mix just removed. Keeping leftovers separate — mixing them next, or spending them alone on something unimportant — preserves the gain.

### The pocket rules (the whole game)

1. **Receive into Pocket 0** by default (or a pocket you chose on purpose — Chapter 12). Fresh address every time.
2. **Mix before you spend** when privacy matters. Unmixed coins are linkable to wherever they came from.
3. **Spend from one pocket only.** Velum enforces this; help it by keeping enough balance in the pocket you plan to spend from.
4. **Change stays in its pocket** automatically. You do not manage change addresses; Velum does.
5. **Leftovers ("Needs care") travel alone.** Mix them again or spend them separately; never top up a payment by combining them with cleaner coins.
6. **More pockets ≠ more privacy by itself.** One good Mix with enough makers, followed by disciplined spending, beats frantic mixing followed by a merge that links everything.

![Privacy Pockets detail](manual/images/08-privacy-pockets.png)

*Figure 5 — The five pockets with balances, per-pocket Privacy progress mini-bars, spendable amounts, and care badges. Empty pockets stay visible so the structure is always clear.*

### Privacy progress: reading the bar honestly

Under the Mix / Receive / Send row, the dashboard shows **Privacy progress**: a segmented bar and an approximate percentage such as `~51%`. Each pocket section on the Coins screen carries a miniature version of the same bar, and Expert mode adds a legend plus an expandable breakdown table (bucket, sats, share, coin count, weight) so you can recompute the number yourself.

The four segments, left to right, are:

| Segment | Meaning |
| --- | --- |
| **Well-mixed** (olive) | Confirmed external coins in Pockets 2–4 |
| **Mixed once** (copper) | Confirmed external coins in Pocket 1 |
| **Leftover / needs care** (hatched) | Change-chain coins in any pocket — the part that did not go through a Mix |
| **Unmixed** (muted) | Confirmed external coins in Pocket 0 |

The percentage is **sats-weighted over confirmed coins only** (unconfirmed coins are excluded and noted separately; frozen coins count in their pocket, because freezing changes spending, not privacy). Each coin contributes its value multiplied by a published weight:

| Coin | Weight |
| --- | --- |
| Pocket 0, external | 0 |
| Change chain, any pocket | 0 |
| Pocket 1, external | 0.70 |
| Pocket 2, external | 0.85 |
| Pocket 3, external | 0.95 |
| Pocket 4, external | 1.00 |
| Address-reused coin | half of the above |

The first Mix is the biggest step, each additional hop helps less, and leftover change earns no credit at any depth because it remains tied to your pre-mix coins. **Worked example:** 0.6 BTC in Pocket 2, 0.3 BTC unmixed in Pocket 0, and 0.1 BTC of leftover change gives (0.6 × 0.85) ÷ 1.0 = **~51%** — and the bar shows you exactly which slices are holding the number down.

**What it is not.** Privacy progress is an approximate guide, not a guarantee, and it is deliberately never called an "anonymity percentage". Real privacy also depends on maker count, amounts, timing, and how carefully you spend — none of which a single number can measure. The wallet also cannot prove a coin in a mixed pocket arrived there by CoinJoin rather than by an ordinary payment to that pocket's address, so read the bar as "coins in mixed pockets", not as proof. A wallet that is unsynced, empty, or still confirming shows guidance instead of a percentage — never a fake 0%. Use the bar to decide your next step (usually: Mix from Pocket 0, or Mix a leftover again on its own), not as a score to chase to 100% at the expense of sensible spending.

### The Coins screen

Sidebar **Coins** (or **Open details** on the dashboard) shows every coin grouped by pocket — pockets are never merged into one list. A summary strip at the top shows total, mixed, unmixed, and (when present) incoming and frozen balances. Below it, each pocket is a full-width section with its own distinct tint and left rail per pocket number (0–4), so pockets are distinguishable at a glance — shading identifies the pocket, it is not a care rating; cleaner vs "Needs care" is shown by the status labels, with its balance, coin count, plain-language status, and a dense sortable table in the same style as the Order Book: amount, label, one status badge per coin (Mixed / Unmixed / Needs care / Frozen / Incoming), and confirmations. Click a column heading to sort; use the filter chips and the **Hide empty pockets** toggle (remembered on this device) to focus. Expert mode adds address, outpoint (`txid:vout`), and mixdepth columns. Each coin and pocket has a single **…** menu (also on right-click) for actions such as Send, Mix, Freeze/Unfreeze, Receive, and Copy, and each coin row expands to show address, transaction, and copy buttons. Buttons at the top:

- **Refresh coins** — re-read the coin list (after a sync, for example).
- **Privacy check** (Expert) — runs the hygiene report: address-reuse warnings and pocket mismatches from the last sync.
- **Spend together** (Expert) — dry-run check: can the ticked coins be spent together safely? Blocks and warnings are explained before any real payment exists.
- **Clear selection** — untick everything.

An empty pocket offers **+ Request new address** (Chapter 12); otherwise use the pocket's **…** menu to receive, mix, or send from that pocket, and a coin's **…** menu to send, freeze, or unfreeze that single coin (Chapter 14). Ticking coin checkboxes builds a selection for the spend-together check or a coin-controlled send; in Easy mode, ticking an unsafe combination is refused with a plain-English reason.

![Coins screen in Expert mode](manual/images/09-coins-expert.png)

*Figure 6 — Coins in Expert mode: summary strip, Privacy progress breakdown, and full-width per-pocket tables with one status per coin, confirmations, and selection checkboxes for coin control. (Screenshot predates the current table layout.)*

---

## 12. Receive bitcoin safely

Receiving is simple, but two habits protect you: **fresh address every time**, and **verify the address you share**.

![Receive panel with QR code](manual/images/05-receive.png)

*Figure 7 — Receive: QR code, fresh address, pocket label, Copy and New address buttons.*

### Steps (dashboard)

1. Press **Receive**. Velum shows the current unused address for **Pocket 0**, as text and as a QR code, labeled with its pocket.
2. Share it with the sender: let them scan the QR code, or press **Copy** and paste the address into your message. (Copied receiving addresses stay on the clipboard until you copy something else. Copied recovery words are cleared after 45 seconds, or when you lock or close the wallet, if the clipboard still holds them. Note that Windows clipboard history / cloud clipboard (Win+V) and third-party clipboard managers may keep their own copy that Velum cannot erase — turn clipboard history off, or clear it after copying addresses you consider sensitive.)
3. **Verify before sending the message:** compare the first and last few characters of the pasted address with the address on Velum's screen — for example `tb1q…example…` style checks on practice networks, `bc1q…` on mainnet. Clipboard-swapping malware exists; this five-second check defeats it.
4. Wait. The payment appears in activity and in Pocket 0 as *Unconfirmed*, then gains confirmations block by block. After the address receives coins, Velum automatically shows the next unused address next time — you do not need to remember which ones are used.
5. Press **New address** any time you want a brand-new address immediately (for example, giving different addresses to two different people). Each request advances to a never-shown address.

### Receiving into a specific pocket

The dashboard Receive button uses Pocket 0, which is right for new money from outside. To receive into another pocket, open **Coins** and use that pocket's **…** menu (Receive to this pocket), or **+ Request new address** on an empty pocket. Think before doing this: receiving unmixed outside coins directly into a pocket full of cleaner mixed coins mixes their histories in that pocket. The usual flow — outside money to Pocket 0, Mix to move it onward — exists for a reason. (Receiving your *own* coins back, for example from another of your wallets, is the main deliberate exception; even then, a fresh address and a clear head about which pocket they join are essential.)

### Address reuse: do not

Reusing an address links every payment to it together publicly and weakens both privacy and future-proofing. Velum allocates fresh addresses and flags reused ones in the Coins screen and privacy check, but it cannot stop you handing an old address to someone. Rules:

- One address, one payment (or one payer, briefly). When in doubt, press **New address** — they are free and effectively unlimited.
- Never publish a Velum address as a permanent public payment address. Every payment to it would be linkable.
- If a sender insists on reusing an old address, give them a fresh one anyway; a fresh address costs them nothing.

### Gap-limit warning

Velum watches a window of upcoming addresses per pocket (the gap limit, 20) so it can spot incoming payments. If you request many addresses without any receiving coins, you can run ahead of the window and Velum warns you. Heed it: use the addresses you already requested before asking for more, or a payment to a far-ahead address may not show up until sync catches up. In normal use — request, receive, repeat — you will never see this warning.

### How much confirmation is enough?

For practice coins, none of this matters. For real money: an unconfirmed payment can still be replaced or double-spent by a dishonest sender, so do not hand over goods or services against it. 1 confirmation is reasonable for small amounts from people you trust; wait for more (up to 6) for large amounts or strangers. And remember Mix needs 5 confirmations, so plan mixing a little ahead of spending.

---

## 13. Send bitcoin (Easy mode)

Sending is a direct on-chain payment — no CoinJoin. If the payment needs privacy, **Mix first, then send from the cleaner pocket** (Chapter 15). Easy mode's Send panel says the same thing and offers a **Learn more** note; take the hint when it matters.

![Send panel in Easy mode](manual/images/06-send-beginner.png)

*Figure 8 — Send in Easy mode: destination with Paste, pocket picker with balances, amount in sats or BTC, Max, and Preview before Confirm.*

### Steps

1. Press **Send** on the dashboard.
2. **Destination:** paste the recipient's address (the **Paste** button helps), or type it carefully. The placeholder hints the expected form for your network (`bc1…` mainnet, `tb1…` practice, `bcrt1…` Regtest). Velum validates the address and its network; a mainnet address in a Signet wallet (or the reverse) is refused rather than paid wrongly. - **Verify the address** against the source you got it from: first and last characters, every time. Bitcoin payments cannot be reversed, and address-swapping malware targets exactly this paste. - If the destination is one of your own Velum addresses, the preview says so and names the pocket — a useful sanity check for moving coins between your own wallets.
3. **Privacy pocket:** choose the one pocket this payment comes from. The picker shows each pocket's spendable balance. Choose a pocket whose history you are comfortable linking to this payment — ideally a cleaner, post-mix pocket. If no single pocket covers the amount, do not merge pockets to force it: Mix or consolidate within a pocket first, or send a smaller amount.
4. **Amount:** type the amount and pick the unit — **sats** or **BTC** toggle. Double-check the unit; confusing sats and BTC is the classic factor-of-100-million mistake, and the preview is your last chance to catch it. - **Max** sends the spendable coins this payment can use together, minus the network fee (a sweep). Leftover "Needs care" coins stay behind when the pocket also has cleaner coins, so Max never forces an unsafe merge. Typing an amount again returns to a fixed-amount payment. Note that typing `0` is *not* a sweep — only the explicit Max button is.
5. Press **Preview send**. Nothing is broadcast yet. The preview shows: - amount and pocket, and the full destination address; - the selected coin total and count (or that Velum will choose coins from the pocket); - the network-fee disclosure (the exact fee is set when the transaction is built; the result screen reports what was paid); - **estimated change** returning to the same pocket, or, for Max, the estimated recipient amount; - a note if leftover change would be **dust** (so tiny it costs more to spend later than it is worth) and is folded into the network fee instead; - any **blocks** (this payment must not proceed — for example an unsafe merge) or **warnings** (proceed only with eyes open).
6. Read the preview like a contract. If you change destination, amount, pocket, or coins afterward, Velum marks the preview stale and **Confirm Send** stays disabled until you preview again. What you confirm is exactly what executes — that binding is enforced by the wallet core, not just the screen.
7. Enter your **wallet password** (after previewing; the field is cleared whenever the panel repaints, so enter it last) and press **Confirm Send**.
8. Velum broadcasts through Tor and shows the result: transaction id (txid) and the network fee paid. The payment appears in activity as *Unconfirmed*, then confirms block by block.

### Choosing the network fee

Both Easy and Expert offer a **Network fee** selector: **Economy** (cheapest, can take longer), **Normal** (recommended), **Fast** (confirms sooner, costs more), and **Custom sat/vB** for busy-network days (minimum 1.001, maximum 200 sat/vB; Velum warns about unusually low or high custom rates). The preview shows the chosen option and an estimated fee, and the fee choice is bound into the preview: changing it afterwards means previewing again before Confirm. After broadcast, a **Transaction broadcasted** popup shows the amount, destination, actual network fee, and transaction id with copy buttons; **Done**, **Esc**, or clicking outside it clears the form.

### Fees, change, and dust in one paragraph

Every send pays a Bitcoin **network fee** to miners; Velum takes none of it. If the coins selected exceed amount + fee, the remainder returns to you as **change** in the same pocket — normal, expected, and labeled "Needs care" in the sense that it is linkable to this payment, so do not later combine it carelessly with cleaner coins. If the change would be dust, it is folded into the fee rather than creating an unspendable crumb. There is no custom fee-rate control in this version; during busy network periods, confirmation may take longer (Chapter 22).

### Whole-coin sends

If you select specific coins on the Coins screen first (Chapter 14), Send uses exactly those. Spending a whole coin (or whole coins) can avoid change entirely, which is tidy for privacy. Easy mode allows single-coin sends from each coin's **…** menu; combining several coins follows the pocket rules, with unsafe combinations blocked.

---

## 14. Expert send and Coin Control

Expert mode keeps every Easy protection that matters — cross-pocket merges stay blocked, previews still bind confirmation — and gives you direct control over *which* coins move.

![Send with coin control in Expert mode](manual/images/07-send-expert-coin-control.png)

*Figure 9 — Expert send with selected coins: exact coin set, change and dust disclosure, and privacy acknowledgement where required.*

### Selecting coins (UTXOs)

A **UTXO** ("coin") is one unspent output — one chunk of bitcoin from one past transaction. On the **Coins** screen:

1. Tick the checkboxes of the coins you want to spend. The combine bar summarizes the selection and, in Easy mode, blocks unsafe sets; in Expert mode it warns and asks for acknowledgement where a set can weaken privacy (for example mixing leftover change-chain coins with cleaner receive-chain coins).
2. Optionally press **Spend together** for a dry-run verdict before opening Send: cross-pocket merges, frozen coins, and unknown coins are **blocks**; unconfirmed coins and partial-reuse spends are **warnings**.
3. Press **Send selected** (or a single coin's **Send** button). The Send panel opens bound to exactly those coins: *"Using N selected coin(s). Whole-coin sends stay in one pocket and can avoid change."*
4. Preview, acknowledge any privacy warning (*"I understand this can weaken privacy or safety"*), enter password, **Confirm Send** — the same preview-bound flow as Easy mode.

**Clear selection** unticks everything and drops any pending coin set. Changing mode, coins, amount, or destination invalidates the preview; re-previewing is cheap, undoing a broadcast is impossible.

### Frozen coins and Unfreeze

A **frozen** coin cannot be spent or mixed. Coins can arrive frozen from JoinMarket state, or be frozen defensively when their freeze state is unknown after a sync — Velum would rather freeze a coin briefly than spend one it should not. Frozen coins are excluded from Available balance. To release one, choose **Unfreeze** from its **…** menu on the Coins screen; Velum clears the local flag and asks JoinMarket to unfreeze too when connected, and tells you honestly if only the local side applied (sync again if it still looks frozen). Freezing is available from the same **…** menu; coin labels are shown when present, and editing labels is a roadmap item.

### Exact amount vs sweep (Max)

- **Exact amount:** recipient gets exactly what you typed; you pay the network fee on top from the selected coins; change (if any) returns to the source pocket. Use for invoices and agreed prices.
- **Max (sweep):** selected/spendable coins are spent in full minus the network fee; the recipient amount is therefore *estimated* in the preview ("before the exact network fee") and final in the result. Use for emptying a pocket or a coin set. Only the Max button sweeps — never a typed zero.

### Privacy check and hygiene

**Privacy check** (Coins screen, Expert) reports address-reuse warnings and pocket mismatches from the last sync. Treat findings as homework: reused-address coins should be mixed before spending, and mismatches should be understood before they surprise you in a preview block. The dashboard Privacy progress bar and per-coin care badges are the always-on summary of the same information.

### What Expert mode still will not let you do

- Merge coins from different pockets. Ever. There is no acknowledgement checkbox for this.
- Confirm anything that differs from the preview.
- Send to a wrong-network or malformed address.
- Spend unconfirmed or frozen coins.
- Set a custom network-fee rate (not in this version) or label coins.

Expertise in Velum means choosing well inside firm guardrails, not removing them.

---

## 15. Mix: CoinJoin with JoinMarket

Mix is Velum's reason to exist. This chapter explains what happens, what it costs, and how to get the privacy you paid for.

![Mix panel](manual/images/10-mix.png)

*Figure 10 — Mix: source pocket, amount in sats or Max, maker-fee disclosure, live order-book summary, Preview fees before Confirm Mix.*

### How CoinJoin works, in plain English

Suppose five people each put a coin into one shared transaction, and five equal-sized coins come out to five fresh addresses. Everyone can see the transaction on the blockchain, but nobody can tell which output belongs to which person — each output could belong to any of the five. That shared transaction is a **CoinJoin**.

In JoinMarket, the person who wants privacy is the **taker** (you, pressing Mix). The other participants are **makers**: people offering their coins for exactly this purpose, earning a small fee from the taker for taking part. Your mixed coin lands in your **next pocket**; any leftover change returns to the source pocket marked "Needs care" (Chapter 11). Coordination happens over Tor, and your keys never leave your PC — makers cannot steal your coin, and the coordinator role is yours as taker.

CoinJoin does not hide that a CoinJoin happened, nor the amount mixed. It reduces the linkability between *your* input and *your* output. Amounts, timing, and your behavior before and after still matter — hence the pocket discipline.

### Before you mix

- Coins must be **confirmed at least 5 times** to mix. Freshly received coins need roughly an hour of blocks first; Velum tells you plainly if they are too young.
- Services must be ready (Tor, Neutrino, JoinMarket synced) and on your wallet's network — Velum verifies this and fails closed otherwise.
- Decide the amount. Mixing a round amount is normal; mixing your whole pocket with **Max** is also fine and leaves leftovers behind safely. Very small mixes waste fees; very large mixes may struggle to find makers with enough liquidity (check the order book, Chapter 17).

### Steps

1. Press **Mix** on the dashboard.
2. **Privacy pocket:** choose the source pocket. Its spendable balance is shown. Mixed coins will arrive in the next pocket (Pocket 4 mixes back into Pocket 0).
3. **Amount in sats:** type a whole number of sats, or press **Max** to mix the whole pocket. With Max, if the pocket holds both cleaner coins and "Needs care" leftovers, only the cleaner coins mix, so leftovers stay separate. Typing an amount returns to fixed-amount mixing.
4. **Makers:** how many makers join your CoinJoin. The default is **4**, set in Settings (2–20; JoinMarket requires at least 2, so 1 is not offered). In Expert mode you can adjust the count for this Mix in the panel. Changing away from 4 — in either direction — asks you to tick an acknowledgement: *"I understand this can reduce privacy and still want to Confirm Mix with this maker count."* Velum **never lowers the count on its own**, even when few makers are online; it would rather refuse than quietly give you a weaker anonymity set.
5. Press **Preview fees**. Nothing is started yet. The preview shows: - **Maker fees (paid to counterparties):** the expected fee band and a **worst-case figure at the wallet's pinned fee caps**, so the most you can pay makers is known before you commit; - **Project / operator fee: 0 sats.** Always. Velum takes nothing; - **Live order book:** matching makers, fee band, usable-maker count, and expandable offer details. If usable makers are fewer than your chosen count, **Confirm Mix stays blocked** — listed depth can look fine while filters leave fewer truly usable counterparties, and Velum counts honestly. On mainnet, an unreadable order book also blocks confirmation rather than mixing blind; - source and destination pockets, any warnings, and (Expert detail) remaining privacy-proof (PoDLE) tries for the scarcest coin — JoinMarket's anti-spam proof budget; if it runs low, waiting is the cure.
6. If you change pocket, amount, or maker count after previewing, the preview goes stale. Pressing **Confirm Mix** then refreshes the preview automatically and only continues if the fees have not moved materially; if they have, the new preview is shown and you confirm again. Confirmation stays bound to the previewed selection; the amount is never re-fitted behind your back at confirm time. Whenever Confirm Mix is unavailable, the exact reason is shown right under the button. In Easy mode the panel stays lean — pocket, amount, a one-line fee summary after preview, then password and Confirm side by side — with explanations under **How Mix works** and the status animation shown only while a Mix runs or has just finished (dismiss it when done). Your typed password is preserved across panel refreshes and cleared after a successful start, when you leave the Mix tab, or when the wallet locks.
7. Enter your **wallet password** (for this Mix only; not stored) and press **Confirm Mix**.
8. Watch the status animation: your coins → meeting makers → CoinJoin transaction → finished coins in the next pocket, ending in a clear completed, failed, or stopped state. **Check status** refreshes it; **Stop** requests cancellation of a running taker CoinJoin. A run id and, when broadcast, a txid are shown.

### Maker count trade-offs

| Makers | Privacy | Cost & reliability |
| --- | --- | --- |
| 2–3 | Smallest anonymity set; each output has fewer possible owners | Cheapest; easiest to fill |
| **4 (default)** | Balanced set size for everyday mixing | Balanced fees; usually fillable |
| 5–6 | Larger set | More maker fees; needs a deeper book |
| 7–20 (custom) | Largest sets for those who want them | Fees scale with makers; thin books may not fill; longer waits |

More makers is not automatically better if it means mixing a distinctive amount at a distinctive time. For most people, the default 4, repeated through pockets over time, is the sensible path. Whatever you choose, choose it on purpose — the acknowledgement checkbox exists to make the trade-off conscious.

### Fees for a Mix

Two fees, neither to Velum:

1. **Maker fees** to each maker, disclosed in the preview with a worst-case cap. Relative-fee makers charge a fraction of the amount; absolute-fee makers charge a flat sats figure.
2. **Bitcoin network fee** for the CoinJoin transaction itself, which is larger than a simple payment because it has many inputs and outputs. Busy-network periods make this dearer; mixing when fees are calm saves real money.

### Incoming funds on the Mix tab

Each pocket summary shows ready-to-mix and **incoming** (unconfirmed) amounts separately, in the pocket cards and the pocket dropdown. A pocket with only a pending payment says it is waiting for its first confirmation instead of showing a bare 0, and a calm banner explains that mixing becomes available after that confirmation. The display updates on its own as blocks arrive. The maker-count privacy warning checkbox sits directly beside the wallet password and Confirm Mix button, and a running Mix updates its stage animation (finding makers, negotiating, signing, broadcasting) in place without moving your scroll position.

**Auto-Mix schedule details.** Under **Technical & schedule details** (collapsed in Easy mode, expanded in Expert), the plan is an aligned table: step number, pocket source → destination, makers, destination (internal, or a truncated external address with Copy), planned wait, and a status badge per step. A failed step shows its error in a separate callout panel naming the step, instead of dense text under the row.

**Auto-Mix pace and destination.** Auto-Mix offers **Standard / Recommended** (about 6 hours mean wait between hops), **Faster** (about 45 minutes; trades some timing privacy for speed), and **Maximum Privacy** (longer randomized delays plus maker sessions), and lets you choose the destination pocket (default Pocket 4). Expert mode can fine-tune maker counts, mean wait, and maker sessions under **Advanced schedule**. Finished coins always land at a fresh, unused address in the chosen pocket of your own wallet — never the address currently shown on Receive, and never an address you type.

**Expert Mode: Advanced schedule.** In Expert mode you can adjust the Auto-Mix schedule yourself instead of relying only on the pace presets.

- **Where to find it.** Switch to **Expert** in **Settings**, then open **Mix → Auto-Mix → Step 1 (Schedule & destination)**. **Advanced schedule** sits directly under the list of mixdepth balances. If **Advanced schedule** is collapsed (it starts collapsed by default), click it to open it.
- **Minimum makers** and **Maximum makers.** How many JoinMarket makers each CoinJoin round asks for; Auto-Mix picks a random number inside this range for every round. Use whole numbers from **2 to 20**, with Minimum makers at or below Maximum makers. More makers means stronger privacy per round, but higher fees and a slower fill. The form lets you type 1, but creating the plan is then refused with “Auto-Mix maker count must be between 2 and 20”.
- **Mean wait (seconds).** The average random wait between hops, from **60 seconds** up to **30 days**. For example, `3600` is about 1 hour and `21600` is about 6 hours. Each actual wait is randomized around this average. Longer, randomized waits make the mixing schedule harder to correlate on-chain, but Auto-Mix then takes longer to finish.
- **Minimum transactions per round** (`mintxcount`). The minimum number of CoinJoin transactions Auto-Mix does in each pocket (mixdepth) before moving those coins on to the next pocket. A higher number mixes more times per pocket, which takes longer and costs more in fees (1–100).
- **Include maker sessions.** When ticked, Auto-Mix also runs 0-fee maker offer sessions between its own taker CoinJoin rounds, so your wallet sometimes takes part in other people’s CoinJoins. This adds activity that makes the schedule less regular.

Leave a field empty to keep the default for the pace you chose. After changing any schedule setting, click **Create plan preview** again so Velum regenerates the schedule with your new values, and check the plan before you start. A plan that was already previewed is marked as out of date and cannot be started until you create a new preview.

### While a Mix runs

- Keep Velum open and the PC awake and online. A CoinJoin is a multi-party dance over Tor; closing the app or sleeping the PC can abort the round. (Auto-lock is deferred while a Mix runs.)
- Do not start a Send or Offer meanwhile — Velum enforces single-flight operation and will refuse overlapping actions with an explanation.
- Be patient. Finding makers, exchanging proofs, and signing can take minutes, and a failed round (a maker drops out, fees move) is normal JoinMarket weather, not lost money: your coins remain yours, and you can preview and try again. No maker fee is earned by a CoinJoin that does not complete.
- **Stop** asks the taker to stop. Stopping is safe for your coins; it simply ends the attempt.

### After a Mix: protect the gain

- [ ] Confirm the mixed coin arrived in the **next pocket** and let it confirm before spending.
- [ ] Note the **leftover "Needs care"** change in the source pocket. Plan to mix it separately or spend it alone — never merge it with the cleaner coins you just created.
- [ ] Spend from the cleaner pocket **without** topping up from other pockets or leftovers.
- [ ] Do not immediately send the exact mixed amount to a service that knows your identity if the point was unlinkability; timing and amount correlation are real. Ordinary patience and varied amounts help.
- [ ] Consider mixing through another pocket later rather than all at once in a memorable burst.

> [!WARNING]
> The fastest way to waste a Mix is to merge afterwards: combining
> mixed coins with unmixed coins, leftovers, or another pocket in one
> payment re-links everything publicly. Velum blocks cross-pocket
> merges and (in Easy mode) leftover merges precisely because this
> mistake is so common and so final.

---

## 16. Offer: Maker mode (Expert)

**Offer** turns your wallet into a JoinMarket **maker**: you offer your coins as liquidity for other people's CoinJoins and earn maker fees. It is an Expert feature — the **Maker** sidebar tab and the Offer button appear only in Expert mode — and it is entirely optional. Most users should master Mix first and treat Offer as a later, deliberate step.

![Offer (Maker) panel](manual/images/11-offer-maker.png)

*Figure 11 — Offer liquidity: opt-in, same wallet, session only. Expert fields adjust order type, fees, and minimum size.*

### What makers do

When someone presses Mix in any JoinMarket wallet, their taker software looks at the order book of maker offers and picks counterparties. If your offer is picked, your coins join their CoinJoin: your coin goes in, an equal-sized coin comes back to your wallet (in the appropriate pocket), and you keep a small fee. Your coins stay under your control throughout — makers sign only the CoinJoin they agreed to — and between CoinJoins your balance is simply your balance.

### Requirements and honest risks

- **Online and unlocked.** Offering only works while Velum is running, synced, and unlocked. Auto-lock is deferred while offering, which means an offering wallet is an *unlocked* wallet: only offer on a PC in a physically secure place, with a screen lock, and stop offering before walking away for long.
- **Session only, never automatic.** Offer never auto-starts on launch or unlock. Every session, you start it on purpose with your password. Restarting Velum or locking ends the offer.
- **Confirmed, unfrozen balance.** Only confirmed, unfrozen coins back an offer. The minimum offer size (default 100,000 sats) also means small balances may never be picked.
- **Fees are small and irregular.** Maker income depends on taker demand, your fee competitiveness, and uptime. Treat it as a modest offset to your own mixing costs and a contribution to the commons, not a salary. Network fees for CoinJoins you join are borne within the CoinJoin economics; your fee settings should account for busy periods.
- **Privacy trade-offs.** Making is a public-ish role: your offers are visible in the order book (under a pseudonymous maker identity, over Tor), and your coins take part in many CoinJoins. That is generally privacy-positive for your coins, but distinctive fee settings can make your offers stand out or get filtered — which is why changing defaults requires an acknowledgement.
- **Single-flight.** While offering, Send and Mix are refused (Sync may still run). Stop offering first if you need to spend or mix.

### Steps

1. Switch to **Expert mode** (Settings → Mode) and press **Offer**.
2. Read the explainer. With **safe defaults** — relative fee `0.00002`, minimum size `100000` sats, transaction-fee contribution `0` — you can offer immediately. These are JoinMarket's customary defaults; most makers should keep them.
3. Expert fields, if you choose to customize: - **Order type:** `reloffer` (relative fee, a fraction of the CoinJoin amount) or `absoffer` (absolute fee, flat sats). - **Relative fee (cjfee_r):** for example `0.00002` = 0.002% of the amount. Capped at 1% (`0.01`); zero-fee offers are refused. - **Absolute fee sats (cjfee_a):** flat fee in sats, capped at 100,000 sats. - **Min size sats:** smallest CoinJoin you will join (default 100,000). Higher minimums mean fewer, larger joins. - Transaction-fee contribution stays **0**, per JoinMarket guidance; it is not editable. Changing fee or minimum size away from defaults requires ticking: *"I understand custom maker settings can weaken privacy or earnings and still want to Offer."*
4. Velum shows an **offer preview** bound to your settings; confirmation must match it, like Send and Mix.
5. Enter your **wallet password** (for this Offer only; not stored) and press **Offer liquidity**.
6. Status moves **Idle → Starting → Offering**. **Check status** refreshes; **Stop offering** withdraws your offer. Stopping is safe and immediate in effect for new CoinJoins; a CoinJoin already in progress completes or fails on its own terms.
7. When done for the day: **Stop offering**, then lock the wallet.

> [!TIP]
> New makers: offer on **Signet** first. Watch a practice CoinJoin pick
> your offer, see the fee arrive, and learn the status flow where the
> coins are worthless. Mainnet offering will feel identical, minus the
> safety net.

---

## 17. The order book (Expert)

The **Orderbook** tab (Expert mode) shows live JoinMarket maker offers as seen by your own wallet's order-book watcher over Tor. It is a window, not a control panel: **view only**. Confirming a Mix on the Wallet tab is what actually chooses counterparties, and your maker count is never auto-reduced based on this list.

![Order book](manual/images/12-orderbook.png)

*Figure 12 — Order book: maker and offer counts, fee range, listed capacity, and the Expert offers table with fee and bond columns.*

### Summary cards

- **Makers** — online counterparties currently listed.
- **Offers** — listed maker offers (a maker can list more than one).
- **Fee range** — the spread of maker fees on offer, so you can see whether today is cheap or dear for mixing.
- **Listed capacity** — largest offer per maker, summed: a rough sense of how much liquidity exists. It is not a promise that your exact amount will fill.
- **Project fee: 0 sats**, restated here as everywhere.
- Source and freshness notes tell you whether the book is live, empty, or unavailable. Velum never invents offers to fill an empty book; an explicit empty state means exactly that.

Press **Refresh** to reload offers. If the watcher or Tor is down, the tab explains that services start automatically with the wallet and to try Refresh shortly; Mix remains governed by its own preview checks.

### Reading the offers table

| Column | Meaning |
| --- | --- |
| **Maker** | Pseudonymous counterparty identifier (truncated). Not a name or account. |
| **Kind** | Offer kind as listed. |
| **JM type** | `reloffer` (relative fee) or `absoffer` (absolute fee). |
| **Min / Max** | Smallest and largest CoinJoin size (sats) this offer will join. Your Mix amount must fit. |
| **Fee** | The maker's fee, displayed in comparable form. Relative fees scale with amount; absolute fees are flat. |
| **Bond** | Whether the maker has a fidelity bond — coins time-locked as a good-behavior deposit. Bonded makers are generally preferred by taker selection. |

### Using the book well

- **Before a large Mix,** check that enough offers cover your amount at fees you accept. If the book is thin, wait, split the Mix, or revisit maker count — consciously, with the acknowledgement, not by hoping.
- **Before offering,** see where your fee would sit. Undercutting everyone earns more joins but less per join and can look distinctive; the defaults exist because they are unremarkable.
- **Empty book on a practice network** is normal at quiet times. On mainnet, an unreadable book blocks Mix confirmation (Chapter 15) — that refusal is protecting you from mixing blind.

---

## 18. Activity history

Activity is your wallet's recent on-chain story, built from local Neutrino history. Velum never invents rows: if it is listed, it happened; conflicted or replaced unconfirmed transactions are excluded rather than shown as ghosts.

![Activity history](manual/images/13-activity.png)

*Figure 13 — Recent activity: block height, type and amount with shortened txid, pocket, and status.*

The dashboard shows the latest few transfers; the full ledger is the dedicated **History** tab (visible in Easy and Expert), reached from the sidebar or the dashboard's **View all in History** link. History has filter chips (**All / Incoming / Outgoing / Mix**, plus **Pending** while anything is unconfirmed), a search box (transaction id, address, label, or amount), and sortable Date, Type, Amount, and Status columns. Types are colour-coded and always labelled: **Incoming** is green with a **+** amount, **Outgoing** is red with a **−** amount, and **Mix** is copper with a neutral amount (a Mix moves coins between your own pockets; only its cost is a fee). The confirmation status pill is separate from the type badge. Expert mode adds pocket, fee, and transaction-id columns.

**Right-click menus.** Right-click any coin, pocket header, activity row, or History row — or use its **…** button, or focus the row and press **Shift+F10** / the **Menu** key — for actions such as Mix from this pocket, Send this coin, Freeze/Unfreeze, Copy address or transaction id, Open in explorer, Receive to this pocket, New address, and View details. Arrow keys move in the menu and **Esc** closes it. On the Coins screen, filter chips (All / Ready / Incoming / Frozen / Needs care), sortable column headings, a hide-empty-pockets toggle, and collapsible pocket sections keep long coin lists scannable; incoming coins are listed first by default. Each row has four columns:

| Column | Meaning |
| --- | --- |
| **Height** | Block height the transaction confirmed in, or `—` while unconfirmed. Higher = newer. |
| **Type / Amount** | Direction and amount in sats, with a shortened transaction id beneath. Types: `receive` (coins arrived), `send` (coins left; amount shown is what left, not change that came back), `mix` (a CoinJoin this wallet took part in), `unknown` (history Velum cannot classify confidently — shown honestly rather than guessed). |
| **Pocket** (Expert: Mixdepth) | Which pocket(s) the transaction touched, when known. A mix typically touches the source and next pocket. |
| **Status** | `Confirmed` or `Unconfirmed` (with confirmation detail where available). Unconfirmed means broadcast and waiting for a block. |

Reading tips:

- A **receive** that stays Unconfirmed for a long time usually means the sender paid a low network fee. The coins are not spendable (and not mixable) until they confirm; there is nothing for you to fix on your side except wait — see Chapter 22.
- A **send** amount excludes change, so it matches what the recipient got, while your balance drops by amount + network fee.
- A **mix** row confirms the CoinJoin landed; check the next pocket for the cleaner coin and the source pocket for "Needs care" leftovers.
- An empty list ("No activity yet") on a new or freshly restored wallet is normal until sync finds history. If a restored wallet stays empty after a full sync, work through Chapter 22 before panicking.

Activity is a convenience view, not an accounting export. For tax or business records, keep your own notes of dates, amounts, and purposes outside the wallet — Velum deliberately stores no labels or memos that could leak if the PC is compromised.

---

## 19. Safety and privacy features explained

This chapter explains each protection in plain English: what it does, what it does not do, and what still depends on you.

### Tor fail-closed

**What:** All Bitcoin and JoinMarket network traffic routes through Tor, which Velum bundles and starts for you (order: Tor, then Neutrino, then JoinMarket, then the order-book watcher; all local components talk over loopback only). Neutrino is launched only with the Tor proxy, and its clearnet initial sync is forced off. **Fail-closed means:** if Tor is down or blocked, sync, Mix, Offer, and broadcast *stop* with an explanation. Velum never falls back to a direct connection that would expose your IP address to peers and observers. **Limits:** Tor hides network origin; it does not hide on-chain amounts or fix address reuse. A network that blocks Tor entirely will block Velum until Tor can connect.

### Neutrino light client

**What:** Instead of downloading the full blockchain or asking a server "what is my balance?" (which would reveal your addresses), Neutrino downloads compact block filters and your PC checks locally which blocks might contain your payments, fetching only those. Keys and address lists stay on your device. **Limits:** A light client trusts that the filter chain it follows is the real one, with less independent verification than your own full node. For most users this is the right trade for a wallet that syncs in minutes; Chapter 22 covers sync problems, and own-node support is a roadmap direction.

### No telemetry, no account, no phone-home

**What:** No analytics, advertising IDs, crash reporting, or update checks. No sign-up, no email, no Velum server in the loop. The only network traffic is Tor-routed Bitcoin/JoinMarket traffic plus loopback chatter between Velum's own local components. **Why it matters:** There is no database of Velum users to breach, subpoena, or sell, and no silent data collection to opt out of.

### Pocket isolation and hygiene enforcement

**What:** Cross-pocket merges are blocked in code, in both modes. Easy mode additionally blocks combining "Needs care" leftovers with cleaner coins and refuses unsafe checkbox selections with a reason. Expert mode surfaces the same risks as warnings requiring explicit acknowledgement. Address reuse is flagged, fresh receive addresses are allocated and persisted before being shown, and the privacy check reports reuse and pocket mismatches. **Limits:** Velum cannot stop you linking coins *outside* the wallet — for example paying the same person from two pockets in a way they can correlate, or reusing an address you published elsewhere. Discipline (Chapter 21) completes what code starts.

### Confirm matches execution

**What:** Send, Mix, and Offer previews are snapshotted by the wallet core. Confirmation must match the snapshot exactly — destination, amount including sweep flag, pocket, selected coins, maker count, offer settings — or it is rejected and you preview again. A typed amount can never silently become a sweep; Max is the only sweep path. Previews expire after about 10 minutes. **Why it matters:** What you read and approved is what happens, even if the screen repaints, a field is edited, or something tries to slip a change between preview and confirm.

### Encrypted wallet file (v2)

**What:** Your phrase entropy is encrypted on disk with **Argon2id** key derivation (64 MiB memory, 3 passes — deliberately expensive to brute-force) and **ChaCha20-Poly1305** authenticated encryption. The file header (network, address type, pocket count, KDF parameters, and more) is authenticated as associated data: flipping the network or any header field without the password breaks decryption. Older v1 files unlock with their original password and upgrade to v2 automatically. Malformed files are clean errors, never crashes. **Limits:** Encryption protects the file at rest. It does not protect an unlocked wallet on a compromised PC, and a weak or reused password can still be guessed offline — hence the 12-character minimum and common-password refusal for new wallets.

### Daemon-network verification

**What:** Before Sync, Send, Mix, or Offer, Velum verifies that JoinMarket, Neutrino, and the order-book watcher are all configured for exactly your unlocked wallet's network, with network-specific data directories. Unknown or missing configuration is treated as a mismatch and the operation is refused before anything is sent to a daemon. **Why it matters:** Practice and real money can never cross wires through a stale background process. A Signet-configured daemon can never receive a mainnet CoinJoin or payment, and vice versa.

### Password vs recovery phrase

| | Password | Recovery phrase |
| --- | --- | --- |
| Protects | The wallet file on this device | The coins themselves, everywhere |
| Needed to | Unlock; confirm Sync/Send/Mix/Offer; reveal phrase | Recover the wallet on any device |
| If forgotten/lost | Recover with the phrase, set a new password | Coins are unrecoverable without it |
| If stolen | Attacker still needs the wallet file to guess/use it | Attacker can take everything, immediately |
| Storage | Password manager is fine; never with the phrase | Paper/metal offline only; never digital |

### Auto-lock, single-flight, and honest status

Auto-lock (15 minutes idle, with bounded deferral during active Mix/Offer/Send — not an indefinite stay-unlocked promise) limits the unlocked window. Send, Mix, Offer, and Sync are single-flight in safe combinations, so operations cannot race each other. Locking mid-broadcast reports the true outcome (including the txid) instead of a misleading failure. Mix and Maker status are never invented: if Velum does not know, it says so. Error messages are written to help without leaking secrets — they never contain phrases, passwords, tokens, or file paths.

### What Velum does not protect against

- **Malware or a compromised PC** that sees your screen, keystrokes, or unlocked wallet. Keep the OS updated, install only verified software, and lock everything.
- **Physical coercion or theft** of an unlocked device or your paper backup. Store backups thoughtfully; consider what a burglar or a border search would find.
- **Your own disclosures:** telling a merchant, exchange, or social media which coins are yours; reusing addresses; merging pockets through another wallet.
- **Amount and timing correlation** by a determined observer, especially for distinctive amounts moved quickly. Patience and ordinary amounts are privacy tools too.
- **Quantum computers, today:** like all current Bitcoin address types, Velum's native SegWit is not post-quantum safe, and Velum claims no quantum resistance. Fresh addresses and pocket hygiene minimize exposed public keys in the meantime; any future migration would be explicit and user-confirmed, never silent.

---

## 20. Settings A–Z: complete reference

Everything adjustable in Velum, in one place. The Settings screen is a compact two-column card layout — **Appearance** beside **Mode**, **Network & connection** beside **Notifications**, **Mix defaults** beside **Rescan / maintenance**, then **Recovery phrase**, **Transaction history**, and **Quit Velum** — collapsing to one column on narrow windows. A few controls live elsewhere (lock, hide balance, per-action fields). All of them are listed here alphabetically by name, with what each does, its default, and when to change it.

![Settings in Easy mode](manual/images/14-settings.png)

*Figure 14 — Settings: Appearance (theme, style, mode, Mix makers), connection controls, recovery-phrase reveal, and recent activity.*

![Settings in Expert mode](manual/images/15-settings-expert.png)

*Figure 15 — Settings in Expert mode: same cards; Expert adds controls in Wallet, Coins, Mix, Offer, and the Orderbook rather than new Settings cards.*

### Quick table

| Setting / control | Where | Default | Change it when… |
| --- | --- | --- | --- |
| Theme (Dark/Light) | Settings → Appearance | Dark | You prefer light screens or bright rooms |
| Design style (Copper/Teal) | Settings → Appearance | Copper | Pure taste; no functional difference |
| Mode (Easy/Expert) | Settings → Appearance | Easy | You want coin control, Offer, order book |
| Mix makers (2/3/4/5/6 + custom 2–20) | Settings → Appearance | 4 | You deliberately want a larger/smaller anonymity set |
| Sync (+ Password for Sync) | Settings → Settings | — (action) | Balances look stale; after Stop backends; startup failed |
| Status | Settings → Settings | — (action) | Diagnosing Tor/Neutrino/JoinMarket |
| Stop backends | Settings → Settings | — (action) | Troubleshooting; before closing in odd states |
| Recovery phrase reveal (+ Hide) | Settings → Recovery phrase | Hidden | Checking/replacing your paper backup, in private |
| Lock | Top bar lock icon | — (action) | Every time you step away |
| Hide/show balance (eye) | Dashboard balance card | Shown | Someone might see your screen |
| Sync pill (refresh) | Dashboard balance card | Synced/Syncing | You want a fresh chain check now |
| Wallet name | Create / Recover forms | `default` | Naming practice vs mainnet wallets clearly |
| Network | Create / Recover forms | None — must choose | Every wallet creation/recovery, deliberately |
| Mainnet confirmation | Create / Recover forms | Unticked | Required to create/recover a mainnet wallet |
| Password | Create / Recover forms | — | Setting the device password (12+ characters) |
| Phrase length (12/24) | Create form | 12 words | You prefer a 24-word backup |
| Replace confirmation | Recover form | Unticked | Only when deliberately overwriting a same-name wallet |
| Amount unit (sats/BTC) | Send panel | sats | You think in BTC for this payment |
| Max (sweep) | Send and Mix panels | Off | Emptying a pocket/coin set on purpose |
| Makers (per Mix, Expert) | Mix panel | From Settings | One Mix needs a different maker count |
| Maker order type/fees/min size | Offer panel (Expert) | Safe defaults | You understand the trade-offs (Chapter 16) |
| Privacy acknowledgements | Send/Mix/Offer/Coins | Unticked | Only when you accept the stated privacy trade-off |

### Appearance

#### Theme — Dark / Light

Dark or light screens, working with either design style. Saved on this device; the Windows title bar follows your choice. **Default: Dark.** Change for comfort and readability — it has no effect on coins, keys, or privacy. (A light screen in a dark room is also more visible to onlookers; the hide-balance eye helps.)

#### Design style — Copper / Teal

**Copper** (default) is the Velum look: dark brown with copper in Dark theme, cream with bronze in Light. **Teal** is the earlier look: charcoal with teal, or parchment with teal. Saved on this device, same wallet in every look. Change purely by taste.

#### Mode — Easy / Expert

**Easy** (default) prevents unsafe merges and hides advanced controls. **Expert** adds the Offer action, Orderbook tab, coin-control checks, per-Mix maker count, custom maker fields, and technical detail — with mandatory privacy warnings and acknowledgements where choices can weaken privacy. Saved on this device; the top-bar chip always shows the current mode. Switch freely; nothing about your coins changes. New users: stay in Easy until Chapters 11 and 15 feel familiar.

#### Mix makers — 2, 3, 4, 5, 6, or custom 2–20

How many JoinMarket makers every Mix asks for, in Easy and Expert. **Default: 4.** Quick buttons cover 2–6; the **Custom number** field accepts 2–20 (values outside are clamped to that range). JoinMarket needs at least 2 makers, so 1 is not offered. The wallet never lowers this on its own, and changing away from 4 makes Mix ask for a privacy acknowledgement before Confirm. Saved on this device and used by the next Mix. See the trade-off table in Chapter 15 before changing it; for most people, leave it at 4.

### Notifications and rescan (Settings)

**Show notifications** (on by default) controls Windows tray notifications for incoming payments received and confirmed, payments sent, and Mix or Auto-Mix rounds started and finished — including while Velum is hidden in the tray. Closing the window hides Velum to the tray — it is not quitting; use the tray menu or Settings → Quit Velum to exit, and verify the tray icon is gone when you need Velum fully stopped. Notifications never contain addresses, transaction ids, wallet names, or pocket numbers; amounts are omitted while the hide-amounts eye is active. **Rescan older history** (same birthday choices as Recover, plus your wallet password) scans further back if a recovery birthday was too recent; it only ever widens the scanned window and shows which block history was scanned from. Easy and Expert each have a one-line description under the mode switch in Settings: Easy is calm and guided, Expert is a denser workbench with coin control and technical detail.

### Connection controls (Settings → Connection & backends card)

The card's promise: *"If Tor or the blockchain connection fails, the wallet stops instead of connecting in the clear."* The status area below the buttons shows the backend banner and detail.

#### Sync, with Password for Sync

**Sync** re-runs the startup sequence: start/verify Tor, Neutrino, and JoinMarket for your wallet's network, scan all five pockets (receive and change chains), refresh coins, balances, and activity. It needs your **wallet password** in the **Password for Sync** field — the password unlocks the JoinMarket wallet for this sync only and is not stored. Without it, Sync explains *"Enter the wallet password to start or repeat Sync."* Use Sync when balances look stale, after **Stop backends**, after a failed startup, or when a payment has not appeared. Sync is also what aligns background services to your wallet's network before Send/Mix/Offer verification.

#### Status

**Status** expands the backend detail: per-component state for Tor, Neutrino, and JoinMarket, restart counts, whether the wallet is in fail-closed state, and a one-line summary. This is the first place to look (and to quote, minus anything personal) when something will not start. It contains no secrets.

#### Stop backends

**Stop backends** shuts down Tor, Neutrino, and JoinMarket processes that Velum started. The wallet then cannot sync, mix, or send until you Sync again — Velum says so plainly. Use it for troubleshooting (a clean restart of services), or if you want network activity fully stopped while the app stays open. Closing Velum also stops its backends; a Tor process Velum did not start (for example your own system Tor) is reused while running and never killed by Velum.

### Recovery phrase card

#### Show recovery phrase / Hide

Enter your **wallet password** and press **Show recovery phrase** to display the words, numbered, for checking against your paper backup. Safeguards: hidden until the password is entered; wrong password keeps it hidden; it **auto-hides after 1 minute**; **Hide** dismisses it immediately; locking clears it. The card warns, correctly: *"Anyone with these words can spend the wallet. Only show them somewhere private, and never type them into a website or send them to anyone."* Use it to verify a backup or make a replacement copy — in private, rarely, and never with cameras or screen-sharing active.

### Recent activity card

The full activity list (Chapter 18), mirrored from the dashboard. No settings here — it is a reference view. If it looks stale, Sync.

### Controls outside Settings

#### Lock (top bar) and auto-lock

Manual lock is the lock icon in the top bar. Auto-lock after 15 minutes idle is fixed and cannot be changed or disabled in this version (Chapter 9). If that feels short while offering as a maker, remember offering defers auto-lock — plan physical security accordingly instead.

#### Hide/show balance (eye) and Sync pill

On the balance card: the eye masks amounts; the pill shows Synced/Syncing/Starting and refreshes from the chain when clicked. Neither is saved as a preference that affects anything else.

#### Create / Recover form settings

Wallet name, network, mainnet confirmation, password, phrase length, and replace confirmation are covered in Chapters 5 and 7. They are chosen per wallet, not global preferences. In particular, **network has no default and cannot be changed for an existing wallet** — a wallet's network is part of its authenticated file header.

#### Per-action fields

Send destination/pocket/amount/unit/Max, Mix pocket/amount/Max/makers (Expert), Offer order type/fees/minimum size, and every privacy acknowledgement checkbox are explained in Chapters 13–16. Password fields in those panels are per-action, cleared on repaint, and never stored.

### What is deliberately not a setting

No telemetry toggle (there is no telemetry), no clearnet mode, no auto-lock duration, no custom fee rate, no coin labels, no fiat currency, no update channel. If a future version adds any of these, it will be documented here with its default and its privacy cost. A setting that does not exist cannot be misconfigured — several of these absences are safety features.

---

## 21. Best-practice checklists

Tear-off habits. If you do only what is on this page, you will be ahead of most Bitcoin users.

### Daily use

- [ ] Glance at the unlock headline: right wallet, right network?
- [ ] Wait for **Synced** before trusting a balance for a decision.
- [ ] Read the **Privacy progress** bar; act on "Needs care" notes.
- [ ] Fresh receive address for every payment; verify pasted addresses first-and-last characters.
- [ ] Preview every Send/Mix like a contract: destination, amount and unit, pocket, fees, change.
- [ ] Lock the wallet when you step away; lock Windows too.
- [ ] Keep Easy mode unless you specifically need Expert controls.

### Privacy hygiene

- [ ] Receive outside money into **Pocket 0**; Mix before spending when privacy matters.
- [ ] Spend from **one pocket**; never top up from another pocket or from "Needs care" leftovers.
- [ ] Mix leftovers separately or spend them alone.
- [ ] Keep maker count at the default **4** unless you have a reason; never accept a silently reduced count (Velum will not offer one).
- [ ] Avoid distinctive amounts and immediate spend-after-mix to identity-linked services.
- [ ] Never reuse addresses; never publish a permanent Velum address.
- [ ] Do not discuss your balances, pockets, or mixing in public or with the person you are paying.
- [ ] Remember exchanges and merchants know who you are; CoinJoin breaks on-chain links, not their records. Plan what each side knows.

### Backup drills

- [ ] Phrase on paper/metal, two copies, two places, checked word by word at creation.
- [ ] Password recorded separately (password manager is fine).
- [ ] Signet recovery rehearsed end to end at least once.
- [ ] Once or twice a year: locate both phrase copies, confirm they are legible and complete, and (in private) compare with Settings → Recovery phrase if needed.
- [ ] After any move, fire, flood, or household change: confirm backups survived and are still private.
- [ ] Inheritance note sealed with one copy if the wallet holds real value.

### Before mainnet, and before larger amounts

- [ ] Completed the full Signet cycle: create, back up, receive, wait for confirmations, Mix, send, recover from phrase.
- [ ] Mainnet wallet created fresh (own phrase), phrase backed up and checked before funding.
- [ ] First mainnet amount is small enough to lose without distress.
- [ ] Full mainnet cycle completed at that small amount before scaling up.
- [ ] PC hygiene: Windows updated, screen lock on, only verified software installed, installer hash verified.

---

## Troubleshooting & Common Errors

Find the message or behavior you are seeing below. Before changing anything, check the **network** shown in Velum, the **sync status**, and **Settings → Status**. Never enter your seed phrase on a website to fix an error.

### PoDLE commitment failed

**Messages:** `Failed to generate PoDLE commitment`, or **"These coins have already used their privacy-proof retries in earlier Mix attempts."**

**No coins were spent.** This check happens before the CoinJoin, and the failed attempt does not send bitcoin or pay a fee.

**Why it happens:** PoDLE (Proof of Discrete Log Equivalence) is JoinMarket's anti-spam protection. Before makers share their coins for a Mix, your wallet must prove that you own a suitable coin (UTXO) in the pocket you are mixing from, without revealing which coin it is. That coin needs all three of the following:

- **At least 5 confirmations.** A newly received coin, including one you just moved from another pocket, cannot be used until it has been confirmed 5 times. On Bitcoin this usually takes around an hour, but it can take longer.
- **At least 20% of the Mix amount.** The proof uses one individual coin. For example, to mix 0.005 BTC you need a single eligible coin worth at least 0.001 BTC (100,000 sats). Several smaller coins may add up to enough bitcoin overall but still fail this check.
- **Unused proof retries.** Each coin gets only a limited number of proof attempts, which prevents repeated probing of makers. Earlier Mix attempts, including failed ones, can use these up.

Velum may show the privacy-proof retries message for any PoDLE commitment failure, so check all three conditions rather than assuming the retries are exhausted.

**How to fix it:**

1. Open **Coins** and check the confirmations and amounts of the coins in that pocket. If the coin is new or has fewer than 5 confirmations, wait until it has **at least 5**, then press **Preview fees** and try again.
2. If the coins are confirmed but each one is smaller than 20% of the Mix amount, lower the Mix amount so that one confirmed coin is at least 20% of it, or use another pocket that has a larger coin.
3. If the coins are confirmed and large enough but have used their retries, create a fresh coin in one of these ways:
   - **Refresh within the same pocket:** Open **Coins**, use that pocket's **…** menu to choose **Receive to this pocket**, and copy a fresh address. Then use **Send** from the same pocket to that address. Use **Max**, or select the individual coin in **Coins → … → Send**. Keep **"Needs care"** leftovers separate from mixed coins. Review the preview and confirm. This separate transfer pays a Bitcoin network fee and does not add privacy by itself. Wait for **5 confirmations**, then Mix again.
   - **Receive a fresh coin:** Receive a new coin into that pocket (on Signet, you can use a test faucet), wait for **5 confirmations**, and try again. The new coin must be at least 20% of the Mix amount. Keep in mind that combining coins from different sources can link them.
   - **Use another pocket:** Mix from a different pocket that has a fresh, confirmed coin with unused retries.
4. Avoid repeating the same failed Mix many times in a row, because further attempts can use up more proof retries.

### Not enough makers or amount below maker minimum

**Why it happens:** The **order book** lists the offers of makers currently online. Each maker sets a minimum and maximum amount it will accept. On Mainnet, makers often require **0.002–0.003 BTC** (200,000–300,000 sats) or more, and some require higher amounts. If your Mix is below their minimum, or above what they can provide, those makers cannot join. A very large Mix may also find too few makers with enough liquidity. Velum needs the number of makers you selected (default **4**) and never lowers that number automatically. Signet has its own, often smaller, set of makers.

**How to fix it:**

1. Wait until Velum is fully synced and check **Settings → Status** to make sure Tor and JoinMarket are connected.
2. Check the Mix amount and its unit. If the amount is below the makers' minimum, try a larger amount that fits within the same pocket, or wait until that pocket has more coins. Do not combine pockets to reach a minimum. If the amount is very large, try a smaller one.
3. In **Expert Mode**, open the **Order Book** to see the current minimums, maximums, and fees.
4. If there are still not enough makers, wait and try again later when more makers are online.
5. If you prefer not to wait, change **Mix makers** in **Settings → Appearance**. You can choose a custom count from **2 to 20**. Fewer makers are easier to find and cost less, but give you a smaller anonymity set. Acknowledge the warning, then press **Preview fees** again.
6. If the order book itself is unavailable, sync again and retry once it loads. Velum blocks confirmation rather than mixing without an order book.

### Mix failed, maker timed out, or fee cap exceeded

**Why it happens:** A CoinJoin is a shared transaction that every participant must sign. Makers are independent computers connected over Tor. A maker may go offline, refuse the round, or respond too slowly. Your own computer sleeping, losing its connection, or closing Velum can also interrupt the round. If the round stops before the transaction is broadcast, the incomplete CoinJoin is discarded. **No coins were spent and no maker fee is paid for an incomplete CoinJoin.**

**Fee caps** stop Velum from paying unexpectedly high fees. On Mainnet, Velum limits maker fees to **0.2%** for relative fees and **500 sats** for absolute fees; on Signet the limits are **0.5%** and **1,000 sats**. If a maker asks for more than the allowed fee, or the fees change beyond what you approved, Velum stops instead of paying it.

**How to fix it:**

1. Read the Mix status and open **History**. If there is no new Mix transaction, the failed round did not spend your coins. If you see a transaction, or the status says **Outcome unknown**, wait for Velum to sync and check again before starting another Mix.
2. If a maker timed out or dropped out, wait a few minutes so that other makers are available. Keep Velum open and your computer awake and online.
3. If a fee cap was exceeded, wait and press **Preview fees** later, when other makers may be online or network fees may be lower. The maker fee caps are fixed safety limits.
4. If needed, adjust the Mix amount or lower the maker count in **Settings → Appearance**, keeping in mind that fewer makers reduce privacy. Review the new fee preview before confirming.
5. If repeated attempts fail, check the [PoDLE commitment failed](#podle-commitment-failed) steps, because each attempt can use a proof retry.

### Tor or Neutrino sync taking a long time

**Why it happens:** All of Velum's wallet traffic goes through **Tor**, which is slower than a direct connection. Velum's **Neutrino** light client downloads **compact block filters** and checks them locally, so it does not have to send your addresses to a server. The first sync, and the first scan of a restored wallet, take the longest. A full-history scan can take many hours on Signet or days on Mainnet over Tor.

**How to fix it:**

1. Leave Velum open and your computer awake. Watch the sync progress; if the percentage or block number is increasing, let it finish.
2. Check that your internet connection works. On hotel or public Wi-Fi, complete any network sign-in page first.
3. Open **Settings → Status** and check Tor, Neutrino, and JoinMarket. Some networks block Tor; trying another network can help confirm this. Velum will not switch to a direct connection if Tor fails.
4. If progress has stopped and a service shows an error, use **Settings → Stop backends**, then **Sync** with your password. You can also restart Velum.
5. Do not delete wallet files or runtime data to speed up syncing. Deleting sync data forces a long rescan.

### "Needs care" leftover coins and privacy warnings

**Why it happens:** When you mix or send only part of your coins, the remainder comes back as **change**. Leftover change from a Mix returns to the source pocket and is marked **"Needs care"**, because it did not become a mixed output and can still be linked to the coins you had before. Velum keeps these leftovers separate from mixed coins.

Velum warns you before combining mixed coins with unmixed coins or leftover change. Combining coins from **different pockets** is blocked entirely. Spending such coins together would publicly show that they belong to the same person.

**What to do:**

1. Open **Coins** and look at the label on each coin. A **"Needs care"** coin is still your bitcoin and can still be spent.
2. To handle a leftover, open that coin's **…** menu and choose to **Mix** it on its own or **Send** it on its own.
3. If a privacy warning appears in a preview, cancel and choose a different single coin or pocket unless you understand and accept the privacy loss.
4. To avoid creating small leftovers, use **Max** when you want to move the whole spendable amount.

### Why does History show an internal transfer?

**Label:** `⇄ Internal transfer`

**Why it happens:** If you use **Send** to move coins from one of your pockets to another, or to a fresh address in the same pocket, both sides of the transaction belong to your wallet. Velum labels this **⇄ Internal transfer** so you can tell it apart from a payment to someone else. The coins remain yours, minus the Bitcoin network fee.

A direct transfer is **not a Mix**. It creates a public on-chain link between the sending coin and the receiving address, even if the coins now appear in a different pocket. Moving mixed coins back into Pocket 0 can also mix their history with unmixed deposits, which is why Velum warns about it.

**What to do:**

1. If you meant to move the coins, wait for the transfer to confirm. Wait for **5 confirmations** before mixing the new coin.
2. If your goal is better privacy, use **Mix** or **Auto-Mix** to move coins to the next pocket instead. A CoinJoin combines your transaction with those of other participants, which a direct transfer does not do.
3. Use a direct transfer within the same pocket only when you need one, for example to refresh a coin whose PoDLE retries are used up.

### Other wallet shows only some of my pockets

**Why it happens:** Velum stores your five pockets as five separate BIP-84 accounts. Many wallets scan only the first account by default, so they show only Pocket 0. The other coins are not lost.

**How to fix it:**

1. Keep your original seed phrase and do not assume the missing balance is gone.
2. Check that the other wallet is on the correct network and uses **BIP-39** with **Native SegWit (BIP-84)**.
3. Import accounts `0'` through `4'` in Sparrow Wallet, Electrum, or a JoinMarket wallet, or restore the seed in Velum. Follow [Seed Recovery & Moving to Another Wallet](#seed-recovery--moving-to-another-wallet).

### Other common problems

**My transaction is stuck unconfirmed.** The network fee may have been low for current network conditions. Wait and check **History** rather than sending the same payment again, which could result in paying twice.

**A received payment does not appear.** Confirm the sender used the correct address and network, then sync Velum and check every pocket. Incoming external deposits appear after **1 confirmation** under Neutrino. If you restored a wallet with a birthday that is too recent, use **Settings → Rescan older history**.

**A coin will not send or mix.** Open **Coins**. The coin may be unconfirmed or **frozen**. Wait for confirmations, or choose **Unfreeze** from the coin's **…** menu if you froze it yourself. Fidelity Bonds must wait until their locktime expires.

**Confirm Send or Confirm Mix stays disabled.** The preview may be missing, expired, or out of date, or a required warning has not been acknowledged. Read the message under the button, fix the cause, create a new preview, acknowledge any warnings, and enter your password.

**I forgot my password.** Restore the wallet from your offline seed phrase and set a new password. If you have lost both the password and the seed phrase, nobody can recover the wallet.

---

## 22. Troubleshooting and FAQ

For step-by-step fixes to specific messages, see [Troubleshooting & Common Errors](#troubleshooting--common-errors).

Start every diagnosis the same way: check the **network** in the top bar, the **sync pill**, and **Settings → Status**. Most "wallet is broken" moments are a service still starting, a wrong-network wallet, or an unconfirmed transaction being impatient. Never "fix" a problem by entering your phrase anywhere except Velum's Recover form.

### Tor or backends will not start

*Symptoms:* stuck on "Preparing wallet", fail-closed banner, Status shows a component failed or restarting.

1. Give it a few minutes on first launch; Tor bootstrap and Neutrino filter sync are not instant, especially on slow connections.
2. Check your internet connection generally (in a browser). Velum needs Tor to reach the network; a captive portal (hotel/airport Wi-Fi login page) must be completed first.
3. Some networks block Tor. Try another network (for example a phone hotspot) to confirm. Velum will not fall back to clearnet — that refusal is the protection working.
4. Press **Settings → Status** and read which component failed. A port held by another program, or a missing runtime component, is named there in plain terms.
5. Try **Stop backends**, then **Sync** with your password, for a clean service restart. If startup failed at unlock, use the retry form's password prompt the same way.
6. Restart Velum, then Windows, if services remain stuck. Your wallet file and coins are unaffected by backend restarts.

Do not delete runtime data folders to "force" a fix unless support documentation for your exact error says so; chain/filter state deletion can mean a long resync, and wallet files must never be deleted as a troubleshooting step.

### Sync seems stuck, balance not showing

1. Confirm the sync pill eventually reaches **Synced**. First sync and restored-wallet scans take longest; the wallet scans all five pockets' receive and change chains.
2. Click the sync pill to refresh, or **Settings → Sync** with password.
3. Check you unlocked the right wallet on the right network. A Signet balance will never appear in a mainnet wallet.
4. For a restored wallet: was the phrase exactly right, English, 12/24 words, native SegWit, pockets 0–4, no BIP-39 passphrase? A passphrase wallet recovers empty here (Chapter 7). Also confirm you recovered on the network the phrase was created on.
5. If a specific payment is missing, check its confirmations with the sender and the address you gave them. Unconfirmed payments show as Unconfirmed once seen; a payment to an old reused address still arrives but may need a full sync to surface.

### Mix fails or finds no makers

- **"Coins need 5 confirmations":** wait for more blocks. Nothing is wrong.
- **Not enough usable makers / Confirm blocked:** the book is thin for your amount or maker count. Options: wait and preview again, mix a different (often smaller or rounder) amount, check the order book (Expert), or consciously lower maker count in Settings with the acknowledgement. Velum will not lower it for you.
- **Order book unavailable (mainnet):** confirmation is blocked rather than mixing blind. Check Status, Sync, and retry when the watcher is back.
- **Maker fee above limit:** a maker's fee exceeded JoinMarket's caps. Preview again later when other makers are online.
- **Round fails midway:** normal JoinMarket weather (a maker dropped out). Coins remain yours; no maker fee is paid for an incomplete CoinJoin. Preview and retry.
- **Privacy-proof (PoDLE) tries low:** wait; the budget refills with time and confirmations.
- Keep the PC awake and Velum open during a Mix; sleep and closure abort rounds.

### Wrong network

- Created a mainnet wallet meaning Signet (or the reverse)? Do not fund it. Create the correct wallet separately; keep or ignore the mistaken empty one. A wallet's network cannot be changed.
- Recovered and balance is zero? Most often the phrase was recovered on the wrong network. Recover again under a new name with the correct network and compare.
- Address refused in Send? The destination is probably for another network (`bc1…` vs `tb1…`). Get the correct-network address from the recipient; never try to "convert" an address yourself.
- Daemon-network verification refused an operation? Sync with password to align services to your wallet's network, then retry. This refusal prevented a cross-network mistake.

### Forgot password vs lost phrase

| Situation | Outcome |
| --- | --- |
| Forgot password, have phrase | Recover from phrase (Chapter 7), set a new password. Coins safe. |
| Have password and wallet file, lost phrase | Wallet still works today, but any PC loss is total loss. Immediately create a new wallet, back up its phrase properly, and move coins there (through a Mix). |
| Forgot password, lost phrase | Coins are unrecoverable. Nobody can reset them. Beware anyone offering recovery for a fee — that is a scam layered on a loss. |
| Phrase may have been seen/copied | Treat as compromised: new wallet, move coins promptly (Chapter 6). |

There is no password hint, reset email, or support override. That is the price and the point of self-custody.

### Fee too low / transaction stuck unconfirmed

Velum sets the network fee when a transaction is built and has no custom fee-rate or fee-bump control in this version. If a send stays Unconfirmed during a busy period:

- Wait. Mempool backlogs clear; most transactions confirm eventually. Check activity status rather than re-sending — re-sending risks paying twice if both confirm.
- Tell the recipient the txid from the result screen/activity so they can see it is broadcast and pending.
- For future sends, avoid broadcasting large, urgent payments at peak fee times when you can; Mix likewise when fees are calm.
- An unconfirmed *receive* is the sender's fee choice; ask them to check their wallet's fee-bump options. Your coins become spendable (and mixable at 5 confirmations) once it confirms.

### Address not credited / payment missing

1. Verify the exact address the sender paid, character by character, against the address Velum showed (including pocket and network).
2. Confirm the sender actually broadcast, and how many confirmations the transaction has. Unconfirmed ≠ arrived for spending purposes.
3. Sync, then check activity and the pocket you expected. Coins received into a non-zero pocket appear there, not in Pocket 0.
4. If you requested many addresses without receiving, heed the gap-limit warning (Chapter 12): sync fully and use requested addresses before asking for more.
5. If the sender paid a wrong address that is not yours, Velum cannot retrieve it. Only the holder of that address's keys can return it.

### Frozen coin will not spend

Frozen coins are excluded from Available and refused by Send/Mix. Press **Unfreeze** on the coin in the Coins screen. If Velum reports only a local unfreeze applied, Sync and check again; JoinMarket's view is authoritative once connected. A coin frozen defensively after sync (unknown freeze state) usually clears on the next good sync.

### "Preview required" / Confirm stays disabled

You changed something after previewing, the preview expired (about 10 minutes), a block exists, or a privacy acknowledgement is unticked. Read the preview area, fix the cause, press **Preview** again, then enter the password and confirm. This friction is confirm-matches- execution working as designed.

### Offer will not start or nobody picks my offer

- Offer needs Expert mode, synced services, confirmed unfrozen balance, and your password each session. It never auto-starts.
- Check minimum size: balances or taker amounts below your min size cannot join. Defaults (relative fee 0.00002, min 100,000 sats) are the unremarkable, pickable choice; distinctive fees get filtered or skipped.
- Quiet periods mean few takers. Uptime is the maker's main lever; earnings are irregular by nature (Chapter 16).

### How to get help safely

- Describe: network, Easy/Expert, screen, buttons pressed, expected vs actual, exact error text, and Status summary. Practice-network screenshots are ideal.
- **Never share:** recovery phrase, password, private keys, or a screenshot showing them. No legitimate helper needs them, ever.
- Be wary of unsolicited "support" contacting you, and of any download offered as a fix. Only install verified releases (Chapter 3).
- Remember beta reality: a clear, reproducible report — especially from Signet — is the fastest route to a fix.

### FAQ

**Is Velum really free?** Yes. Zero project fees, always 0 sats in the app. Network fees go to miners; maker fees go to makers. Velum is a strictly non-commercial project and solicits no donations.

**Do I need to run a node or install Tor/JoinMarket myself?** No. The installer bundles Tor, Neutrino, and JoinMarket and manages them.

**Can Velum or anyone freeze or reverse my coins?** No. Keys are on your device; confirmed Bitcoin transactions are irreversible. That also means mistakes cannot be undone — previews and verification matter.

**What if my PC dies?** Recover from your phrase on a new PC (Chapter 7). Without the phrase, coins are gone.

**12 or 24 words?** Either. Twelve is the default and easier to back up accurately; twenty-four is available. Backup quality matters more.

**Why five pockets?** JoinMarket's mixdepth model: enough separation for repeated mixing without unmanageable fragmentation. Pocket 4 mixes back to Pocket 0.

**Why will Velum not let me merge pockets "just this once"?** Because that merge publicly links the pockets and undoes mixing, permanently. The block has no override on purpose.

**Why 4 makers?** A balanced anonymity set at balanced cost. You may choose 2–20, consciously, with an acknowledgement away from 4.

**Can I mix on mainnet now?** Yes, in this beta, behind the same protections as Signet. Start small; practice first.

**Does Velum show dollar prices?** No. Fetching prices would leak network information; balances are BTC/sats.

**Hardware wallet / multisig / Lightning?** Not in this build. See the roadmap for directions, without dates or promises.

---

## 23. Glossary A–Z

**Address** — A string (mainnet `bc1q…`, practice `tb1q…`) you share to receive bitcoin. Fresh address for every payment; never reuse.

**Anonymity set** — The group of possible owners an observer must consider for a mixed coin. More makers generally means a larger set.

**Argon2id** — The deliberately expensive key-derivation function that turns your password into the wallet-file encryption key.

**Auto-lock** — Automatic locking after 15 minutes idle (bounded deferral during active Mix/Offer/Send; lock manually if an operation stalls or its outcome is unknown).

**Available balance** — Confirmed, unfrozen, spendable coins. Total balance also counts unconfirmed and frozen coins.

**BIP-39** — The standard for recovery phrases (English 12/24 words in Velum) and the optional passphrase Velum does not yet accept on recover.

**BIP-84** — The derivation standard for native SegWit (`bc1q…`) accounts; Velum pockets are BIP-84 account indices.

**Block / blockchain** — Blocks bundle transactions roughly every 10 minutes; the blockchain is the public, append-only record of all of them.

**Bond (fidelity bond)** — Coins a maker time-locks as a good-behavior deposit; bonded makers are preferred in taker selection.

**Change** — The remainder returned to you when selected coins exceed payment + fee. In Velum it returns to the same pocket and is labeled "Needs care" when linkable to before.

**ChaCha20-Poly1305** — The authenticated encryption protecting the wallet file; tampering breaks decryption.

**CoinJoin** — A shared transaction combining several people's coins into equal outputs, reducing linkability between inputs and outputs.

**Coin control** — Choosing exactly which UTXOs a payment spends (Expert, Coins screen).

**Confirmation** — Inclusion in a block (1), plus each block after. Mix requires 5; unconfirmed coins cannot be spent.

**Daemon** — A background service. Velum manages Tor, Neutrino, JoinMarket (`jmwalletd`), and the order-book watcher as local daemons.

**Dust** — Change so tiny it would cost more to spend than it is worth; Velum folds it into the network fee and says so.

**Easy mode** — Default guided interface; unsafe merges blocked.

**Expert mode** — Full controls: Offer, order book, coin-control checks, custom maker fields; warnings require acknowledgement.

**Fail-closed** — Stopping rather than proceeding unsafely: no Tor, no network action; mismatched daemon network, no operation.

**Fee, maker** — Paid by a Mix taker to each maker. Disclosed with a worst-case cap before confirming.

**Fee, network** — Paid to Bitcoin miners for block space. Velum takes none of it.

**Fee, project/operator** — Velum's cut: always 0 sats.

**Fidelity bond** — See Bond.

**Frozen coin** — A coin barred from spending/mixing until unfrozen (Coins screen → Unfreeze).

**Gap limit** — How many upcoming addresses per pocket Velum watches (20). Requesting far ahead triggers a warning.

**Hygiene** — Coin-handling discipline: pocket separation, fresh addresses, leftover care. Privacy check reports hygiene findings.

**JoinMarket** — The marketplace/protocol organizing CoinJoins between takers and makers over Tor.

**Leftover / Needs care** — Change that did not go through a CoinJoin and remains linkable. Mix separately or spend alone; never merge with cleaner coins.

**Light client** — Wallet sync without the full blockchain. Velum uses Neutrino compact block filters.

**Mainnet** — The real Bitcoin network, real funds. Explicit confirmation required to create/recover a wallet on it.

**Maker** — A JoinMarket participant offering coins for others' CoinJoins, earning maker fees. In Velum: Offer (Expert).

**Max / sweep** — Spending/mixing the whole usable pocket or coin set minus fees. Only the Max button sweeps; a typed 0 does not.

**Mempool** — The waiting area of unconfirmed transactions. Busy mempool = slower, dearer confirmations.

**Mix** — Velum's CoinJoin action as taker; coins move to the next pocket, leftovers stay marked "Needs care".

**Mixdepth** — JoinMarket's name for a Privacy Pocket (MD0–MD4 in Expert mode).

**Native SegWit** — Modern address type (`bc1q…` / `tb1q…`) Velum uses for all pockets.

**Neutrino** — Compact-filter light-client protocol; private sync without a full node or address-revealing server.

**Offer** — Maker mode: offering liquidity for fees, opt-in per session, Expert only, never auto-starts.

**Order book** — Live list of maker offers (fees, sizes, bonds), viewed in Expert mode; view-only.

**Pocket (Privacy Pocket)** — One of five separated coin groups (0–4). Spend from one at a time; pockets never merge.

**PoDLE** — JoinMarket's privacy-preserving anti-spam proof; preview may show remaining tries for the scarcest coin.

**Preview-bound confirmation** — Confirm must match the previewed snapshot exactly, or re-preview. What you approved is what executes.

**Private key** — Secret number authorizing spending. Derived from your phrase; never leaves the device; never share anything equivalent.

**Recovery phrase** — 12/24 English words encoding the master secret. The wallet in word form. Offline backup only; never share.

**Regtest** — Local developer testing network; worthless self-made coins.

**Satoshi (sat)** — Smallest Bitcoin unit; 100,000,000 sats = 1 BTC.

**Signet** — Public practice network with worthless test coins; recommended rehearsal space.

**Sweep** — See Max.

**Sync** — Refreshing services, chain state, coins, balances, and activity; needs your password; aligns daemon network.

**Taker** — The JoinMarket participant who initiates and pays for a CoinJoin. In Velum: Mix.

**Testnet** — Older public practice network; worthless test coins.

**Tor** — Relay network hiding connection origin. Velum routes through it by default and fails closed without it.

**Txid** — Transaction identifier; your receipt for looking a payment up and sharing status (sharing a txid reveals that transaction publicly — share deliberately).

**UTXO (coin)** — One unspent transaction output: a single chunk of bitcoin from one past transaction, shown per pocket on the Coins screen.

**Wallet file** — The encrypted `<name>.wallet` file on your PC (Argon2id + ChaCha20-Poly1305, format v2). Useless without the password; replaceable with the phrase.

---

*End of manual. Practice on Signet, back up your phrase, mix with discipline, and start small on mainnet. Welcome to private Bitcoin.*

---

## 24. Building Velum Wallet From Source

Most people should simply download the installer and verify it
(Chapter 3). Building from source is for developers, auditors, and
the curious who want to check that the app matches the published
code, or who want to contribute. It is a Windows build: the GUI uses
WebView2 and the installer is NSIS, so cross-compiling from Linux is
not supported.

> [!WARNING]
> A build you make yourself is for your own testing. Do not hand an
> unsigned, self-built installer to other people as "Velum Wallet",
> and do not put real coins in any build until the test suites pass
> and you have practiced on Signet.

### What you need

- **Git**, to clone the repository.
- **Rust** via rustup. The exact toolchain is pinned in
  `rust-toolchain.toml` at the repository root (currently `1.100.1`);
  rustup installs it on first use. Release builds never float on
  `stable`.
- **MSVC Build Tools** / the Visual Studio C++ workload.
- **WebView2** Evergreen Runtime (usually preinstalled on
  Windows 10/11). The installer bundles the offline WebView2
  installer, so installing downloads nothing.
- **Tauri CLI 2** for installer builds:
  `cargo install tauri-cli --version "^2"`.
- **Node.js** for the UI tests and **Python 3** for the script tests.
- A **VPN/proxy for downloads** — the fetch scripts refuse to run
  without one.

### Steps

1. Clone the repository and enter it:

   ```powershell
   git clone <repository-url> velum-wallet
   cd velum-wallet
   ```

2. Set your proxy and fetch the Tor and Neutrino runtimes into
   `runtime\bin`:

   ```powershell
   $env:HTTPS_PROXY = "http://127.0.0.1:8080"
   $env:HTTP_PROXY  = "http://127.0.0.1:8080"
   $env:ALL_PROXY   = "socks5h://127.0.0.1:9050"
   .\scripts\fetch-runtimes.ps1 -All
   ```

   Adjust the proxy addresses to your own setup. Verify downloads
   against the repository-pinned hashes/signatures — a checksum from
   the same origin as the binary proves nothing.

3. Assemble the portable JoinMarket runtime **offline** from pinned
   inputs. Unset the proxy variables first; the script refuses to run
   with them set:

   ```powershell
   Remove-Item Env:HTTPS_PROXY, Env:HTTP_PROXY, Env:ALL_PROXY
   .\scripts\assemble-jmwalletd-runtime.ps1 `
       -ExpectedPinnedInputsSha256 <digest recorded in the repo>
   ```

4. Run the supply-chain gate, stage the installer payload, and build
   the NSIS installer:

   ```powershell
   .\scripts\check-supply-chain.ps1
   .\scripts\stage-windows-installer-runtime.ps1
   cd apps\windows-gui
   cargo tauri build -- --locked
   ```

   The installer appears in
   `apps/windows-gui/src-tauri/target/release/bundle/nsis/`.
   Staging is fail-closed and writes `PAYLOAD-MANIFEST.sha256` over
   every staged file; the stage script's `-Build` mode also enforces
   the offline-WebView2 and no-MSI gates.

5. For a development build instead, from the repository root:
   `cargo build -p privacy-wallet-gui`, then
   `cargo run -p privacy-wallet-gui`.

### Run the tests

```powershell
cargo test -p wallet-core
python3 -m unittest discover -s scripts -p 'test_*.py'
node --test apps/windows-gui/ui/test/*.test.mjs
```

All three suites — Rust, Python, and UI JavaScript — should pass.
The deeper engineering notes live in `docs/WINDOWS_INSTALLER.md`,
`docs/BACKENDS.md`, and `apps/windows-gui/README.md` in the
repository. If you find a problem, report it with practice-network
examples only — never a real recovery phrase, password, or personal
information.

## License & Disclaimer

**Non-commercial open-source software:** Velum Wallet is strictly free, non-commercial, independent open-source software. It is not a company and provides no commercial service. The project collects no fees or commissions and solicits no donations. Bitcoin network fees are paid to miners, and optional JoinMarket maker fees are paid directly between peers.

**Non-custodial local software:** Velum Wallet is a non-custodial desktop interface that runs locally and connects to the decentralized JoinMarket protocol. The project operates no central coordinator and no hosted servers for the wallet. The project and its contributors have no access to or control over users' keys or funds.

**No warranty or liability:** This software is provided "AS IS", without warranty of any kind, express or implied, and without liability of any kind. To the maximum extent permitted by applicable law, the authors, contributors, and copyright holders are not liable for any claim, damages, or loss, including loss of Bitcoin or other funds, arising from or in connection with the software or its use.

**User responsibility:** Users are solely responsible for safeguarding their recovery seed phrase, wallet files, backups, and passwords; for verifying the integrity and authenticity of the software before installing or using it; and for ensuring that their use complies with all applicable local laws and regulations. The software is intended for lawful use to protect ordinary financial privacy and Bitcoin fungibility.

# GUI command surface

Thin Tauri commands over `wallet_core::GuiSession`. Beginner **Mix** (JoinMarket
taker CoinJoin) is available after unlock on Signet when backends are ready.
**Offer liquidity (Maker)** is a separate opt-in (same keys; per-session; never
auto-starts on unlock or launch). Send broadcasts through JoinMarket direct-send after a preview-bound confirmation.

## Errors

Older commands reject with a plain string. Newer ones reject with an object:

```json
{ "kind": "hygiene", "code": "cross_mixdepth_merge", "message": "…",
  "hygiene": { "code": "…", "severity": "block", "message": "…",
               "mixdepths_involved": [0, 2], "subjects": [] },
  "retryable": false, "fail_closed": false }
```

`kind`: `hygiene`, `tor_required`, `port_in_use`, `backend_unavailable`,
`wallet_locked`, `invalid_input`, `storage`, `internal`. Messages never contain
seed words, passwords, tokens, file paths, loopback URLs, or daemon response bodies; upstream errors are mapped to coarse kinds.

## Commands

| Command | Returns | Notes |
| --- | --- | --- |
| `session_status` | `SessionStatus` | Secret-free: `wallet_exists`, `unlocked`, `wallets[]`, `selected_wallet`, and network from the unlocked session or the selected file header. Drives first-run / chooser / locked / unlocked UI. |
| `list_wallets` | `WalletListEntry[]` | Local `*.wallet` names with optional public network peek. |
| `select_wallet(name)` | `SessionStatus` | Chooses which wallet to unlock (must exist; lock first if another is open). |
| `clear_wallet_selection` | `SessionStatus` | Returns to the chooser without deleting files. |
| `lock_wallet` | `SessionStatus` | Drops in-memory wallet state, clears selection, releases the JoinMarket session (failure is surfaced as `lock_warning`, never silent). UI must clear any displayed seed phrase and the recover textarea on lock. Idle auto-lock defaults to 15 minutes. |
| `create_wallet` | `CreateResult` | Optional `name` (default `default`). Refuses while another wallet is unlocked, if that name exists, or for reserved names (`privacy-wallet`, Windows device names). Password ≥12 chars, not common/blocklisted. Includes recovery phrase once plus master `fingerprint`; UI must require backup confirmation and auto-hide/clear the phrase. |
| `recover_wallet` | `WalletSummary` | Optional `name`. `overwrite=true` only required when that named file already exists. Refuses while unlocked. Show the restore-compatibility notice first (English 12/24, BIP-84, mixdepths 0–4; BIP-39 passphrase opens a different wallet unless entered). Summary carries `fingerprint` to confirm the expected wallet. Clear the phrase field after recover, success or failure. |
| `unlock_wallet` | `WalletSummary` | Optional `name` (or previously selected). Refuses while another wallet is unlocked. `network` is the wallet's actual network, never a UI default. Legacy v1 files upgrade to the authenticated v2 format on unlock. Passphrase wallets reject with code `passphrase_required` until the BIP-39 passphrase is supplied. |
| `list_coins_by_mixdepth` | `CoinListView` | One list per mixdepth (empty ones included), rows carry chain (`receive`/`change`), index, derivation path, reuse flag, notes. `synced=false` until a sync ran. |
| `new_receive_address(mixdepth)` | `ReceiveAddressInfo` | Allocates a never-shown address and persists the index **before** returning it; rolls back if the write fails. May carry a gap-limit warning. |
| `receive_address(mixdepth)` | `string` | Legacy peek; does not consume the address. |
| `check_spend(utxo_ids)` | `SpendCheck` | Dry-run validation: cross-mixdepth merge, frozen, unknown ids are `blocks`; unconfirmed and partial-reuse spends are `warnings`. |
| `preview_send(destination, amount_sats, mixdepth, utxo_ids?, mode?, fee?)` | `SendPreview` | Hygiene + destination checks for a direct payment. No broadcast. Easy mode blocks leftover/cleaner merges; Expert surfaces warnings that need ack. Follows wallet network (no Mix Mainnet guard). |
| `start_send(password, destination, amount_sats, mixdepth, utxo_ids?, mode?, privacy_ack?, fee?)` | `SendBroadcastResult` | Confirm must match the server-side `preview_send` snapshot exactly (destination, amount, pocket, coins, mode, coin-cache version) or it rejects with code `preview_required`. Single-flight vs Mix/Maker/Sync; daemon network strictly verified against the wallet network. Unlocks JM for this call only, then `POST .../taker/direct-send` with the preview-resolved inputs. A lock during broadcast still returns the txid. |
| `hygiene_report` | `HygieneReport` | Address-reuse warnings and mixdepth mismatches for the last sync. |
| `backend_status` | `BackendStatus` | Tor / Neutrino / jmwalletd state, restart counters, `fail_closed`, `summary`. |
| `sync_wallet(password)` | `SyncReport` | Scans receive and change chains of every mixdepth (gap limit 20), advances and persists indices, caches coins for the views above. |
| `preview_mix(mixdepth, amount_sats, counterparties?, utxo_ids?)` | `MixPreview` | Confirm-panel preview: single-mixdepth / sweep selection, destination label (next mixdepth), **maker-fee disclosure**, and a **localhost order-book summary** (matching makers / fee band / optional offer details). Does not allocate an address or POST a CoinJoin. Fails closed if wallet locked, Tor blocked, Neutrino not ready, or jmwalletd not ready. Order-book fetch is best-effort: unavailable → explicit empty state, never invented offers. Default makers stay 4 (not auto-reduced). |
| `start_mix(password, mixdepth, amount_sats, counterparties?, utxo_ids?)` | `MixStartResult` | Confirm must match the server-side `preview_mix` snapshot (amount after sweep-fitting is never re-fit at confirm) or it rejects with code `preview_required`. Single-flight; daemon network strictly verified; Mainnet allowed in the Mainnet beta build via the single `mix_network_guard` switch. Password unlocks JoinMarket for **this call only**. |
| `mix_status` | `MixStatusView` | Simple idle / running / complete / failed / cancelled poll (no progress view). |
| `stop_mix` | `MixStatusView` | Requests `taker/stop` when a JM session exists. |
| `maker_explainer` | `string` | Plain-language opt-in copy for Offer liquidity (no daemon call). |
| `maker_status` | `MakerStatusView` | Idle / starting / offering / stopping / failed. Polls JM `session.maker_running` when a token exists; never invents offering. |
| `start_maker(password, overrides?)` | `MakerStatusView` | `POST .../maker/start` after opt-in. Single-flight; daemon network strictly verified; Mainnet allowed in the Mainnet beta build. Backend `preview_maker(overrides)` binds confirmation to the previewed offer, and the UI calls it (show preview, then enable Confirm) so enforcement is always active. Password for this call only. Never auto-starts. |
| `stop_maker` | `MakerStatusView` | `GET .../maker/stop` when a JM session exists. |

Sync results are session-only; coins are not written to disk.

## Mix (taker) — Wallet screen

After unlock, **Mix** is the primary action. The dashboard panel:

- Previews JoinMarket **taker-to-maker** fees (illustrative band + clear copy that fees are paid to makers, not this project; project fee is always 0 sats)
- Confirms with the wallet password (session-only; not stored for Mix auto-start)
- Shows a simple start / result / error state (`mix_status`); no CoinJoin progress animation yet
- Refuses Mainnet; requires jmwalletd + Neutrino ready

## Offer liquidity (Maker) — Wallet screen

After unlock, **Offer** is a secondary action (Mix stays primary). The panel:

- Explains opt-in clearly (earn maker fees; coins stay under user control; never auto-starts)
- Easy: Offer / Stop with safe JM defaults and plain status
- Expert: denser fee/offer fields with a privacy acknowledgement when defaults change
- Uses `maker/start` + `maker/stop`; role is **per-session only**
- Refuses Mainnet and down backends the same way Mix does; refuses zero-fee / non-zero txfee contribution

## Coins screen (read-only)

The WebView UI (`apps/windows-gui/ui/`) renders these commands through
`coins-view.js` helpers:

- Per-mixdepth panels (empty ones stay visible; never merged)
- Hygiene report panel (reuse, mixdepth mismatch, gap-limit)
- Backend status banner (`fail_closed` styling)
- Dry-run spend check on checkbox selection (shows `cross_mixdepth_merge` etc.)
- New receive address per mixdepth (may show a gap-limit warning)

Coins keeps a dry-run selection check. Real payments use **Send** on Wallet (direct)
or **Mix** (CoinJoin). Both keep cross-mixdepth merges blocked.


## Backend hooks the Tauri/UI layer must wire

- `auto_lock_if_idle()` on a timer and on OS suspend/lock; clear displayed
  seed phrase + recover textarea whenever a lock is reported.
- `preview_maker(overrides)` before enabling Maker Confirm.
- Passphrase entry for recover/unlock (`recover_wallet_named_with_passphrase`,
  `unlock_wallet_with_passphrase`) and the restore-compatibility notice.
- `confirm_mnemonic_backup(typed_phrase)` for backup re-entry after create.
- `change_password(old, new)` rotates the local file only until the daemon
  client exposes a change-password endpoint; show its `warning` verbatim and
  do not present it as a full rotation.
- Bridge input limits are enforced in the session (utxo ids ≤1000/≤80 chars,
  destination ≤128, mnemonic ≤512, password ≤1024); mirror them in Tauri
  argument handling. Scope `shell:allow-open` to the single project URL (or
  drop the plugin) and consider `withGlobalTauri: false` in Tauri config.
- Amount parsing must be strict in the UI (no comma/exponent/hex/sign
  coercion); sweep is only the explicit Max control. The backend binds
  confirm to the previewed amount/sweep flag, so a parse failure after
  preview cannot silently become a sweep, but the preview itself must show
  the true amount.

## UX v2 backend additions

All parameters below are optional/additive; existing calls keep working
unchanged. Rust argument names are shown; from JS use Tauri's camelCase
mapping (`target_mixdepth` → `targetMixdepth`, `hide_amounts` →
`hideAmounts`; single-word names like `birthday`, `fee`, `enabled`
are unchanged). JSON struct fields stay snake_case as shown.

### Wallet birthday / scan window (recovery + scan further back)

`recover_wallet(password, mnemonic, network, overwrite, name?, birthday?)`
where `birthday` is one of:

```json
{ "kind": "last_7_days" }
{ "kind": "last_30_days" }
{ "kind": "last_6_months" }
{ "kind": "custom_date", "date": "2025-01-31" }
{ "kind": "custom_height", "height": 800000 }
{ "kind": "full_history" }
```

Presets resolve against the Neutrino tip at first sync (144 blocks/day
plus a 150-block safety margin, clamped to the network floor: Mainnet
481824, Signet 1). The choice is stored as a pending scan scoped to
that wallet name + network only, applied as the JoinMarket
`scan_start_height` override for the recovery sync, persisted as the
wallet `birthday_height` once resolved, and cleared (override removed,
daemon restarted without it) after a clean recovery scan. A crash
mid-recovery resumes the same pending scan; it never applies to
another wallet. `WalletSummary` gains `birthday_height`,
`scan_start_height`, `recovery_scan_pending`; `SessionStatus` gains
`birthday_height`, `recovery_scan_pending`, `notifications_enabled`,
`hide_amounts`.

`rescan_older_history(password, birthday)` → `{ scan_start_height,
previous_birthday_height, report }`. Widen-only: the new start height
must be strictly earlier than both the stored birthday and the last
completed scan start, or it is refused with a plain message. Requires
a prior sync (tip known). Same pending-scan lifecycle as recovery.

### Sync progress

`sync_progress()` → `{ phase, in_progress, percent, current_height,
start_height, target_height, blocks_per_sec, eta_seconds,
elapsed_seconds, message }`. `phase` is `starting`,
`downloading_filters`, `scanning_history`, `idle`, or `error`.
`percent`/`eta_seconds` are `null` when no honest figure exists
(never invented). Cheap to poll (~1s) during sync; does not touch the
idle auto-lock timer and never starts a scan. `message` is
banner-ready and contains no paths.

### Incoming (unconfirmed) balances

`WalletBalanceView.incoming_sats` (wallet total) and per pocket
`mixdepths[].incoming_sats` / `incoming_coin_count`; `CoinListView`
gains `incoming_sats` and per pocket `incoming_sats`,
`incoming_coin_count` (frozen stays separate in `frozen_sats`).
Incoming = unconfirmed and not frozen.

### Notifications

`set_notifications_enabled(enabled)` → `bool` (default on; UI persists
the preference and mirrors it on load). `set_hide_amounts(hide_amounts)`
→ `bool` mirrors the UI hide-amounts preference so tray text omits
amounts exactly when the UI does. Balloons show on the existing tray
icon for incoming received/confirmed, sent, Mix started/finished, and
Auto-Mix round started/finished. First observation after unlock/lock/
wallet switch only seeds a baseline (no replay); events dedupe by
txid/transition; text never contains addresses, txids, wallet names,
or pocket numbers.

### Send network fee

`preview_send(..., fee?)` / `start_send(..., fee?)` where `fee` is:

```json
{ "kind": "economy" }
{ "kind": "normal" }
{ "kind": "fast" }
{ "kind": "custom", "sat_per_vb": 1.5 }
```

Absent `fee` keeps the previous daemon-default behaviour exactly.
Economy/Normal/Fast map to JoinMarket `txfee` confirmation targets
12/3/1 blocks; custom maps to `txfee = round(sat_per_vb * 1000)`
sat/kvB (minimum 1.001 sat/vB, maximum 200 sat/vB). The fee choice is
bound into the preview snapshot: changing it after preview rejects
with `preview_required`, like an amount edit. `SendPreview` gains
`fee_option` (`default|economy|normal|fast|custom`), `fee_txfee`,
`fee_block_target`, `fee_rate_milli_sat_vb`, `estimated_fee_sats`,
`fee_warning`. Preset estimates use a documented static basis
(1/2/5 sat/vB); the final fee is set by the daemon at send time and
verified against the existing caps (200 sat/vB, 2,000,000 sats).
Sweep and dust-change handling use the estimated fee.
`SendBroadcastResult` gains `fee_option`, `fee_txfee`.

### Auto-Mix schedule + target pocket

`tumbler_create_plan(parameters?, force, target_mixdepth?)`.
`parameters.schedule_preset` is `standard` | `faster` |
`maximum_privacy` (expands to real schedule parameters; explicit
fields win; the preset name itself is never sent to the daemon).
`target_mixdepth` optionally chooses the pocket the plan sweeps into
(default final pocket); the destination is still a fresh unused
wallet-owned address allocated in wallet-core, never user-typed.

### Order book freshness

`browse_orderbook()` always performs a fresh live read (no cache).
`OrderbookBrowseView` gains `fetched_at_unix_seconds` and
`snapshot_timestamp` (watcher snapshot time when provided).

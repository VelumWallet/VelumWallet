/**
 * UX v2 render-module tests: birthday picker, scan progress, incoming
 * pockets, Coins/Activity redesign + context menus, Easy/Expert,
 * notifications pref, fee selector, maker-warning adjacency, Mix and
 * Auto-Mix structure/animation, orderbook refresh, Send sections +
 * broadcast modal, History view.
 * Run: node --test apps/windows-gui/ui/test/ux-v2-render.test.mjs
 */
import assert from "node:assert/strict";
import { createRequire } from "node:module";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { test } from "node:test";

const require = createRequire(import.meta.url);
const uiDir = join(dirname(fileURLToPath(import.meta.url)), "..");
const SetupView = require(join(uiDir, "setup-view.js"));
const DashboardView = require(join(uiDir, "dashboard-view.js"));
const CoinsView = require(join(uiDir, "coins-view.js"));
const TumblerView = require(join(uiDir, "tumbler-view.js"));
const OrderbookView = require(join(uiDir, "orderbook-view.js"));
const UiPrefs = require(join(uiDir, "ui-prefs.js"));
const FormHelpers = require(join(uiDir, "form-helpers.js"));
const ContextMenu = require(join(uiDir, "context-menu.js"));
const HistoryView = require(join(uiDir, "history-view.js"));

const TXID = "a".repeat(64);
const TXID2 = "b".repeat(64);

/* ---------- 4.1 Recover birthday picker ---------- */

test("birthday picker renders choices, default 6 months, helper, full warning", () => {
  const r = SetupView.renderBirthdayPicker({});
  assert.match(r.html, /When did you first use this wallet\?/);
  assert.match(r.html, /Last 7 days/);
  assert.match(r.html, /Last 30 days/);
  assert.match(r.html, /data-birthday-choice="6m" checked/);
  assert.match(r.html, /Custom date or block height/);
  assert.match(r.html, /Full history \(slowest\)/);
  assert.match(r.html, /choosing too late can hide older coins/);
  assert.doesNotMatch(r.html, /birthday-full-warning/);
  const full = SetupView.renderBirthdayPicker({ choice: "full" });
  assert.match(full.html, /id="recover-birthday-full-warning"/);
  assert.match(full.html, /many hours on Signet, or days on Mainnet/);
  const custom = SetupView.renderBirthdayPicker({ choice: "custom", mode: "easy" });
  assert.match(custom.html, /id="recover-birthday-date"/);
  assert.match(custom.html, /expert-only[^>]*>Or block height|Or block height/);
  const expert = SetupView.renderBirthdayPicker({ choice: "custom", mode: "expert" });
  assert.doesNotMatch(expert.html, /birthday-field expert-only/);
});

test("birthday conversion: presets, custom date margin, height, clamping, floors", () => {
  const tip = 900000;
  assert.equal(SetupView.birthdayStartHeight({ choice: "7d", network: "bitcoin", tipHeight: tip }), tip - 1008);
  assert.equal(SetupView.birthdayStartHeight({ choice: "30d", network: "signet", tipHeight: tip }), tip - 4320);
  assert.equal(SetupView.birthdayStartHeight({ choice: "6m", network: "bitcoin", tipHeight: tip }), tip - 26280);
  assert.equal(SetupView.birthdayStartHeight({ choice: "full", network: "bitcoin", tipHeight: tip }), 481824);
  assert.equal(SetupView.birthdayStartHeight({ choice: "full", network: "signet", tipHeight: tip }), 1);
  // No tip yet: caller stores the choice and resolves later.
  assert.equal(SetupView.birthdayStartHeight({ choice: "7d", network: "signet" }), null);
  // Custom date subtracts a 1-day + 6-block safety margin.
  const now = Date.parse("2026-01-31T00:00:00Z");
  const h = SetupView.birthdayStartHeight({
    choice: "custom", customDate: "2026-01-01", network: "bitcoin", tipHeight: tip, now,
  });
  assert.equal(h, tip - 30 * 144 - 144 - 6);
  assert.equal(SetupView.birthdayStartHeight({
    choice: "custom", customHeight: "800000", network: "bitcoin", tipHeight: tip,
  }), 800000);
  // Clamped to floor, never 0 on Mainnet.
  assert.equal(SetupView.birthdayStartHeight({ choice: "6m", network: "bitcoin", tipHeight: 490000 }), 481824);
});

test("birthday validation rejects bad custom input", () => {
  assert.equal(SetupView.validateBirthday({ choice: "custom" }).ok, false);
  assert.equal(SetupView.validateBirthday({ choice: "custom", customHeight: "abc" }).ok, false);
  assert.equal(SetupView.validateBirthday({ choice: "custom", customHeight: "100", network: "bitcoin" }).ok, false);
  assert.equal(SetupView.validateBirthday({
    choice: "custom", customHeight: "999999", network: "signet", tipHeight: 900000,
  }).ok, false);
  assert.equal(SetupView.validateBirthday({
    choice: "custom", customDate: "2999-01-01", now: Date.parse("2026-01-01T00:00:00Z"),
  }).ok, false);
  assert.equal(SetupView.validateBirthday({ choice: "full" }).warning.length > 0, true);
  const recover = SetupView.validateRecover({
    network: "signet", password: "a long enough phrase", mnemonic: Array(12).fill("word").join(" "),
    birthday: { choice: "custom" },
  });
  assert.equal(recover.ok, false);
  assert.ok(recover.errors.some((e) => /custom date/.test(e)));
});

/* ---------- 4.2 Scan progress ---------- */

test("scan progress determinate: percent, blocks, ETA, no fake detail", () => {
  const r = DashboardView.renderLoadingBar({
    title: "Starting wallet services",
    progress: {
      phase: "scan", percent: 42, current_height: 275300, target_height: 336166,
      eta_seconds: 360, in_progress: true,
    },
  });
  assert.equal(r.determinate, true);
  assert.equal(r.percent, 42);
  assert.match(r.html, /Scanning blockchain history… 42%/);
  assert.match(r.html, /Block 275,300 of 336,166/);
  assert.match(r.html, /About 6 minutes left/);
  assert.match(r.html, /aria-valuenow="42"/);
  assert.match(r.html, /not stuck/);
});

test("scan progress indeterminate never invents a percentage", () => {
  const r = DashboardView.renderLoadingBar({
    progress: { phase: "scan", in_progress: true }, elapsedSec: 95,
  });
  assert.equal(r.determinate, false);
  assert.equal(r.percent, null);
  assert.match(r.html, /Scanning blockchain history…/);
  assert.doesNotMatch(r.html, /aria-valuenow/);
  assert.match(r.html, /is-indeterminate/);
  assert.match(r.html, /01:35/);
  const filters = DashboardView.renderLoadingBar({
    progress: { phase: "filters", current_height: 100, target_height: 200 },
  });
  assert.match(filters.html, /Downloading block filters…/);
  assert.equal(filters.percent, 50);
  const err = DashboardView.renderLoadingBar({
    progress: { phase: "scan", error: "Scan stopped: connection lost" },
  });
  assert.match(err.html, /is-error/);
  assert.match(err.html, /connection lost/);
  const pill = DashboardView.renderSyncPillProgress({ phase: "scan", percent: 42 });
  assert.equal(pill.label, "Scanning 42%");
  assert.equal(DashboardView.renderSyncPillProgress({ phase: "scan" }).label, "Scanning…");
});

/* ---------- 4.3 Incoming pockets ---------- */

const pocketsFixture = [
  { mixdepth: 0, spendable_sats: 0, total_sats: 500000, incoming_sats: 500000, incoming_count: 1 },
  { mixdepth: 1, spendable_sats: 1200000, total_sats: 1200000, incoming_sats: 0 },
  { mixdepth: 2, spendable_sats: 0, total_sats: 0, incoming_sats: 0 },
];

test("pocket summary shows incoming, ready, empty; banner when nothing mixable", () => {
  const r = DashboardView.renderPocketSummary(pocketsFixture, { mode: "easy", unit: "btc" });
  assert.match(r.html, /Pocket 0 · Deposit \/ Unmixed<\/strong> — 0\.00500000 BTC incoming · waiting for 5 confirmations/);
  assert.match(r.html, /Pocket 1 · Mixed<\/strong> — 0\.01200000 BTC ready to mix/);
  assert.match(r.html, /Pocket 2 · Mixed<\/strong> — empty/);
  assert.doesNotMatch(r.html, /mix-incoming-banner/);
  const waiting = DashboardView.renderPocketSummary([pocketsFixture[0]], {});
  assert.match(waiting.html, /Your bitcoin is on its way/);
  const sats = DashboardView.renderPocketSummary(pocketsFixture, { unit: "sats" });
  assert.match(sats.html, /500,000 sats incoming/);
});

test("pocketIncoming sums unconfirmed, keeps frozen separate; dropdown label", () => {
  const inc = DashboardView.pocketIncoming({
    spendable_sats: 1000,
    coins: [
      { value_sats: 500, confirmations: 0, frozen: false },
      { value_sats: 700, confirmations: 0, frozen: true },
      { value_sats: 900, confirmations: 3, frozen: false },
    ],
  });
  assert.equal(inc.incomingSats, 500);
  assert.equal(inc.incomingCount, 1);
  assert.equal(
    DashboardView.pocketOptionLabel(pocketsFixture[0], "easy", "btc"),
    "Pocket 0 · Deposit / Unmixed — 0 sats ready · 0.00500000 BTC incoming");
  assert.equal(
    DashboardView.pocketOptionLabel(pocketsFixture[1], "easy", "btc"),
    "Pocket 1 · Mixed — 1,200,000 sats");
  const mix = DashboardView.renderMixPanel(null, null, {
    open: true, mode: "easy", pockets: pocketsFixture,
  });
  assert.match(mix.html, /id="mix-pocket-summary"/);
  assert.match(mix.html, /incoming/);
});

/* ---------- 4.4 Coins + context menu ---------- */

const coin = (over) => Object.assign({
  utxo: TXID + ":0", address: "tb1qexampleaddress000000000000000000",
  value_sats: 100000, confirmations: 6, frozen: false, chain: "receive",
  index: 0, derivation_path: "m/84'/1'/0'/0/0", address_reused: false, notes: [],
}, over || {});

test("coin sort/filter/status pills follow the stated rules", () => {
  const coins = [
    coin({ utxo: TXID + ":0", value_sats: 50000, confirmations: 10 }),
    coin({ utxo: TXID + ":1", value_sats: 30000, confirmations: 0 }),
    coin({ utxo: TXID + ":2", value_sats: 90000, confirmations: 2 }),
    coin({ utxo: TXID + ":3", value_sats: 20000, confirmations: 5, frozen: true }),
    coin({ utxo: TXID + ":4", value_sats: 40000, confirmations: 8, chain: "change" }),
  ];
  const sorted = CoinsView.sortCoins(coins, "recommended");
  assert.equal(sorted[0].confirmations, 0, "incoming first");
  assert.equal(sorted[1].confirmations, 2, "then fewest confirmations");
  assert.deepEqual(CoinsView.sortCoins(coins, "amount").map((c) => c.value_sats),
    [90000, 50000, 40000, 30000, 20000]);
  assert.equal(CoinsView.filterCoins(coins, "incoming").length, 1);
  assert.equal(CoinsView.filterCoins(coins, "frozen").length, 1);
  assert.equal(CoinsView.filterCoins(coins, "needs-care").length, 1);
  assert.equal(CoinsView.coinStatus(coins[1]).label, "Incoming (0 confirmations)");
  assert.equal(CoinsView.coinStatus(coins[3]).id, "frozen");
  assert.match(CoinsView.coinStatusPill(coins[0]), /coin-status-ready/);
});

test("coins render: toolbar, grouped headers, collapse, menu hooks, pills", () => {
  const view = {
    synced: true, total_sats: 150000,
    mixdepths: [
      { mixdepth: 0, label: "Mixdepth 0", total_sats: 150000, spendable_sats: 100000,
        coins: [coin({}), coin({ utxo: TXID2 + ":1", value_sats: 50000, confirmations: 0 })],
        warnings: [] },
      { mixdepth: 1, label: "Mixdepth 1", total_sats: 0, spendable_sats: 0, coins: [], warnings: [] },
    ],
  };
  const easy = CoinsView.renderCoinList(view, { mode: "easy" });
  assert.match(easy.html, /id="coins-toolbar"/);
  assert.match(easy.html, /data-action="coins-filter" data-filter="incoming"/);
  assert.match(easy.html, /id="coins-sort"/);
  assert.match(easy.html, /incoming first/);
  assert.match(easy.html, /data-context-menu="pocket"/);
  assert.match(easy.html, /data-action="toggle-pocket-collapse"/);
  assert.match(easy.html, /0\.00100000 BTC ready · 0\.00050000 BTC incoming · 2 coins/);
  assert.match(easy.html, /data-context-menu="coin"/);
  assert.match(easy.html, /coin-status-incoming/);
  assert.match(easy.html, /data-action="open-context-menu"/);
  assert.doesNotMatch(easy.html, /btn-freeze/); // Freeze lives in the row … menu
  const filtered = CoinsView.renderCoinList(view, { mode: "easy", filter: "frozen" });
  assert.match(filtered.html, /No coins match this filter/);
  const collapsed = CoinsView.renderCoinList(view, { mode: "easy", collapsed: { 0: true } });
  assert.match(collapsed.html, /Pocket collapsed/);
  const expert = CoinsView.renderCoinList(view, { mode: "expert" });
  assert.match(expert.html, /coins-mode-expert/);
  assert.match(expert.html, /outpoint/);
});

test("context menu items per row type, rendering, escaping", () => {
  const items = ContextMenu.menuItemsForCoin(
    { utxo: TXID + ":0", address: "tb1q<evil>", confirmations: 0, frozen: false },
    { mixdepth: 0 });
  const actions = items.filter((i) => !i.separator).map((i) => i.action);
  assert.deepEqual(actions, [
    "mix-from-pocket", "send-this-coin", "send-from-pocket", "freeze-coin",
    "copy-address", "copy-txid", "open-txid-explorer", "view-coin-details",
  ]);
  assert.equal(items[0].disabled, true, "unconfirmed cannot mix yet");
  const frozen = ContextMenu.menuItemsForCoin(
    { utxo: TXID + ":0", confirmations: 3, frozen: true }, { mixdepth: 1 });
  assert.ok(frozen.some((i) => i.action === "unfreeze-coin"));
  const pocket = ContextMenu.menuItemsForPocket({ mixdepth: 2, spendable_sats: 0, total_sats: 0 });
  assert.equal(pocket[0].disabled, true);
  assert.ok(pocket.some((i) => i.action === "new-address"));
  const activity = ContextMenu.menuItemsForActivity({ txid: TXID, amount_sats: 5000, addresses: ["tb1qabc"] });
  assert.ok(activity.some((i) => i.action === "copy-amount"));
  assert.ok(activity.some((i) => i.action === "copy-address"));
  const rendered = ContextMenu.renderContextMenu(items, { label: "Coin actions" });
  assert.match(rendered.html, /role="menu"/);
  assert.match(rendered.html, /role="menuitem"/);
  assert.match(rendered.html, /data-copy="tb1q&lt;evil&gt;"/);
  assert.doesNotMatch(rendered.html, /<evil>/);
  assert.match(rendered.html, new RegExp('data-open-txid="' + TXID + '"'));
});

test("context menu position clamping and keyboard logic", () => {
  assert.deepEqual(
    ContextMenu.clampMenuPosition({ x: 790, y: 590, menuWidth: 220, menuHeight: 300, viewportWidth: 800, viewportHeight: 600 }),
    { x: 570, y: 290 });
  assert.deepEqual(
    ContextMenu.clampMenuPosition({ x: 10, y: 10, menuWidth: 220, menuHeight: 300, viewportWidth: 800, viewportHeight: 600 }),
    { x: 10, y: 10 });
  assert.equal(ContextMenu.isContextMenuKey({ key: "F10", shiftKey: true }), true);
  assert.equal(ContextMenu.isContextMenuKey({ key: "F10" }), false);
  assert.equal(ContextMenu.isContextMenuKey({ key: "ContextMenu" }), true);
  const items = [
    { action: "a", label: "A" }, { separator: true },
    { action: "b", label: "B", disabled: true }, { action: "c", label: "C" },
  ];
  assert.deepEqual(ContextMenu.menuKeyAction(items, 0, "ArrowDown"), { index: 3, action: "focus" });
  assert.deepEqual(ContextMenu.menuKeyAction(items, 3, "ArrowDown"), { index: 0, action: "focus" });
  assert.deepEqual(ContextMenu.menuKeyAction(items, 3, "ArrowUp"), { index: 0, action: "focus" });
  assert.equal(ContextMenu.menuKeyAction(items, 0, "Escape").action, "close");
  assert.equal(ContextMenu.menuKeyAction(items, 0, "Enter").action, "activate");
  assert.equal(ContextMenu.menuKeyAction(items, 0, "End").index, 3);
});

/* ---------- 4.4/4.8 Activity ---------- */

const activityItems = [
  { txid: TXID, direction: "receive", amount_sats: 500000, confirmed: true, height: 100, confirmations: 3, status: "confirmed", addresses: [], mixdepths: [0], timestamp: 1767225600 },
  { txid: TXID2, direction: "send", amount_sats: 200000, confirmed: false, height: 0, confirmations: 0, status: "unconfirmed", addresses: [], mixdepths: [1], timestamp: 1767312000 },
  { txid: "c".repeat(64), direction: "mix", amount_sats: 1000000, confirmed: true, height: 99, confirmations: 4, status: "confirmed", addresses: [], mixdepths: [0, 1], timestamp: 1767139200 },
];

test("activity badges, signs, date groups, context hooks, view-all preview", () => {
  const now = Date.parse("2026-01-02T12:00:00Z");
  const r = DashboardView.renderActivityList({ items: activityItems }, { mode: "easy", now });
  assert.match(r.html, /tx-type-incoming/);
  assert.match(r.html, /tx-type-outgoing/);
  assert.match(r.html, /tx-type-mix/);
  assert.match(r.html, /\+5,000 sats|\+500,000 sats/);
  assert.match(r.html, /−200,000 sats/);
  assert.match(r.html, /activity-date-group/);
  assert.match(r.html, /status-pill status-pending/);
  assert.match(r.html, /data-context-menu="activity"/);
  assert.match(r.html, /data-action="open-context-menu"/);
  const preview = DashboardView.renderActivityList(
    { items: activityItems }, { mode: "easy", limit: 2, now });
  assert.equal(preview.shownCount, 2);
  assert.equal(preview.itemCount, 3);
  assert.match(preview.html, /View all in History →/);
  assert.match(preview.html, /data-action="view-all-history"/);
  const expert = DashboardView.renderActivityList({ items: activityItems }, { mode: "expert", now });
  assert.match(expert.html, new RegExp(TXID));
  assert.match(expert.html, /Block 100/);
});

/* ---------- 4.5/4.6 Easy/Expert + notifications ---------- */

test("notifications pref defaults on, persists, toggle renders", () => {
  UiPrefs.resetForTests({});
  assert.equal(UiPrefs.getNotificationsEnabled(), true);
  assert.equal(UiPrefs.setNotificationsEnabled(false), false);
  assert.equal(UiPrefs.getNotificationsEnabled(), false);
  assert.equal(UiPrefs.setNotificationsEnabled(true), true);
  const html = UiPrefs.renderNotificationsToggle(true);
  assert.match(html, /id="settings-notifications"/);
  assert.match(html, /Show notifications/);
  assert.match(html, /checked/);
  assert.doesNotMatch(UiPrefs.renderNotificationsToggle(false), / checked/);
  const panel = UiPrefs.renderPrefsPanel({ mode: "expert" });
  assert.match(panel.html, /id="settings-notifications"/);
  assert.match(panel.html, /Expert: dense coin control/);
  assert.match(UiPrefs.modeDescription("easy"), /Easy: calm guided/);
  UiPrefs.resetForTests({});
});

test("Easy vs Expert render differences across panels", () => {
  const easyMix = DashboardView.renderMixPanel(null, null, { open: true, mode: "easy", pockets: pocketsFixture });
  const expertMix = DashboardView.renderMixPanel(null, null, { open: true, mode: "expert", pockets: pocketsFixture });
  assert.doesNotMatch(easyMix.html, /id="mix-counterparties" data-min/);
  assert.match(expertMix.html, /Makers \(2–20, default 4\)/);
  const easySend = DashboardView.renderSendPanel({ mode: "easy", pockets: pocketsFixture });
  const expertSend = DashboardView.renderSendPanel({ mode: "expert", pockets: pocketsFixture });
  assert.match(easySend.html, /<details class="technical-details send-technical"/);
  assert.match(expertSend.html, /technical-details-open send-technical/);
  assert.match(easySend.html, /id="send-fee-selector"/);
  assert.match(expertSend.html, /id="send-fee-selector"/);
  const easyAuto = TumblerView.renderAutoMix({ mode: "easy", plan: null, pockets: pocketsFixture });
  const expertAuto = TumblerView.renderAutoMix({ mode: "expert", plan: null, pockets: pocketsFixture });
  assert.doesNotMatch(easyAuto.html, /tumbler-advanced/);
  assert.match(expertAuto.html, /id="tumbler-advanced"/);
});

/* ---------- 4.7 Fee selector ---------- */

test("fee conversion boundaries, warnings, estimate, snapshot binding", () => {
  assert.equal(FormHelpers.resolveFeeChoice("economy").txfee, 12);
  assert.equal(FormHelpers.resolveFeeChoice("normal").txfee, 3);
  assert.equal(FormHelpers.resolveFeeChoice("fast").txfee, 1);
  assert.equal(FormHelpers.parseCustomFeeRate("1.5").txfee, 1500);
  assert.equal(FormHelpers.parseCustomFeeRate("1.001").txfee, 1001);
  assert.equal(FormHelpers.parseCustomFeeRate("1").ok, false);
  assert.equal(FormHelpers.parseCustomFeeRate("0").ok, false);
  assert.equal(FormHelpers.parseCustomFeeRate("-2").ok, false);
  assert.equal(FormHelpers.parseCustomFeeRate("abc").ok, false);
  assert.equal(FormHelpers.parseCustomFeeRate("201").ok, false);
  assert.equal(FormHelpers.parseCustomFeeRate("200").txfee, 200000);
  assert.match(FormHelpers.feeRateWarning(1.2), /Very low fee/);
  assert.match(FormHelpers.feeRateWarning(80), /Very high fee/);
  assert.equal(FormHelpers.feeRateWarning(5), null);
  assert.equal(FormHelpers.estimateFeeSats(141, 2), 282);
  const snap = FormHelpers.makeSendSnapshot({
    destination: "tb1qabc", amount_sats: 1000, mixdepth: 0, fee_choice: "fast",
  });
  assert.equal(FormHelpers.sendSnapshotMatches(snap, {
    destination: "tb1qabc", amount_sats: 1000, mixdepth: 0, fee_choice: "fast",
  }), true);
  assert.equal(FormHelpers.sendSnapshotMatches(snap, {
    destination: "tb1qabc", amount_sats: 1000, mixdepth: 0, fee_choice: "economy",
  }), false, "changing fee invalidates preview");
  assert.equal(FormHelpers.sendSnapshotMatches(snap, {
    destination: "tb1qabc", amount_sats: 1000, mixdepth: 0,
    fee_choice: "custom", fee_custom_sat_vb: "2.5",
  }), false);
});

test("fee selector renders four options, custom input, warning, estimate", () => {
  const r = DashboardView.renderFeeSelector({ choice: "custom", customSatVb: "1.2", estimatedVsize: 200 });
  assert.match(r.html, /data-fee-choice="economy"/);
  assert.match(r.html, /data-fee-choice="normal"/);
  assert.match(r.html, /data-fee-choice="fast"/);
  assert.match(r.html, /data-fee-choice="custom" checked/);
  assert.match(r.html, /id="send-fee-custom"/);
  assert.match(r.html, /Very low fee/);
  assert.match(r.html, /Estimated network fee/);
  const bad = DashboardView.renderSendPanel({
    mode: "easy", feeChoice: "custom", feeCustomSatVb: "0.5",
    preview: { amount_sats: 1000, mixdepth: 0, destination: "tb1qabc", check: { allowed: true } },
  });
  assert.equal(bad.canConfirm, false);
  assert.match(bad.html, /id="send-fee-error"/);
});

/* ---------- 4.9/4.10 Mix structure ---------- */

test("maker warning sits adjacent to mix password in Easy and Expert", () => {
  for (const mode of ["easy", "expert"]) {
    const r = DashboardView.renderMixPanel(null, null, {
      open: true, mode, pockets: pocketsFixture,
      form: { mixdepth: 1, amount_sats: 100000, counterparties: 2 },
    });
    const warnAt = r.html.indexOf('id="mix-maker-warning"');
    const ackAt = r.html.indexOf('id="mix-privacy-ack"');
    const pwAt = r.html.indexOf('id="mix-password"');
    const confirmAt = r.html.indexOf('id="btn-mix-start"');
    assert.ok(warnAt > 0 && ackAt > warnAt && pwAt > ackAt, mode + " warning before password");
    assert.ok(confirmAt > pwAt, mode + " confirm after password");
    assert.ok(pwAt - warnAt < 900, mode + " warning adjacent, not far above");
  }
  const def = DashboardView.renderMixPanel(null, null, {
    open: true, mode: "expert", pockets: pocketsFixture,
    form: { mixdepth: 1, amount_sats: 100000, counterparties: 4 },
  });
  assert.match(def.html, /id="mix-maker-warning" role="status" hidden/);
});

test("mix sections and multi-stage animation states", () => {
  const idle = DashboardView.renderMixPanel(null, null, { open: true, mode: "easy", pockets: pocketsFixture });
  assert.match(idle.html, /mix-section-pockets/);
  assert.match(idle.html, /mix-section-setup/);
  assert.match(idle.html, /mix-section-confirm/);
  // UX v3: idle Easy hides the status animation; Expert keeps it calm,
  // and a running Easy Mix shows it.
  assert.doesNotMatch(idle.html, /mix-section-status/);
  assert.doesNotMatch(idle.html, /data-mix-state="idle"/);
  const idleExpert = DashboardView.renderMixPanel(null, null, { open: true, mode: "expert", pockets: pocketsFixture });
  assert.match(idleExpert.html, /mix-section-status/);
  assert.match(idleExpert.html, /data-mix-state="idle"/);
  const runningPanel = DashboardView.renderMixPanel(null, { phase: "running" }, { open: true, mode: "easy", pockets: pocketsFixture });
  assert.match(runningPanel.html, /mix-section-status/);
  assert.match(runningPanel.html, /data-mix-state="running"/);
  for (const [phase, state] of [
    ["starting", "starting"], ["running", "running"],
    ["complete", "completed"], ["failed", "failed"], ["cancelled", "stopped"],
  ]) {
    const anim = DashboardView.renderMixStageAnimation({ phase });
    assert.equal(anim.state, state);
    assert.match(anim.html, /Finding makers/);
    assert.match(anim.html, /Broadcasting &amp; confirming/);
  }
  const running = DashboardView.renderMixStageAnimation({ phase: "running", stage: "signing" });
  assert.match(running.html, /data-stage="signing" data-stage-state="active"/);
  const done = DashboardView.renderMixStageAnimation({ phase: "complete" });
  assert.doesNotMatch(done.html, /data-stage-state="active"/);
});

/* ---------- 4.11 Auto-Mix ---------- */

const planFixture = (over) => Object.assign({
  plan_id: "p1", status: "pending", current_phase: 0, total_phases: 3,
  estimated_duration_seconds: 86400, destination_mixdepth: 4, stale: false,
  phases: [
    { kind: "taker_coinjoin", index: 0, status: "pending", wait_seconds: 3600, mixdepth: 0, amount: 500000 },
    { kind: "maker_session", index: 1, status: "pending", wait_seconds: 0 },
    { kind: "taker_coinjoin", index: 2, status: "pending", wait_seconds: 3600, mixdepth: 1, amount: 490000 },
  ],
}, over || {});

test("auto-mix hero, numbered cards, pace presets, target, ack adjacency", () => {
  const r = TumblerView.renderAutoMix({
    mode: "easy", plan: planFixture(), pockets: pocketsFixture, acked: false,
  });
  assert.match(r.html, /id="tumbler-hero"/);
  assert.match(r.html, /automix-card-schedule/);
  assert.match(r.html, /automix-card-fees/);
  assert.match(r.html, /automix-card-confirm/);
  assert.match(r.html, /data-pace-preset="standard" checked/);
  assert.match(r.html, /data-pace-preset="faster"/);
  assert.match(r.html, /trade some timing privacy/);
  assert.match(r.html, /data-pace-preset="maximum-privacy"/);
  assert.match(r.html, /id="tumbler-target-mixdepth"/);
  assert.match(r.html, /fresh, unused address/);
  assert.match(r.html, /0 wallet fee/);
  assert.match(r.html, /<details class="technical-details tumbler-technical/);
  const ackAt = r.html.indexOf('id="tumbler-ack"');
  const pwAt = r.html.indexOf('id="tumbler-password"');
  const startAt = r.html.indexOf('id="btn-tumbler-start"');
  assert.ok(ackAt > 0 && pwAt > ackAt && startAt > pwAt);
  assert.ok(pwAt - ackAt < 700, "ack adjacent to password");
  const expert = TumblerView.renderAutoMix({
    mode: "expert", plan: planFixture(), pockets: pocketsFixture,
  });
  assert.match(expert.html, /technical-details-open tumbler-technical/);
  assert.match(expert.html, /id="tumbler-adv-maker-min"/);
});

test("pace parameters and advanced validation", () => {
  assert.deepEqual(TumblerView.paceParameters("standard"), { time_lambda_seconds: 21600, include_maker_sessions: true });
  assert.equal(TumblerView.paceParameters("faster").time_lambda_seconds, 2700);
  assert.equal(TumblerView.paceParameters("maximum-privacy").include_maker_sessions, true);
  assert.equal(TumblerView.paceParameters("faster", { maker_count_min: 3 }).maker_count_min, 3);
  assert.equal(TumblerView.validateAdvancedSchedule({ maker_count_min: 9, maker_count_max: 5 }).ok, false);
  assert.equal(TumblerView.validateAdvancedSchedule({ time_lambda_seconds: 10 }).ok, false);
  assert.equal(TumblerView.validateAdvancedSchedule({ maker_count_min: 5, mintxcount: 2 }).ok, true);
});

test("auto-mix animation states incl. waiting between rounds", () => {
  assert.equal(TumblerView.autoMixStageState(null).state, "idle");
  assert.equal(TumblerView.autoMixStageState(planFixture({ status: "running" })).state, "running");
  const waiting = planFixture({ status: "running", current_phase: 0 });
  waiting.phases[0] = Object.assign({}, waiting.phases[0], { status: "awaiting_confirmation" });
  assert.equal(TumblerView.autoMixStageState(waiting).state, "waiting");
  assert.equal(TumblerView.autoMixStageState(planFixture({ status: "completed" })).state, "completed");
  assert.equal(TumblerView.autoMixStageState(planFixture({ status: "cancelled" })).state, "stopped");
  assert.equal(TumblerView.autoMixStageState(planFixture({ status: "failed" })).state, "failed");
  const hero = TumblerView.renderAutoMixHero(planFixture({ status: "running" }));
  assert.match(hero.html, /Round 1 of 2/);
});

/* ---------- 4.12 Orderbook refresh ---------- */

test("orderbook refresh states, timestamp, error, sort preservation", () => {
  const view = {
    available: true, maker_count: 1, offer_count: 1, bonded_offer_count: 0,
    fee_range_display: "0.02%", listed_capacity_sats: 100000, project_fee_sats: 0,
    headline: "Live liquidity order book", detail: "", source: "watcher",
    updated_hint: "", offers: [{
      counterparty: "makerA", offer_kind: "Percent fee", ordertype: "sw0reloffer",
      minsize: 10000, maxsize: 100000, fee_display: "0.02%", has_bond: false,
    }],
  };
  const idle = OrderbookView.renderOrderbook(view, { mode: "expert", lastUpdatedAt: Date.parse("2026-01-02T14:03:22") });
  assert.match(idle.html, /id="btn-refresh-orderbook" data-action="refresh-orderbook">Refresh</);
  assert.match(idle.html, /id="orderbook-updated"[^>]*>Updated \d{2}:03:22</);
  const busy = OrderbookView.renderOrderbook(view, { mode: "expert", refreshing: true });
  assert.match(busy.html, /disabled aria-disabled="true" aria-busy="true"/);
  assert.match(busy.html, /Refreshing…/);
  const err = OrderbookView.renderOrderbook(view, { mode: "easy", refreshError: "Watcher <down>" });
  assert.match(err.html, /id="orderbook-refresh-error"/);
  assert.match(err.html, /Watcher &lt;down&gt;/);
  const sorted = OrderbookView.renderOrderbook(view, {
    mode: "expert", sort: { key: "maxsize", dir: "desc" },
  });
  assert.match(sorted.html, /data-sort-key="maxsize" data-sort-dir="desc"/);
  assert.match(sorted.html, /aria-sort="descending"/);
  const empty = OrderbookView.renderOrderbook(null, { mode: "easy" });
  assert.match(empty.html, /id="btn-refresh-orderbook"/, "refresh always wired/rendered");
});

/* ---------- 4.13 Send sections + broadcast modal ---------- */

test("send sections and broadcast modal render", () => {
  const r = DashboardView.renderSendPanel({
    mode: "easy", pockets: pocketsFixture, mixdepth: 1,
    utxoIds: [TXID + ":0"], selectedTotalSats: 1200000,
    preview: {
      amount_sats: 100000, mixdepth: 1, destination: "tb1qdestinationaddress00000000000",
      estimated_vsize: 141, fee_reserve_sats: 141, max_fee_sats: 5000,
      check: { allowed: true },
    },
    result: { txid: TXID, fee_sats: 282, amount_sats: 100000, destination: "tb1qdestinationaddress00000000000" },
  });
  assert.match(r.html, /send-section-recipient/);
  assert.match(r.html, /send-section-review/);
  assert.match(r.html, /id="send-source-chip"/);
  assert.match(r.html, /id="send-fee-selector"/);
  assert.match(r.html, /id="send-broadcast-modal"/);
  assert.match(r.html, /Transaction broadcasted/);
  assert.match(r.html, /0\.00100000 BTC/);
  assert.match(r.html, /282 sats/);
  assert.match(r.html, new RegExp('data-copy="' + TXID + '"'));
  assert.match(r.html, /id="btn-send-broadcast-done" data-action="dismiss-broadcast-modal"/);
  assert.match(r.html, /id="send-result"/, "inline result preserved");
  const modal = DashboardView.renderBroadcastModal({ txid: "<script>" });
  assert.doesNotMatch(modal.html, /<script>/);
});

/* ---------- 4.14 History ---------- */

test("history filters, search, sort, badges, expert columns, empty states", () => {
  const now = Date.parse("2026-01-02T12:00:00Z");
  const all = HistoryView.renderHistory({ items: activityItems, mode: "easy", now });
  assert.match(all.html, /id="history-panel"/);
  assert.match(all.html, /data-action="history-filter" data-filter="incoming"/);
  assert.match(all.html, /data-filter="pending"/, "pending chip when unconfirmed exist");
  assert.match(all.html, /id="history-search"/);
  assert.match(all.html, /tx-type-incoming/);
  assert.match(all.html, /tx-type-outgoing/);
  assert.match(all.html, /tx-type-mix/);
  assert.match(all.html, /history-date-group/);
  assert.match(all.html, /data-context-menu="activity"/);
  assert.equal(all.shownCount, 3);
  const incoming = HistoryView.renderHistory({ items: activityItems, filter: "incoming", now });
  assert.equal(incoming.shownCount, 1);
  const searched = HistoryView.renderHistory({ items: activityItems, query: TXID2.slice(0, 8), now });
  assert.equal(searched.shownCount, 1);
  const byAmount = HistoryView.sortHistoryItems(activityItems, { key: "amount", dir: "asc" });
  assert.deepEqual(byAmount.map((i) => i.amount_sats), [200000, 500000, 1000000]);
  const expert = HistoryView.renderHistory({ items: activityItems, mode: "expert", now });
  assert.match(expert.html, /history-pocket/);
  assert.match(expert.html, /Mixdepth 0/);
  assert.doesNotMatch(all.html, /history-pocket/);
  const empty = HistoryView.renderHistory({ items: [] });
  assert.match(empty.html, /No transactions yet/);
  const noMatch = HistoryView.renderHistory({ items: activityItems, query: "zzzz" });
  assert.match(noMatch.html, /Nothing matches/);
  assert.match(noMatch.html, /data-action="history-clear-filters"/);
  const sorted = HistoryView.renderHistory({
    items: activityItems, sort: { key: "amount", dir: "asc" }, now,
  });
  assert.match(sorted.html, /data-sort-key="amount"[^>]*>Amount/);
  assert.match(sorted.html, /aria-sort="ascending"/);
});

test("history escaping: labels and addresses cannot inject markup", () => {
  const r = HistoryView.renderHistory({
    items: [{
      txid: TXID, direction: "receive", amount_sats: 1000, confirmed: true,
      height: 5, confirmations: 2, status: "confirmed",
      addresses: ['"><script>alert(1)</script>'], mixdepths: [0],
    }],
  });
  assert.doesNotMatch(r.html, /<script>/);
});

/**
 * GUI overhaul: confirmations/txid links, Max sweep, BTC/sats, Mix tab,
 * Auto-Mix, Easy Mix/Coins, Orderbook Easy, Light/Copper default.
 */
import assert from "node:assert/strict";
import { readFileSync, existsSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { test } from "node:test";

const __dirname = dirname(fileURLToPath(import.meta.url));
const uiDir = join(__dirname, "..");
const require = createRequire(import.meta.url);
const DashboardView = require(join(uiDir, "dashboard-view.js"));
const CoinsView = require(join(uiDir, "coins-view.js"));
const OrderbookView = require(join(uiDir, "orderbook-view.js"));
const FormHelpers = require(join(uiDir, "form-helpers.js"));
const TumblerView = require(join(uiDir, "tumbler-view.js"));
const UiPrefs = require(join(uiDir, "ui-prefs.js"));
const indexHtml = readFileSync(join(uiDir, "index.html"), "utf8");
const appJs = readFileSync(join(uiDir, "app.js"), "utf8");
const bootstrap = readFileSync(join(uiDir, "theme-bootstrap.js"), "utf8");
const readme = readFileSync(join(uiDir, "..", "..", "..", "README.md"), "utf8");

const TX = "a".repeat(64);
const preview = (over = {}) => ({
  source_mixdepth: 0,
  destination_mixdepth: 1,
  destination_label: "Fresh receive address in Pocket 1",
  amount_sats: 691808,
  sweep: true,
  counterparties: 4,
  fees: { project_fee_sats: 0, amount_sats: 691808, counterparties: 4, is_sweep: true, summary: "fees", details: [] },
  orderbook: { available: true, enough_makers: true, matching_maker_count: 6, maker_count: 6, offers: [{ minsize: 100000, maxsize: 5000000 }] },
  network: "signet",
  notes: [],
  ...over,
});

test("activity rows show confirmation counts and clickable txid in Easy and Expert", () => {
  const list = DashboardView.renderActivityList({
    items: [
      { txid: TX, direction: "receive", amount_sats: 1000, confirmed: false, confirmations: 0, height: 0, mixdepths: [0] },
      { txid: "b".repeat(64), direction: "send", amount_sats: 2000, confirmed: true, confirmations: 1, height: 10, mixdepths: [1] },
      { txid: "c".repeat(64), direction: "mix", amount_sats: 3000, confirmed: true, confirmations: 3, height: 8, mixdepths: [0, 1] },
    ],
    notes: [],
  });
  assert.match(list.html, /0 confirmations · waiting/);
  assert.match(list.html, /1 confirmation(?!s)/);
  assert.match(list.html, /3 confirmations/);
  assert.match(list.html, new RegExp('data-open-txid="' + TX + '"'));
  assert.match(list.html, /Copy txid/);
  assert.doesNotMatch(list.html, /activity-txid easy-only|activity-txid expert-only/);
  assert.match(list.html, /reveals the transaction id to that website/);
  assert.match(list.html, /Tor or a VPN/);
});

test("invalid txids never become explorer links", () => {
  for (const bad of ["xyz", "a".repeat(63), "g".repeat(64), TX + ":0", ""]) {
    assert.equal(FormHelpers.isValidTxid(bad), false, bad);
    assert.doesNotMatch(DashboardView.txidHtml(bad, "x"), /data-open-txid/);
    assert.doesNotMatch(CoinsView.txidHtml(bad, "x"), /data-open-txid/);
    assert.doesNotMatch(TumblerView.txidHtml(bad, "x"), /data-open-txid/);
  }
  assert.equal(FormHelpers.isValidTxid(TX.toUpperCase()), true);
  const list = DashboardView.renderActivityList({
    items: [{ txid: "not-a-txid", direction: "receive", amount_sats: 1, confirmations: 2, mixdepths: [0] }],
    notes: [],
  });
  assert.doesNotMatch(list.html, /data-open-txid/);
  assert.match(appJs, /open_tx_in_explorer/);
  assert.match(appJs, /\^\[0-9a-fA-F\]\{64\}\$/);
});

test("Max -> Preview fees -> Confirm Mix enabled (sweep regression)", () => {
  // Backend sweep preview reports the pocket amount; live form is sweep with
  // the balance shown for display only.
  const form = { mixdepth: 0, amount_sats: 0, amount_raw: "0.00691808", sweep: true, counterparties: 4 };
  assert.equal(DashboardView.mixPreviewMatchesSettings(preview(), form), true);
  const snap = FormHelpers.makeMixSnapshot({ mixdepth: 0, amount_sats: 0, sweep: true, counterparties: 4, utxo_ids: [] });
  assert.equal(FormHelpers.mixSnapshotMatches(snap, form), true);
  // Displayed amount may differ (balance moved) and still match sweep.
  assert.equal(FormHelpers.mixSnapshotMatches(snap, { ...form, amount_sats: 691808 }), true);
  const r = DashboardView.renderMixPanel(preview(), null, {
    open: true, mode: "easy", form,
    pockets: [{ mixdepth: 0, spendable_sats: 691808 }],
  });
  assert.equal(r.confirmEnabled, true);
  assert.match(r.html, /id="mix-amount"[^>]*value="0\.00691808"/);
  assert.match(r.html, /Max: mixes the whole pocket/);
  assert.match(r.html, /id="btn-mix-max"[^>]*aria-pressed="true"|aria-pressed="true"[^>]*>Max/);
});

test("typed 0 is never a sweep and typed amounts must match preview exactly", () => {
  assert.equal(FormHelpers.parseAmountToSats("0", "btc").ok, false);
  assert.equal(FormHelpers.parseAmountToSats("0", "sats").ok, false);
  assert.equal(FormHelpers.parseAmountToSats("0.00000000", "btc").ok, false);
  const snap = FormHelpers.makeMixSnapshot({ mixdepth: 0, amount_sats: 0, sweep: true, counterparties: 4 });
  assert.equal(FormHelpers.mixSnapshotMatches(snap, { mixdepth: 0, amount_sats: 0, sweep: false, counterparties: 4 }), false);
  assert.equal(DashboardView.mixPreviewMatchesSettings(preview(), { mixdepth: 0, amount_sats: 0, sweep: false, counterparties: 4 }), false);
  const typed = preview({ sweep: false, amount_sats: 50000, fees: { project_fee_sats: 0, is_sweep: false, summary: "f", details: [] } });
  assert.equal(DashboardView.mixPreviewMatchesSettings(typed, { mixdepth: 0, amount_sats: 50001, sweep: false, counterparties: 4 }), false);
  assert.equal(DashboardView.mixPreviewMatchesSettings(typed, { mixdepth: 0, amount_sats: 50000, sweep: false, counterparties: 4 }), true);
});

test("BTC default with exact BigInt conversion, >8 decimals rejected", () => {
  assert.equal(FormHelpers.parseAmountToSats("0.006", "btc").sats, 600000);
  assert.equal(FormHelpers.parseAmountToSats("0.048", "btc").sats, 4800000);
  assert.equal(FormHelpers.parseAmountToSats("0.00000001", "btc").sats, 1);
  assert.equal(FormHelpers.parseAmountToSats("0.000000001", "btc").ok, false);
  assert.equal(FormHelpers.parseAmountToSats("1,5", "btc").ok, false);
  assert.equal(FormHelpers.satsToBtcString(691808), "0.00691808");
  assert.equal(FormHelpers.formatAmountForUnit(600000, "sats"), "600000");
  assert.equal(FormHelpers.formatAmountForUnit(600000, "btc"), "0.006");
  // Round trip preserves sats exactly.
  for (const sats of [1, 546, 100000, 691808, 2100000000000000]) {
    assert.equal(FormHelpers.parseAmountToSats(FormHelpers.satsToBtcString(sats), "btc").sats, sats);
  }
  const mix = DashboardView.renderMixPanel(null, null, { open: true, mode: "easy" });
  assert.match(mix.html, /id="mix-amount-unit" value="btc"/);
  assert.match(mix.html, /id="btn-mix-unit-btc"[^>]*active/);
  const send = DashboardView.renderSendPanel({ mode: "easy" });
  assert.match(send.html, /id="send-amount-unit" value="btc"/);
  assert.match(send.html, /id="btn-unit-btc"[^>]*active/);
  assert.match(appJs, /let sendAmountUnit = "btc"/);
  assert.match(appJs, /let mixAmountUnit = "btc"/);
  // Unit switch preserves preview (no invalidation on switch).
  assert.doesNotMatch(appJs, /A unit switch is an edit/);
});

test("Send Max displays the pocket amount in the selected unit", () => {
  const pockets = [{ mixdepth: 0, spendable_sats: 4800000, total_sats: 4800000 }];
  const btc = DashboardView.renderSendPanel({ mode: "easy", sweep: true, mixdepth: 0, pockets });
  assert.match(btc.html, /id="send-amount"[^>]*value="0\.048"/);
  assert.match(btc.html, /4,800,000 sats/);
  const sats = DashboardView.renderSendPanel({ mode: "easy", sweep: true, mixdepth: 0, pockets, amountUnit: "sats" });
  assert.match(sats.html, /id="send-amount"[^>]*value="4800000"/);
  const result = DashboardView.renderSendPanel({ mode: "easy", result: { txid: TX } });
  assert.match(result.html, new RegExp('data-open-txid="' + TX + '"'));
  assert.match(result.html, /Copy txid/);
});

test("Mix live minimum from smallest maker minimum, hint and neutral note", () => {
  assert.equal(FormHelpers.smallestMakerMinimum([{ minsize: 50000 }, { minsize: 100000 }, { minsize: 0 }]), 50000);
  assert.equal(FormHelpers.smallestMakerMinimum([]), null);
  const tooSmall = DashboardView.renderMixPanel(null, null, {
    open: true, mode: "easy", minMixSats: 100000,
    form: { mixdepth: 0, amount_sats: 10000, amount_raw: "0.0001", counterparties: 4 },
  });
  assert.match(tooSmall.html, /Too small: makers on the order book currently accept from 100,000 sats \(0\.001 BTC\)/);
  const ok = DashboardView.renderMixPanel(null, null, {
    open: true, mode: "easy", minMixSats: 100000,
    form: { mixdepth: 0, amount_sats: 200000, amount_raw: "0.002", counterparties: 4 },
  });
  assert.match(ok.html, /Minimum mixable now:/);
  const unknown = DashboardView.renderMixPanel(null, null, { open: true, mode: "easy" });
  assert.match(unknown.html, /minimum mixable amount depends on makers currently online/i);
  assert.match(appJs, /browse_orderbook/);
  assert.match(appJs, /liveMixMinimumSats/);
});

test("dedicated Mix tab moves the panel out of Wallet", () => {
  assert.match(indexHtml, /data-nav="mix"/);
  assert.match(indexHtml, /id="view-mix"/);
  assert.match(indexHtml, /id="btn-mix-single"/);
  assert.match(indexHtml, /id="btn-mix-auto"/);
  assert.match(indexHtml, /id="auto-mix-root"/);
  const dash = indexHtml.slice(indexHtml.indexOf('id="view-dashboard"'), indexHtml.indexOf('id="view-mix"'));
  assert.doesNotMatch(dash, /mix-panel-root/);
  assert.match(indexHtml.slice(indexHtml.indexOf('id="view-mix"')), /mix-panel-root/);
  assert.ok(existsSync(join(uiDir, "art", "nav-mix.svg")));
  assert.match(appJs, /"dashboard", "mix", "mixdepths", "orderbook", "maker", "history", "settings"/);
  assert.match(appJs, /function openMixPanel\(pocket\)/);
  assert.match(appJs, /btn-mix-pocket/);
  assert.match(appJs, /90000/);
  assert.deepEqual(DashboardView.navItems().map((i) => i.id),
    ["dashboard", "mix", "mixdepths", "orderbook", "maker", "history", "settings"]);
});

test("Easy Mix step cards, summary, inline confirm reason, technical details", () => {
  const easy = DashboardView.renderMixPanel(preview(), null, {
    open: true, mode: "easy",
    form: { mixdepth: 0, amount_sats: 0, sweep: true, counterparties: 4 },
    pockets: [{ mixdepth: 0, spendable_sats: 691808 }],
  });
  assert.match(easy.html, /step-card/);
  assert.match(easy.html, /What will happen/);
  assert.match(easy.html, /leftover change stays/);
  assert.match(easy.html, /id="mix-confirm-reason"/);
  assert.match(easy.html, /<details class="technical-details"/);
  const noPreview = DashboardView.renderMixPanel(null, null, { open: true, mode: "easy" });
  assert.match(noPreview.html, /Press Preview fees first/);
  const expert = DashboardView.renderMixPanel(preview(), null, { open: true, mode: "expert" });
  assert.match(expert.html, /technical-details-open/);
  assert.doesNotMatch(expert.html, /<details class="technical-details"/);
  assert.match(appJs, /scheduleAutoPreview/);
  assert.match(appJs, /previewMixFlow\(\{ auto: true \}\)/);
});

const plan = (over = {}) => ({
  plan_id: "p1", status: "pending", destinations: ["addr"], current_phase: 0,
  total_phases: 3, estimated_duration_seconds: 90000, destination_mixdepth: 4,
  phases: [
    { kind: "taker_coinjoin", index: 0, status: "completed", wait_seconds: 0, mixdepth: 0, amount: 500000, counterparty_count: 5, destination: "INTERNAL", txid: TX, attempt_count: 1 },
    { kind: "maker_session", index: 1, status: "running", wait_seconds: 3600, mixdepth: 1, amount: 0, target_cj_count: 2, cj_served: 1 },
    { kind: "taker_coinjoin", index: 2, status: "pending", wait_seconds: 21600, mixdepth: 1, amount: 490000, counterparty_count: 6, destination: "INTERNAL", txid: null },
  ],
  created_at: "2026-01-01T00:00:00Z", updated_at: "2026-01-01T01:00:00Z",
  error: null, stale: false, ...over,
});

test("Auto-Mix start screen explains tray, sleep, 6-conf, mutual exclusion", () => {
  const r = TumblerView.renderAutoMix({ mode: "easy", plan: null, pockets: [{ mixdepth: 0, spendable_sats: 500000 }] });
  assert.match(r.html, /close Velum to the tray/);
  assert.match(r.html, /keep the PC on/);
  assert.match(r.html, /not to sleep|asks Windows not to sleep/);
  assert.match(r.html, /6 confirmations/);
  assert.match(r.html, /Pocket 0/);
  assert.match(r.html, /btn-tumbler-create/);
  const blocked = TumblerView.renderAutoMix({ mode: "easy", plan: null, mixRunning: true });
  assert.match(blocked.html, /Single Mix is running/);
  assert.match(blocked.html, /btn-tumbler-create" disabled/);
  const blockedMaker = TumblerView.renderAutoMix({ mode: "easy", plan: null, makerRunning: true });
  assert.match(blockedMaker.html, /Maker Offer is running/);
});

test("Auto-Mix plan preview, ack/password start, progress, stop, stale, clear", () => {
  const pending = TumblerView.renderAutoMix({ mode: "easy", plan: plan() });
  assert.match(pending.html, /About <strong>2 mix rounds<\/strong>/);
  assert.match(pending.html, /0-fee/);
  assert.match(pending.html, /tumbler-ack/);
  assert.match(pending.html, /tumbler-password/);
  assert.match(pending.html, /btn-tumbler-start" disabled/);
  assert.match(pending.html, /Tick the confirmation box/);
  const acked = TumblerView.renderAutoMix({ mode: "expert", plan: plan(), acked: true });
  assert.doesNotMatch(acked.html, /btn-tumbler-start" disabled/);
  assert.match(acked.html, /mixdepth 0/);

  const running = TumblerView.renderAutoMix({ mode: "easy", plan: plan({ status: "running", current_phase: 1 }) });
  assert.match(running.html, /Step 2 of 3/);
  assert.match(running.html, /waiting about 1 hours|waiting about/);
  assert.match(running.html, new RegExp('data-open-txid="' + TX + '"'));
  assert.match(running.html, /btn-tumbler-stop"/);
  const stop = TumblerView.renderAutoMix({ mode: "easy", plan: plan({ status: "running" }), stopConfirm: true });
  assert.match(stop.html, /Stop Auto-Mix\?/);
  assert.match(stop.html, /stay where they are, in your wallet pockets/);
  assert.match(stop.html, /btn-tumbler-stop-confirm/);

  const stale = TumblerView.renderAutoMix({ mode: "easy", plan: plan({ status: "running", stale: true }) });
  assert.match(stale.html, /interrupted/);
  assert.match(stale.html, /Clear finished plan/);
  const done = TumblerView.renderAutoMix({ mode: "easy", plan: plan({ status: "completed", current_phase: 3 }) });
  assert.match(done.html, /Finished coins are in Pocket 4/);
  assert.match(done.html, /btn-tumbler-delete/);
  const failed = TumblerView.renderAutoMix({ mode: "easy", plan: plan({ status: "failed", error: "boom" }) });
  assert.match(failed.html, /boom/);
  assert.match(failed.html, /remain in your wallet pockets/);
});

test("mock bridge implements the tumbler and explorer contract", async () => {
  const mock = TumblerView.createMockBridge();
  assert.equal(await mock.tumbler_status(), null);
  const created = await mock.tumbler_create_plan(null, false);
  assert.equal(created.status, "pending");
  await assert.rejects(() => mock.tumbler_create_plan(null, false));
  await assert.rejects(() => mock.tumbler_start(""));
  const started = await mock.tumbler_start("secret-password");
  assert.equal(started.status, "running");
  assert.equal(JSON.stringify(mock.calls).includes("secret-password"), false);
  await assert.rejects(() => mock.tumbler_delete_plan());
  const stopped = await mock.tumbler_stop();
  assert.equal(stopped.status, "cancelled");
  assert.equal(await mock.tumbler_delete_plan(), null);
  assert.equal(await mock.open_tx_in_explorer(TX), true);
  await assert.rejects(() => mock.open_tx_in_explorer("nope"));
  // App wiring uses the real command names and clears the password field.
  for (const cmd of ["tumbler_create_plan", "tumbler_start", "tumbler_status", "tumbler_stop", "tumbler_delete_plan"]) {
    assert.match(appJs, new RegExp(cmd));
  }
  assert.match(appJs, /\$\("tumbler-password"\)\.value = ""/);
  assert.ok(FormHelpers.PASSWORD_FIELD_IDS.includes("tumbler-password"));
});

test("Easy Coins pocket cards and per-coin rows", () => {
  const view = {
    synced: true, total_sats: 700000, notes: [],
    mixdepths: [
      { mixdepth: 0, total_sats: 500000, spendable_sats: 500000, hygiene_note: "", warnings: [],
        coins: [{ utxo: TX + ":0", value_sats: 500000, address: "tb1qexampleaddress", chain: "receive", confirmations: 3, frozen: false, address_reused: false, derivation_path: "m/84'/1'/0'/0/0", notes: [] }] },
      { mixdepth: 1, total_sats: 200000, spendable_sats: 200000, hygiene_note: "", warnings: [],
        coins: [{ utxo: "b".repeat(64) + ":1", value_sats: 200000, address: "tb1qother", chain: "change", confirmations: 0, frozen: false, address_reused: false, notes: [] }] },
    ],
  };
  const r = CoinsView.renderCoinList(view, { mode: "easy" });
  assert.match(r.html, /Not mixed yet/);
  assert.match(r.html, /Needs care — leftover/);
  // UX v3: pocket actions live in the pocket … menu, not three
  // duplicated buttons per pocket.
  assert.doesNotMatch(r.html, /Mix this pocket|Send from this pocket|Receive to this pocket/);
  assert.match(r.html, /data-action="open-context-menu" aria-label="Actions for this pocket"/);
  assert.match(r.html, /500,000 sats total/);
  assert.match(r.html, /3 confirmations/);
  assert.match(r.html, /0 confirmations · waiting/);
  assert.match(r.html, new RegExp('data-open-txid="' + TX + '"'));
  assert.match(r.html, /coin-details/);
  assert.doesNotMatch(r.html, /coin-md-pill/); // one status pill per coin
  assert.equal(CoinsView.pocketStatusLabel({ mixdepth: 2, warnings: [] },
    [{ chain: "receive", confirmations: 6 }]), "Mixed / private");
});

test("Orderbook Easy summary and no expert-only nav gating", () => {
  assert.doesNotMatch(indexHtml, /nav-item expert-only" data-nav="orderbook"/);
  const sample = {
    available: true, source: "watcher", offer_count: 2, maker_count: 2,
    listed_capacity_sats: 7000000, fee_range_display: "0.02% – 0.10%",
    bonded_offer_count: 1, headline: "2 makers", detail: "d", project_fee_sats: 0,
    updated_hint: "Updated just now (loopback).",
    offers: [
      { counterparty: "makerA12345678", offer_kind: "Percent fee", ordertype: "sw0reloffer", minsize: 100000, maxsize: 5000000, fee_display: "0.02%", has_bond: true },
      { counterparty: "makerB", offer_kind: "Fixed fee", ordertype: "sw0absoffer", minsize: 50000, maxsize: 2000000, fee_display: "500 sats", has_bond: false },
    ],
  };
  const easy = OrderbookView.renderOrderbook(sample, { mode: "easy" });
  assert.match(easy.html, /What is the order book\?/);
  assert.match(easy.html, /2 makers online/);
  assert.match(easy.html, /Typical maker fees/);
  assert.match(easy.html, /Smallest amount a maker accepts: <strong>50,000 sats<\/strong>/);
  assert.match(easy.html, /Largest amount a maker accepts: <strong>5,000,000 sats<\/strong>/);
  assert.match(easy.html, /Last update: Updated just now/);
  assert.doesNotMatch(easy.html, /orderbook-table/);
  const expert = OrderbookView.renderOrderbook(sample, { mode: "expert" });
  assert.match(expert.html, /orderbook-table/);
  assert.match(appJs, /view-orderbook[\s\S]{0,200}refreshOrderbook/);
});

test("Light/Copper fresh default, saved theme preserved", () => {
  assert.match(indexHtml, /<html lang="en" data-theme="dark" data-mode="easy" data-style="copper">/);
  assert.match(indexHtml, /theme-dark mode-easy style-copper/);
  assert.match(bootstrap, /privacyWallet\.theme"\) \|\| "dark"/);
  UiPrefs.resetForTests({});
  assert.equal(UiPrefs.getTheme(), "dark");
  assert.equal(UiPrefs.getStyle(), "copper");
  UiPrefs.resetForTests({ theme: "dark" });
  assert.equal(UiPrefs.getTheme(), "dark"); // saved choice preserved
  assert.equal(UiPrefs.normalizeTheme("dark"), "dark");
  UiPrefs.resetForTests({});
});

test("README Key Features & Official Channels notes", () => {
  assert.match(readme, /## Key Features/);
  assert.match(readme, /fresh Bech32 address after every use/);
  assert.match(readme, /1 confirmation/);
  assert.match(readme, /every 90 seconds/);
  assert.match(readme, /Independent Project & Official Channels/);
});

test("Mix fee preview renders a clear receipt breakdown with arriving pocket estimate", () => {
  const preview = {
    source_mixdepth: 0,
    destination_mixdepth: 1,
    destination_label: "Fresh receive in Mixdepth 1",
    amount_sats: 500000,
    sweep: false,
    counterparties: 4,
    fees: {
      project_fee_sats: 0,
      counterparties: 4,
      amount_sats: 500000,
      is_sweep: false,
      illustrative_maker_fee_low_sats: 200,
      illustrative_maker_fee_high_sats: 4000,
      worst_case_maker_fee_per_maker_sats: 500,
      worst_case_maker_fee_total_sats: 2000,
      summary: "Estimated maker fees",
      details: ["Extra daemon note"],
    },
    orderbook: { available: true, enough_makers: true, matching_maker_count: 8 },
  };
  const easy = DashboardView.renderMixPanel(preview, null, {
    open: true,
    mode: "easy",
    form: { mixdepth: 0, amount_sats: 500000, counterparties: 4 },
  });
  assert.match(easy.html, /class="mix-fees mix-fee-card"/);
  assert.match(easy.html, /0 wallet fee/);
  assert.match(easy.html, /Amount to mix/);
  assert.match(easy.html, /Maker fees \(4 mixing partners\)/);
  assert.match(easy.html, /Maximum maker fee cap/);
  assert.match(easy.html, /Bitcoin network fee/);
  assert.match(easy.html, /Project \/ operator fee/);
  assert.match(easy.html, /Estimated arriving in Pocket 1/);
  assert.match(easy.html, /More fee notes/);
});

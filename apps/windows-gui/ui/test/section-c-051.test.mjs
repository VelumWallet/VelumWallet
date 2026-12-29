/** 0.5.1 Section C: epoch/reset, Max, calculator, layout, shading, timer, menu. */
import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { dirname, join } from "node:path";
import vm from "node:vm";

const uiDir = join(dirname(fileURLToPath(import.meta.url)), "..");
const read = (f) => readFileSync(join(uiDir, f), "utf8");
const appJs = read("app.js");
const stylesCss = read("styles.css");
const indexHtml = read("index.html");

function load(...files) {
  const ctx = vm.createContext({ console, setTimeout, clearTimeout, URLSearchParams });
  ctx.window = ctx;
  for (const f of files) vm.runInContext(read(f), ctx, { filename: f });
  return ctx;
}

test("walletEpoch guards async refreshes and seed reveal; reset clears state", () => {
  assert.match(appJs, /let walletEpoch = 0/);
  assert.match(appJs, /function resetWalletUiState\(\)/);
  assert.match(appJs, /walletEpoch \+= 1/);
  for (const v of ["lastMakerStatus", "tumblerPlan", "lastOrderbookView", "lastCoinsView",
    "pendingSendUtxoIds", "sendUnknownOutcome", "makerFundConfirm"]) {
    assert.match(appJs, new RegExp(v + " = (null|false)"), v);
  }
  for (const id of ["maker-tab-root", "auto-mix-root", "orderbook-root", "balance-card-root",
    "mixdepth-list", "coins-list", "activity-full"]) {
    assert.ok(appJs.includes('"' + id + '"'), id);
  }
  assert.match(appJs, /input\[type='checkbox'\]/);
  // Seed reveal never paints after epoch change.
  assert.match(appJs, /reveal_recovery_phrase[\s\S]{0,400}epochStale\(epoch\)/);
  // Poll guards.
  assert.match(appJs, /mixPollInFlight/);
  assert.match(appJs, /tumblerPollInFlight/);
  assert.match(appJs, /coinsRefreshInFlight/);
  assert.match(appJs, /activityInFlight/);
});

test("failed lock restores auto-lock/polls and shows unlocked error", () => {
  assert.match(appJs, /scheduleAutoLock\(\)/);
  assert.match(appJs, /showUnlockedError\("Lock failed/);
  assert.match(appJs, /const st = await call\("lock_wallet"\)/);
  // Backend lock happens before reset/teardown.
  const body = appJs.slice(appJs.indexOf("async function lockWalletFlow()"));
  assert.ok(body.indexOf('call("lock_wallet")') < body.indexOf("resetWalletUiState()"));
});

test("receive fallback only on command-missing; copy auto-clear + failure", () => {
  assert.match(appJs, /isCommandMissingError\(e\)/);
  assert.match(appJs, /copyTextToClipboard/);
  assert.match(appJs, /Copy failed/);
  assert.doesNotMatch(appJs, /id="btn-recv-copy"/);
});

test("Send Max populates exact sweepable; needs-care uses sweep; pocket switch clears selection", () => {
  assert.match(appJs, /sweepable_sats/);
  assert.match(appJs, /pendingSendUtxoIds = null; \/\/ stale selection from another pocket/);
  assert.match(appJs, /btn-send-needs-care[\s\S]{0,600}sendSweep = true/);
  const ctx = load("form-helpers.js", "dashboard-view.js");
  const r = ctx.DashboardView.renderSendPanel({
    open: true, mode: "easy", amountUnit: "sats",
    pockets: [{ mixdepth: 2, spendable_sats: 50000, sweepable_sats: 42000, total_sats: 50000 }],
    mixdepth: 2, amountRaw: "", sweep: true,
  });
  assert.match(r.html, /id="send-amount"[^>]*value="42000"/);
});

test("unknown send outcome disarms, blocks retry, do-not-resend", () => {
  assert.match(appJs, /sendUnknownOutcome = true/);
  assert.match(appJs, /isUnknownSendOutcome/);
  const ctx = load("form-helpers.js", "dashboard-view.js");
  const r = ctx.DashboardView.renderSendPanel({
    open: true, unknownOutcome: true,
    pockets: [{ mixdepth: 0, spendable_sats: 1 }],
    form: { mixdepth: 0 },
    preview: { amount_sats: 1, fee_sats: 1, destination: "bc1qexample" },
  });
  assert.match(r.html, /do not resend/i);
  assert.match(r.html, /btn-send-reconcile/);
  assert.match(r.html, /id="btn-send-confirm" disabled/);
});

test("amount parser .5 / 5. parity, comma hint, BIP21", () => {
  const ctx = load("form-helpers.js");
  const F = ctx.FormHelpers;
  assert.equal(F.parseAmountToSats(".5", "btc").sats, 50000000);
  assert.equal(F.parseAmountToSats("5.", "btc").sats, 500000000);
  assert.match(F.parseAmountToSats("0,01", "btc").error, /comma|dot/i);
  const uri = F.parseBip21("bitcoin:bc1qexample?amount=0.001");
  assert.equal(uri.address, "bc1qexample");
  assert.equal(uri.amountSats, 100000);
  assert.ok(F.parseBip21("bitcoin:bc1qexample?req-x=1").error);
  assert.ok(F.parseBip21("bitcoin:?amount=1").error);
  assert.equal(F.truncateErrorText("x".repeat(500)).length <= 245, true);
});

test("maker calculator math: per-CoinJoin, monthly, annual, lock total", () => {
  const ctx = load("form-helpers.js", "maker-view.js");
  const M = ctx.MakerView;
  const d = { bondSats: 5000000, lockMonths: 3, liquidSats: 10000000, feePct: 0.002, activity: "typical" };
  const r = M.calculateMakerEstimate(d);
  assert.equal(r.perCoinJoinSats, 100); // 0.002% of 50% of 0.10 BTC
  assert.equal(r.monthlySats, 600);
  assert.equal(r.annualSats, 7200);
  assert.equal(r.lockTotalSats, 1800); // 3-month lock
  const longer = M.calculateMakerEstimate({ ...d, lockMonths: 12 });
  assert.equal(longer.annualSats, 7200);
  assert.equal(longer.lockTotalSats, 7200);
  const clamped = M.calculateMakerEstimate({ ...d, feePct: 5 });
  assert.equal(clamped.feeClamped, true);
  assert.equal(clamped.feePct, 1);
  const noBond = M.calculateMakerEstimate({ ...d, bondSats: 0 });
  assert.equal(noBond.monthlySats, 0);
  assert.ok(noBond.warnings.length);
  const dust = M.calculateMakerEstimate({ ...d, liquidSats: 50000 });
  assert.equal(dust.monthlySats, 0);
  assert.ok(dust.warnings.length);
  const inf = M.calculateMakerEstimate({ ...d, liquidSats: Infinity, feePct: NaN });
  assert.ok(Number.isFinite(inf.monthlySats));
  const card = M.renderMakerView({ unit: "btc" });
  assert.match(card, /per CoinJoin/);
  assert.match(card, /Assumptions/);
});

test("maker tab through call(), double-submit, fund confirm, sweep external optional", () => {
  const makerSection = appJs.slice(appJs.indexOf("Maker tab (fidelity bonds)"));
  assert.doesNotMatch(makerSection, /await invoke\(/);
  assert.match(appJs, /makerActionInFlight/);
  assert.match(appJs, /makerFundConfirm/);
  assert.match(appJs, /externalAddress/);
  assert.match(appJs, /validateBondAddressNetwork/);
  assert.match(appJs, /empty/i);
  const ctx = load("form-helpers.js", "maker-view.js");
  const empty = ctx.MakerView.renderMakerView({ walletEmpty: true, pockets: [{ mixdepth: 0 }] });
  assert.match(empty, /no spendable coins yet/i);
});

test("layout CSS: zero h-scroll, tokens, QR, responsive coins, mix animation", () => {
  assert.match(stylesCss, /\.wallet-view \{ overflow-x: hidden; overflow-y: auto/);
  assert.match(stylesCss, /body\.unlocked main \{ overflow-x: hidden; overflow-y: auto/);
  assert.match(stylesCss, /--surface: var\(--surface-/);
  assert.match(stylesCss, /--panel: var\(--panel-bg\)/);
  assert.match(stylesCss, /\.fb-qr-box \{[^}]*overflow: hidden/);
  assert.match(stylesCss, /\.fb-qr-box svg \{[^}]*max-width: 100%/);
  assert.match(stylesCss, /@media \(max-width: 1100px\) \{[\s\S]*?coins-col-outpoint \{ display: none/);
  assert.match(stylesCss, /coins-col-menu \{[^}]*position: sticky; right: 0/);
  assert.match(stylesCss, /\.mix-animation-art \{ overflow: visible/);
  assert.match(stylesCss, /@media \(max-width: 760px\) \{[\s\S]*?hero-actions/);
  assert.match(stylesCss, /button\.linkish\.txid-link \{[^}]*overflow-wrap: anywhere/);
});

test("pocket shading 0..4 and Pocket 0 unmixed label", () => {
  for (let i = 0; i <= 4; i++) assert.match(stylesCss, new RegExp("\\.pocket-shade-" + i + " \\{"));
  const ctx = load("form-helpers.js", "coins-view.js", "dashboard-view.js");
  const pockets = [0, 1, 2, 3, 4].map((i) => ({
    mixdepth: i, spendable_sats: 1000, total_sats: 1000,
    coins: [{ utxo: "a".repeat(64) + ":0", value_sats: 1000, confirmations: 3, chain: "receive" }],
  }));
  const coins = ctx.CoinsView.renderCoinList({ mixdepths: pockets }, { mode: "easy" });
  for (let i = 0; i <= 4; i++) assert.match(coins.html, new RegExp("pocket-shade-" + i));
  assert.match(coins.html, /Deposit \/ Unmixed/);
  const sums = ctx.DashboardView.renderMixdepthSummaries({ mixdepths: pockets });
  assert.match(sums.html, /pocket-shade-0/);
  assert.match(sums.html, /Deposit \/ Unmixed/);
});

test("mix elapsed timer stops on terminal phase", () => {
  const ctx = load("form-helpers.js", "dashboard-view.js");
  const done = ctx.DashboardView.renderMixPanel(
    null, { phase: "completed", message: "done", elapsed_sec: 65 },
    { open: true });
  assert.match(done.html, /data-elapsed-active="false"/);
  assert.match(done.html, /Took /);
  assert.match(appJs, /mixRunStartedAt = null/);
});

test("single context-menu manager; keyboard only owner handles", () => {
  const menu = read("context-menu.js");
  assert.match(menu, /activeMenuClose/);
  assert.match(menu, /closeActiveContextMenu/);
  assert.match(menu, /activeMenuClose === close/);
});

test("hide balance persists, masks pockets/activity/history, drops data-sats", () => {
  const prefs = load("ui-prefs.js");
  prefs.UiPrefs.setHideAmounts(true);
  assert.equal(prefs.UiPrefs.getHideAmounts(), true);
  const ctx = load("form-helpers.js", "dashboard-view.js", "history-view.js");
  const card = ctx.DashboardView.renderBalanceCard(
    { total_sats: 123456, spendable_sats: 123456, network: "signet" },
    { amountsHidden: true });
  assert.doesNotMatch(card.html, /data-sats=/);
  assert.doesNotMatch(card.html, /123,456|0\.00123456/);
  const act = ctx.DashboardView.renderActivityList(
    { items: [{ txid: "a".repeat(64), direction: "receive", amount_sats: 999, confirmations: 2, mixdepths: [0] }], notes: [] },
    { amountsHidden: true });
  assert.doesNotMatch(act.html, /data-amount-sats/);
});

test("clearnet confirmation for brand and explorer; version 0.5.7", () => {
  assert.match(appJs, /confirmClearnet/);
  assert.match(appJs, /outside Tor \(clearnet\)/);
  assert.match(indexHtml, /0\.5\.7/);
  assert.doesNotMatch(indexHtml + appJs, /0\.5\.0/);
});

test("auto-mix truthful presets, untouched checkbox unset, fee text, dest ack", () => {
  const ctx = load("form-helpers.js", "tumbler-view.js");
  const T = ctx.TumblerView;
  assert.equal(T.paceParameters("maximum-privacy").mintxcount, 3);
  assert.equal(T.paceParameters("maximum-privacy").maker_count_min, 8);
  assert.match(T.feeText({ fee_estimate_sats: 500, fee_cap_sats: 900 }), /500/);
  assert.match(T.feeText({}), /not available|estimate/i);
  assert.match(appJs, /advancedTouched/);
  assert.match(appJs, /tumbler-dest-ack|tumblerDestAcked/);
  assert.match(appJs, /mix-dest-ack|mixDestAcked/);
});

test("boot failure is not first-run; loading generation; visibility idle", () => {
  assert.match(appJs, /boot-error/);
  assert.match(appJs, /loadingGeneration/);
  assert.doesNotMatch(appJs, /visibilitychange[\s\S]{0,300}noteUserActivity\(\)/);
});

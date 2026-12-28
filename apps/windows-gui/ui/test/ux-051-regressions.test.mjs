/**
 * 0.5.1 UX fix regressions: broadcast modal, linkish width, Send Max
 * group display, maker filtered-offer acknowledgement, bond sweep
 * destination, calculator labelling, tumbler wiring, QR quiet zone.
 * Run: node --test apps/windows-gui/ui/test/ux-051-regressions.test.mjs
 */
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

function load(...files) {
  const ctx = vm.createContext({ console, setTimeout, clearTimeout, URLSearchParams });
  ctx.window = ctx;
  for (const f of files) vm.runInContext(read(f), ctx, { filename: f });
  return ctx;
}

test("broadcast modal is a true modal: inert background, trap, Escape, focus return", () => {
  assert.match(appJs, /function syncBroadcastModal\(\)/);
  assert.match(appJs, /setInert\(sibling, true\)/);
  assert.match(appJs, /trapTab\(ev, modal\)/);
  assert.match(appJs, /ev\.key === "Escape"[\s\S]{0,120}dismissBroadcastModal\(\)/);
  assert.match(appJs, /broadcastReturnFocusId/);
  // Repaint of the same modal does not steal focus: focus only on open,
  // and a repaint restores focus to the control that had it.
  assert.match(appJs, /const newlyOpened = broadcastModalTxid !== txid/);
  assert.match(appJs, /if \(newlyOpened\) \{[\s\S]{0,160}done\.focus\(\)/);
  assert.match(appJs, /modalFocusId/);
  assert.doesNotMatch(appJs, /broadcastDone\.focus\(\)/);
});

test("linkish buttons and sync pill size to content", () => {
  assert.match(stylesCss, /button\.linkish, \.linkish, \.secondary\.linkish,\s*button\.linkish\.txid-link, \.balance-sync-pill \{\s*width: auto;/);
  assert.match(stylesCss, /button\.linkish\.txid-link \{ display: inline;/);
});

test("Send Max display is the selected group total, not the whole pocket", () => {
  const start = appJs.indexOf("function sendMaxGroup(mixdepth)");
  const end = appJs.indexOf("function pocketOptionsFromCoins", start);
  assert.ok(start > 0 && end > start);
  const ctx = vm.createContext({ console });
  ctx.lastCoinsView = { mixdepths: [{ mixdepth: 1, coins: [
    { value_sats: 500000, confirmations: 6, chain: "receive" },
    { value_sats: 200000, confirmations: 6, chain: "change" },
    { value_sats: 900000, confirmations: 0, chain: "receive" },
    { value_sats: 700000, confirmations: 6, chain: "receive", frozen: true },
  ] }] };
  vm.runInContext(appJs.slice(start, end), ctx);
  const g = ctx.sendMaxGroup(1);
  assert.equal(g.sats, 500000);
  assert.match(g.label, /cleaner group only/);
  // Cleaner dust -> needs-care group alone, matching backend choice.
  ctx.lastCoinsView.mixdepths[0].coins = [
    { value_sats: 600, confirmations: 6, chain: "receive" },
    { value_sats: 200000, confirmations: 6, chain: "change" },
  ];
  const g2 = ctx.sendMaxGroup(1);
  assert.equal(g2.sats, 200000);
  assert.match(g2.label, /Needs care group on its own/);
  // Backend-provided group total wins.
  ctx.lastCoinsView.mixdepths[0].send_max_group_total_sats = 123456;
  assert.equal(ctx.sendMaxGroup(1).sats, 123456);
  assert.match(appJs, /maxDisplaySats: sendMaxGroup\(mixdepth\)\.sats/);
});

test("maker filtered-offer acknowledgement is a confirm step with preview shown", () => {
  const ctx = load("maker-view.js");
  const html = ctx.MakerView.renderMakerView({
    makerStatus: { phase: "idle", offering: false, message: "Not offering." },
    mode: "easy", makerMode: "bonded",
    bondSummary: { bonds: [], has_active_bond: false },
    pockets: [], filteredAckRequired: true, filteredAckChecked: false,
    filteredAckMessage: "No advertisable bond.",
    makerPreviewMessage: "Offer preview: 0.002% fee. Eligible confirmed balance: 100000 sats.",
  });
  assert.match(html, /id="maker-filtered-ack"/);
  assert.match(html, /may be filtered/);
  assert.match(html, /Offer preview: 0\.002% fee/);
  assert.match(html, /Start Maker anyway/);
  assert.match(appJs, /acknowledgeFilteredOffer: ackChecked/);
  assert.match(appJs, /filtered_offer_ack_required/);
  assert.match(appJs, /makerFilteredAck\.previewMessage = previewMessage/);
});

test("bond sweep: no Pocket 0, external disables pocket, actual destination reported", () => {
  const ctx = load("maker-view.js");
  const html = ctx.MakerView.renderMakerView({
    makerStatus: { phase: "idle", offering: false },
    mode: "easy", makerMode: "bonded",
    bondSummary: { bonds: [{ utxo: "aa:0", value_sats: 100000, confirmations: 10,
      unlock_date_utc: "2026-01-01", seconds_remaining: 0, address: "tb1qexample",
      is_expired: true, is_advertisable: false }], total_locked_sats: 100000 },
    pockets: [0, 1, 2, 3, 4].map((mixdepth) => ({ mixdepth, spendable_sats: 0 })),
  });
  assert.doesNotMatch(html, /<option value="0"/);
  assert.match(html, /<option value="1" selected>Pocket 1<\/option>/);
  assert.match(html, /aria-invalid="false"/);
  assert.match(html, /aria-describedby="fb-sweep-ext-note-/);
  assert.match(appJs, /destSel\.disabled = !!typed/);
  assert.match(appJs, /Sweep to External Address/);
  assert.match(appJs, /ext\.oninput = apply/);
  assert.match(appJs, /const actualDest = res\.destination/);
  assert.match(appJs, /did not echo the destination/);
  assert.match(appJs, /does not match the external address you entered/);
  assert.match(appJs, /payload\.externalAddress = externalAddress/);
});

test("calculator: annual earnings amount label, bond-independent disclosure, economics warning", () => {
  const ctx = load("maker-view.js");
  const html = ctx.MakerView.renderMakerView({
    makerStatus: { phase: "idle", offering: false }, mode: "easy",
    makerMode: "bonded", bondSummary: { bonds: [] }, pockets: [],
  });
  assert.match(html, /Est\. Annual Earnings/);
  assert.doesNotMatch(html, /Est\. Annual Rate/);
  assert.match(html, /do not scale with bond size or lock length/);
  assert.match(html, /Economics warning/);
  const high = ctx.MakerView.calculateMakerEstimate({
    bondSats: 5000000, lockMonths: 3, liquidSats: 10000000, feePct: 0.2, activity: "typical",
  });
  assert.ok(high.warnings.some((w) => /Economics warning/.test(w)));
  const small = ctx.MakerView.calculateMakerEstimate({
    bondSats: 5000000, lockMonths: 3, liquidSats: 10000000, feePct: 0.002, activity: "typical",
  });
  const bigBond = ctx.MakerView.calculateMakerEstimate({
    bondSats: 50000000, lockMonths: 12, liquidSats: 10000000, feePct: 0.002, activity: "typical",
  });
  assert.equal(small.annualSats, bigBond.annualSats); // disclosed model
  assert.ok(bigBond.durationMultiplier > small.durationMultiplier);
});

test("tumbler sends parameters, invalidates on edit, detailed create, warnings shown", () => {
  assert.match(appJs, /call\("tumbler_start", \{\s*password: password,\s*parameters: built\.parameters,/);
  assert.match(appJs, /call\("tumbler_create_plan_detailed"/);
  assert.match(appJs, /call\("tumbler_invalidate_plan_binding"\)/);
  assert.doesNotMatch(appJs, /call\("tumbler_start_with_parameters",/);
  assert.doesNotMatch(appJs, /call\("tumbler_create_plan",/);
  assert.match(appJs, /could not be invalidated/);
  const ctx = load("tumbler-view.js");
  const r = ctx.TumblerView.renderAutoMix({
    mode: "easy", plan: null, pockets: [],
    warnings: ["Destination pocket warning example."],
    planStaleSettings: true,
  });
  assert.match(r.html, /Destination pocket warning example/);
  assert.match(r.html, /Settings changed since this plan was created/);
});

test("QR quiet zone is 4 modules and label is correct", () => {
  const ctx = load("qrcode.js");
  const svg = ctx.VelumQr.toSvg("tb1qexampleaddress", { modulePx: 3, margin: 1, label: "Receive address QR code" });
  const mat = ctx.VelumQr.makeMatrix("tb1qexampleaddress");
  const dim = Number(svg.match(/width="(\d+)"/)[1]);
  assert.equal(dim, (mat.length + 8) * 3);
  assert.match(svg, /role="img" aria-label="Receive address QR code"/);
});

test("send fee wording is flagged-above-bound, not capped; BIP21 amount under sweep warns", () => {
  const ctx = load("dashboard-view.js");
  const r = ctx.DashboardView.renderSendPanel({
    mode: "easy", mixdepth: 1, pockets: [{ mixdepth: 1, spendable_sats: 100000 }],
    preview: { amount_sats: 50000, mixdepth: 1, destination: "tb1qdest",
      max_fee_sats: 2000, fee_reserve_sats: 500, check: { allowed: true } },
    previewCurrent: true,
  });
  assert.match(r.html, /flagged for your review/);
  assert.doesNotMatch(r.html, /capped at/);
  assert.match(appJs, /bip\.amountSats != null && vals\.sweep/);
  assert.match(appJs, /link amount would be ignored/);
});

test("unknown send outcome persists across lock; maker residual state cleared", () => {
  const reset = appJs.slice(appJs.indexOf("function resetWalletUiState()"),
    appJs.indexOf("function noteUserActivity()"));
  assert.doesNotMatch(reset, /sendUnknownOutcome = false/);
  assert.match(reset, /makerFundConfirm = null/);
  assert.match(reset, /makerActionInFlight = false/);
  assert.match(appJs, /status\.send_outcome_unknown === true/);
  assert.match(appJs, /status\.unlocked && status\.send_outcome_unknown === false/);
  // Maker typed passwords are not preserved across renders.
  assert.match(appJs, /if \(el\.type === "password"\) return;/);
  assert.match(appJs, /if \(el\.type === "password"\) \{ el\.value = ""; return; \}/);
});

test("easy errors strip raw kind; layout CSS fixes present", () => {
  const ctx = load("coins-view.js");
  const e = ctx.CoinsView.renderGuiError({
    kind: "invalid_input", code: "bad_thing", message: "Enter a valid amount.",
    hygiene: null, retryable: false, fail_closed: false,
  });
  assert.match(e.html, /<strong class="expert-only">Check input: <\/strong>/);
  assert.match(e.html, /Something went wrong:/);
  assert.doesNotMatch(e.text, /bad_thing/);
  assert.doesNotMatch(stylesCss, /table \{ display: block;/);
  assert.match(stylesCss, /\.table-scroll-wrap, \.coins-table-wrap, \.orderbook-table-wrap,/);
  assert.match(stylesCss, /#btn-send-max\.active, #btn-mix-max\.active/);
  assert.match(stylesCss, /coins-pocket\[class\*="pocket-shade-"\] \.coins-table tbody \.coins-col-menu/);
  assert.match(stylesCss, /body\.theme-light \.pocket-shade-1 \{ --pocket-tint: #a86234; \}/);
  assert.match(stylesCss, /\.md-summary-card\.is-warning\[class\*="pocket-shade-"\]/);
  assert.match(stylesCss, /button:disabled, button\[disabled\] \{\s*opacity: 0\.62;/);
  assert.match(stylesCss, /\.mix-animation-art \{ overflow: visible; padding-right: 0;/);
  assert.match(stylesCss, /\.mix-anim-caption, \.automix-anim-caption \{ font-size: 18px;/);
});

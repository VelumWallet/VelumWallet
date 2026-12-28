/**
 * UX v3 Mix tests: lean Easy Mix layout + confirm reasons, CoinJoin
 * flow animation states, Auto-Mix schedule table + error callout.
 * Run: node --test apps/windows-gui/ui/test/ux-v3-mix.test.mjs
 */
import assert from "node:assert/strict";
import { createRequire } from "node:module";
import { existsSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { test } from "node:test";

const require = createRequire(import.meta.url);
const uiDir = join(dirname(fileURLToPath(import.meta.url)), "..");
const DashboardView = require(join(uiDir, "dashboard-view.js"));
const TumblerView = require(join(uiDir, "tumbler-view.js"));

const pockets = [0, 1, 2, 3, 4].map((i) => ({
  mixdepth: i,
  spendable_sats: i === 0 ? 600000 : 0,
  total_sats: i === 0 ? 600000 : 0,
}));
const preview = (over = {}) => ({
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
    worst_case_maker_fee_total_sats: 2000,
    summary: "Estimated maker fees",
    details: ["Extra daemon note"],
  },
  orderbook: { available: true, enough_makers: true, matching_maker_count: 8 },
  ...over,
});
const form = { mixdepth: 0, amount_sats: 500000, counterparties: 4 };
const easy = (p, status, opts = {}) =>
  DashboardView.renderMixPanel(p, status, { open: true, mode: "easy", form, pockets, ...opts });

test("Easy Mix is lean: pocket+amount, fee line, password+Confirm; explainers folded", () => {
  const r = easy(preview(), null);
  const learnAt = r.html.indexOf('<details class="mix-learn-more">');
  assert.ok(learnAt !== -1);
  assert.match(r.html, /<summary>How Mix works<\/summary>/);
  // Essentials appear before the disclosure, in order.
  const amountAt = r.html.indexOf('id="mix-amount"');
  const feeAt = r.html.indexOf("mix-fee-summary-line");
  const rowAt = r.html.indexOf("mix-confirm-row");
  assert.ok(amountAt !== -1 && amountAt < feeAt && feeAt < rowAt && rowAt < learnAt);
  // Steps, What will happen, all-pockets list and receipt live inside it.
  for (const marker of ["mix-steps", "What will happen", 'id="mix-pocket-summary"',
    "mix-fee-card", "leftover-mix-note"]) {
    assert.ok(r.html.indexOf(marker) > learnAt, marker + " folded into learn-more");
  }
  // Password, Confirm and the reason share one row.
  const row = r.html.slice(rowAt, r.html.indexOf("mix-actions", rowAt));
  assert.match(row, /id="mix-password"/);
  assert.match(row, /id="btn-mix-start"/);
  assert.match(row, /id="mix-confirm-reason"/);
});

test("Easy fee summary line quotes maker range, network and receive amount", () => {
  const r = easy(preview(), null);
  assert.match(r.html,
    /Fees: maker ~0\.00000200 BTC–0\.00004000 BTC \+ network fee paid separately · you receive 0\.00500000 BTC in Pocket 1/);
  const withNet = preview();
  withNet.fees = { ...withNet.fees, network_fee_sats: 450 };
  assert.match(easy(withNet, null).html, /\+ network ~0\.00000450 BTC/);
  // No preview yet: no summary line.
  assert.doesNotMatch(easy(null, null).html, /mix-fee-summary-line/);
});

test("Easy hides animation + Stop/Check when idle; shows running/finished + dismiss", () => {
  const idle = easy(preview(), { phase: "idle", message: "Idle" });
  assert.doesNotMatch(idle.html, /id="mix-animation"/);
  assert.doesNotMatch(idle.html, /id="btn-mix-stop"/);
  assert.doesNotMatch(idle.html, /id="btn-mix-status"/);
  assert.equal(idle.statusShown, false);

  const running = easy(preview(), { phase: "running", message: "Mixing" });
  assert.match(running.html, /id="mix-animation"[^>]*data-mix-state="running"/);
  assert.match(running.html, /id="btn-mix-stop"/);
  assert.match(running.html, /id="btn-mix-status"/);
  assert.doesNotMatch(running.html, /mix-status-dismiss/);

  for (const phase of ["complete", "failed", "cancelled", "unknown"]) {
    const done = easy(preview(), { phase, message: "x" });
    assert.match(done.html, /id="mix-animation"/, phase);
    assert.match(done.html, /data-action="mix-status-dismiss"/, phase);
    const dismissed = easy(preview(), { phase, message: "x" }, { statusDismissed: true });
    assert.doesNotMatch(dismissed.html, /id="mix-animation"/, phase + " dismissed");
    assert.doesNotMatch(dismissed.html, /id="btn-mix-stop"/, phase + " dismissed");
  }
});

test("Expert keeps technical detail, receipt, idle animation and Stop/Check visible", () => {
  const r = DashboardView.renderMixPanel(preview(), null,
    { open: true, mode: "expert", form, pockets });
  assert.doesNotMatch(r.html, /mix-learn-more/);
  assert.match(r.html, /technical-details-open/);
  assert.match(r.html, /mix-fee-card/);
  assert.doesNotMatch(r.html, /mix-fee-summary-line/);
  assert.match(r.html, /id="mix-animation"[^>]*data-mix-state="idle"/);
  assert.match(r.html, /id="btn-mix-stop"/);
  assert.match(r.html, /id="mix-pocket-summary"/);
  assert.ok(r.html.indexOf("What will happen") === -1); // Expert heading is Summary
  assert.match(r.html, /<strong>Summary<\/strong>/);
});

test("disabled Confirm reason is inline for every cause", () => {
  const cases = [
    [easy(null, null), "preview_required", /Press Preview fees first\./],
    [easy(preview(), null, { form: { ...form, amount_sats: 600000 } }),
      "preview_stale", /Settings changed since the preview — Confirm Mix will refresh/],
    [easy(preview({ orderbook: { available: true, enough_makers: false, matching_maker_count: 2 } }), null),
      "thin_orderbook", /Not enough makers right now \(need 4, found 2\)\./],
    [easy(preview(), null, { passwordPresent: false }),
      "password_required", /Enter your wallet password\./],
    [easy(null, null, { form: { mixdepth: 0, amount_sats: 1000, counterparties: 4 }, minMixSats: 100000 }),
      "amount_below_minimum", /Amount below minimum — makers currently accept from 100,000 sats/],
    [easy(preview({ counterparties: 6 }), null,
      { form: { ...form, counterparties: 6 }, privacyAck: false }),
      "maker_ack_required", /Tick the maker-count confirmation box/],
    [easy(preview(), { phase: "running", message: "go" }), "mix_running", /already running/],
    [easy(preview(), null, { inFlight: true }), "in_flight", /Starting your Mix/],
  ];
  for (const [r, reason, text] of cases) {
    assert.equal(r.confirmReason, reason);
    assert.equal(r.confirmEnabled, false, reason);
    assert.match(r.confirmReasonText, text, reason);
    assert.match(r.html, new RegExp('id="btn-mix-start"[^>]*disabled[^>]*data-confirm-reason="' + reason + '"'), reason);
    const reasonAt = r.html.indexOf('id="mix-confirm-reason"');
    assert.ok(reasonAt > r.html.indexOf("mix-confirm-row"), reason + " reason in confirm row");
    assert.match(r.html.slice(reasonAt, reasonAt + 400), text, reason + " inline");
  }
  // Stale is never a dead end.
  const stale = cases[1][0];
  assert.doesNotMatch(stale.html, /Press Preview fees again|preview again\./);
  assert.match(stale.html, /id="mix-preview-stale"[^>]*>[^<]*Confirm Mix will refresh/);
  // Ready state.
  const ready = easy(preview(), null, { passwordPresent: true });
  assert.equal(ready.confirmEnabled, true);
  assert.match(ready.confirmReasonText, /Ready to confirm\./);
});

test("animation states are distinct and carry flow stops + error text", () => {
  const states = {
    idle: "idle", starting: "starting", running: "running",
    complete: "completed", failed: "failed", cancelled: "stopped", unknown: "unknown",
  };
  for (const [phase, state] of Object.entries(states)) {
    const a = DashboardView.renderMixStageAnimation({ phase });
    assert.equal(a.state, state, phase);
    assert.match(a.html, new RegExp('id="mix-animation"[^>]*data-mix-state="' + state +
      '" data-mix-phase="' + phase + '"'), phase);
    for (const stop of ["coins", "makers", "transaction", "pocket"]) {
      assert.match(a.html, new RegExp('data-flow-step="' + stop + '"'), phase + " " + stop);
    }
    assert.match(a.html, /Connecting makers/);
    assert.match(a.html, /Broadcasting/);
  }
  const active = DashboardView.renderMixStageAnimation({ phase: "running" });
  assert.match(active.html, /data-mix-active="true"/);
  assert.match(active.html, /mix-anim-flow/);
  const done = DashboardView.renderMixStageAnimation({ phase: "complete" });
  assert.doesNotMatch(done.html, /data-stage-state="active"/);
  assert.match(done.html, /mix-anim-check/);
  const failed = DashboardView.renderMixStageAnimation(
    { phase: "failed", error: "boom <script>alert(1)</script>" });
  assert.match(failed.html, /mix-animation-error" role="alert">boom &lt;script&gt;/);
  assert.doesNotMatch(failed.html, /<script>/);
});

test("Auto-Mix hero mirrors the flow states with error text", () => {
  const running = TumblerView.renderAutoMixHero({ status: "running", phases: [] });
  assert.match(running.html, /id="tumbler-hero"[^>]*data-automix-state="running"/);
  assert.match(running.html, /automix-anim-flow/);
  const failed = TumblerView.renderAutoMixHero(
    { status: "failed", error: "round <b>failed</b>", phases: [] });
  assert.match(failed.html, /data-automix-state="failed"/);
  assert.match(failed.html, /automix-hero-error" role="alert">round &lt;b&gt;failed&lt;\/b&gt;/);
});

test("styles.css carries Mix reduced-motion and state rules", () => {
  const css = readFileSync(join(uiDir, "styles.css"), "utf8");
  assert.match(css, /@media \(prefers-reduced-motion: reduce\)/);
  assert.match(css, /\.mix-confirm-row/);
  assert.match(css, /\.mix-fee-summary-line/);
  assert.match(css, /\.tumbler-schedule/);
  assert.match(css, /font-variant-numeric: tabular-nums/);
});

const plan = (over = {}) => ({
  plan_id: "p1", status: "running", current_phase: 1, total_phases: 4,
  destination_mixdepth: 4, stale: false,
  phases: [
    { kind: "taker_coinjoin", index: 0, status: "completed", wait_seconds: 0, mixdepth: 0, amount: 500000, counterparty_count: 5, destination: "INTERNAL", txid: "a".repeat(64) },
    { kind: "maker_session", index: 1, status: "running", wait_seconds: 3600, mixdepth: 1, amount: 0, target_cj_count: 2, cj_served: 1 },
    { kind: "taker_coinjoin", index: 2, status: "awaiting_confirmation", wait_seconds: 21600, mixdepth: 1, amount: 490000, counterparty_count: 6, destination: "INTERNAL" },
    { kind: "taker_coinjoin", index: 3, status: "pending", wait_seconds: 21600, mixdepth: 2, amount: 480000, counterparty_count: 4, destination: "tb1qexampleaddress000000000000000000000" },
  ],
  ...over,
});

test("schedule renders aligned table with columns, routes and badges", () => {
  const html = TumblerView.renderPhases(plan(), "easy");
  assert.match(html, /<table class="tumbler-schedule">/);
  for (const col of ["Step #", "Pocket", "Makers", "Destination", "Planned wait", "Status"]) {
    assert.match(html, new RegExp('<th scope="col">' + col.replace("#", "#") + "</th>"), col);
  }
  assert.match(html, /Pocket 0 → 1/); // next taker source
  assert.match(html, /Maker session · Pocket 1/);
  assert.match(html, /Pocket 1 → 2/);
  assert.match(html, /Pocket 2 → 4/); // final round: plan destination
  assert.match(html, /tumbler-status-done">Done</);
  assert.match(html, /tumbler-status-running">Running</);
  assert.match(html, /tumbler-status-waiting">Waiting for confirmations</);
  assert.match(html, /tumbler-status-waiting">Waiting</);
  assert.match(html, /tumbler-dest-internal">INTERNAL</);
  assert.match(html, /tb1qexampl…000000/);
  assert.match(html, /data-copy="tb1qexampleaddress000000000000000000000"/);
  assert.match(html, /about 6 hours/);
  const expert = TumblerView.renderPhases(plan(), "expert");
  assert.match(expert, /<th scope="col">Mixdepth<\/th>/);
  assert.match(expert, /mixdepth 0 → 1/);
});

test("failed step gets a separate error callout with mono path, escaped", () => {
  const p = plan();
  p.phases[2] = { ...p.phases[2], status: "failed",
    error: "Commitment history is missing at C:\\wallet\\cmtdata\\commitments.json <script>x</script>" };
  const html = TumblerView.renderPhases(p, "easy");
  const tableEnd = html.indexOf("</table>");
  const calloutAt = html.indexOf('class="tumbler-step-error"');
  assert.ok(calloutAt > tableEnd, "callout separated from the table rows");
  assert.match(html, /tumbler-step-error" role="alert" data-step="3"/);
  assert.match(html, /<strong>Step 3 failed<\/strong>/);
  assert.match(html, /tumbler-step-error-path"><code>C:\\wallet\\cmtdata\\commitments\.json<\/code>/);
  assert.doesNotMatch(html, /<script>/);
  assert.match(html, /tumbler-status-failed">Failed</);
  // The row itself carries no dense inline error.
  const row = html.slice(html.indexOf('data-step="3"'), html.indexOf("</tr>", html.indexOf('data-step="3"')));
  assert.doesNotMatch(row, /Commitment history/);
});

test("technical details: collapsed Easy, expanded Expert, id kept", () => {
  const easyHtml = TumblerView.renderAutoMix({ mode: "easy", plan: plan() }).html;
  assert.match(easyHtml, /<details class="technical-details tumbler-technical[^"]*" id="tumbler-technical-details">/);
  assert.match(easyHtml, /<table class="tumbler-schedule">/);
  const expertHtml = TumblerView.renderAutoMix({ mode: "expert", plan: plan() }).html;
  assert.match(expertHtml, /<div class="technical-details technical-details-open tumbler-technical" id="tumbler-technical-details">/);
  assert.match(expertHtml, /<table class="tumbler-schedule">/);
});

/**
 * GUI polish pass: pocket status classifier, friendly activity, grouped
 * numbers, Easy/Expert terminology, copy affordances, and CSS targets.
 * Run: node --test apps/windows-gui/ui/test/gui-polish.test.mjs
 */
import { createRequire } from "node:module";
import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { dirname, join } from "node:path";

const require = createRequire(import.meta.url);
const here = dirname(fileURLToPath(import.meta.url));
const DashboardView = require(join(here, "..", "dashboard-view.js"));
const CoinsView = require(join(here, "..", "coins-view.js"));
const OrderbookView = require(join(here, "..", "orderbook-view.js"));
globalThis.CoinsView = CoinsView;
const indexHtml = readFileSync(join(here, "..", "index.html"), "utf8");
const stylesCss = readFileSync(join(here, "..", "styles.css"), "utf8");

function coinsView(coins) {
  return { mixdepths: [{ mixdepth: 2, coins }] };
}

test("pocketStatus: frozen coin is not mislabeled Unconfirmed", () => {
  const view = coinsView([
    { value_sats: 8000000, frozen: true, confirmations: 90 },
    { value_sats: 9420000, frozen: false, confirmations: 90 },
  ]);
  const s = DashboardView.pocketStatus({ mixdepth: 2 }, view, 17420000, 9420000);
  assert.equal(s.kind, "frozen");
  assert.equal(s.easy, "Part frozen");
  assert.equal(s.expert, "Frozen");
});

test("pocketStatus: unconfirmed, both, confirmed, empty, unavailable", () => {
  const unconf = DashboardView.pocketStatus(
    { mixdepth: 2 },
    coinsView([{ value_sats: 100, confirmations: 0 }]),
    100,
    0
  );
  assert.equal(unconf.easy, "Waiting to confirm");
  assert.equal(unconf.expert, "Unconfirmed");

  const both = DashboardView.pocketStatus(
    { mixdepth: 2 },
    coinsView([
      { value_sats: 100, frozen: true, confirmations: 5 },
      { value_sats: 50, confirmations: 0 },
    ]),
    150,
    0
  );
  assert.equal(both.kind, "frozen-unconfirmed");
  assert.match(both.easy, /Part frozen/);
  assert.match(both.expert, /Frozen \+ unconfirmed/);

  const ok = DashboardView.pocketStatus(
    { mixdepth: 2 },
    coinsView([{ value_sats: 100, confirmations: 3 }]),
    100,
    100
  );
  assert.equal(ok.kind, "confirmed");

  assert.equal(DashboardView.pocketStatus({ mixdepth: 2 }, null, 0, 0).kind, "empty");

  const unknown = DashboardView.pocketStatus({ mixdepth: 2 }, null, 100, 40);
  assert.equal(unknown.kind, "unavailable");
  assert.doesNotMatch(unknown.easy, /Unconfirmed/);
});

test("grouped sats with BTC equivalent and grouped prose numbers", () => {
  assert.equal(DashboardView.satsWithBtc(10000000), "10,000,000 sats (0.10000000 BTC)");
  assert.equal(
    DashboardView.groupNumbersInText("cap 20000 sats at block 284912, ~4000-80000 sats"),
    "cap 20,000 sats at block 284,912, ~4,000-80,000 sats"
  );
});

test("activity rows are beginner-friendly with signs and copy in Expert", () => {
  const list = DashboardView.renderActivityList({
    items: [
      { txid: "a".repeat(64), direction: "receive", amount_sats: 5200000, confirmed: false, height: 0, mixdepths: [3] },
      { txid: "b".repeat(64), direction: "mix", amount_sats: 10850000, confirmed: true, height: 284912, mixdepths: [0, 1] },
      { txid: "c".repeat(64), direction: "send", amount_sats: 1500000, confirmed: true, height: 284800, mixdepths: [1] },
    ],
    notes: [],
  });
  assert.match(list.html, /Received/);
  assert.match(list.html, /Mixed for privacy/);
  assert.match(list.html, /Sent/);
  assert.match(list.html, /\+5,200,000 sats/);
  assert.match(list.html, /0\.05200000 BTC/);
  assert.match(list.html, /0 confirmations/);
  assert.match(list.html, /Block 284,912/);
  assert.match(list.html, /Copy txid/);
  assert.match(list.html, /Pocket 3/);
  assert.match(list.html, /MD3/);
  assert.doesNotMatch(list.html, />receive</);
});

test("Easy warning shows plain sentence only; Expert keeps formatted code", () => {
  const html = CoinsView.warningItemHtml({
    code: "address_reuse",
    message: "Address reused in Mixdepth 2 — spend together or none.",
    severity: "warn",
    mixdepths_involved: [2],
  });
  const easy = html.match(/<span class="easy-only">([\s\S]*?)<\/span>/)[1];
  assert.doesNotMatch(easy, /address_reuse/);
  assert.doesNotMatch(easy, /Mixdepth/);
  assert.match(easy, /Pocket 2/);
  assert.match(html, /<code class="warn-code">address_reuse<\/code>/);
  assert.match(html, /\[MD 2\]/);
});

test("selection bar shows total and pocket-isolation warning", () => {
  const bar = CoinsView.renderCombineBar(
    [
      { utxo: "a:0", mixdepth: 0, tone: "good", chain: "receive", care: "cleaner", value_sats: 1000000 },
      { utxo: "b:0", mixdepth: 1, tone: "good", chain: "receive", care: "cleaner", value_sats: 2000000 },
    ],
    "expert"
  );
  assert.match(bar.html, /3,000,000 sats/);
  assert.match(bar.html, /pocket isolation would be lost/);
});

test("maker summary is a plain-English live sentence", () => {
  const html = DashboardView.makerSummary(
    { ordertype: "reloffer", cjfee_r: "0.00002", cjfee_a: "500", minsize: "100000" },
    71010000
  );
  assert.match(html, /You offer up to/);
  assert.match(html, /0\.71010000 BTC/);
  assert.match(html, /0\.002%/);
  assert.match(html, /minimum fee 500 sats/);
  assert.match(html, /100,000 sats \(0\.00100000 BTC\)/);
});

test("offer panel: summary first, explainer collapsed, fields in a grid", () => {
  const r = DashboardView.renderMakerPanel(
    {
      running: false,
      phase: "idle",
      message:
        "Eligible confirmed balance: 71010000 sats. Offering never starts automatically.",
      offer: { ordertype: "reloffer", cjfee_r: "0.00002", cjfee_a: "500", minsize: "100000", txfee: "0" },
    },
    { mode: "expert", open: true }
  );
  assert.match(r.html, /id="maker-summary"/);
  assert.ok(r.html.indexOf('id="maker-summary"') < r.html.indexOf("maker-explainer-details"));
  assert.match(r.html, /<details class="maker-explainer-details">/);
  assert.match(r.html, /class="maker-fields"/);
  assert.match(r.html, /Minimum size \(sats\)/);
});

test("orderbook summary cards and single source line", () => {
  const r = OrderbookView.renderOrderbook(
    {
      available: true,
      offer_count: 2,
      fee_range_display: "0.02% – 0.15%",
      offers: [
        { maker_id: "makerA", ordertype: "sw0reloffer", minsize: 100000, maxsize: 50000000, cjfee_r: 0.0002, has_bond: true },
        { maker_id: "makerB", ordertype: "sw0absoffer", minsize: 50000, maxsize: 2000000, cjfee_a: 500, has_bond: false },
      ],
      maker_count: 2,
      bonded_offer_count: 1,
      fee_range: "0.02% – 0.15%",
      listed_capacity_sats: 52000000,
      project_fee_sats: 0,
      updated_hint: "Source: local watcher (loopback only).",
    },
    { mode: "expert" }
  );
  assert.match(r.html, /PROJECT FEE|Project fee/);
  assert.match(r.html, /0 sats/);
  assert.match(r.html, /1 bonded/);
  assert.equal((r.html.match(/loopback only/g) || []).length, 1);
  assert.match(r.html, /data-sort="minsize"/);
  assert.match(r.html, /Copy maker|aria-label="Copy maker id"/);
});

test("settings and setup hierarchy copy", () => {
  assert.match(indexHtml, /Connection &amp; backends|Connection & backends/);
  assert.match(indexHtml, /id="settings-makers-current"/);
  assert.match(indexHtml, /class="setup-steps"/);
  assert.match(indexHtml, /Real funds:/);
  assert.match(indexHtml, /id="password-strength"/);
  assert.match(indexHtml, /Anyone with these words can spend the wallet/);
});

test("CSS: targets, focus rings, coins footer, reduced motion, teal comment intact", () => {
  assert.match(stylesCss, /input\[type="checkbox"\] \{\s*width: 24px;\s*height: 24px;/);
  assert.match(stylesCss, /\.balance-sync-pill \{ min-height: 28px;/);
  assert.match(stylesCss, /#btn-send-learn-more \{ min-height: 32px; \}/);
  assert.match(stylesCss, /:focus-visible/);
  assert.match(stylesCss, /\.md-column \.md-actions \{[^}]*grid-column: 1 \/ -1;/s);
  assert.match(stylesCss, /prefers-reduced-motion: reduce/);
  assert.match(stylesCss, /\/\* =+\s*\n\s*Design style: Teal/);
});

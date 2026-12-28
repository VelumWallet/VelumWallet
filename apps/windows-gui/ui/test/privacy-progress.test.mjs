/**
 * Node tests for Privacy progress scoring/rendering.
 * Run: node --test apps/windows-gui/ui/test/privacy-progress.test.mjs
 */
import { createRequire } from "node:module";
import test from "node:test";
import assert from "node:assert/strict";
import { fileURLToPath } from "node:url";
import { dirname, join } from "node:path";

const require = createRequire(import.meta.url);
const here = dirname(fileURLToPath(import.meta.url));
const PP = require(join(here, "..", "privacy-progress.js"));
const CoinsView = require(join(here, "..", "coins-view.js"));

const coin = (sats, over = {}) => ({
  value_sats: sats, confirmations: 6, frozen: false,
  chain: "receive", address_reused: false, ...over,
});
const view = (pockets, synced = true) => ({
  synced,
  mixdepths: pockets.map((coins, md) => ({ mixdepth: md, coins })),
});

test("empty wallet: no percentage", () => {
  const t = PP.score(view([[], [], [], [], []]));
  assert.equal(t.state, "empty");
  assert.equal(t.percent, null);
  assert.match(PP.renderDashboard(view([[]]), "easy").html, /No coins yet/);
  assert.doesNotMatch(PP.renderDashboard(view([[]]), "easy").html, /~\d+%/);
});

test("unsynced: no percentage even with coins", () => {
  const t = PP.score(view([[coin(1000)]], false));
  assert.equal(t.state, "unsynced");
  assert.equal(t.percent, null);
  assert.match(PP.renderDashboard(view([[coin(1000)]], false), "easy").html, /Sync your wallet/);
});

test("unconfirmed-only: waiting, no percentage", () => {
  const v = view([[coin(5000, { confirmations: 0 })]]);
  const t = PP.score(v);
  assert.equal(t.state, "waiting");
  assert.equal(t.percent, null);
  assert.match(PP.renderDashboard(v, "easy").html, /Waiting to confirm/);
});

test("all Pocket 0 external is 0%", () => {
  assert.equal(PP.score(view([[coin(100000)]])).percent, 0);
});

test("all Pocket 4 external is 100% (no cap)", () => {
  assert.equal(PP.score(view([[], [], [], [], [coin(100000)]])).percent, 100);
});

test("leftover change gets zero credit at any depth", () => {
  const t = PP.score(view([[], [], [], [], [coin(100000, { chain: "change" })]]));
  assert.equal(t.percent, 0);
  assert.equal(t.buckets.find((b) => b.key === "leftover").sats, 100000);
});

test("address-reused coins count at half weight", () => {
  const t = PP.score(view([[], [], [coin(100000, { address_reused: true })]]));
  assert.equal(t.percent, Math.round(85 / 2)); // 0.85 * 0.5
});

test("sats-weighted, not coin-count weighted", () => {
  // One large mixed coin vs many dust unmixed coins.
  const dust = Array.from({ length: 50 }, () => coin(100));
  const t = PP.score(view([dust, [], [], [], [coin(1000000)]]));
  assert.ok(t.percent >= 99, `expected >=99, got ${t.percent}`);
});

test("worked example: 0.6 BTC Pocket 2 + 0.3 unmixed + 0.1 leftover = ~51%", () => {
  const v = view([
    [coin(30000000), coin(10000000, { chain: "change" })],
    [],
    [coin(60000000)],
  ]);
  assert.equal(PP.score(v).percent, 51);
});

test("segment shares sum to 100%", () => {
  const t = PP.score(view([
    [coin(12345), coin(6789, { chain: "change" })],
    [coin(22222)],
    [coin(33333, { address_reused: true })],
    [coin(4444, { chain: "change" })],
    [coin(5555)],
  ]));
  const sum = t.buckets.reduce((s, b) => s + b.share, 0);
  assert.ok(Math.abs(sum - 100) < 1e-9, `shares sum ${sum}`);
});

test("unconfirmed excluded from numerator and denominator, noted", () => {
  const v = view([[], [], [], [], [coin(100000), coin(900000, { confirmations: 0 })]]);
  const t = PP.score(v);
  assert.equal(t.percent, 100);
  assert.equal(t.unconfirmedSats, 900000);
  assert.match(PP.renderDashboard(v, "easy").html, /waiting to confirm \(not counted yet\)/);
});

test("frozen coins counted by pocket, noted in Expert", () => {
  const v = view([[], [], [coin(100000, { frozen: true })]]);
  assert.equal(PP.score(v).percent, 85);
  assert.match(PP.renderDashboard(v, "expert").html, /frozen \(counted by pocket/);
  assert.doesNotMatch(PP.renderDashboard(v, "easy").html, /frozen \(counted/);
});

test("dashboard: ~% label, aria composition, focusable info, honest copy", () => {
  const html = PP.renderDashboard(view([[coin(50000)], [coin(50000)]]), "easy").html;
  assert.match(html, /Privacy progress/);
  assert.match(html, /~35%/);
  assert.match(html, /role="img" aria-label="Privacy progress about 35 percent/);
  assert.match(html, /<details class="pp-info"><summary/);
  assert.match(html, /approximate guide, not a guarantee/);
  assert.doesNotMatch(html, /[Aa]nonymity %/);
});

test("expert dashboard adds legend and weight/provenance caveat", () => {
  const html = PP.renderDashboard(view([[coin(50000)], [coin(50000)]]), "expert").html;
  assert.match(html, /pp-legend/);
  assert.match(html, /Well-mixed/);
  assert.match(html, /no CoinJoin provenance/);
  assert.match(html, /coins in mixed pockets/);
});

test("per-pocket mini-bar: empty pocket is empty track, no 0%", () => {
  const empty = PP.renderMiniBar({ mixdepth: 3, coins: [] });
  assert.match(empty.html, /pp-bar-mini pp-bar-empty/);
  assert.doesNotMatch(empty.html, /0%/);
  const full = PP.renderMiniBar({ mixdepth: 0, coins: [coin(1000), coin(1000, { chain: "change" })] });
  assert.match(full.html, /pp-seg-leftover/);
  assert.match(full.html, /pp-seg-unmixed/);
});

test("expert breakdown table recomputes the headline", () => {
  const v = view([[coin(30000000)], [], [coin(60000000)]]);
  const { html, score } = PP.renderExpertBreakdown(v);
  assert.match(html, /Privacy progress breakdown \(~57%/);
  assert.equal(score.percent, 57);
  assert.match(html, /<th>Bucket<\/th><th>Sats<\/th><th>Share<\/th><th>Coins<\/th><th>Weight<\/th>/);
});

test("coins list carries mini-bars and expert-only breakdown", () => {
  const v = {
    synced: true, total_sats: 90000000, notes: [],
    mixdepths: [0, 1, 2, 3, 4].map((md) => ({
      mixdepth: md, label: "Mixdepth " + md, badge: "MD" + md,
      total_sats: md === 0 ? 30000000 : md === 2 ? 60000000 : 0,
      spendable_sats: md === 0 ? 30000000 : md === 2 ? 60000000 : 0,
      hygiene_note: "", warnings: [],
      coins: md === 0 ? [{ ...coin(30000000), utxo: "a:0", address: "tb1qx", index: 0, derivation_path: "m/84'/1'/0'/0/0", notes: [] }]
        : md === 2 ? [{ ...coin(60000000), utxo: "b:0", address: "tb1qy", index: 0, derivation_path: "m/84'/1'/2'/0/0", notes: [] }]
        : [],
    })),
  };
  const easy = CoinsView.renderCoinList(v, { mode: "easy" }).html;
  assert.equal((easy.match(/pp-bar-mini/g) || []).length, 5);
  assert.doesNotMatch(easy, /pp-breakdown/);
  const expert = CoinsView.renderCoinList(v, { mode: "expert" }).html;
  assert.match(expert, /pp-breakdown/);
});

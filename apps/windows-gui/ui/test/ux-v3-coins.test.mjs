/**
 * UX v3 Coins redesign tests: full-width stacked pocket sections,
 * summary strip, hide-empty toggle, sortable table, one status pill
 * per coin, expandable detail row, Easy vs Expert columns, empty
 * states.
 * Run: node --test apps/windows-gui/ui/test/ux-v3-coins.test.mjs
 */
import assert from "node:assert/strict";
import { createRequire } from "node:module";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { test } from "node:test";

const require = createRequire(import.meta.url);
const uiDir = join(dirname(fileURLToPath(import.meta.url)), "..");
const CoinsView = require(join(uiDir, "coins-view.js"));

const TX = (ch) => ch.repeat(64);
function coin(over) {
  return Object.assign({
    utxo: TX("a") + ":0",
    value_sats: 100000,
    address: "tb1qexampleaddress0000000000000000000000",
    chain: "receive",
    confirmations: 6,
    frozen: false,
    address_reused: false,
    derivation_path: "m/84'/1'/0'/0/0",
    notes: [],
  }, over || {});
}
function pocket(md, coins) {
  const total = coins.reduce((s, c) => s + c.value_sats, 0);
  return {
    mixdepth: md, label: "Mixdepth " + md, badge: "MD" + md,
    total_sats: total, spendable_sats: total,
    hygiene_note: "", warnings: [], coins,
  };
}
function sampleView() {
  const mixdepths = [
    pocket(0, [
      coin({ utxo: TX("a") + ":0", value_sats: 100000, confirmations: 6 }),
      coin({ utxo: TX("b") + ":1", value_sats: 50000, confirmations: 0 }),
      coin({ utxo: TX("c") + ":0", value_sats: 20000, chain: "change", confirmations: 3 }),
    ]),
    pocket(1, [
      coin({ utxo: TX("d") + ":0", value_sats: 80000, confirmations: 10, label: "After first mix" }),
      coin({ utxo: TX("e") + ":2", value_sats: 30000, confirmations: 4, frozen: true }),
    ]),
    pocket(2, []),
    pocket(3, []),
    pocket(4, []),
  ];
  return {
    synced: true, notes: [], mixdepths,
    total_sats: mixdepths.reduce((s, m) => s + m.total_sats, 0),
  };
}
const count = (html, re) => (html.match(re) || []).length;

test("full-width stacked sections, no five-column grid", () => {
  const r = CoinsView.renderCoinList(sampleView(), { mode: "easy" });
  assert.doesNotMatch(r.html, /md-columns/);
  assert.match(r.html, /class="coins-sections coins-mode-easy"/);
  assert.equal(count(r.html, /class="mixdepth-coins coins-pocket/g), 5);
  assert.equal(count(r.html, /<table class="coins-table">/g), 2);
  // Pocket isolation hint appears exactly once.
  assert.equal(count(r.html, /coins-isolation-hint/g), 1);
  assert.match(r.html, /should not be combined/);
});

test("summary strip partitions the balance", () => {
  const view = sampleView();
  const s = CoinsView.coinsSummary(view);
  // mixed: 80k confirmed receive in pocket 1; unmixed: 100k pocket 0
  // + 20k change leftover; incoming 50k; frozen 30k.
  assert.deepEqual(
    [s.totalSats, s.mixedSats, s.unmixedSats, s.incomingSats, s.frozenSats],
    [280000, 80000, 120000, 50000, 30000]);
  assert.equal(s.mixedSats + s.unmixedSats + s.incomingSats + s.frozenSats, s.totalSats);
  const r = CoinsView.renderCoinList(view, { mode: "easy" });
  for (const key of ["total", "mixed", "unmixed", "incoming", "frozen"]) {
    assert.match(r.html, new RegExp('data-summary="' + key + '"'));
  }
  assert.match(r.html, /Total balance[\s\S]*?0\.00280000 BTC/);
  assert.match(r.html, /Mixed[\s\S]*?0\.00080000 BTC/);
  // No incoming/frozen tiles when there are none.
  const clean = { synced: true, notes: [], total_sats: 100000,
    mixdepths: [pocket(0, [coin({})]), pocket(1, []), pocket(2, []), pocket(3, []), pocket(4, [])] };
  const rc = CoinsView.renderCoinList(clean, { mode: "easy" });
  assert.doesNotMatch(rc.html, /data-summary="incoming"/);
  assert.doesNotMatch(rc.html, /data-summary="frozen"/);
});

test("pocket sections show one balance, coin count and plain status", () => {
  const r = CoinsView.renderCoinList(sampleView(), { mode: "easy" });
  assert.match(r.html, /Pocket 0/);
  assert.match(r.html, /0\.00170000 BTC <span class="coins-pocket-balance-sats">170,000 sats total/);
  assert.match(r.html, /3 coins/);
  assert.match(r.html, /class="pocket-status">[^<]+</);
  assert.match(r.html, /data-context-menu="pocket"/);
  assert.match(r.html, /data-action="toggle-pocket-collapse"/);
  // No duplicated pocket action buttons; the … menu covers them.
  assert.doesNotMatch(r.html, /btn-mix-pocket|btn-send-pocket|Mix this pocket|Send from this pocket|Receive to this pocket/);
  // Receive button only in empty pockets (3 of them here).
  assert.equal(count(r.html, /btn-new-recv/g), 3);
});

test("hide-empty toggle hides and restores empty pockets", () => {
  const shown = CoinsView.renderCoinList(sampleView(), { mode: "easy" });
  assert.match(shown.html, /id="coins-hide-empty" data-action="coins-hide-empty" \/>/);
  assert.equal(count(shown.html, /coins-pocket/g) >= 5, true);
  assert.equal(shown.hiddenEmptyCount, 0);

  const hidden = CoinsView.renderCoinList(sampleView(), { mode: "easy", hideEmpty: true });
  assert.match(hidden.html, /id="coins-hide-empty" data-action="coins-hide-empty" checked \/>/);
  assert.equal(count(hidden.html, /class="mixdepth-coins coins-pocket/g), 2);
  assert.equal(hidden.hiddenEmptyCount, 3);
  assert.match(hidden.html, /3 empty pockets hidden/);
  assert.doesNotMatch(hidden.html, /btn-new-recv/);

  const emptyWallet = { synced: true, notes: [], total_sats: 0,
    mixdepths: [0, 1, 2, 3, 4].map((i) => pocket(i, [])) };
  const allHidden = CoinsView.renderCoinList(emptyWallet, { hideEmpty: true });
  assert.match(allHidden.html, /All pockets are empty and hidden/);
  assert.equal(count(allHidden.html, /class="mixdepth-coins coins-pocket/g), 0);
});

test("sortable headers carry aria-sort and sorting orders rows", () => {
  const r = CoinsView.renderCoinList(sampleView(), { mode: "easy", sort: "amount" });
  for (const key of ["amount", "label", "status", "confirmations"]) {
    assert.match(r.html, new RegExp('data-action="coins-sort-header" data-sort="' + key + '"'));
  }
  assert.match(r.html, /aria-sort="descending"><button[^>]*data-sort="amount"/);
  assert.match(r.html, /aria-sort="none"><button[^>]*data-sort="label"/);
  // Amount descending inside pocket 0: 100k, 50k, 20k.
  const pocket0 = r.html.split('data-mixdepth="1"')[0];
  const amounts = [...pocket0.matchAll(/data-value-sats="(\d+)"/g)].map((m) => Number(m[1]));
  assert.deepEqual(amounts, [100000, 50000, 20000]);
  // Reversed direction flips the order.
  const rev = CoinsView.renderCoinList(sampleView(),
    { mode: "easy", sort: "amount", sortDirection: "asc" });
  assert.match(rev.html, /aria-sort="ascending"><button[^>]*data-sort="amount"/);
  const revAmounts = [...rev.html.split('data-mixdepth="1"')[0]
    .matchAll(/data-value-sats="(\d+)"/g)].map((m) => Number(m[1]));
  assert.deepEqual(revAmounts, [20000, 50000, 100000]);
  // Label sort uses the coin label / plain descriptor.
  const coins = [coin({ label: "Zebra" }), coin({ utxo: TX("b") + ":0", label: "Alpha" })];
  assert.deepEqual(
    CoinsView.sortCoins(coins, "label", [], "asc", 0).map((c) => c.label),
    ["Alpha", "Zebra"]);
  // Toolbar sort select stays for compatibility, including Label.
  assert.match(r.html, /id="coins-sort"/);
  assert.match(r.html, /<option value="label">Label<\/option>/);
});

test("exactly one status pill per coin row, no badge stacking", () => {
  const r = CoinsView.renderCoinList(sampleView(), { mode: "expert" });
  const rows = r.html.split('<tr class="coin-row"').slice(1);
  assert.equal(rows.length, 5);
  for (const row of rows) {
    const cells = row.split("</tr>")[0];
    assert.equal(count(cells, /coin-status-pill/g), 1, cells);
  }
  assert.doesNotMatch(r.html,
    /hygiene-badge|care-badge|care-pill|coin-md-badge|coin-md-pill|chain-tag|frozen-tag|coin-privacy/);
  // Plain status labels, ids unchanged for filters.
  assert.match(r.html, /coin-status-ready"[^>]*>Unmixed</);
  assert.match(r.html, /coin-status-ready"[^>]*>Mixed</);
  assert.match(r.html, /coin-status-incoming"[^>]*>Incoming \(0 confirmations\)</);
  assert.match(r.html, /coin-status-needs-care"[^>]*>Needs care</);
  assert.match(r.html, /coin-status-frozen"[^>]*>Frozen</);
  assert.equal(CoinsView.coinStatus(coin({}), [], 1).id, "ready");
  assert.equal(CoinsView.coinStatus(coin({}), []).label, "Ready · 6 confirmations");
  // No duplicated row action buttons; single … menu per row.
  assert.doesNotMatch(r.html, /btn-send-one|btn-freeze|btn-unfreeze/);
  assert.equal(count(r.html, /data-action="open-context-menu" aria-label="Actions for this coin"/g), 5);
});

test("row hooks for context menu, guards and selection survive", () => {
  const r = CoinsView.renderCoinList(sampleView(), { mode: "easy" });
  assert.match(r.html, /<tr class="coin-row" tabindex="0" data-context-menu="coin" data-utxo="a{64}:0" data-care="cleaner" data-mixdepth="0" data-address="tb1q[^"]*" data-confirmations="6" data-frozen="false"/);
  assert.match(r.html, /<input type="checkbox" class="coin-check" data-utxo="a{64}:0" data-mixdepth="0" data-chain="receive" data-care="cleaner" data-value-sats="100000" data-hygiene-tone="good"/);
  assert.match(r.html, /data-chain="change" data-care="needs_care"/);
});

test("detail row carries copy actions and technical fields", () => {
  const r = CoinsView.renderCoinList(sampleView(), { mode: "easy" });
  assert.equal(count(r.html, /<tr class="coin-detail-row">/g), 5);
  assert.match(r.html, /<details class="coin-details"><summary>Details<\/summary>/);
  assert.match(r.html, /data-copy="tb1qexampleaddress[^"]*" aria-label="Copy coin address"/);
  assert.match(r.html, new RegExp('data-copy="' + TX("a") + '" aria-label="Copy transaction id"'));
  assert.match(r.html, new RegExp('data-copy="' + TX("a") + ':0" aria-label="Copy coin outpoint"'));
  assert.match(r.html, new RegExp('data-open-txid="' + TX("a") + '"'));
  assert.match(r.html, /Frozen<\/span><span class="coin-detail-value">Yes — frozen</);
  // Derivation path is Expert-only.
  assert.doesNotMatch(r.html, /m\/84/);
  const expert = CoinsView.renderCoinList(sampleView(), { mode: "expert" });
  assert.match(expert.html, /Derivation path/);
  assert.match(expert.html, /m\/84&#39;\/1&#39;\/0&#39;\/0\/0/);
});

test("Easy columns are plain; Expert adds address, outpoint, mixdepth", () => {
  const easy = CoinsView.renderCoinList(sampleView(), { mode: "easy" });
  for (const head of ["Amount", "Label", "Status", "Confirmations"]) {
    assert.match(easy.html, new RegExp(">" + head + '<span class="coins-sort-arrow"'));
  }
  assert.doesNotMatch(easy.html, /coins-col-address|coins-col-outpoint|coins-col-md/);
  // Label column: own label, else plain descriptor.
  assert.match(easy.html, /<span class="coin-label">After first mix<\/span>/);
  assert.match(easy.html, /<span class="coin-label">Received<\/span>/);
  assert.match(easy.html, /<span class="coin-label">Leftover<\/span>/);
  assert.match(easy.html, /<span class="coin-label">Mixed coin<\/span>/);
  assert.equal(CoinsView.coinLabel(coin({ label: "  Rent  " }), 0), "Rent");

  const expert = CoinsView.renderCoinList(sampleView(), { mode: "expert" });
  assert.match(expert.html, /coins-table coins-table-expert/);
  assert.match(expert.html, /<th scope="col" class="coins-col-address">Address<\/th>/);
  assert.match(expert.html, /<th scope="col" class="coins-col-outpoint">Outpoint<\/th>/);
  assert.match(expert.html, /<th scope="col" class="coins-col-md">Mixdepth<\/th>/);
  assert.match(expert.html, /class="addr coin-addr" title="tb1qexampleaddress[^"]*">tb1q\.\.\./);
  assert.match(expert.html, /aaaaaa\.\.\.aaaaaa:0/);
  assert.match(expert.html, /<td class="coins-col-md">1<\/td>/);
});

test("empty wallet, empty pocket and filtered-empty states", () => {
  const emptyWallet = { synced: true, notes: [], total_sats: 0,
    mixdepths: [0, 1, 2, 3, 4].map((i) => pocket(i, [])) };
  const r = CoinsView.renderCoinList(emptyWallet, { mode: "easy" });
  assert.match(r.html, /class="coins-empty-wallet"/);
  assert.match(r.html, /Receive into Pocket 0 to get started/);
  assert.equal(count(r.html, /class="mixdepth-coins coins-pocket/g), 5);
  assert.match(r.html, /No coins yet/);
  assert.equal(count(r.html, /btn-new-recv/g), 5);

  const filtered = CoinsView.renderCoinList(sampleView(),
    { mode: "easy", filter: "frozen" });
  assert.match(filtered.html, /No coins match this filter/);
  // Pocket 1 has the frozen coin, so its table still renders.
  assert.equal(count(filtered.html, /<tr class="coin-row"/g), 1);
  assert.match(filtered.html, /coin-status-frozen/);
});

test("coin labels and addresses are escaped", () => {
  const view = { synced: true, notes: [], total_sats: 1000,
    mixdepths: [pocket(0, [coin({
      value_sats: 1000, label: '<img src=x onerror="pwn">',
      address: 'tb1q"><script>alert(1)</script>',
    })])] };
  const r = CoinsView.renderCoinList(view, { mode: "expert" });
  assert.doesNotMatch(r.html, /<script>|<img/);
  assert.match(r.html, /&lt;img/);
  assert.doesNotMatch(r.html, /onclick=/);
  // No inline styles in the coin table itself (the privacy mini-bar
  // above it predates this redesign and sets its segment widths).
  assert.doesNotMatch(r.html.split("coins-table-wrap")[1], /style=/);
});

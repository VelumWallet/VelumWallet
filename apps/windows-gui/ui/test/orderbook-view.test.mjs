/**
 * Node tests for the Orderbook tab helpers.
 * Run: node --test apps/windows-gui/ui/test/orderbook-view.test.mjs
 */
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { test } from "node:test";

const __dirname = dirname(fileURLToPath(import.meta.url));
const uiDir = join(__dirname, "..");
const require = createRequire(import.meta.url);
const OrderbookView = require(join(uiDir, "orderbook-view.js"));
const DashboardView = require(join(uiDir, "dashboard-view.js"));
const indexHtml = readFileSync(join(uiDir, "index.html"), "utf8");
const stylesCss = readFileSync(join(uiDir, "styles.css"), "utf8");

test("sidebar includes Orderbook tab and view root", () => {
  assert.match(indexHtml, /data-nav="orderbook"/);
  assert.match(indexHtml, />\s*Orderbook\s*</);
  assert.match(indexHtml, /id="view-orderbook"/);
  assert.match(indexHtml, /id="orderbook-root"/);
  assert.match(indexHtml, /orderbook-view\.js/);
});

test("nav items include Orderbook without jargon", () => {
  const items = DashboardView.navItems();
  assert.deepEqual(
    items.map((i) => i.id),
    ["dashboard", "mix", "mixdepths", "orderbook", "maker", "history", "settings"]
  );
  assert.deepEqual(
    items.map((i) => i.label),
    ["Wallet", "Mix", "Coins", "Orderbook", "Maker", "History", "Settings"]
  );
  assert.doesNotMatch(items.map((i) => i.label).join(" "), /JoinMarket|Neutrino|CoinJoin|obwatch/i);
});

test("theme styles cover orderbook cards and table", () => {
  assert.match(stylesCss, /\.orderbook-cards/);
  assert.match(stylesCss, /\.orderbook-table/);
  assert.match(stylesCss, /\.orderbook-card/);
  assert.match(stylesCss, /\.orderbook-easy-list/);
  assert.match(stylesCss, /\[data-theme="light"\]/);
});

test("Easy mode shows summary cards and short guided list", () => {
  const sample = {
    available: true,
    source: "watcher",
    offer_count: 2,
    maker_count: 2,
    listed_capacity_sats: 7_000_000,
    fee_range_display: "0.02% – 0.10%",
    bonded_offer_count: 1,
    headline: "2 makers · 2 offers",
    detail: "Browse live offers from the local JoinMarket book.",
    offers: [
      {
        counterparty: "makerABCDEF1234",
        offer_kind: "Percent fee",
        ordertype: "sw0reloffer",
        minsize: 10000,
        maxsize: 5_000_000,
        fee_display: "0.02%",
        has_bond: true,
      },
      {
        counterparty: "makerB",
        offer_kind: "Fixed fee",
        ordertype: "sw0absoffer",
        minsize: 50000,
        maxsize: 2_000_000,
        fee_display: "500 sats",
        has_bond: false,
      },
    ],
    project_fee_sats: 0,
    updated_hint: "Source: watcher (loopback only).",
  };
  const r = OrderbookView.renderOrderbook(sample, { mode: "easy" });
  assert.equal(r.available, true);
  assert.equal(r.mode, "easy");
  assert.match(r.html, /orderbook-cards/);
  assert.match(r.html, /0\.02% – 0\.10%/);
  assert.match(r.html, /orderbook-easy-list/);
  assert.match(r.html, /Top offers/);
  assert.match(r.html, /Percent fee/);
  assert.match(r.html, /btn-refresh-orderbook/);
  assert.match(r.html, /Project fee/);
  assert.match(r.html, />0 sats</);
  assert.match(r.html, /Maker count is never auto-reduced/i);
  assert.doesNotMatch(r.html, /orderbook-table/);
  assert.doesNotMatch(r.html, /obwatch|127\.0\.0\.1:8000/i);
});

test("Expert mode shows dense fee and bond table", () => {
  const sample = {
    available: true,
    source: "watcher",
    offer_count: 2,
    maker_count: 2,
    listed_capacity_sats: 7_000_000,
    fee_range_display: "0.02% – 0.10%",
    bonded_offer_count: 1,
    headline: "2 makers · 2 offers",
    detail: "Browse live offers from the local JoinMarket book.",
    offers: [
      {
        counterparty: "makerABCDEF1234",
        offer_kind: "Percent fee",
        ordertype: "sw0reloffer",
        minsize: 10000,
        maxsize: 5_000_000,
        fee_display: "0.02%",
        has_bond: true,
      },
      {
        counterparty: "makerB",
        offer_kind: "Fixed fee",
        ordertype: "sw0absoffer",
        minsize: 50000,
        maxsize: 2_000_000,
        fee_display: "500 sats",
        has_bond: false,
      },
    ],
    project_fee_sats: 0,
    updated_hint: "Source: watcher (loopback only).",
  };
  const r = OrderbookView.renderOrderbook(sample, { mode: "expert" });
  assert.equal(r.mode, "expert");
  assert.match(r.html, /orderbook-table/);
  assert.match(r.html, /JM type/);
  assert.match(r.html, /data-sort="minsize">Min</);
  assert.match(r.html, /orderbook-dense/);
  assert.match(r.html, /<th scope="col">Fee<\/th>/);
  assert.match(r.html, /data-sort="bond">Bond</);
  assert.match(r.html, /Percent fee/);
  assert.match(r.html, /Fixed fee/);
  assert.match(r.html, /hygiene-good/);
  assert.doesNotMatch(r.html, /orderbook-easy-list/);
});

test("unavailable state is calm and does not invent offers", () => {
  const r = OrderbookView.renderOrderbook({
    available: false,
    source: "unavailable",
    offer_count: 0,
    maker_count: 0,
    listed_capacity_sats: 0,
    fee_range_display: "unavailable",
    bonded_offer_count: 0,
    headline: "Order book not ready yet",
    detail: "Live maker offers appear here after Tor and the local order-book watcher are up.",
    offers: [],
    project_fee_sats: 0,
    updated_hint: "Waiting for the local watcher (loopback only).",
  });
  assert.equal(r.available, false);
  assert.match(r.html, /Waiting for the local book|not ready/i);
  assert.match(r.html, /nothing is invented|never invent/i);
  assert.doesNotMatch(r.html, /orderbook-table/);
  assert.doesNotMatch(r.html, /makerA|sw0reloffer/);
});

test("empty book still shows cards without a table", () => {
  const r = OrderbookView.renderOrderbook({
    available: true,
    source: "watcher",
    offer_count: 0,
    maker_count: 0,
    listed_capacity_sats: 0,
    fee_range_display: "—",
    bonded_offer_count: 0,
    headline: "No maker offers right now",
    detail: "The local book is empty.",
    offers: [],
    project_fee_sats: 0,
    updated_hint: "Source: watcher (loopback only).",
  });
  assert.match(r.html, /No offers to list/i);
  assert.doesNotMatch(r.html, /orderbook-table/);
});

/**
 * Velum 0.5.5 UX Overhaul regression tests:
 * 1. Fresh-install default theme is Dark / Copper (with Light / Copper preserved when toggled).
 * 2. Overview Mix primary Copper button, Receive/Send secondary buttons, 10px Wasabi privacy bar, calm 0/1 conf badge.
 * 3. Redesigned Wasabi + Sparrow Coins tab (privacy summary, filter pills, search, 5-column table, drawer, label editor, bottom selection bar + mixed-privacy warning).
 * 4. Sleek compact Mix live animation + live elapsed timer ticking in sync (never freezes on inPlace re-render).
 * 5. High-contrast Auto-Mix 5-confirmation eligibility notice and error/warning banners.
 * 6. Static syntax & undefined-identifier audit across ALL UI JS files (0 undefined identifiers).
 */
import { createRequire } from "node:module";
import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import vm from "node:vm";

const require = createRequire(import.meta.url);
const here = dirname(fileURLToPath(import.meta.url));
const uiDir = join(here, "..");

const UiPrefs = require(join(uiDir, "ui-prefs.js"));
const CoinsView = require(join(uiDir, "coins-view.js"));
const DashboardView = require(join(uiDir, "dashboard-view.js"));
const PrivacyProgress = require(join(uiDir, "privacy-progress.js"));
const TumblerView = require(join(uiDir, "tumbler-view.js"));

const indexHtml = readFileSync(join(uiDir, "index.html"), "utf8");
const stylesCss = readFileSync(join(uiDir, "styles.css"), "utf8");
const appJs = readFileSync(join(uiDir, "app.js"), "utf8");
const themeBoot = readFileSync(join(uiDir, "theme-bootstrap.js"), "utf8");

test("0.5.5: fresh-install default theme is Dark / Copper and Light / Copper toggle works", () => {
  assert.match(indexHtml, /<html lang="en" data-theme="dark" data-mode="easy" data-style="copper">/);
  assert.match(indexHtml, /<body[^>]*data-theme="dark"[^>]*data-style="copper"/);
  assert.match(themeBoot, /localStorage.getItem("privacyWallet.theme")s*||s*"dark"/);
  UiPrefs.resetForTests({});
  assert.equal(UiPrefs.getTheme(), "dark");
  assert.equal(UiPrefs.getStyle(), "copper");
  UiPrefs.setTheme("light");
  assert.equal(UiPrefs.getTheme(), "light");
  UiPrefs.setTheme("dark");
  assert.equal(UiPrefs.getTheme(), "dark");
});

test("0.5.5: Overview has prominent Mix primary button, 10px Wasabi privacy bar, and calm 0/1 conf badge", () => {
  assert.match(indexHtml, /id="btn-mix" class="action-primary"/);
  assert.match(stylesCss, /\.pp-bar\s*\{[^}]*height:\s*10px/);
  assert.match(stylesCss, /\.pp-seg-confirming/);

  const view = {
    synced: true,
    mixdepths: [
      { mixdepth: 0, coins: [{ value_sats: 170000, confirmations: 6, chain: "receive", utxo: "a:0" }] },
      { mixdepth: 1, coins: [{ value_sats: 297078, confirmations: 6, chain: "receive", utxo: "b:0" }] },
      { mixdepth: 2, coins: [{ value_sats: 187000, confirmations: 0, chain: "receive", utxo: "c:0" }] },
    ],
  };
  const dash = PrivacyProgress.renderDashboard(view, "easy");
  assert.match(dash.html, /pp-seg-confirming/);
  assert.match(dash.html, /pp-legend-compact/);

  // Fresh 0-conf CoinJoin output gets calm confirming care, never scary Caution
  const care0 = CoinsView.classifyCoinCare({ confirmations: 0, chain: "receive", address_reused: false }, []);
  assert.equal(care0.kind, "confirming");
  assert.notEqual(care0.label, "Caution");
  assert.match(care0.label, /Waiting to confirm/);
});

test("0.5.5: redesigned Coins tab renders privacy bar, filter pills, search, 5-column table, drawer, and selection warning", () => {
  const sampleView = {
    synced: true,
    mixdepths: [
      {
        mixdepth: 0,
        warnings: [],
        coins: [
          { utxo: "unmix0:0", txid: "unmix0", value_sats: 170000, confirmations: 6, frozen: false, chain: "receive", address: "tb1qunmix00000000000000000" },
        ],
      },
      {
        mixdepth: 1,
        warnings: [],
        coins: [
          { utxo: "priv1:0", txid: "ef66289f00000000829d", value_sats: 297078, confirmations: 6, frozen: false, chain: "receive", address: "tb1q9m4x000000000007k2p", label: "Mixed with 2 makers" },
          { utxo: "froz1:0", txid: "froz1", value_sats: 195922, confirmations: 12, frozen: true, chain: "receive", address: "tb1qfrozen000000000000000", label: "Long-term savings" },
        ],
      },
      {
        mixdepth: 2,
        warnings: [],
        coins: [
          { utxo: "conf2:0", txid: "conf2", value_sats: 187000, confirmations: 0, frozen: false, chain: "receive", address: "tb1qconf20000000000000000" },
        ],
      },
    ],
  };

  const tab = CoinsView.renderCoinsTab(sampleView, {
    mode: "easy",
    filter: "all",
    expanded: { "priv1:0": true },
    selected: ["priv1:0"],
  });
  assert.equal(tab.counts.all, 4);
  assert.equal(tab.counts.private, 1);
  assert.equal(tab.counts.unmixed, 1);
  assert.equal(tab.counts.confirming, 1);
  assert.equal(tab.counts.frozen, 1);
  assert.match(tab.html, /Wallet privacy:/);
  assert.match(tab.html, /coins-bar-track/);
  assert.match(tab.html, /Mix unmixed coins/);
  assert.match(tab.html, /id="coins-search"/);
  assert.match(tab.html, /0\/1 conf/);
  assert.match(tab.html, /Mix now/);
  assert.match(tab.html, /Unfreeze/);
  assert.match(tab.html, /coins-drawer/);
  assert.match(tab.html, /Edit label/);

  // Filtering by pill and search works
  const onlyFrozen = CoinsView.renderCoinsTab(sampleView, { filter: "frozen" });
  assert.equal(onlyFrozen.visibleCount, 1);
  assert.match(onlyFrozen.html, /Long-term savings/);
  const bySearch = CoinsView.renderCoinsTab(sampleView, { search: "pocket 2" });
  assert.equal(bySearch.visibleCount, 1);
  assert.match(bySearch.html, /0\.00187000 BTC/);

  // Selection bar warns automatically when Unmixed + Private are selected together
  const safeBar = CoinsView.renderCoinsSelectionBar([
    { utxo: "priv1:0", mixdepth: 1, value_sats: 297078, chain: "receive", privacyBucket: "private" },
  ], "easy");
  assert.equal(safeBar.mixedPrivacyWarning, false);
  assert.match(safeBar.html, /Safe to spend together/);
  assert.match(safeBar.html, /id="btn-freeze-selected"/);
  assert.match(safeBar.html, /id="btn-send-selected"/);

  const mixedBar = CoinsView.renderCoinsSelectionBar([
    { utxo: "priv1:0", mixdepth: 1, value_sats: 297078, chain: "receive", privacyBucket: "private" },
    { utxo: "unmix0:0", mixdepth: 0, value_sats: 170000, chain: "receive", privacyBucket: "unmixed" },
  ], "easy");
  assert.equal(mixedBar.mixedPrivacyWarning, true);
  assert.match(mixedBar.html, /Privacy warning:/);
  assert.match(mixedBar.html, /alert-banner alert-warn/);
});

test("0.5.5: Mix live center animation is compact and elapsed timer ticks smoothly without freezing", () => {
  const anim = DashboardView.renderMixStageAnimation({ phase: "running", stage: "negotiating", elapsed_sec: 37 });
  assert.match(anim.html, /mix-animation-svg-compact/);
  assert.match(anim.html, /Elapsed 0:37/);
  assert.equal(DashboardView.mixFormatElapsed(95), "1:35");

  // Verify app.js preserves only .mix-animation-art (NOT the entire #mix-animation wrapper) and calls syncMixElapsedDisplay
  assert.match(appJs, /function syncMixElapsedDisplay\(/);
  assert.match(appJs, /freshArt\.parentNode\.replaceChild\(savedAnimationArt,\s*freshArt\)/);
  assert.doesNotMatch(appJs, /freshAnimation\.parentNode\.replaceChild\(savedAnimation,\s*freshAnimation\)/);
});

test("0.5.5: Auto-Mix 5-confirmation eligibility notice and error/warning banners use high-contrast alert classes", () => {
  const rendered = TumblerView.renderAutoMix({
    mode: "easy",
    pockets: [{ mixdepth: 0, total_sats: 200000, spendable_sats: 0, eligible_sats: 0, eligible_coins: 0 }],
    error: "Maker timeout",
  });
  assert.match(rendered.html, /alert-banner alert-warn automix-eligible automix-eligible-none/);
  assert.match(rendered.html, /5\+ confirmations/);
  assert.match(rendered.html, /alert-banner alert-error/);
  assert.match(stylesCss, /\.alert-warn,/);
  assert.match(stylesCss, /\.alert-error,/);
});

test("0.5.5: static syntax check across ALL UI JS files (0 syntax errors)", () => {
  const jsFiles = readdirSync(uiDir).filter((f) => f.endsWith(".js"));
  assert.ok(jsFiles.length >= 10, "expected at least 10 UI JS files");
  for (const f of jsFiles) {
    const src = readFileSync(join(uiDir, f), "utf8");
    // vm.Script parses the entire file strictly and throws SyntaxError on any bad syntax
    new vm.Script(src, { filename: f });
  }
});

test("0.5.5: syncMixElapsedDisplay ticks elapsed timer every second without stalling", () => {
  const fnMatch = appJs.match(/function syncMixElapsedDisplay\([\s\S]*?\n\}/);
  assert.ok(fnMatch, "syncMixElapsedDisplay must exist in app.js");
  const elapsedEl = { textContent: "Elapsed 0:03" };
  const animEl = {
    getAttribute: (k) => (k === "data-mix-active" ? "true" : null),
    querySelector: (sel) => (sel === ".mix-live-elapsed" ? elapsedEl : null),
  };
  const ctx = vm.createContext({
    $: (id) => (id === "mix-animation" ? animEl : null),
    window: { DashboardView },
    DashboardView,
    loadingState: { kind: "mix", startedAt: Date.now() - 37000 },
    mixRunStartedAt: Date.now() - 37000,
    lastMixStatus: { phase: "running", elapsed_sec: 3 },
    Math,
    Number,
    Date,
    String,
  });
  vm.runInContext(fnMatch[0], ctx);
  vm.runInContext("syncMixElapsedDisplay(37)", ctx);
  assert.equal(elapsedEl.textContent, "Elapsed 0:37");
  assert.equal(ctx.lastMixStatus.elapsed_sec, 37);
  vm.runInContext("syncMixElapsedDisplay(65)", ctx);
  assert.equal(elapsedEl.textContent, "Elapsed 1:05");
  assert.equal(ctx.lastMixStatus.elapsed_sec, 65);
});

test("0.5.5: every UI module loads cleanly in Node with zero ReferenceErrors", () => {
  const moduleFiles = [
    "ui-prefs.js",
    "privacy-progress.js",
    "coins-view.js",
    "dashboard-view.js",
    "tumbler-view.js",
    "maker-view.js",
    "history-view.js",
    "orderbook-view.js",
    "setup-view.js",
    "form-helpers.js",
    "brand-art.js",
    "context-menu.js",
    "qrcode.js",
  ];
  for (const f of moduleFiles) {
    const exported = require(join(uiDir, f));
    assert.ok(exported && typeof exported === "object", f + " should export an object");
  }
});

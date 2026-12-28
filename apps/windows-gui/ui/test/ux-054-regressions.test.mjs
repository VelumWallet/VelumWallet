/**
 * Velum 0.5.4 regression tests:
 * - renderMixPanelRoot must not reference undefined `error` (fixes Preview Mix
 *   silently discarding preview and leaving Confirm Mix disabled for both
 *   fixed amounts like 100,000 sats and Max/sweep).
 * - previewMixFlow preserves lastMixPreview + lastMixSnapshot and enables
 *   Confirm Mix for both 100,000 sats and Max/sweep.
 * - renderAutoMixRoot cleanly scrolls Auto-Mix error into view when `error` is set.
 * - Independent Project & Official Channels notice + velumwallet.com / verify
 *   links + GPG key 652B262562C9FDCF + zero background auto-update wording in
 *   Settings -> About and NSIS LICENSE-NOTICE.txt.
 */
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { test } from "node:test";
import vm from "node:vm";

const here = dirname(fileURLToPath(import.meta.url));
const uiDir = join(here, "..");
const guiDir = join(uiDir, "..");
const require = createRequire(import.meta.url);
const FormHelpers = require(join(uiDir, "form-helpers.js"));
const DashboardView = require(join(uiDir, "dashboard-view.js"));

const appJs = readFileSync(join(uiDir, "app.js"), "utf8");
const indexHtml = readFileSync(join(uiDir, "index.html"), "utf8");
const licenseNotice = readFileSync(
  join(guiDir, "src-tauri", "windows", "LICENSE-NOTICE.txt"),
  "utf8"
);

function extractFunction(src, name) {
  const marker = new RegExp("(?:async\\s+)?function\\s+" + name + "\\s*\\(");
  const m = marker.exec(src);
  assert.ok(m, "Function not found: " + name);
  const start = m.index;
  const openBrace = src.indexOf("{", start);
  let depth = 0;
  for (let i = openBrace; i < src.length; i++) {
    const ch = src[i];
    if (ch === "{") depth++;
    else if (ch === "}") {
      depth--;
      if (depth === 0) return src.slice(start, i + 1);
    }
  }
  throw new Error("Unbalanced braces for " + name);
}

test("0.5.4: renderMixPanelRoot does not throw and previewMixFlow enables Confirm Mix for 100,000 sats and Max", async () => {
  const renderMixFn = extractFunction(appJs, "renderMixPanelRoot");
  const previewMixFn = extractFunction(appJs, "previewMixFlow");
  const applyGateFn = extractFunction(appJs, "applyMixConfirmGate");
  const mixGateFn = extractFunction(appJs, "mixConfirmGate");

  // Source guard: no misplaced tumbler/error block in renderMixPanelRoot
  assert.doesNotMatch(renderMixFn, /if\s*\(\s*error\s*\)/);
  assert.doesNotMatch(renderMixFn, /tumbler-start-error/);

  function makeEl(id, extra = {}) {
    return {
      id,
      value: "",
      checked: false,
      disabled: false,
      innerHTML: "",
      textContent: "",
      className: "",
      classList: {
        _set: new Set(),
        add(c) { this._set.add(c); },
        remove(c) { this._set.delete(c); },
        contains(c) { return this._set.has(c); },
      },
      _attrs: {},
      setAttribute(k, v) { this._attrs[k] = String(v); },
      removeAttribute(k) { delete this._attrs[k]; },
      getAttribute(k) { return k in this._attrs ? this._attrs[k] : null; },
      focus() {},
      contains() { return false; },
      querySelectorAll() { return []; },
      scrollIntoView() {},
      addEventListener() {},
      removeEventListener() {},
      ...extra,
    };
  }

  for (const scenario of [
    { label: "typed 100,000 sats", amount_sats: 100000, amount_raw: "100000", sweep: false },
    { label: "Max / sweep", amount_sats: 0, amount_raw: "", sweep: true },
  ]) {
    const els = {
      "mix-panel-root": makeEl("mix-panel-root"),
      "mix-error": makeEl("mix-error"),
      "btn-mix-preview": makeEl("btn-mix-preview"),
      "btn-mix-start": makeEl("btn-mix-start", { disabled: true }),
      "mix-confirm-hint": makeEl("mix-confirm-hint"),
      "mix-mixdepth": makeEl("mix-mixdepth", { value: "0" }),
      "mix-amount": makeEl("mix-amount", { value: scenario.amount_raw }),
      "mix-counterparties": makeEl("mix-counterparties", { value: "4" }),
      "mix-password": makeEl("mix-password", { value: "test-pass" }),
      "mix-privacy-ack": makeEl("mix-privacy-ack", { checked: true }),
    };

    const formVals = {
      mixdepth: 0,
      amount_sats: scenario.amount_sats,
      amount_raw: scenario.amount_raw,
      amount_unit: "sats",
      sweep: scenario.sweep,
      counterparties: 4,
      password: "test-pass",
      amount_error: null,
      counterparties_error: null,
      mixdepth_error: null,
    };

    const previewResponse = {
      network: "signet",
      mixdepth: 0,
      source_mixdepth: 0,
      destination_mixdepth: 1,
      destination_label: "Fresh receive in Pocket 1",
      amount_sats: scenario.sweep ? 490000 : 100000,
      sweep: scenario.sweep,
      counterparties: 4,
      fees: {
        project_fee_sats: 0,
        estimated_miner_fee_sats: 800,
        estimated_maker_fee_sats: 400,
        max_maker_fee_sats: 1200,
        total_estimated_fee_sats: 1200,
      },
      orderbook: { available: true, matching_maker_count: 8, maker_count: 8 },
    };

    let showErrorCalled = false;
    const ctx = vm.createContext({
      window: {
        FormHelpers,
        DashboardView,
        CoinsView: { preferMixPocket: () => 0 },
        scrollY: 0,
        scrollTo() {},
      },
      document: {
        activeElement: null,
        querySelector: () => null,
        querySelectorAll: () => [],
        createElement: (tag) => makeEl(tag),
      },
      FormHelpers,
      DashboardView,
      CoinsView: { preferMixPocket: () => 0 },
      $: (id) => els[id] || null,
      call: async (cmd, args) => {
        assert.equal(cmd, "preview_mix");
        assert.equal(args.mixdepth, 0);
        assert.equal(args.amountSats, scenario.amount_sats);
        return previewResponse;
      },
      setBtnLoading: () => {},
      showError: () => { showErrorCalled = true; },
      epochStale: () => false,
      captureSecretFieldState: (el) => (el ? { value: el.value } : null),
      restoreSecretFieldState: (el, st) => { if (el && st) el.value = st.value; },
      pocketOptionsFromCoins: () => [
        { mixdepth: 0, available_sats: 500000, spendable_sats: 500000, sweepable_sats: 500000, total_sats: 500000 },
      ],
      currentMode: () => "easy",
      preferredMixMakers: () => 4,
      liveMixMinimumSats: () => 50000,
      mixMakerRange: () => ({ min: 2, max: 20 }),
      walletPocketIds: () => [0, 1, 2, 3, 4],
      mixGroupNote: () => "",
      bindMixPanelActions: () => {},
      bindMixFormChangeGuard: () => {},
      bindCopyButtons: () => {},
      syncMixMakerWarning: () => {},
      bindTxidLinks: () => {},
      mixFormValues: () => ({ ...formVals }),
      mixFormValuesOrNull: () => ({ ...formVals }),
      walletEpoch: 1,
      mixPreviewInFlight: false,
      mixStartInFlight: false,
      mixConfirmRefreshing: false,
      mixConfirmNotice: "",
      mixConfirmReasonText: () => "",
      servicesReady: true,
      tumblerPlan: null,
      lastMakerStatus: null,
      mixStatusDismissed: false,
      mixDestAcked: true,
      mixAmountUnit: "sats",
      mixPocketOverride: null,
      mixRunStartedAt: null,
      lastMixPreview: null,
      lastMixSnapshot: null,
      lastMixStatus: null,
      lastSessionStatus: { network: "signet" },
      lastCoinsView: { pockets: [] },
      lastOrderbookView: { available: true, matching_maker_count: 8, maker_count: 8 },
    });

    vm.runInContext(
      [mixGateFn, applyGateFn, renderMixFn, previewMixFn].join("\n\n"),
      ctx
    );

    const res = await vm.runInContext("previewMixFlow()", ctx);
    assert.ok(res, scenario.label + ": previewMixFlow must return the preview");
    assert.equal(showErrorCalled, false, scenario.label + ": must not hit catch/showError");
    assert.ok(ctx.lastMixPreview, scenario.label + ": lastMixPreview must be preserved");
    assert.ok(ctx.lastMixSnapshot, scenario.label + ": lastMixSnapshot must be preserved");
    assert.equal(
      els["btn-mix-start"].disabled,
      false,
      scenario.label + ": Confirm Mix button (#btn-mix-start) must become enabled after Preview fees"
    );
    assert.equal(
      els["btn-mix-start"].getAttribute("data-confirm-reason"),
      "",
      scenario.label + ": Confirm Mix gate reason must be empty"
    );
  }
});

test("0.5.4: renderAutoMixRoot scrolls Auto-Mix error into view when error is set", () => {
  const autoMixFn = extractFunction(appJs, "renderAutoMixRoot");
  assert.match(autoMixFn, /if\s*\(\s*error\s*\)/);
  assert.match(autoMixFn, /tumbler-start-error/);
});

test("0.5.4: Settings About and NSIS LICENSE-NOTICE include independence notice, official links, GPG key, and no auto-update", () => {
  assert.match(indexHtml, /Velum Wallet 0\.5\.\d+/);
  assert.match(indexHtml, /Independent Project &amp; Official Channels/i);
  assert.match(indexHtml, /no exchange, no token, no cloud custody, no mobile app/i);
  assert.match(indexHtml, /no affiliation with any similarly named wallet, exchange, or service/i);
  assert.match(indexHtml, /https:\/\/velumwallet\.com\/verify/);
  assert.match(indexHtml, /652B262562C9FDCF/);
  assert.match(indexHtml, /zero background auto-update/i);
  assert.match(indexHtml, /id="btn-about-website"/);
  assert.match(indexHtml, /id="btn-about-verify"/);

  assert.match(licenseNotice, /INDEPENDENT PROJECT & OFFICIAL CHANNELS/);
  assert.match(licenseNotice, /no exchange, no token, no cloud custody, no mobile app/i);
  assert.match(licenseNotice, /https:\/\/velumwallet\.com/);
  assert.match(licenseNotice, /https:\/\/velumwallet\.com\/verify/);
  assert.match(licenseNotice, /652B262562C9FDCF/);
  assert.match(licenseNotice, /zero background auto-update/i);
});

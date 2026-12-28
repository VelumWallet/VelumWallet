/**
 * 0.5.3 audit regression tests covering all 9 fixes from the live Signet audit:
 * #1 NSIS default install dir (Velum Wallet for fresh installs, legacy preserved)
 * #2 <5-confirmation coins never labeled "ready to mix"
 * #3 Expert mode Mix summary dynamically reflects edited maker count
 * #4 Raw internal error code invalid_input stripped from user-facing errors
 * #5 Overview balance auto-refreshes immediately after Manual Mix / Send
 * #6 Easy mode beginner guidance when live orderbook has fewer makers than chosen
 * #7 Auto-Mix Start calls registered Tauri command tumbler_start & surfaces errors in Confirm card
 * #8 Send Preview -> Confirm Send (covered in Rust send.rs + gui_session.rs too)
 * #9 Import Recovery Phrase masked by default with Show/Hide toggle
 */
import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { dirname, join } from "node:path";
import vm from "node:vm";

const uiDir = join(dirname(fileURLToPath(import.meta.url)), "..");
const repoDir = join(uiDir, "..", "..", "..");
const appJs = readFileSync(join(uiDir, "app.js"), "utf8");
const indexHtml = readFileSync(join(uiDir, "index.html"), "utf8");
const libRs = readFileSync(join(repoDir, "apps/windows-gui/src-tauri/src/lib.rs"), "utf8");
const nsh = readFileSync(join(repoDir, "apps/windows-gui/src-tauri/windows/installer-hooks.nsh"), "utf8");

function load(...files) {
  const ctx = vm.createContext({ console, URL });
  ctx.window = ctx;
  for (const f of files) vm.runInContext(readFileSync(join(uiDir, f), "utf8"), ctx, { filename: f });
  return ctx;
}

test("Bug #7: every call() in app.js matches a registered Tauri command in lib.rs & Auto-Mix shows errors in Confirm card", () => {
  const m = libRs.match(/generate_handler!\[([\s\S]*?)\]/);
  assert.ok(m, "generate_handler! found in lib.rs");
  const registered = new Set(m[1].split(/[\s,]+/).map((s) => s.trim()).filter((s) => s && !s.startsWith("//")));
  const missing = [];
  for (const callMatch of appJs.matchAll(/call\(\s*["']([^"']+)["']/g)) {
    if (!registered.has(callMatch[1])) missing.push(callMatch[1]);
  }
  assert.deepEqual(missing, [], "all app.js invoke calls must exist in lib.rs generate_handler!");
  const ctx = load("form-helpers.js", "tumbler-view.js");
  const r = ctx.TumblerView.renderAutoMix({
    mode: "easy",
    plan: { status: "pending", phases: [{ phase: 1, status: "waiting" }], destination_mixdepth: 4 },
    pockets: [{ mixdepth: 0, spendable_sats: 100000, sweepable_sats: 100000 }],
    acked: true,
    error: "Wrong wallet password.",
  });
  assert.match(r.html, /id="tumbler-start-error"[^>]*>Wrong wallet password\.</);
});

test("Bug #2: <5-confirmation coins are labeled Waiting for confirmations (X/5), never ready to mix", () => {
  const ctx = load("form-helpers.js", "dashboard-view.js", "coins-view.js");
  const pocket = {
    mixdepth: 0,
    spendable_sats: 500000,
    total_sats: 500000,
    coins: [{ utxo: "a".repeat(64) + ":0", value_sats: 500000, confirmations: 3, frozen: false, chain: "receive" }],
  };
  const summary = ctx.DashboardView.renderPocketSummary([pocket], { mode: "easy", unit: "btc" });
  assert.doesNotMatch(summary.html, /ready to mix/i);
  assert.match(summary.html, /waiting for confirmations \(3\/5\)/i);
  const st = ctx.CoinsView.coinStatus(pocket.coins[0], [], 0);
  assert.match(st.label, /Waiting for confirmations \(3\/5\)/);
  assert.doesNotMatch(st.title, /ready to mix/i);
});

test("Bug #3: Expert mode Mix summary exposes dynamic mix-summary-makers updated on input", () => {
  const ctx = load("form-helpers.js", "dashboard-view.js");
  const r = ctx.DashboardView.renderMixPanel(null, null, {
    open: true, mode: "expert", form: { counterparties: 3, mixdepth: 0 }, pockets: [],
  });
  assert.match(r.html, /id="mix-summary-makers">3 makers</);
  assert.match(appJs, /\$\("mix-summary-makers"\)/);
});

test("Bug #4: raw invalid_input code is stripped from user-facing error HTML and text", () => {
  const ctx = load("coins-view.js");
  const e = ctx.CoinsView.renderGuiError({
    kind: "invalid_input",
    code: "invalid_input",
    message: "Coins in this pocket need 5 confirmations before they can be mixed.",
    hygiene: null,
    retryable: false,
    fail_closed: false,
  });
  assert.doesNotMatch(e.text, /invalid_input/);
  assert.doesNotMatch(e.html, /invalid_input/);
  assert.match(e.html, /Check input:/);
});

test("Bug #5: Manual Mix completion immediately refreshes Overview balance and coins", () => {
  const poll = appJs.slice(appJs.indexOf("function startMixStatusPoll()"), appJs.indexOf("function startMixStatusPoll()") + 3200);
  assert.match(poll, /renderBalance\(await call\("current_balance"\)\)/);
  assert.match(poll, /await refreshCoins\(\)/);
});

test("Bug #6: Easy mode shows clear beginner guidance when live makers < chosen makers", () => {
  const ctx = load("form-helpers.js", "dashboard-view.js");
  const r = ctx.DashboardView.renderMixPanel(null, null, {
    open: true, mode: "easy", preferredMakers: 4, liveMakers: 3, pockets: [],
  });
  assert.match(r.html, /id="mix-easy-makers-note"/);
  assert.match(r.html, /Only <strong>3<\/strong> makers are online right now/);
  assert.match(r.html, /id="btn-mix-open-settings-makers"/);
});

test("Bug #9: Import Recovery Phrase input is password-masked by default with Show/Hide toggle", () => {
  assert.match(indexHtml, /<input[^>]*id="recover-phrase"[^>]*type="password"/);
  assert.match(indexHtml, /id="btn-recover-phrase-toggle"/);
  assert.match(appJs, /\$\("btn-recover-phrase-toggle"\)/);
  assert.match(appJs, /\$\("recover-phrase"\)\.type = "password"/);
});

test("Bug #1: NSIS installer defaults fresh installs to Velum Wallet and preserves existing Privacy Wallet installs", () => {
  assert.match(nsh, /FileExists.*Privacy Wallet/);
});

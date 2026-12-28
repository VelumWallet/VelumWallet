/**
 * UX v3 app wiring: Mix Confirm reliability (password preservation,
 * stale-preview auto-refresh, inline disabled reasons, status dismiss),
 * Coins hide-empty/sort-header wiring, and compact Settings groups.
 * Run: node --test apps/windows-gui/ui/test/ux-v3-app.test.mjs
 */
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { test } from "node:test";

const uiDir = join(dirname(fileURLToPath(import.meta.url)), "..");
const appJs = readFileSync(join(uiDir, "app.js"), "utf8");
const indexHtml = readFileSync(join(uiDir, "index.html"), "utf8");
const require = createRequire(import.meta.url);
const UiPrefs = require(join(uiDir, "ui-prefs.js"));

// Extract the pure helpers from app.js (it is a browser script, not a module).
const helperStart = appJs.indexOf("// ---- Mix reliability helpers");
const helperEnd = appJs.indexOf("// ---- end Mix reliability helpers ----");
assert.ok(helperStart > -1 && helperEnd > helperStart, "helper markers present");
const helpers = new Function(
  appJs.slice(helperStart, helperEnd) +
    "\nreturn { mixPreviewFeeTotals, mixFeeChangeIsMaterial," +
    " mixConfirmReasonText, captureSecretFieldState, restoreSecretFieldState," +
    " MIX_FEE_MATERIAL_ABS_SATS, MIX_FEE_MATERIAL_REL };"
)();

const preview = (fees, extra = {}) => ({ fees, ...extra });

test("material fee change: threshold is max(1000 sats, 1%) on fees and receive", () => {
  const base = preview({
    amount_sats: 100000, is_sweep: false,
    worst_case_maker_fee_total_sats: 2000, miner_fee_bound_sats: 500,
    project_fee_sats: 0,
  });
  const totals = helpers.mixPreviewFeeTotals(base);
  assert.equal(totals.totalFeesSats, 2500);
  assert.equal(totals.receiveSats, 100000);

  const small = preview({
    amount_sats: 100000, is_sweep: false,
    worst_case_maker_fee_total_sats: 2400, miner_fee_bound_sats: 600,
    project_fee_sats: 0,
  });
  assert.equal(helpers.mixFeeChangeIsMaterial(base, small), false);

  const feeJump = preview({
    amount_sats: 100000, is_sweep: false,
    worst_case_maker_fee_total_sats: 4000, miner_fee_bound_sats: 500,
    project_fee_sats: 0,
  });
  assert.equal(helpers.mixFeeChangeIsMaterial(base, feeJump), true);

  // 1% of a large receive amount beats the 1000-sat floor.
  const big = preview({
    amount_sats: 5000000, is_sweep: false,
    worst_case_maker_fee_total_sats: 2000, miner_fee_bound_sats: 500,
  });
  const bigMoved = preview({
    amount_sats: 4940000, is_sweep: false,
    worst_case_maker_fee_total_sats: 2000, miner_fee_bound_sats: 500,
  });
  assert.equal(helpers.mixFeeChangeIsMaterial(big, bigMoved), true);
  const bigSmall = preview({
    amount_sats: 4990000, is_sweep: false,
    worst_case_maker_fee_total_sats: 2000, miner_fee_bound_sats: 500,
  });
  assert.equal(helpers.mixFeeChangeIsMaterial(big, bigSmall), false);

  // Sweep receive is amount minus fees.
  const sweep = preview({
    amount_sats: 100000, is_sweep: true,
    worst_case_maker_fee_total_sats: 2000, miner_fee_bound_sats: 500,
  });
  assert.equal(helpers.mixPreviewFeeTotals(sweep).receiveSats, 97500);

  // Missing fee disclosure on either side is always material.
  assert.equal(helpers.mixFeeChangeIsMaterial(base, preview(null)), true);
  assert.equal(helpers.mixFeeChangeIsMaterial(null, base), true);
  assert.equal(helpers.MIX_FEE_MATERIAL_ABS_SATS, 1000);
  assert.equal(helpers.MIX_FEE_MATERIAL_REL, 0.01);
});

test("disabled Confirm reason text covers every gate cause", () => {
  const cases = {
    password_empty: /password/i,
    preview_required: /Preview fees first/,
    preview_stale: /refresh the fees first/,
    thin_orderbook: /Not enough makers available \(need 6, found 2\)/,
    amount_below_minimum: /below the minimum \(50,000 sats\)/,
    ack_required: /confirmation box/,
    in_flight: /please wait/i,
    services_not_ready: /Tor, Neutrino, and JoinMarket/,
    mix_running: /already running/,
    tumbler_running: /Auto-Mix is running/,
    maker_running: /Maker Offer is running/,
  };
  for (const [reason, pattern] of Object.entries(cases)) {
    const text = helpers.mixConfirmReasonText(reason, {
      makers: 6, found: 2, minSats: 50000,
    });
    assert.match(text, pattern, reason);
  }
  assert.match(helpers.mixConfirmReasonText(""), /Ready to confirm/);
});

test("secret field capture/restore keeps value, focus, and caret", () => {
  const el = {
    value: "typed-password", selectionStart: 3, selectionEnd: 5,
    focused: false, range: null,
    focus() { this.focused = true; },
    setSelectionRange(a, b) { this.range = [a, b]; },
  };
  const saved = helpers.captureSecretFieldState(el, el);
  assert.deepEqual(saved, {
    value: "typed-password", focused: true, selectionStart: 3, selectionEnd: 5,
  });
  const fresh = { ...el, value: "", focused: false, range: null,
    focus() { this.focused = true; },
    setSelectionRange(a, b) { this.range = [a, b]; } };
  helpers.restoreSecretFieldState(fresh, saved);
  assert.equal(fresh.value, "typed-password");
  assert.equal(fresh.focused, true);
  assert.deepEqual(fresh.range, [3, 5]);

  // Unfocused field: value restored, focus not stolen.
  const unfocused = helpers.captureSecretFieldState(el, { id: "other" });
  assert.equal(unfocused.focused, false);
  const fresh2 = { ...fresh, value: "", focused: false };
  helpers.restoreSecretFieldState(fresh2, unfocused);
  assert.equal(fresh2.value, "typed-password");
  assert.equal(fresh2.focused, false);
  assert.equal(helpers.captureSecretFieldState(null, null), null);
});

test("Mix password preserved across all repaints; explicit clears stay", () => {
  // Central save/restore in renderMixPanelRoot, preserving by default.
  assert.match(appJs, /const preserveSecrets = opts\.preserveSecrets !== false;/);
  assert.match(appJs, /captureSecretFieldState\(\$\("mix-password"\), document\.activeElement\)/);
  assert.match(appJs, /restoreSecretFieldState\(\$\("mix-password"\), savedSecret\)/);
  // Auto-Mix password gets the same treatment.
  assert.match(appJs, /captureSecretFieldState\(\$\("tumbler-password"\), document\.activeElement\)/);
  assert.match(appJs, /restoreSecretFieldState\(\$\("tumbler-password"\), savedSecret\)/);
  // Clearing paths: finished poll, submitted start, leaving, locking.
  assert.match(appJs, /renderMixPanelRoot\(\{ inPlace: true, preserveSecrets: false \}\)/);
  assert.match(appJs, /renderMixPanelRoot\(\{ preserveSecrets: false \}\)/);
  assert.match(appJs, /renderMixPanelRoot\(\{ preserveSecrets: !submitted \}\)/);
  assert.match(appJs, /lastRenderedMixChoice !== mixChoice/);
  assert.match(appJs, /if \(\$\("tumbler-password"\)\) \$\("tumbler-password"\)\.value = "";/);
  // The password is never routed through the form-values object.
  assert.doesNotMatch(appJs, /\$\("mix-password"\)\.value = keep\.password/);
});

test("stale preview auto-refreshes on Confirm; no dead-end copy remains", () => {
  assert.doesNotMatch(appJs, /Press Preview fees again/);
  assert.match(appJs, /reason: "preview_stale", actionable: true/);
  assert.match(appJs, /btn\.disabled = !gate\.enabled && !gate\.actionable;/);
  assert.match(appJs, /previewMixFlow\(\{ auto: true, keepNotice: true \}\)/);
  assert.match(appJs, /fee preview was refreshed[\s\S]*press Confirm Mix again/);
  assert.match(appJs, /review the new preview above/);
  assert.match(appJs, /fee preview could not be refreshed/);
  // Preview flow reports success/failure to the Confirm handler.
  assert.match(appJs, /return preview;/);
  assert.match(appJs, /if \(mixPreviewInFlight\) return null;/);
  // Start still uses exactly the previewed snapshot.
  assert.match(appJs, /const snap = lastMixSnapshot;/);
  assert.match(appJs, /call\("start_mix", \{/);
});

test("gate covers password, ack, minimum, in-flight, services; reason element ensured", () => {
  for (const reason of [
    "password_empty", "preview_required", "preview_stale", "thin_orderbook",
    "amount_below_minimum", "ack_required", "in_flight", "services_not_ready",
    "mix_running", "tumbler_running", "maker_running",
  ]) {
    assert.match(appJs, new RegExp('reason: "' + reason + '"'), reason);
  }
  assert.match(appJs, /let reasonEl = \$\("mix-confirm-reason"\);/);
  assert.match(appJs, /reasonEl\.id = "mix-confirm-reason";/);
  assert.match(appJs, /reasonEl\.textContent = reasonText;/);
});

test("Mix status dismiss is wired and resets for a new/running Mix", () => {
  assert.match(appJs, /data-action='mix-status-dismiss'/);
  assert.match(appJs, /mixStatusDismissed = true;/);
  assert.match(appJs, /statusDismissed: mixStatusDismissed,/);
  assert.match(appJs, /isActiveMixPhase\(statusPhase\)\) \{\s*\n\s*mixStatusDismissed = false;/);
});

test("Coins hide-empty persists as a boolean pref; sort headers wired", () => {
  UiPrefs.resetForTests({});
  assert.equal(UiPrefs.getCoinsHideEmpty(), false);
  assert.equal(UiPrefs.setCoinsHideEmpty(true), true);
  assert.equal(UiPrefs.getCoinsHideEmpty(), true);
  assert.equal(UiPrefs.setCoinsHideEmpty(false), false);
  assert.equal(UiPrefs.getCoinsHideEmpty(), false);
  UiPrefs.resetForTests({ coinsHideEmpty: true });
  assert.equal(UiPrefs.getCoinsHideEmpty(), true);
  UiPrefs.resetForTests({});

  assert.match(appJs, /hideEmpty: !!coinsState\.hideEmpty,/);
  assert.match(appJs, /coinsState\.hideEmpty = loadCoinsHideEmptyPref\(\);/);
  assert.match(appJs, /el\.id === "coins-hide-empty"/);
  assert.match(appJs, /saveCoinsHideEmptyPref\(coinsState\.hideEmpty\);/);
  assert.match(appJs, /action === "coins-sort-header"/);
  assert.match(appJs, /\["amount", "confirmations", "status", "label"\]\.includes\(key\)/);
  assert.match(appJs, /sortDirection: coinsState\.sortDirection,/);
  // Selection survives the repaint (existing keptSelection path).
  assert.match(appJs, /keptSelection/);
});

test("compact Settings: paired groups, every control ID preserved", () => {
  const settings = indexHtml.slice(
    indexHtml.indexOf('id="view-settings"'),
    indexHtml.indexOf("</main>")
  );
  assert.match(settings, /class="settings-grid"/);
  for (const group of [
    "appearance", "mode", "network", "notifications",
    "mix-defaults", "rescan", "security", "wallet",
  ]) {
    assert.match(settings, new RegExp('data-settings-group="' + group + '"'), group);
  }
  for (const id of [
    "btn-theme-dark", "btn-theme-light", "btn-style-copper", "btn-style-teal",
    "btn-mode-easy", "btn-mode-expert", "mode-descriptions-root",
    "notifications-settings-root", "settings-makers-current",
    "settings-makers-custom", "settings-makers-note",
    "btn-sync", "btn-backend-status", "btn-shutdown", "sync-password",
    "backend-banner", "backend-status", "sync-status", "totals",
    "hygiene-policy", "rescan-older-card", "rescan-scanned-from",
    "rescan-birthday-root", "rescan-password", "btn-rescan-older",
    "rescan-status", "recovery-phrase-card", "recovery-phrase-form",
    "recovery-phrase-password", "btn-recovery-show", "recovery-phrase-error",
    "recovery-phrase-reveal", "recovery-phrase-words", "btn-recovery-hide",
    "btn-quit-settings", "quit-status", "activity-full",
  ]) {
    assert.match(settings, new RegExp('id="' + id + '"'), id);
  }
  for (const hook of [
    'data-theme-choice="dark"', 'data-theme-choice="light"',
    'data-style-choice="copper"', 'data-style-choice="teal"',
    'data-mode-choice="easy"', 'data-mode-choice="expert"',
    'data-makers-choice="2"', 'data-makers-choice="4"', 'data-makers-choice="6"',
    'data-action="view-all-history"',
  ]) {
    assert.ok(settings.includes(hook), hook);
  }
  // Safety-critical copy intact; long hints shortened.
  assert.match(settings, /Anyone with these words can spend the wallet\./);
  assert.match(settings, /no support team will ever ask for them/);
  assert.match(settings, /only ever widens/);
  assert.match(settings, /Connection &amp; backends/);
  assert.doesNotMatch(settings, /larger anonymity set but higher total fees/);
  assert.doesNotMatch(settings, /Stop backends<\/strong> shuts them down until the next unlock/);
});

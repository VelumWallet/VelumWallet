/**
 * Security regressions for the GUI audit fixes (E1, E5-E8, E12-E15,
 * E17-E18, B1/B2, F1-F3, D4/D5/D10 UI parts).
 * Run: node --test apps/windows-gui/ui/test/security-regressions.test.mjs
 */
import assert from "node:assert/strict";
import { createRequire } from "node:module";
import { mkdtempSync, readFileSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { test } from "node:test";

const here = dirname(fileURLToPath(import.meta.url));
const uiDir = join(here, "..");
const guiDir = join(uiDir, "..");
const require = createRequire(import.meta.url);
const FormHelpers = require(join(uiDir, "form-helpers.js"));
const DashboardView = require(join(uiDir, "dashboard-view.js"));
const CoinsView = require(join(uiDir, "coins-view.js"));
const OrderbookView = require(join(uiDir, "orderbook-view.js"));
const SetupView = require(join(uiDir, "setup-view.js"));
const serveUi = require(join(guiDir, "scripts", "serve-ui.js"));

const appJs = readFileSync(join(uiDir, "app.js"), "utf8");
const indexHtml = readFileSync(join(uiDir, "index.html"), "utf8");
const libRs = readFileSync(join(guiDir, "src-tauri", "src", "lib.rs"), "utf8");
const tauriConf = JSON.parse(
  readFileSync(join(guiDir, "src-tauri", "tauri.conf.json"), "utf8")
);
const capabilities = JSON.parse(
  readFileSync(join(guiDir, "src-tauri", "capabilities", "default.json"), "utf8")
);

test("amount parser: invalid input errors and never becomes sweep (B2/E5/F1/F2)", () => {
  const bad = [
    ["", "sats"], ["   ", "sats"], ["abc", "sats"], ["1o00", "sats"],
    ["-5", "sats"], ["+5", "sats"], ["100.5", "sats"], ["1.9", "sats"],
    ["1,000", "sats"], ["0x10", "sats"], ["1e3", "sats"], ["1 000", "sats"],
    ["0", "sats"], ["00", "sats"],
    ["", "btc"], ["abc", "btc"], ["-1", "btc"], ["0,01", "btc"],
    ["1,5", "btc"], ["1e-3", "btc"], ["0x10", "btc"],
    ["0.000000001", "btc"], ["1.123456789", "btc"], ["0", "btc"],
    ["0.00000000", "btc"],
    ["21000001", "btc"], ["99999999999999999999", "sats"],
    [null, "sats"], [undefined, "btc"],
  ];
  for (const [raw, unit] of bad) {
    const r = FormHelpers.parseAmountToSats(raw, unit);
    assert.equal(r.ok, false, `${JSON.stringify(raw)} ${unit}`);
    assert.equal(r.sats, null, `${JSON.stringify(raw)} ${unit} must not be 0/sweep`);
    assert.equal(r.sweep, false);
    assert.ok(r.error);
  }
});

test("amount parser: exact values, and sweep only via explicit Max", () => {
  assert.deepEqual(FormHelpers.parseAmountToSats("1", "sats"),
    { ok: true, sats: 1, sweep: false, error: null });
  assert.equal(FormHelpers.parseAmountToSats(" 10000 ", "sats").sats, 10000);
  assert.equal(FormHelpers.parseAmountToSats("0.00000001", "btc").sats, 1);
  assert.equal(FormHelpers.parseAmountToSats("0.29", "btc").sats, 29000000);
  assert.equal(FormHelpers.parseAmountToSats("1.5", "btc").sats, 150000000);
  assert.equal(FormHelpers.parseAmountToSats("21000000", "btc").sats, 2100000000000000);
  // Explicit Max is the only 0.
  assert.deepEqual(FormHelpers.parseAmountToSats("", "sats", { sweep: true }),
    { ok: true, sats: 0, sweep: true, error: null });
  assert.deepEqual(FormHelpers.parseAmountToSats("0", "btc", { sweep: true }),
    { ok: true, sats: 0, sweep: true, error: null });
});

test("send snapshot: any edit breaks the match (B1/E6/F3)", () => {
  const vals = {
    destination: "bc1qexample", amount_sats: 10000, sweep: false,
    mixdepth: 1, utxo_ids: ["b:1", "a:0"], mode: "easy",
  };
  const snap = FormHelpers.makeSendSnapshot(vals);
  assert.equal(FormHelpers.sendSnapshotMatches(snap, vals), true);
  // Coin order does not matter; everything else does.
  assert.equal(FormHelpers.sendSnapshotMatches(snap,
    { ...vals, utxo_ids: ["a:0", "b:1"] }), true);
  for (const edit of [
    { destination: "bc1qother" },
    { amount_sats: 0, sweep: true },
    { amount_sats: 10001 },
    { amount_sats: null },
    { mixdepth: 2 },
    { utxo_ids: ["a:0"] },
    { utxo_ids: [] },
    { mode: "expert" },
  ]) {
    assert.equal(FormHelpers.sendSnapshotMatches(snap, { ...vals, ...edit }),
      false, JSON.stringify(edit));
  }
  assert.equal(FormHelpers.sendSnapshotMatches(null, vals), false);
});

test("mix snapshot: amount/makers/pocket/sweep edits break the match", () => {
  const vals = {
    mixdepth: 0, amount_sats: 50000, sweep: false,
    counterparties: 4, utxo_ids: [],
  };
  const snap = FormHelpers.makeMixSnapshot(vals);
  assert.equal(FormHelpers.mixSnapshotMatches(snap, vals), true);
  for (const edit of [
    { amount_sats: 60000 }, { amount_sats: 0, sweep: true },
    { amount_sats: null }, { counterparties: 5 }, { counterparties: null },
    { mixdepth: 1 },
  ]) {
    assert.equal(FormHelpers.mixSnapshotMatches(snap, { ...vals, ...edit }),
      false, JSON.stringify(edit));
  }
  // Dashboard gate agrees: typed 0 does not match a sweep preview.
  const sweepPreview = {
    source_mixdepth: 0, amount_sats: 0, sweep: true, counterparties: 4,
    fees: { is_sweep: true },
  };
  assert.equal(DashboardView.mixPreviewMatchesSettings(sweepPreview,
    { mixdepth: 0, amount_sats: 0, counterparties: 4, sweep: false }), false);
  assert.equal(DashboardView.mixPreviewMatchesSettings(sweepPreview,
    { mixdepth: 0, amount_sats: 0, counterparties: 4, sweep: true }), true);
  assert.equal(DashboardView.mixPreviewMatchesSettings(sweepPreview,
    { mixdepth: 0, amount_sats: null, amount_error: "x", counterparties: 4, sweep: true }), false);
});

test("send panel: stale preview disables Confirm and keeps live form values", () => {
  const preview = {
    mixdepth: 1, amount_sats: 1000, destination: "bc1qpreviewed",
    requires_privacy_ack: true, check: { allowed: true, blocks: [], warnings: [] },
  };
  const stale = DashboardView.renderSendPanel({
    mode: "easy", preview, previewCurrent: false, privacyAck: true,
    destination: "bc1qedited", amountRaw: "0,5", amount_sats: null,
    mixdepth: 1, network: "bitcoin",
  });
  assert.equal(stale.canConfirm, false);
  assert.match(stale.html, /id="btn-send-confirm"[^>]*disabled/);
  assert.match(stale.html, /send-preview-stale/);
  // The edited (invalid) amount text and destination stay visible.
  assert.match(stale.html, /value="bc1qedited"/);
  assert.match(stale.html, /value="0,5"/);
  assert.match(stale.html, /placeholder="bc1…"/);
  assert.doesNotMatch(stale.html, /autocomplete="current-password"/);

  const current = DashboardView.renderSendPanel({
    mode: "easy", preview, previewCurrent: true, privacyAck: true,
    destination: "bc1qpreviewed", amountRaw: "1000", amount_sats: 1000,
    mixdepth: 1, network: "signet",
  });
  assert.equal(current.canConfirm, true);
  assert.match(current.html, /placeholder="tb1…"/);
  assert.equal(DashboardView.destinationPlaceholder("regtest"), "bcrt1…");
  assert.equal(DashboardView.destinationPlaceholder(""), "Destination address");
});

test("esc escapes single quotes in every view module (E12)", () => {
  const hostile = `"><svg onload='x'>&`;
  for (const view of [FormHelpers, DashboardView, CoinsView, OrderbookView]) {
    const out = view.esc(hostile);
    assert.doesNotMatch(out, /[<>"']/);
    assert.match(out, /&#39;/);
    assert.match(out, /&quot;/);
  }
  // Hostile maker fields render inert in the orderbook.
  const r = OrderbookView.renderOrderbook({
    available: true, source: "watcher", offer_count: 1, maker_count: 1,
    listed_capacity_sats: 1000, fee_range_display: "x", bonded_offer_count: 0,
    headline: "h", detail: "d", project_fee_sats: 0,
    offers: [{
      counterparty: `"><svg onload=alert(1)>`, ordertype: "reloffer",
      minsize: 1, maxsize: 2, cjfee_display: "0.1", has_bond: false,
    }],
  }, { mode: "expert" });
  assert.doesNotMatch(r.html, /<svg onload/);
});

test("clearSeedFields empties phrase, mnemonic, reveal list and passwords (E7/D10)", () => {
  const els = new Map();
  const mk = (id) => {
    const el = {
      id, value: "secret", innerHTML: "words", textContent: "words",
      dataset: { keep: "1" }, firstChild: null,
      classList: { _s: new Set(), add(c) { this._s.add(c); }, contains(c) { return this._s.has(c); } },
      removeChild() {},
    };
    els.set(id, el);
    return el;
  };
  for (const id of ["recover-phrase", "unlock-password", "password",
    "recover-password", "send-password", "mix-password", "maker-password",
    "mnemonic-once", "recovery-phrase-words", "recovery-phrase-reveal"]) mk(id);
  const doc = {
    getElementById: (id) => els.get(id) || null,
    querySelectorAll: () => [...els.values()],
  };
  FormHelpers.clearSeedFields(doc);
  for (const id of ["recover-phrase", "unlock-password", "password",
    "recover-password", "send-password", "mix-password", "maker-password"]) {
    assert.equal(els.get(id).value, "", id);
  }
  assert.equal(els.get("mnemonic-once").innerHTML, "");
  assert.equal(els.get("mnemonic-once").dataset.keep, undefined);
  assert.ok(els.get("mnemonic-once").classList.contains("hidden"));
  assert.equal(els.get("recovery-phrase-words").textContent, "");
});

test("new-wallet password rule: 12+ chars, common passwords refused (D5)", () => {
  assert.equal(SetupView.PASSWORD_MIN_LEN, 12);
  assert.equal(SetupView.passwordMeetsRule("12345678"), false);
  assert.equal(SetupView.passwordMeetsRule("password123"), false);
  assert.equal(SetupView.passwordMeetsRule("password1234"), false);
  assert.equal(SetupView.passwordMeetsRule("aaaaaaaaaaaa"), false);
  assert.equal(SetupView.passwordMeetsRule("a-long-enough-phrase"), true);
  // Counts characters, not bytes.
  assert.equal(SetupView.passwordMeetsRule("🔑".repeat(12)), false); // repeated
  assert.match(SetupView.passwordRuleText(), /at least 12 characters/i);
});

test("serve-ui: malformed URL, traversal, tests and symlinks refused (E15)", async () => {
  assert.equal(serveUi.parsePort("1430"), 1430);
  assert.equal(serveUi.parsePort("0"), null);
  assert.equal(serveUi.parsePort("70000"), null);
  assert.equal(serveUi.parsePort("abc"), null);
  assert.equal(serveUi.resolveRequestPath(uiDir, "/%E0%A4%A").status, 400);
  assert.equal(serveUi.resolveRequestPath(uiDir, "/../src-tauri/tauri.conf.json").status, 403);
  assert.equal(serveUi.resolveRequestPath(uiDir, "/%2e%2e/%2e%2e/etc/passwd").status, 403);
  assert.equal(serveUi.resolveRequestPath(uiDir, "/test/security-regressions.test.mjs").status, 403);
  assert.equal(serveUi.resolveRequestPath(uiDir, "/index.html").status, 200);

  const root = mkdtempSync(join(tmpdir(), "velum-ui-"));
  const outside = mkdtempSync(join(tmpdir(), "velum-out-"));
  writeFileSync(join(root, "index.html"), "hello");
  writeFileSync(join(outside, "secret.txt"), "secret");
  symlinkSync(join(outside, "secret.txt"), join(root, "link.txt"));
  const server = serveUi.createServer(root);
  await new Promise((r) => server.listen(0, "127.0.0.1", r));
  const port = server.address().port;
  try {
    const ok = await fetch(`http://127.0.0.1:${port}/index.html`);
    assert.equal(ok.status, 200);
    const bad = await fetch(`http://127.0.0.1:${port}/%E0%A4%A`);
    assert.equal(bad.status, 400);
    const link = await fetch(`http://127.0.0.1:${port}/link.txt`);
    assert.equal(link.status, 403);
    const alive = await fetch(`http://127.0.0.1:${port}/index.html`);
    assert.equal(alive.status, 200, "server survives malformed URL");
  } finally {
    server.close();
  }
});

test("Tauri shell: no forced Signet/no-auth, scoped shell, no global bridge (E1/E8/E18)", () => {
  assert.doesNotMatch(libRs, /apply_signet_dev_env_defaults/);
  assert.doesNotMatch(libRs, /set_var\("NEUTRINO_NETWORK"/);
  assert.doesNotMatch(libRs, /set_var\("NEUTRINO_NO_AUTH"/);
  assert.match(libRs, /remove_var\("NEUTRINO_NO_AUTH"\)/);
  assert.match(libRs, /VELUM_DEV_ALLOW_NEUTRINO_NO_AUTH/);
  assert.match(libRs, /acquire_single_instance_lock/);
  assert.match(libRs, /tokio::time::timeout/);

  assert.equal(tauriConf.app.withGlobalTauri, false);
  const csp = tauriConf.app.security.csp;
  assert.match(csp, /script-src 'self'/);
  assert.doesNotMatch(csp, /unsafe-eval|script-src[^;]*unsafe-inline/);
  assert.match(csp, /base-uri 'none'/);
  assert.match(csp, /form-action 'none'/);
  assert.match(csp, /object-src 'none'/);

  const perms = capabilities.permissions;
  assert.equal(perms.length, 1);
  assert.equal(perms[0].identifier, "shell:allow-open");
  assert.deepEqual(perms[0].allow, [
    { url: "^https://velumwallet\\.com$" },
    { url: "^https://velumwallet\\.com/verify$" },
    { url: "^https://mempool\\.space/tx/[0-9a-fA-F]{64}$" },
    { url: "^https://mempool\\.space/signet/tx/[0-9a-fA-F]{64}$" },
  ]);
  assert.doesNotMatch(JSON.stringify(capabilities), /core:default/);
});

test("UI copy and fields: neutral network copy, protected secret fields (E7/E13/E17)", () => {
  assert.doesNotMatch(indexHtml, /recommended to start/);
  assert.doesNotMatch(indexHtml, /autocomplete="(current|new)-password"/);
  assert.match(indexHtml, /id="recover-phrase"[^>]*autocomplete="off"[^>]*spellcheck="false"/);
  assert.match(indexHtml, /<script src="form-helpers\.js"><\/script>/);
  assert.doesNotMatch(appJs, /amountInputToSats/);
  assert.doesNotMatch(appJs, /Number\(amt\.value\) \|\| 0/);
  // Passwords are not restored across repaints.
  assert.doesNotMatch(appJs, /\$\("send-password"\)\.value = vals\.password/);
  assert.doesNotMatch(appJs, /\$\("mix-password"\)\.value = keep\.password/);
  // No pre-wallet backend warmup in boot's locked/error paths.
  const boot = appJs.slice(appJs.indexOf("async function boot()"));
  assert.match(boot, /if \(st\.unlocked\) \{\s*\n\s*warmupBackends\(\)/);
  // Idle auto-lock hook + seed auto-hide are wired.
  assert.match(appJs, /AUTO_LOCK_IDLE_MS = 15 \* 60 \* 1000/);
  assert.match(appJs, /MNEMONIC_ONCE_HIDE_MS/);
  assert.match(appJs, /RECOVERY_REVEAL_HIDE_MS/);
  // IPC timeouts are applied in call().
  assert.equal(FormHelpers.ipcTimeoutMs("session_status"), 30000);
  assert.ok(FormHelpers.ipcTimeoutMs("sync_wallet") > FormHelpers.ipcTimeoutMs("session_status"));
  assert.equal(FormHelpers.isIdleExpired(0, 1000, 500), false);
  assert.equal(FormHelpers.isIdleExpired(1000, 1600, 500), true);
});

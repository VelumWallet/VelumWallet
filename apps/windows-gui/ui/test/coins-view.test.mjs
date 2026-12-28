/**
 * Node tests for the read-only Coins view helpers.
 * Run: node --test apps/windows-gui/ui/test/coins-view.test.mjs
 * No Tauri, no WebKit, no DOM.
 */
import { createRequire } from "node:module";
import test from "node:test";
import assert from "node:assert/strict";
import { fileURLToPath } from "node:url";
import { dirname, join } from "node:path";

const require = createRequire(import.meta.url);
const here = dirname(fileURLToPath(import.meta.url));
const CoinsView = require(join(here, "..", "coins-view.js"));

function sampleCoinList() {
  return {
    synced: true,
    total_sats: 30000,
    notes: ["gap-limit scan advanced indices (round 1); re-scanning"],
    mixdepths: [
      {
        mixdepth: 0,
        label: "Mixdepth 0",
        badge: "MD0",
        total_sats: 10000,
        spendable_sats: 10000,
        hygiene_note: "Keep Mixdepth 0 separate — never spend it together with another mixdepth.",
        warnings: [],
        coins: [
          {
            utxo: "aaa:0",
            address: "bc1qrecv0",
            value_sats: 10000,
            confirmations: 6,
            frozen: false,
            chain: "receive",
            index: 0,
            derivation_path: "m/84'/0'/0'/0/0",
            address_reused: false,
            notes: [],
          },
        ],
      },
      {
        mixdepth: 1,
        label: "Mixdepth 1",
        badge: "MD1",
        total_sats: 0,
        spendable_sats: 0,
        hygiene_note: "Keep Mixdepth 1 separate.",
        warnings: [],
        coins: [],
      },
      {
        mixdepth: 2,
        label: "Mixdepth 2",
        badge: "MD2",
        total_sats: 20000,
        spendable_sats: 15000,
        hygiene_note: "Keep Mixdepth 2 separate.",
        warnings: [
          {
            code: "address_reuse",
            severity: "warning",
            message: "Address reuse: one address in Mixdepth 2 holds 2 coins.",
            mixdepths_involved: [2],
            subjects: ["bc1qreused"],
          },
        ],
        coins: [
          {
            utxo: "bbb:0",
            address: "bc1qreused",
            value_sats: 15000,
            confirmations: 3,
            frozen: false,
            chain: "receive",
            index: 1,
            derivation_path: "m/84'/0'/2'/0/1",
            address_reused: true,
            notes: ["Address reused — spend all coins on this address together or none."],
          },
          {
            utxo: "ccc:1",
            address: "bc1qchg",
            value_sats: 5000,
            confirmations: 0,
            frozen: false,
            chain: "change",
            index: 0,
            derivation_path: "m/84'/0'/2'/1/0",
            address_reused: false,
            notes: ["Change output — stays in this mixdepth.", "Unconfirmed."],
          },
        ],
      },
      {
        mixdepth: 3,
        label: "Mixdepth 3",
        badge: "MD3",
        total_sats: 0,
        spendable_sats: 0,
        hygiene_note: "Keep Mixdepth 3 separate.",
        warnings: [],
        coins: [],
      },
      {
        mixdepth: 4,
        label: "Mixdepth 4",
        badge: "MD4",
        total_sats: 0,
        spendable_sats: 0,
        hygiene_note: "Keep Mixdepth 4 separate.",
        warnings: [],
        coins: [],
      },
    ],
  };
}

test("empty mixdepths stay visible and are never merged", () => {
  const view = sampleCoinList();
  const problems = CoinsView.assertSeparated(view, 5);
  assert.deepEqual(problems, []);
  const rendered = CoinsView.renderCoinList(view);
  assert.equal(rendered.mixdepthCount, 5);
  assert.equal(rendered.emptyCount, 3);
  assert.equal(rendered.coinCount, 3);
  assert.equal(rendered.synced, true);
  assert.equal(rendered.totalSats, 30000);
  // Every mixdepth section is present, including empty ones.
  for (let i = 0; i < 5; i++) {
    assert.match(rendered.html, new RegExp('data-mixdepth="' + i + '"'));
  }
  assert.match(rendered.html, /No coins yet/);
  assert.match(rendered.html, /Request a fresh address below to receive into this pocket/);
  // The repeated per-column "keep separate" reminder is omitted; the page lead covers it.
  assert.doesNotMatch(rendered.html, /Keep Mixdepth 0 separate/);
  // Coins are not collapsed into one list.
  assert.equal((rendered.html.match(/class="[^"]*mixdepth-coins[^"]*"/g) || []).length, 5);
});

test("unsynced coin list says so instead of presenting zero as fact", () => {
  const view = {
    synced: false,
    total_sats: 0,
    notes: ["Not synced yet — wait for services to finish loading, then refresh coins."],
    mixdepths: [0, 1, 2, 3, 4].map((i) => ({
      mixdepth: i,
      label: "Mixdepth " + i,
      badge: "MD" + i,
      total_sats: 0,
      spendable_sats: 0,
      hygiene_note: "Keep separate.",
      warnings: [],
      coins: [],
    })),
  };
  const rendered = CoinsView.renderCoinList(view);
  assert.equal(rendered.synced, false);
  assert.match(rendered.html, /Not synced yet/);
  assert.equal(rendered.emptyCount, 5);
});

test("per-coin notes and reuse warnings render", () => {
  const rendered = CoinsView.renderCoinList(sampleCoinList());
  assert.match(rendered.html, /address_reuse/);
  assert.match(rendered.html, /reused address/);
  assert.match(rendered.html, /Unconfirmed/);
  // Derivation path moved to Expert detail in UX v3.
  assert.doesNotMatch(rendered.html, /m\/84&#39;/);
  assert.match(CoinsView.renderCoinList(sampleCoinList(), { mode: "expert" }).html,
    /m\/84&#39;\/0&#39;\/2&#39;\/1\/0/);
  assert.match(rendered.html, /Change output/);
  assert.match(rendered.html, /bc1qreused/);
});

test("cross-mixdepth dry-run spend check renders a block end-to-end", () => {
  const check = {
    allowed: false,
    mixdepth: null,
    total_sats: 25000,
    blocks: [
      {
        code: "cross_mixdepth_merge",
        severity: "block",
        message:
          "Blocked: coins from different mixdepths (MD0, MD2) must not be spent together.",
        mixdepths_involved: [0, 2],
        subjects: ["aaa:0", "bbb:0"],
      },
    ],
    warnings: [
      {
        code: "unconfirmed_coin",
        severity: "warning",
        message: "Warning: some selected coins are unconfirmed.",
        mixdepths_involved: [2],
        subjects: ["ccc:1"],
      },
    ],
  };
  const rendered = CoinsView.renderSpendCheck(check);
  assert.equal(rendered.allowed, false);
  assert.match(rendered.className, /blocked/);
  assert.deepEqual(rendered.blockCodes, ["cross_mixdepth_merge"]);
  assert.deepEqual(rendered.warnCodes, ["unconfirmed_coin"]);
  assert.match(rendered.html, /Nothing was sent/i);
  assert.match(rendered.html, /cross_mixdepth_merge/);
  assert.match(rendered.html, /\[MD 0, 2\]/);
  assert.match(rendered.html, /unconfirmed_coin/);
  // Must never claim a broadcast happened.
  assert.doesNotMatch(rendered.html, /broadcast|sent to the network|transaction submitted/i);
});

test("allowed dry-run still says nothing was sent", () => {
  const rendered = CoinsView.renderSpendCheck({
    allowed: true,
    mixdepth: 2,
    total_sats: 15000,
    blocks: [],
    warnings: [],
  });
  assert.equal(rendered.allowed, true);
  assert.match(rendered.html, /nothing was sent/i);
  assert.match(rendered.html, /Mixdepth 2/);
});

test("structured GuiError path (hygiene + fail-closed) renders for the UI", () => {
  const hygieneErr = {
    kind: "hygiene",
    code: "cross_mixdepth_merge",
    message: "Blocked: coins from different mixdepths",
    hygiene: {
      code: "cross_mixdepth_merge",
      severity: "block",
      message: "Blocked: coins from different mixdepths (MD0, MD1)",
      mixdepths_involved: [0, 1],
      subjects: [],
    },
    retryable: false,
    fail_closed: false,
  };
  const h = CoinsView.renderGuiError(hygieneErr);
  assert.equal(h.failClosed, false);
  assert.equal(h.kind, "hygiene");
  assert.equal(h.code, "cross_mixdepth_merge");
  assert.match(h.html, /cross_mixdepth_merge/);
  assert.match(h.html, /sev-block|gui-error/);

  const torErr = {
    kind: "tor_required",
    code: "tor_required",
    message: "Tor is required but unavailable — networking is blocked (fail-closed)",
    hygiene: null,
    retryable: true,
    fail_closed: true,
  };
  const t = CoinsView.renderGuiError(torErr);
  assert.equal(t.failClosed, true);
  assert.match(t.text, /\[blocked: Tor required\]/);
  assert.match(t.html, /fail-closed/);

  const plain = CoinsView.renderGuiError("wallet is locked");
  assert.equal(plain.text, "wallet is locked");
  assert.equal(plain.kind, "string");
});

test("backend status fail-closed banner", () => {
  const status = {
    tor: {
      name: "tor",
      state: "failed",
      detail: "stopped; will not restart until retried",
      failure: { code: "tor_exhausted", message: "restart limit reached" },
      restart_attempts: 3,
      total_failures: 3,
    },
    neutrino: { name: "neutrino", state: "stopped", detail: "not running", failure: null, restart_attempts: 0, total_failures: 0 },
    jm: { name: "jmwalletd", state: "stopped", detail: "not running", failure: null, restart_attempts: 0, total_failures: 0 },
    tor_required: true,
    network_allowed: false,
    fail_closed: true,
    summary: "Network blocked (fail-closed): Tor unavailable — restart limit reached.",
  };
  const r = CoinsView.renderBackendStatus(status);
  assert.equal(r.failClosed, true);
  assert.match(r.className, /fail-closed/);
  assert.match(r.html, /Network blocked/);
  assert.match(r.html, /tor_exhausted/);
  assert.match(r.html, /state-failed/);
});

test("hygiene report renders blocks and warnings", () => {
  const report = {
    synced: true,
    blocks: [
      {
        code: "mixdepth_mismatch",
        severity: "block",
        message: "Blocked: coin claims Mixdepth 3 but derives to Mixdepth 0.",
        mixdepths_involved: [3, 0],
        subjects: ["aaa:0"],
      },
    ],
    warnings: [
      {
        code: "address_reuse",
        severity: "warning",
        message: "Address reuse: one address in Mixdepth 0 holds 2 coins.",
        mixdepths_involved: [0],
        subjects: ["bc1qx"],
      },
      {
        code: "gap_limit",
        severity: "warning",
        message: "21 unused addresses in a row on Mixdepth 1.",
        mixdepths_involved: [1],
        subjects: [],
      },
    ],
    policy: "Each mixdepth is a separate privacy boundary.",
  };
  const r = CoinsView.renderHygieneReport(report);
  assert.equal(r.hasBlocks, true);
  assert.equal(r.hasWarnings, true);
  assert.equal(r.blockCount, 1);
  assert.equal(r.warnCount, 2);
  assert.match(r.html, /mixdepth_mismatch/);
  assert.match(r.html, /gap_limit/);
  assert.match(r.html, /separate privacy boundary/);
});

test("new receive address card shows gap-limit warning", () => {
  const info = {
    mixdepth: 0,
    label: "Mixdepth 0",
    address: "bc1qfresh",
    index: 25,
    derivation_path: "m/84'/0'/0'/0/25",
    warnings: [
      {
        code: "gap_limit",
        severity: "warning",
        message: "26 unused addresses in a row on Mixdepth 0.",
        mixdepths_involved: [0],
        subjects: [],
      },
    ],
  };
  const r = CoinsView.renderReceiveAddress(info);
  assert.equal(r.hasGapWarning, true);
  assert.equal(r.address, "bc1qfresh");
  assert.match(r.html, /gap_limit/);
  assert.match(r.html, /bc1qfresh/);
});

test("HTML escaping prevents injection from API strings", () => {
  const rendered = CoinsView.renderGuiError({
    kind: "internal",
    code: "x",
    message: '<script>alert(1)</script>',
    hygiene: null,
    retryable: false,
    fail_closed: false,
  });
  assert.doesNotMatch(rendered.html, /<script>/);
  assert.match(rendered.html, /&lt;script&gt;/);
});

test("merged or gapped mixdepth slots are rejected by invariant check", () => {
  const bad = sampleCoinList();
  bad.mixdepths = [bad.mixdepths[0], bad.mixdepths[2]]; // skipped MD1
  const problems = CoinsView.assertSeparated(bad, 5);
  assert.ok(problems.length >= 1);
  assert.ok(problems.some((p) => /expected 5|slot holds|gaps/i.test(p)));
});

test("pocket sections use a full-width table and BTC amounts", () => {
  const rendered = CoinsView.renderCoinList(sampleCoinList());
  assert.doesNotMatch(rendered.html, /md-columns/);
  assert.match(rendered.html, /coins-sections/);
  assert.match(rendered.html, /coins-table/);
  assert.match(rendered.html, /md-index/);
  assert.match(rendered.html, /0\.00010000 BTC/);
  assert.match(rendered.html, /Good|Caution/);
  assert.match(rendered.html, /confirmations/);
  assert.match(rendered.html, /\+ Request new address/);
});

test("change-chain row shows Needs care labeling", () => {
  const rendered = CoinsView.renderCoinList(sampleCoinList());
  assert.match(rendered.html, /Needs care/);
  assert.match(rendered.html, /data-chain="change"/);
  assert.match(rendered.html, /data-care="needs_care"/);
  // One status per coin: this leftover is unconfirmed, so Incoming
  // outranks Needs care in the pill; the label still says Leftover.
  assert.match(rendered.html, /coin-status-incoming/);
  assert.match(rendered.html, /<span class="coin-label">Leftover<\/span>/);
  assert.doesNotMatch(rendered.html, /care-badge/);
  assert.doesNotMatch(rendered.html, /bad bank/i);
  const badge = CoinsView.coinHygieneBadge(
    { chain: "change", confirmations: 1, address_reused: false },
    []
  );
  assert.equal(badge.label, "Needs care");
  assert.equal(badge.tone, "caution");
});

test("Receive card includes local QR, Copy, and New address without requiring network", () => {
  // Load local QR helper the way index.html does.
  require(join(here, "..", "qrcode.js"));
  const info = {
    mixdepth: 0,
    label: "Mixdepth 0",
    address: "tb1qtmkv4scjyypfl0pyxgjcke2u8hl65r64svq6vf",
    index: 3,
    derivation_path: "m/84'/1'/0'/0/3",
    warnings: [],
  };
  const easy = CoinsView.renderReceiveAddress(info, { mode: "easy" });
  assert.match(easy.html, /recv-qr/);
  assert.match(easy.html, /<svg/);
  assert.match(easy.html, /btn-recv-copy/);
  assert.match(easy.html, /btn-recv-new/);
  assert.match(easy.html, /expert-only recv-derivation/);
  assert.match(easy.html, /Privacy pocket 0/);
  assert.match(easy.html, /recv-body/);
  assert.match(easy.html, /next unused address is shown/);
  const expert = CoinsView.renderReceiveAddress(info, { mode: "expert" });
  assert.match(expert.html, /recv-derivation/);
  assert.match(expert.html, /m\/84/);
});

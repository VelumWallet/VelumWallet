/**
 * Coins / txid manager: mixdepth labels, send-one, Easy/Expert combine rails.
 * Run: node --test apps/windows-gui/ui/test/coins-manager.test.mjs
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
const CoinsView = require(join(uiDir, "coins-view.js"));
const indexHtml = readFileSync(join(uiDir, "index.html"), "utf8");
const stylesCss = readFileSync(join(uiDir, "styles.css"), "utf8");

function fakeCheck(partial) {
  return {
    checked: !!partial.checked,
    getAttribute(name) {
      return partial[name] != null ? String(partial[name]) : null;
    },
  };
}

const sampleView = {
  synced: true,
  total_sats: 150000,
  notes: [],
  mixdepths: [
    {
      mixdepth: 0,
      label: "Mixdepth 0",
      badge: "MD0",
      total_sats: 100000,
      spendable_sats: 100000,
      hygiene_note: "Keep Mixdepth 0 separate.",
      warnings: [{ code: "address_reuse", severity: "warn", message: "reuse" }],
      coins: [
        {
          utxo: "aaa111:0",
          address: "tb1qleftovercoinaddress000000000000001",
          value_sats: 40000,
          confirmations: 6,
          frozen: false,
          address_reused: false,
          chain: "change",
          derivation_path: "m/84'/1'/0'/1/0",
          notes: [],
        },
        {
          utxo: "aaa111:1",
          address: "tb1qmd0receivecleanish00000000000002",
          value_sats: 60000,
          confirmations: 6,
          frozen: false,
          address_reused: true,
          chain: "receive",
          derivation_path: "m/84'/1'/0'/0/0",
          notes: [],
        },
      ],
    },
    {
      mixdepth: 1,
      label: "Mixdepth 1",
      badge: "MD1",
      total_sats: 50000,
      spendable_sats: 50000,
      hygiene_note: "Keep Mixdepth 1 separate.",
      warnings: [],
      coins: [
        {
          utxo: "bbb222:1",
          address: "tb1qcleanmixedcoinaddress000000000002",
          value_sats: 50000,
          confirmations: 3,
          frozen: false,
          address_reused: false,
          chain: "receive",
          derivation_path: "m/84'/1'/1'/0/0",
          notes: [],
        },
      ],
    },
  ],
};

test("coins shell has combine bar root", () => {
  assert.match(indexHtml, /id="combine-bar-root"/);
  assert.match(indexHtml, /id="coins-lead-root"/);
  assert.match(stylesCss, /\.coin-md-pill/);
  assert.match(stylesCss, /\.combine-bar/);
});

test("every coin row shows its pocket table and a single menu", () => {
  const r = CoinsView.renderCoinList(sampleView);
  assert.match(r.html, /Mixdepth 0/);
  assert.match(r.html, /Mixdepth 1/);
  assert.match(r.html, /coins-sections/);
  assert.match(r.html, /coins-table/);
  // UX v3: no badge stacking or duplicated row buttons; the … menu
  // (and right-click) carries Send/Freeze.
  assert.doesNotMatch(r.html, /coin-md-pill|coin-md-badge|btn-send-one|btn-freeze/);
  assert.match(r.html, /data-action="open-context-menu" aria-label="Actions for this coin"/);
  assert.match(r.html, /outpoint (?:<[^>]+>)?aaa111:0/);
  assert.match(r.html, /data-mixdepth="0"/);
  assert.match(r.html, /data-mixdepth="1"/);
  assert.match(r.html, /data-hygiene-tone=/);
});

test("Easy mode blocks cross-mixdepth selection", () => {
  const a = fakeCheck({ checked: true, "data-mixdepth": "0", "data-hygiene-tone": "caution" });
  const b = fakeCheck({ checked: true, "data-mixdepth": "1", "data-hygiene-tone": "good" });
  const guard = CoinsView.easySelectionGuard([a, b], b);
  assert.equal(guard.allowed, false);
  assert.equal(guard.code, "cross_mixdepth");
  assert.match(guard.reason, /one privacy pocket/i);
});

test("Easy mode blocks merging linked leftovers with clean coins", () => {
  const linked = fakeCheck({
    checked: true,
    "data-mixdepth": "0",
    "data-hygiene-tone": "caution",
    "data-chain": "change",
    "data-care": "needs_care",
  });
  const clean = fakeCheck({
    checked: true,
    "data-mixdepth": "0",
    "data-hygiene-tone": "good",
    "data-chain": "receive",
    "data-care": "cleaner",
  });
  const guard = CoinsView.easySelectionGuard([linked, clean], clean);
  assert.equal(guard.allowed, false);
  assert.equal(guard.code, "leftover_with_clean");
  assert.match(guard.reason, /Needs care/i);
  assert.match(CoinsView.easyRestrictionMessage(guard.code), /Needs care/i);
});

test("Easy mode allows combining same-mixdepth same-tone coins", () => {
  const a = fakeCheck({ checked: true, "data-mixdepth": "1", "data-hygiene-tone": "good" });
  const b = fakeCheck({ checked: true, "data-mixdepth": "1", "data-hygiene-tone": "good" });
  const guard = CoinsView.easySelectionGuard([a, b], b);
  assert.equal(guard.allowed, true);
});

test("combine bar blocks cross-mixdepth even in Expert summary", () => {
  const bar = CoinsView.renderCombineBar(
    [
      { utxo: "a:0", mixdepth: 0, tone: "good" },
      { utxo: "b:1", mixdepth: 1, tone: "good" },
    ],
    "expert"
  );
  assert.equal(bar.canCombine, false);
  assert.match(bar.blockedReason, /across mixdepths/i);
  assert.match(bar.html, /MD0/);
  assert.match(bar.html, /MD1/);
});

test("combine bar allows single-coin send", () => {
  const bar = CoinsView.renderCombineBar(
    [{ utxo: "bbb222:1", mixdepth: 1, tone: "good" }],
    "easy"
  );
  assert.equal(bar.canSendOne, true);
  assert.match(bar.html, /Single-coin send/i);
  assert.match(bar.html, /Check send from this coin/);
});

test("Expert privacy gate requires ack for deanonymizing warnings", () => {
  const warns = CoinsView.expertPrivacyWarnings({
    allowed: true,
    blocks: [],
    warnings: [
      { code: "address_reuse", message: "Spending links the rest of this address." },
    ],
  });
  assert.equal(warns.length, 1);
  assert.equal(warns[0].requiresAck, true);
  const gate = CoinsView.renderExpertPrivacyGate(warns, false);
  assert.equal(gate.needsAck, true);
  assert.equal(gate.canProceed, false);
  assert.match(gate.html, /Privacy warning/);
  assert.match(gate.html, /expert-privacy-ack/);
  const acked = CoinsView.renderExpertPrivacyGate(warns, true);
  assert.equal(acked.canProceed, true);
});

test("coins lead differs for Easy vs Expert", () => {
  const easy = CoinsView.renderCoinsLead("easy");
  const expert = CoinsView.renderCoinsLead("expert");
  assert.match(easy.html, /Needs care/i);
  assert.match(easy.html, /Cleaner/i);
  assert.match(easy.html, /will not let you combine coins from different pockets/i);
  assert.match(expert.html, /needs acknowledgment/i);
  assert.match(expert.html, /change-chain/i);
});

test("change-chain coins are labeled Needs care (not bad bank)", () => {
  const care = CoinsView.classifyCoinCare({
    chain: "change",
    confirmations: 6,
    address_reused: false,
    value_sats: 1000,
  });
  assert.equal(care.kind, "needs_care");
  assert.equal(care.label, "Needs care");
  assert.equal(care.tone, "caution");
  assert.match(care.title, /Leftover/i);
  assert.match(care.expertNote, /change chain|BIP-84/i);
  assert.doesNotMatch(care.label, /bad bank/i);
  assert.doesNotMatch(care.title, /bad bank/i);

  const clean = CoinsView.classifyCoinCare({
    chain: "receive",
    confirmations: 3,
    address_reused: false,
    value_sats: 1000,
  });
  assert.equal(clean.kind, "cleaner");
  assert.equal(clean.label, "Cleaner");

  const r = CoinsView.renderCoinList(sampleView);
  assert.match(r.html, /Needs care/);
  assert.match(r.html, /Cleaner/);
  assert.match(r.html, /coin-status-needs-care/);
  assert.match(r.html, /data-care="needs_care"/);
  assert.match(r.html, /data-chain="change"/);
  assert.match(r.html, /care-easy-note/);
  assert.match(r.html, /care-expert-note/);
  assert.doesNotMatch(r.html, /bad bank/i);
  assert.match(stylesCss, /\.care-badge/);
  assert.match(stylesCss, /\.care-needs_care/);
});

test("Easy combine bar surfaces leftover restriction why-message", () => {
  const bar = CoinsView.renderCombineBar(
    [
      { utxo: "aaa111:0", mixdepth: 0, tone: "caution", chain: "change", care: "needs_care" },
      { utxo: "bbb222:1", mixdepth: 0, tone: "good", chain: "receive", care: "cleaner" },
    ],
    "easy"
  );
  assert.equal(bar.canCombine, false);
  assert.equal(bar.blockedCode, "leftover_with_clean");
  assert.match(bar.blockedReason, /Needs care/i);
  assert.match(bar.html, /data-restriction-code="leftover_with_clean"/);
  assert.match(bar.html, /Needs care/i);
});

test("Easy preferSendFocus steers to cleaner post-mix pocket", () => {
  const focus = CoinsView.preferEasySendFocus(sampleView);
  assert.ok(focus);
  assert.equal(focus.mixdepth, 1);
  assert.match(focus.reason, /cleaner/i);
  assert.match(focus.reason, /Needs care/i);
});

test("evaluateSelectionSafety Easy blocks change+receive with restriction message", () => {
  const result = CoinsView.evaluateSelectionSafety(
    [
      { mixdepth: 0, chain: "change" },
      { mixdepth: 0, chain: "receive" },
    ],
    "easy"
  );
  assert.equal(result.ok, false);
  assert.equal(result.hardBlocks[0].code, "easy_change_merge");
  assert.match(result.hardBlocks[0].message, /Needs care/i);
  const html = CoinsView.renderSelectionSafety(result).html;
  assert.match(html, /Blocked in Easy mode/);
  assert.match(html, /Why:/);
  assert.match(html, /Needs care/);
});

test("Expert change+receive still warns with mandatory ack path", () => {
  const result = CoinsView.evaluateSelectionSafety(
    [
      { mixdepth: 0, chain: "change" },
      { mixdepth: 0, chain: "receive" },
    ],
    "expert"
  );
  assert.equal(result.ok, true);
  assert.equal(result.warnings[0].code, "expert_change_merge_warn");
  assert.match(result.warnings[0].message, /change-chain|leftover change/i);
});

test("coin row shortens a long txid and the list does not scroll sideways", () => {
  const long = "0f58a0fbe470f28c9d18128f82e17a3f50a2861799a5760bf6f031f78c908278";
  const view = JSON.parse(JSON.stringify(sampleView));
  view.mixdepths[0].coins[0].utxo = long + ":0";
  const r = CoinsView.renderCoinList(view);
  assert.match(r.html, /outpoint (?:<[^>]+>)?0f58a0\.\.\.908278/);
  assert.doesNotMatch(r.html, new RegExp("txid " + long));
  assert.match(r.html, new RegExp('title="[^"]*' + long));
  assert.match(stylesCss, /\.coin-rows\s*\{[^}]*overflow-x:\s*hidden/);
});

import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { createRequire } from "node:module";

const require = createRequire(import.meta.url);
const ErrorGuide = require("../error-guide.js");
const TumblerView = require("../tumbler-view.js");
const CoinsView = require("../coins-view.js");
const uiDir = path.resolve(import.meta.dirname, "..");

test("ErrorGuide maps PoDLE exhaustion to calm explanation + Refresh coins fix", () => {
  const info = ErrorGuide.explainBlockingError(
    "Failed to generate any fresh PoDLE commitment from available UTXOs",
    { area: "mix", mixdepth: 0 }
  );
  assert.equal(info.kind, "podle_exhausted");
  assert.equal(info.actionKind, "refresh-coins");
  assert.equal(info.actionLabel, "Refresh coins");
  const html = ErrorGuide.renderBlockingErrorHtml(
    { code: "PODLE_EXHAUSTED", message: "Pocket 0 coins have used all mix attempts" },
    { area: "automix", mixdepth: 0 }
  );
  assert.match(html, /data-error-fix="refresh-coins"/);
  assert.match(html, /data-error-area="automix"/);
  assert.match(html, /<details class="error-tech-details"><summary>Technical details<\/summary>/);
});

test("ErrorGuide maps same-pocket block, confirmations, makers, and offline errors", () => {
  assert.equal(
    ErrorGuide.explainBlockingError("Blocked: destination is in the same privacy pocket (pocket 0).", { area: "send", mixdepth: 0 }).actionKind,
    "refresh-coins"
  );
  assert.equal(
    ErrorGuide.explainBlockingError("Waiting for confirmations (2 of 5)", { area: "mix", mixdepth: 0 }).kind,
    "low_confirmations"
  );
  assert.equal(
    ErrorGuide.explainBlockingError("Not enough makers available for this amount", { area: "mix", mixdepth: 0 }).actionKind,
    "fewer-makers"
  );
  assert.equal(
    ErrorGuide.explainBlockingError("JoinMarket daemon is not responding", { area: "mix", mixdepth: 0 }).actionKind,
    "reconnect"
  );
});

test("Auto-Mix shows Retrying (attempt N of 4) with backoff, No funds moved, and preserved last error in both Easy and Expert Mode", () => {
  const plan = {
    plan_id: "retry-plan",
    status: "running",
    current_phase: 0,
    total_phases: 2,
    destination_mixdepth: 4,
    retry_delay_seconds: 1800,
    parameters: { max_phase_retries: 3 },
    phases: [
      {
        kind: "taker_coinjoin",
        index: 0,
        status: "pending",
        wait_seconds: 600,
        attempt_count: 1,
        mixdepth: 0,
        amount: 310000,
        counterparty_count: 2,
        destination: "INTERNAL",
        error: null,
      },
      {
        kind: "taker_coinjoin",
        index: 1,
        status: "pending",
        wait_seconds: 1200,
        attempt_count: 0,
        mixdepth: 1,
        amount: 300000,
        counterparty_count: 2,
        destination: "INTERNAL",
        error: null,
      },
    ],
  };

  for (const mode of ["easy", "expert"]) {
    const out = TumblerView.renderAutoMix({
      mode,
      plan,
      pockets: [{ mixdepth: 0, spendable_sats: 310000, total_sats: 310000 }],
      lastStepErrors: { 1: "Not enough makers online for 310000 sats" },
    });
    assert.match(out.html, /Retrying \(attempt 1 of 4\)/, mode + " should show Retrying badge");
    assert.match(out.html, /No funds moved/, mode + " should reassure No funds moved");
    assert.match(out.html, /Wait after this step/, mode + " should use Wait after this step column");
    assert.doesNotMatch(out.html, />Planned wait</, mode + " should not use Planned wait header");
    assert.match(out.html, /attempt 1 of 4/, mode + " should show attempt count");
  }
});

test("Auto-Mix shows confirmation resume banner with Cancel and Try again on failed plan", () => {
  const failedPlan = {
    plan_id: "fail-plan",
    status: "failed",
    current_phase: 0,
    total_phases: 1,
    destination_mixdepth: 4,
    error: "Not enough makers online",
    phases: [
      {
        kind: "taker_coinjoin",
        index: 0,
        status: "failed",
        wait_seconds: 0,
        attempt_count: 3,
        mixdepth: 0,
        amount: 200000,
        counterparty_count: 2,
        destination: "INTERNAL",
        error: "Not enough makers online",
      },
    ],
  };
  const out = TumblerView.renderAutoMix({
    mode: "easy",
    plan: failedPlan,
    pockets: [{ mixdepth: 0, spendable_sats: 200000, total_sats: 200000 }],
    refreshResume: { mixdepth: 0, confirmations: 2, required: 5 },
  });
  assert.match(out.html, /Waiting for confirmations \(2 of 5\), Auto-Mix will continue/);
  assert.match(out.html, /data-tumbler-action="cancel-refresh-resume"/);
  assert.match(out.html, /data-tumbler-action="try-again"/);
});

test("Auto-Mix Expert minimum makers is 2 and fractional route never shows 1 -> 1", () => {
  const plan = {
    plan_id: "frac-plan",
    status: "pending",
    current_phase: 0,
    total_phases: 2,
    destination_mixdepth: 4,
    phases: [
      { kind: "taker_coinjoin", index: 0, status: "pending", wait_seconds: 600, attempt_count: 0, mixdepth: 1, amount: 100000, counterparty_count: 2, destination: "INTERNAL" },
      { kind: "taker_coinjoin", index: 1, status: "pending", wait_seconds: 600, attempt_count: 0, mixdepth: 1, amount: 100000, counterparty_count: 2, destination: "INTERNAL" },
    ],
  };
  const out = TumblerView.renderAutoMix({
    mode: "expert",
    plan,
    pockets: [{ mixdepth: 1, spendable_sats: 200000, total_sats: 200000 }],
    advancedOpen: true,
  });
  assert.doesNotMatch(out.html, /mixdepth 1 → 1/);
  assert.match(out.html, /data-advanced="maker_count_min"/);
  const badParams = TumblerView.validateAdvancedSchedule({ maker_count_min: "1" });
  assert.equal(badParams.ok, false, "maker_count_min=1 should be rejected");
  const okParams = TumblerView.validateAdvancedSchedule({ maker_count_min: "2" });
  assert.equal(okParams.ok, true, "maker_count_min=2 should be accepted");
  assert.equal(okParams.values.maker_count_min, 2);
});

test("Coins view shows Expert mix attempts remaining and Refresh coins button when exhausted", () => {
  const view = {
    synced: true,
    total_sats: 300000,
    incoming_sats: 0,
    notes: [],
    mixdepths: [
      {
        mixdepth: 0,
        label: "Pocket 0",
        badge: "Deposit",
        total_sats: 300000,
        spendable_sats: 300000,
        incoming_sats: 0,
        incoming_coin_count: 0,
        frozen_sats: 0,
        bond_sats: 0,
        hygiene_note: "",
        warnings: [],
        coins: [
          {
            utxo: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa:0",
            address: "tb1qw508d6qejxtdg4y5r3zarvary0c5xw7kxpjzsx",
            value_sats: 300000,
            confirmations: 10,
            frozen: false,
            chain: "receive",
            index: 0,
            derivation_path: "m/84'/1'/0'/0/0",
            address_reused: false,
            notes: [],
            is_fidelity_bond: false,
            podle_attempts_remaining: 0,
            podle_attempts_max: 3,
          },
        ],
      },
    ],
  };
  const expertOut = CoinsView.renderCoinsTab(view, { mode: "expert" });
  assert.match(expertOut.html, /0 of 3 mix attempts left/);
  assert.match(expertOut.html, /data-action="refresh-coins"/);

  const easyOut = CoinsView.renderCoinsTab(view, { mode: "easy" });
  assert.doesNotMatch(easyOut.html, /0 of 3 mix attempts left/);
  assert.match(easyOut.html, /data-action="refresh-coins"/);
});

test("index.html includes Beta version 0.5.7, Refresh coins modal, error-guide.js, and Expert log export", () => {
  const html = fs.readFileSync(path.join(uiDir, "index.html"), "utf8");
  assert.match(html, /0\.5\.7 \(Beta\)/);
  assert.match(html, /src="error-guide\.js"/);
  assert.match(html, /id="refresh-coins-modal"/);
  assert.match(html, /id="btn-open-log-folder"/);
  assert.match(html, /id="btn-export-logs"/);
});

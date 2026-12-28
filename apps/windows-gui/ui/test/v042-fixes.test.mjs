/**
 * 0.4.2 regressions: Mix unit toggle (BTC / sats / Max), Confirm after a
 * partial-Max preview, Coins stacked full-width layout, packed Settings
 * columns, and the live Mix / Auto-Mix status card.
 * Run: node --test apps/windows-gui/ui/test/v042-fixes.test.mjs
 */
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { test } from "node:test";

const uiDir = join(dirname(fileURLToPath(import.meta.url)), "..");
const read = (f) => readFileSync(join(uiDir, f), "utf8");
const appJs = read("app.js");
const css = read("styles.css");
const require = createRequire(import.meta.url);
const DashboardView = require(join(uiDir, "dashboard-view.js"));
const TumblerView = require(join(uiDir, "tumbler-view.js"));
const FormHelpers = require(join(uiDir, "form-helpers.js"));

test("Mix unit is owned by mixAmountUnit, not re-read from the hidden field", () => {
  const start = appJs.indexOf("function mixFormValues()");
  const body = appJs.slice(start, appJs.indexOf("\n}", start));
  assert.doesNotMatch(body, /mixAmountUnit\s*=\s*unitEl/);
  assert.match(appJs, /btn-mix-unit-sats/);
});

test("sats / BTC conversion keeps the same sats value", () => {
  assert.equal(FormHelpers.parseAmountToSats("100000", "sats").sats, 100000);
  assert.equal(FormHelpers.parseAmountToSats("0.001", "btc").sats, 100000);
  assert.equal(FormHelpers.formatAmountForUnit(100000, "sats"), "100000");
  assert.equal(FormHelpers.formatAmountForUnit(100000, "btc"), "0.001");
});

const partialNote =
  "Mixing the whole pocket cannot find enough makers that will accept it. Mixing 900000 sats instead; the rest stays in this pocket.";
const partialPreview = {
  source_mixdepth: 0, amount_sats: 900000, sweep: false, counterparties: 2,
  notes: [partialNote],
  fees: { amount_sats: 900000, is_sweep: false },
};

test("Confirm: a partial-Max preview still matches the explicit Max choice", () => {
  assert.equal(
    DashboardView.mixPreviewMatchesSettings(partialPreview, {
      mixdepth: 0, amount_sats: 0, sweep: true, counterparties: 2,
    }),
    true
  );
  // A typed amount is not Max, so it must not match a partial-Max preview.
  assert.equal(
    DashboardView.mixPreviewMatchesSettings(partialPreview, {
      mixdepth: 0, amount_sats: 900000, sweep: false, counterparties: 2,
    }),
    false
  );
});

test("Confirm: BTC, sats and Max previews match their own form values", () => {
  const fixed = { source_mixdepth: 0, amount_sats: 100000, sweep: false, counterparties: 2, notes: [], fees: { is_sweep: false } };
  // Same sats whether typed as 0.001 BTC or 100000 sats.
  for (const unit of ["btc", "sats"]) {
    const raw = unit === "btc" ? "0.001" : "100000";
    const sats = FormHelpers.parseAmountToSats(raw, unit).sats;
    assert.equal(DashboardView.mixPreviewMatchesSettings(fixed, { mixdepth: 0, amount_sats: sats, sweep: false, counterparties: 2 }), true, unit);
  }
  const sweep = { source_mixdepth: 0, amount_sats: 0, sweep: true, counterparties: 2, notes: [], fees: { is_sweep: true } };
  assert.equal(DashboardView.mixPreviewMatchesSettings(sweep, { mixdepth: 0, amount_sats: 0, sweep: true, counterparties: 2 }), true);
  assert.equal(DashboardView.mixPreviewMatchesSettings(sweep, { mixdepth: 0, amount_sats: 100000, sweep: false, counterparties: 2 }), false);
  // Changed maker count still invalidates.
  assert.equal(DashboardView.mixPreviewMatchesSettings(fixed, { mixdepth: 0, amount_sats: 100000, sweep: false, counterparties: 4 }), false);
});

test("Max shows the pocket balance, not the previously typed amount", () => {
  const html = DashboardView.renderMixPanel(null, null, {
    open: true, mode: "easy", amountUnit: "sats", maxDisplaySats: 1234567,
    pockets: [{ mixdepth: 0, spendable_sats: 1234567, total_sats: 1234567 }],
    form: { mixdepth: 0, amount_raw: "100000", amount_sats: 0, sweep: true, counterparties: 4, counterparties_raw: "4" },
  }).html;
  const m = html.match(/id="mix-amount" value="([^"]*)"/);
  assert.ok(m);
  assert.equal(m[1], "1234567");
});

test("Maker shortfall text explains listed vs usable without lowering the count", () => {
  const text = DashboardView.mixMakerShortfallText(
    { maker_count: 6, matching_maker_count: 3, requested_counterparties: 4, ignored_maker_count: 1 }, 4);
  assert.match(text, /Only 3 makers can take this Mix, but 4 were chosen \(the Order Book lists 6\)/);
  assert.match(text, /never lowered automatically/);
  assert.match(text, /1 refused earlier/);
});

test("Coins pockets override the legacy two-column .mixdepth-coins grid", () => {
  assert.match(css, /\.coins-sections \.coins-pocket\.mixdepth-coins \{[^}]*display:\s*flex;[^}]*flex-direction:\s*column;/);
});

test("Settings uses packed columns instead of row-aligned grid", () => {
  assert.match(css, /\.settings-grid \{[^}]*columns:\s*2;/);
});

test("Single Mix live status card shows phase badge, explanation and route", () => {
  const r = DashboardView.renderMixStageAnimation(
    { phase: "running", message: "Mix running", elapsed_sec: 75 },
    { route: { from: "Pocket 0", to: "Pocket 1", amount: "100,000 sats", makers: "2 makers" } }
  );
  assert.match(r.html, /mix-live-badge/);
  assert.match(r.html, /Negotiating with makers/);
  assert.match(r.html, /Elapsed 1:15/);
  assert.match(r.html, /Pocket 0/);
  assert.match(r.html, /data-mix-stage="1"/);
  assert.match(r.html, /mix-anim-traveller/);
});

test("Auto-Mix hero shows live badge, round progress and route", () => {
  const phases = [];
  for (let i = 0; i < 8; i++) phases.push({ kind: "taker_coinjoin", index: i, status: i < 2 ? "completed" : i === 2 ? "running" : "pending", wait_seconds: 0, mixdepth: i % 4, counterparty_count: 2 });
  const html = TumblerView.renderAutoMixHero({ status: "running", current_phase: 2, phases, destination_mixdepth: 1 }, { mode: "easy" }).html;
  assert.match(html, /CoinJoin round in progress/);
  assert.match(html, /Round 3 of 8/);
  assert.match(html, /role="progressbar"/);
  assert.match(html, /2 of 8 mix rounds finished/);
  assert.match(html, /Pocket 2/);
});

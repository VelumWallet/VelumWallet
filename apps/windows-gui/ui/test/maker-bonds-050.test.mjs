import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join, dirname } from "node:path";
import { fileURLToPath } from "node:url";
import { createRequire } from "node:module";

const require = createRequire(import.meta.url);
const __dirname = dirname(fileURLToPath(import.meta.url));
const uiDir = join(__dirname, "..");

const MakerView = require(join(uiDir, "maker-view.js"));
const CoinsView = require(join(uiDir, "coins-view.js"));
const DashboardView = require(join(uiDir, "dashboard-view.js"));
const indexHtml = readFileSync(join(uiDir, "index.html"), "utf8");
const appJs = readFileSync(join(uiDir, "app.js"), "utf8");

test("Maker tab is wired in sidebar as an Expert Mode only tab", () => {
  assert.match(indexHtml, /data-nav="maker"/);
  assert.match(indexHtml, /nav-item expert-only"[^>]*data-nav="maker"/);
  assert.match(indexHtml, /id="view-maker"/);
  assert.match(indexHtml, /id="maker-tab-root"/);
  assert.match(indexHtml, /src="maker-view.js"/);
  assert.ok(DashboardView.navItems().some((item) => item.id === "maker"));
  assert.match(appJs, /showWalletView\("maker"\)/);
  assert.match(appJs, /fidelity_bond_summary/);
  assert.match(appJs, /create_fidelity_bond_address/);
  assert.match(appJs, /fund_fidelity_bond/);
  assert.match(appJs, /sweep_expired_fidelity_bond/);
  assert.match(appJs, /recover_fidelity_bond_month/);
  assert.match(appJs, /yieldgen_report/);
});

test("Locktime presets compute future YYYY-MM pinned to 1st of month 00:00 UTC across year boundary", () => {
  const dec22 = new Date(Date.UTC(2026, 11, 22, 17, 0, 0)); // 2026-12-22 UTC
  const p1 = MakerView.computeLockdatePreset(1, dec22);
  const p3 = MakerView.computeLockdatePreset(3, dec22);
  const p6 = MakerView.computeLockdatePreset(6, dec22);
  const p12 = MakerView.computeLockdatePreset(12, dec22);

  assert.equal(p1.lockdate, "2027-01");
  assert.equal(p1.unlockDateUtc, "2027-01-01 00:00 UTC");
  assert.equal(p3.lockdate, "2027-03");
  assert.equal(p3.unlockDateUtc, "2027-03-01 00:00 UTC");
  assert.equal(p6.lockdate, "2027-06");
  assert.equal(p6.unlockDateUtc, "2027-06-01 00:00 UTC");
  assert.equal(p12.lockdate, "2027-12");
  assert.equal(p12.unlockDateUtc, "2027-12-01 00:00 UTC");
});

test("Maker tab renders Bonded vs 0% Bondless modes, hard-lock gating, and single-deposit warning", () => {
  const now = new Date(Date.UTC(2026, 11, 22, 0, 0, 0));
  const bondedHtml = MakerView.renderMakerView({
    mode: "easy",
    makerMode: "bonded",
    selectedMonths: 3,
    hardlockConfirmed: false,
    nowDate: now,
    createdBond: {
      lockdate: "2027-03",
      unlock_date_utc: "2027-03-01 00:00 UTC",
      address: "tb1qbondtestaddress00000000000000000000000000",
      already_funded: false,
    },
  });

  // Easy mode keeps Expert fee fields hidden
  assert.doesNotMatch(bondedHtml, /id="maker-tab-cjfee-r"/);
  assert.match(bondedHtml, /Bonded Maker/);
  assert.match(bondedHtml, /0% Fee Bondless Maker/);
  assert.match(bondedHtml, /Start Bonded Maker/);
  // Hard-lock confirmation gates Generate Bond Address button
  assert.match(bondedHtml, /id="btn-fb-create-addr" disabled/);
  assert.match(bondedHtml, /cannot be unlocked early/i);
  assert.match(bondedHtml, /12-word recovery phrase/i);
  // Single-deposit warning is prominent
  assert.match(bondedHtml, /Fund once only/i);
  assert.match(bondedHtml, /tb1qbondtestaddress/);

  // Once hard-lock is confirmed, Generate button is enabled
  const confirmedHtml = MakerView.renderMakerView({
    mode: "easy",
    makerMode: "bondless",
    selectedMonths: 6,
    hardlockConfirmed: true,
    nowDate: now,
  });
  assert.match(confirmedHtml, /Start 0% Bondless Maker/);
  assert.match(confirmedHtml, /sw0absoffer/);
  assert.match(confirmedHtml, /id="btn-fb-create-addr">/);
});

test("Active and expired bonds render status, countdown, and Sweep button only when expired", () => {
  const html = MakerView.renderMakerView({
    mode: "easy",
    unit: "sats",
    bondSummary: {
      total_locked_sats: 750000,
      has_active_bond: true,
      has_expired_bond: true,
      bonds: [
        {
          utxo: "aaaa:0",
          address: "tb1qactivebondaddress000000000000000",
          value_sats: 500000,
          confirmations: 6,
          lockdate: "2027-06",
          unlock_date_utc: "2027-06-01 00:00 UTC",
          is_expired: false,
          is_advertisable: true,
          seconds_remaining: 86400 * 10 + 7200,
          frozen: false,
          multi_utxo_warning: false,
        },
        {
          utxo: "bbbb:0",
          address: "tb1qexpiredbondaddress00000000000000",
          value_sats: 250000,
          confirmations: 200,
          lockdate: "2026-11",
          unlock_date_utc: "2026-11-01 00:00 UTC",
          is_expired: true,
          is_advertisable: false,
          seconds_remaining: 0,
          frozen: false,
          multi_utxo_warning: false,
        },
      ],
    },
  });

  assert.match(html, /Active &amp; Advertised/);
  assert.match(html, /Expired — Ready to Sweep/);
  assert.match(html, /500,000 sats/);
  assert.match(html, /250,000 sats/);
  assert.match(html, /10 days, 2 hours left/);
  assert.match(html, /data-sweep-bond-utxo="bbbb:0"/);
  assert.doesNotMatch(html, /data-sweep-bond-utxo="aaaa:0"/);
  assert.match(html, /Sweep to Spendable Pocket/);
});

test("How Fidelity Bonds Work explainer and Recommended Fees guide render cleanly", () => {
  const html = MakerView.renderMakerView({ mode: "easy" });
  assert.match(html, /How Fidelity Bonds Work/);
  assert.match(html, /OP_CLTV/);
  assert.match(html, /Sybil attacks/i);
  assert.match(html, /never sent to any third party/i);
  assert.match(html, /does <em>not<\/em> pay interest/i);
  assert.match(html, /Recommended Fees &amp; Realistic Market Expectations/);
  assert.match(html, /0.001%.*0.01%/);
  assert.match(html, /0.002%/);
  assert.match(html, /100,000 sats/);
  assert.match(html, /not a high-yield savings product/i);
  assert.match(html, /Rough estimate only/i);
  assert.match(html, /never guaranteed/i);
});

test("Estimated Maker Returns Calculator math handles edge cases and real JM bond curve", () => {
  // Zero liquid balance => 0 earnings
  const zeroLiq = MakerView.calculateMakerEstimate({
    bondSats: 5_000_000,
    lockMonths: 6,
    liquidSats: 0,
    feePct: 0.002,
    activity: "typical",
  });
  assert.equal(zeroLiq.monthlySats, 0);
  assert.equal(zeroLiq.annualSats, 0);
  assert.ok(zeroLiq.durationMultiplier > 1);

  // Zero-fee bondless mode => 0 earnings and 0x boost when bond is 0
  const bondless = MakerView.calculateMakerEstimate({
    bondSats: 0,
    lockMonths: 3,
    liquidSats: 10_000_000,
    feePct: 0,
    activity: "high",
  });
  assert.equal(bondless.monthlySats, 0);
  assert.equal(bondless.annualSats, 0);
  assert.equal(bondless.durationMultiplier, 0);
  assert.equal(bondless.bondWeight, 0);

  // Longer lock periods strictly increase JoinMarket bond weight & relative multiplier
  const m1 = MakerView.calculateMakerEstimate({ bondSats: 5_000_000, lockMonths: 1, liquidSats: 10_000_000, feePct: 0.002, activity: "typical" });
  const m3 = MakerView.calculateMakerEstimate({ bondSats: 5_000_000, lockMonths: 3, liquidSats: 10_000_000, feePct: 0.002, activity: "typical" });
  const m6 = MakerView.calculateMakerEstimate({ bondSats: 5_000_000, lockMonths: 6, liquidSats: 10_000_000, feePct: 0.002, activity: "typical" });
  const m12 = MakerView.calculateMakerEstimate({ bondSats: 5_000_000, lockMonths: 12, liquidSats: 10_000_000, feePct: 0.002, activity: "typical" });
  assert.ok(Math.abs(m1.durationMultiplier - 1.0) < 1e-6);
  assert.ok(m3.bondWeight > m1.bondWeight);
  assert.ok(m6.bondWeight > m3.bondWeight);
  assert.ok(m12.bondWeight > m6.bondWeight);
  assert.ok(m12.durationMultiplier > 20); // ~12^1.3 ≈ 25.3x

  // Activity presets scale earnings proportionally (low=2, typical=6, high=15)
  const low = MakerView.calculateMakerEstimate({ bondSats: 5_000_000, lockMonths: 3, liquidSats: 10_000_000, feePct: 0.002, activity: "low" });
  const typ = MakerView.calculateMakerEstimate({ bondSats: 5_000_000, lockMonths: 3, liquidSats: 10_000_000, feePct: 0.002, activity: "typical" });
  const high = MakerView.calculateMakerEstimate({ bondSats: 5_000_000, lockMonths: 3, liquidSats: 10_000_000, feePct: 0.002, activity: "high" });
  assert.equal(low.monthlySats, 200);   // 5,000,000 * 0.00002 * 2 = 200 sats
  assert.equal(typ.monthlySats, 600);   // 5,000,000 * 0.00002 * 6 = 600 sats
  assert.equal(high.monthlySats, 1500); // 5,000,000 * 0.00002 * 15 = 1500 sats
  assert.equal(typ.annualSats, 7200);
});

test("Coins tab badges locked fidelity bond UTXOs and disables their selection checkbox", () => {
  const view = {
    synced: true,
    total_sats: 600000,
    incoming_sats: 0,
    notes: [],
    mixdepths: [
      {
        mixdepth: 0,
        label: "Mixdepth 0",
        badge: "MD0",
        total_sats: 600000,
        spendable_sats: 100000,
        incoming_sats: 0,
        incoming_coin_count: 0,
        frozen_sats: 0,
        bond_sats: 500000,
        hygiene_note: "Keep Mixdepth 0 separate.",
        warnings: [],
        coins: [
          {
            utxo: "1111111111111111111111111111111111111111111111111111111111111111:0",
            address: "tb1qnormal000000000000000000000000000000000",
            value_sats: 100000,
            confirmations: 6,
            frozen: false,
            chain: "receive",
            index: 0,
            derivation_path: "m/84'/1'/0'/0/0",
            address_reused: false,
            notes: [],
            is_fidelity_bond: false,
          },
          {
            utxo: "2222222222222222222222222222222222222222222222222222222222222222:0",
            address: "tb1qbond000000000000000000000000000000000000",
            value_sats: 500000,
            confirmations: 20,
            frozen: false,
            chain: "bond",
            index: 0,
            derivation_path: "m/84'/1'/0'/0/0",
            address_reused: false,
            notes: ["Locked fidelity bond until 2027-06-01 00:00 UTC"],
            is_fidelity_bond: true,
            locktime: "2027-06-01 00:00:00",
            bond_expired: false,
          },
        ],
      },
    ],
  };

  const { html } = CoinsView.renderCoinList(view, { mode: "easy" });
  assert.match(html, /Locked Bond · 2027-06-01/);
  assert.match(html, /Fidelity bond/);
  assert.match(html, /class="coin-check-bond" data-fidelity-bond="true" disabled/);
  assert.match(html, /data-fidelity-bond="true"/);
});

/**
 * Node tests for unlocked dashboard helpers and Wallet markup.
 * Run: node --test apps/windows-gui/ui/test/dashboard-view.test.mjs
 */
import { createRequire } from "node:module";
import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { dirname, join } from "node:path";

const require = createRequire(import.meta.url);
const here = dirname(fileURLToPath(import.meta.url));
const DashboardView = require(join(here, "..", "dashboard-view.js"));
const CoinsView = require(join(here, "..", "coins-view.js"));
globalThis.CoinsView = CoinsView;
const indexHtml = readFileSync(join(here, "..", "index.html"), "utf8");
const stylesCss = readFileSync(join(here, "..", "styles.css"), "utf8");
const appJs = readFileSync(join(here, "..", "app.js"), "utf8");

function sampleBalance() {
  return {
    total_sats: 30000,
    available_sats: 25000,
    sync_status: "local wallet created — starting Tor, Neutrino, and JoinMarket",
    hygiene_policy:
      "Each mixdepth is a separate privacy boundary. Prefer a fresh bc1q receive address every time.",
    mixdepths: [0, 1, 2, 3, 4].map((i) => ({
      mixdepth: i,
      badge: "MD" + i,
      label: "Mixdepth " + i,
      balance_sats: i === 0 ? 30000 : 0,
      available_sats: i === 0 ? 30000 : 0,
      receive_address: i === 0 ? "bcrt1qexampleaddress0000000000000000000" : "",
      hygiene_note:
        i === 3
          ? "Warning: review Mixdepth 3 before spending with others."
          : "Keep Mixdepth " + i + " separate from other mixdepths.",
      warnings: i === 3 ? [{ code: "hygiene_check", severity: "warning", message: "check" }] : [],
    })),
  };
}

test("balance card shows BTC totals without inventing a USD price", () => {
  const r = DashboardView.renderBalanceCard(sampleBalance());
  assert.equal(r.totalSats, 30000);
  assert.equal(r.availableSats, 25000);
  assert.match(r.html, /0\.00030000 BTC/);
  assert.match(r.html, /Available/);
  assert.doesNotMatch(r.html, /no price yet/i);
  // Full sync detail stays on the pill tooltip, not as a card body line.
  assert.match(r.html, /title="[^"]*starting Tor, Neutrino, and JoinMarket/i);
  assert.doesNotMatch(r.html, /sync-line|id="sync-status-line"/);
  assert.match(r.html, /btn-toggle-balance/);
  assert.match(r.html, /balance-sync-pill/);
  assert.match(r.html, /balance-glow/);
  assert.doesNotMatch(r.html, /\$28,734\.56|broadcast|transaction submitted/i);
});

test("balance visibility toggle can hide amounts without inventing values", () => {
  const r = DashboardView.renderBalanceCard(sampleBalance(), { amountsHidden: true });
  assert.match(r.html, /•••••••• BTC/);
  assert.doesNotMatch(r.html, /0\.00030000 BTC/);
});

test("home balance card uses a one-line policy hint and keeps network prefix", () => {
  assert.equal(
    DashboardView.homePolicyHint(
      "Each mixdepth is a separate privacy boundary. Prefer a fresh tb1q receive address every time."
    ),
    "Keep pockets separate. Prefer a fresh tb1q receive address every time."
  );
  assert.match(
    DashboardView.homePolicyHint(
      "Each mixdepth is a separate privacy boundary. Prefer a fresh bc1q receive address every time."
    ),
    /bc1q/
  );
  const signet = DashboardView.renderBalanceCard(
    Object.assign(sampleBalance(), {
      sync_status: "Neutrino synced at height 334817 (filters 334817), 8 peers",
      hygiene_policy:
        "Each mixdepth is a separate privacy boundary. Never spend coins from different mixdepths in one transaction. Prefer a fresh tb1q receive address every time.",
    })
  );
  assert.match(signet.html, /policy-home/);
  assert.match(signet.html, /Keep pockets separate/);
  assert.match(signet.html, /tb1q/);
  assert.doesNotMatch(signet.html, /Never spend coins from different/);
  // Neutrino detail may appear in the pill title attribute only.
  assert.doesNotMatch(signet.html, />Neutrino synced at height/);
  assert.doesNotMatch(signet.html, /sync-line|id="sync-status-line"/);
  assert.match(signet.html, /title="[^"]*Neutrino synced at height 334817/);
  assert.equal(signet.synced, true);
});

test("mixdepth summary cards keep five slots and Clean/Warning badges", () => {
  const r = DashboardView.renderMixdepthSummaries(sampleBalance());
  assert.equal(r.mixdepthCount, 5);
  assert.equal(r.emptyCount, 4);
  assert.equal(r.mode, "easy");
  for (let i = 0; i < 5; i++) {
    assert.match(r.html, new RegExp('data-mixdepth="' + i + '"'));
  }
  assert.match(r.html, /md-summary-grid/);
  assert.match(r.html, /md-summary-card/);
  assert.match(r.html, /hygiene-badge/);
  assert.match(r.html, /Checking/);
  assert.match(r.html, /Empty/);
  assert.doesNotMatch(r.html, />Clean</);
  assert.doesNotMatch(r.html, /md-card-addr|bcrt1q/);
  assert.match(r.html, /Confirmed/);
  assert.match(r.html, /Empty/);
  assert.doesNotMatch(r.html, /md-summary-rows/);
  assert.doesNotMatch(r.html, /No receive address yet/i);
});


test("home pocket badges follow coin care instead of the keep-separate note", () => {
  const coinsView = {
    mixdepths: [
      {
        mixdepth: 0,
        warnings: [],
        coins: [{ value_sats: 30000, chain: "receive", confirmations: 2 }],
      },
      {
        mixdepth: 1,
        warnings: [],
        coins: [{ value_sats: 2666, chain: "change", confirmations: 2 }],
      },
    ],
  };
  const view = sampleBalance();
  view.mixdepths[1].balance_sats = 2666;
  view.mixdepths[1].available_sats = 2666;
  const r = DashboardView.renderMixdepthSummaries(view, { coinsView });
  assert.match(r.html, />Cleaner</);
  assert.match(r.html, />Needs care</);
  assert.match(r.html, />Empty</);
  assert.doesNotMatch(r.html, />Clean</);
});

test("Expert mixdepth cards expose denser sats meta", () => {
  const r = DashboardView.renderMixdepthSummaries(sampleBalance(), { mode: "expert" });
  assert.equal(r.mode, "expert");
  assert.match(r.html, /data-mode="expert"/);
  assert.match(r.html, /md-card-sats/);
  assert.match(r.html, /30,000 sats/);
});

test("activity empty state is honest; send panel can broadcast after confirm", () => {
  const a = DashboardView.renderActivityEmpty();
  assert.equal(a.itemCount, 0);
  assert.match(a.html, /No activity yet/i);
  assert.match(a.html, /activity-table/);
  assert.doesNotMatch(a.html, /May 24, 2025|txid|sent 0\.|received 0\./i);

  const s = DashboardView.renderSendPanel();
  assert.equal(s.broadcasts, true);
  assert.match(s.html, /<strong>Send<\/strong>/);
  assert.match(s.html, /Confirm Send/i);
  assert.match(s.html, /id="btn-send-preview"/);
  assert.match(s.html, /Mix/i);
  assert.match(s.html, /data-broadcasts="true"/);
});

test("send confirm stays disabled until preview allows it", () => {
  const blocked = DashboardView.renderSendPanel({
    mode: "easy",
    preview: {
      mixdepth: 0,
      amount_sats: 1000,
      destination: "tb1qexample",
      requires_privacy_ack: false,
      check: {
        allowed: false,
        blocks: [{ code: "cross_mixdepth_merge", message: "Blocked: cross mixdepth" }],
        warnings: [],
      },
    },
  });
  assert.equal(blocked.canConfirm, false);
  assert.match(blocked.html, /Blocked: cross mixdepth/);

  const ok = DashboardView.renderSendPanel({
    mode: "easy",
    preview: {
      mixdepth: 1,
      amount_sats: 1000,
      destination: "tb1qexample",
      requires_privacy_ack: false,
      check: { allowed: true, blocks: [], warnings: [] },
    },
  });
  assert.equal(ok.canConfirm, true);
  assert.doesNotMatch(ok.html, /id="btn-send-confirm"[^>]*disabled/);
});

test("mix panel discloses maker fees and zero project fee", () => {
  const preview = {
    source_mixdepth: 0,
    destination_mixdepth: 1,
    destination_label: "Fresh receive address in Mixdepth 1 (allocated when Mix starts)",
    amount_sats: 100000,
    sweep: false,
    counterparties: 4,
    selected_utxo_count: 0,
    fees: {
      project_fee_sats: 0,
      counterparties: 4,
      amount_sats: 100000,
      is_sweep: false,
      illustrative_maker_fee_low_sats: 40,
      illustrative_maker_fee_high_sats: 800,
      summary: "You pay JoinMarket maker fees to about 4 counterparties (not to this wallet).",
      details: [
        "Maker fees are paid to JoinMarket liquidity providers who co-spend in the CoinJoin.",
        "This project charges 0 operator / coordinator fees.",
      ],
    },
    network: "signet",
    notes: [],
  };
  const r = DashboardView.renderMixPanel(preview, { phase: "idle", message: "Idle" }, { open: true });
  assert.equal(r.projectFeeSats, 0);
  assert.match(r.html, /id="mix-panel"/);
  assert.match(r.html, /Maker fees/);
  assert.match(r.html, /not to this wallet|counterparties/i);
  assert.match(r.html, /Project \/ operator fee/);
  assert.match(r.html, /Confirm Mix/);
  assert.match(r.html, /Preview fees/);
  assert.match(r.html, /mix-password/);
  assert.doesNotMatch(r.html, /auto-start|stored password/i);
  // UX v3: idle Easy hides the status card; a running Mix shows it
  // before Confirm.
  assert.doesNotMatch(r.html, /id="mix-status-box"/);
  const running = DashboardView.renderMixPanel(preview, { phase: "running", message: "Mixing" }, { open: true });
  const statusAt = running.html.indexOf("id=\"mix-status-box\"");
  const actionsAt = running.html.indexOf("id=\"btn-mix-start\"");
  assert.ok(statusAt !== -1 && actionsAt !== -1 && statusAt < actionsAt);
});

test("unlocked markup has Mix as primary plus Receive/Send", () => {
  assert.match(indexHtml, /class="[^"]*sidebar/);
  assert.match(indexHtml, /Privacy Mode Active/);
  assert.match(indexHtml, /data-nav="dashboard"/);
  assert.match(indexHtml, /data-nav="mixdepths"/);
  assert.match(indexHtml, /data-nav="orderbook"/);
  assert.match(indexHtml, /data-nav="settings"/);
  assert.match(indexHtml, />\s*Wallet\s*</);
  assert.match(indexHtml, />\s*Coins\s*</);
  assert.match(indexHtml, />\s*Orderbook\s*</);
  assert.match(indexHtml, />\s*Settings\s*</);
  assert.match(indexHtml, /id="btn-mix"/);
  assert.match(indexHtml, /id="btn-receive"/);
  assert.match(indexHtml, /id="btn-send"/);
  assert.match(indexHtml, /id="mix-panel-root"/);
  assert.match(indexHtml, /id="btn-lock"/);
  assert.match(indexHtml, /id="shell-network-name"/);
  assert.match(indexHtml, /id="wallet-home"/);
  assert.match(indexHtml, /id="view-dashboard"/);
  assert.match(indexHtml, /id="view-mixdepths"/);
  assert.match(indexHtml, /id="view-orderbook"/);
  assert.match(indexHtml, /id="view-settings"/);
  assert.match(indexHtml, /id="activity-preview"/);
  assert.match(indexHtml, /hero-row/);
  assert.match(indexHtml, /dashboard-view\.js/);
  assert.match(indexHtml, /id="btn-mix" class="action-primary"/);
  assert.match(appJs, /function setHeroActionHighlight/);
  assert.match(indexHtml, /action-caption/);
  assert.match(indexHtml, /dashboard-panel/);
  assert.match(indexHtml, /maker fees apply|JoinMarket taker/i);
  // Setup remains distinct and first-run rules stay intact.
  assert.match(indexHtml, /Choose a network/);
  assert.match(indexHtml, /I understand this uses real bitcoin on Bitcoin mainnet/);
  assert.match(indexHtml, /Connections go through Tor by default/);
});

test("theme uses dark brown background and copper accents", () => {
  assert.match(stylesCss, /--bg:\s*#1a140f/i);
  assert.match(stylesCss, /--accent:\s*#c9956c/i);
  assert.match(stylesCss, /\.wallet-shell/);
  assert.match(stylesCss, /\.balance-hero/);
  assert.match(stylesCss, /\.hygiene-badge/);
  assert.match(stylesCss, /\.md-summary-grid/);
  assert.match(stylesCss, /\.md-summary-card/);
  assert.match(stylesCss, /\.md-columns/);
  assert.match(stylesCss, /\[data-theme="light"\]/);
  assert.match(stylesCss, /\.balance-sync-pill/);
  assert.match(stylesCss, /\.action-caption/);
});

test("mixdepth detail still requests a new address per depth", () => {
  const view = {
    synced: true,
    total_sats: 0,
    notes: [],
    mixdepths: [
      {
        mixdepth: 0,
        label: "Mixdepth 0",
        badge: "MD0",
        total_sats: 0,
        spendable_sats: 0,
        hygiene_note: "Keep Mixdepth 0 separate.",
        warnings: [],
        coins: [],
      },
    ],
  };
  const rendered = CoinsView.renderCoinList(view);
  assert.match(rendered.html, /Request new address/);
  assert.match(rendered.html, /btn-new-recv/);
  assert.match(rendered.html, /No coins yet/);
  assert.match(rendered.html, /Request a fresh address below to receive into this pocket/);
});

test("nav items stay beginner-simple", () => {
  const items = DashboardView.navItems();
  assert.deepEqual(
    items.map((i) => i.id),
    ["dashboard", "mix", "mixdepths", "orderbook", "maker", "history", "settings"]
  );
  assert.deepEqual(
    items.map((i) => i.label),
    ["Wallet", "Mix", "Coins", "Orderbook", "Maker", "History", "Settings"]
  );
  assert.doesNotMatch(items.map((i) => i.label).join(" "), /JoinMarket|Neutrino|CoinJoin/);
});

test("loading bar is animated when progress is unknown and shows a percent when known", () => {
  const ind = DashboardView.renderLoadingBar({
    title: "Syncing the wallet",
    detail: "The wallet is working, not stuck.",
    elapsedSec: 75,
  });
  assert.equal(ind.determinate, false);
  assert.equal(ind.kind, "sync");
  assert.match(ind.html, /id="loading-bar"/);
  assert.match(ind.html, /loading-bar-card loading-kind-sync is-indeterminate/);
  assert.match(ind.html, /loading-kicker/);
  assert.match(ind.html, />Sync</);
  assert.match(ind.html, /loading-mark/);
  assert.match(ind.html, /loading-track/);
  assert.match(ind.html, /loading-pips/);
  assert.equal((ind.html.match(/class="loading-pip"/g) || []).length, 5);
  assert.match(ind.html, /role="progressbar"/);
  assert.match(ind.html, /01:15/);
  assert.match(ind.html, /not stuck/);
  assert.doesNotMatch(ind.html, /aria-valuenow/);
  assert.doesNotMatch(ind.html, /txid|0x[0-9a-f]{8}/i);

  const det = DashboardView.renderLoadingBar({
    title: "Catching up",
    kind: "sync",
    percent: 40,
    elapsedSec: 8,
  });
  assert.equal(det.determinate, true);
  assert.equal(det.percent, 40);
  assert.match(det.html, /aria-valuenow="40"/);
  assert.match(det.html, /width: 40%/);
  assert.match(det.html, />40%</);
  assert.match(det.html, /loading-pip is-lit/);

  assert.equal(DashboardView.formatElapsed(5), "00:05");
  assert.equal(DashboardView.formatElapsed(75), "01:15");
  assert.equal(DashboardView.isActiveMixPhase("starting"), true);
  assert.equal(DashboardView.isActiveMixPhase("failed"), false);
});

test("starting Mix status does not repeat the global loading bar inside the panel", () => {
  const r = DashboardView.renderMixPanel(null, {
    phase: "starting",
    message: "Starting Mix (taker CoinJoin)…",
    elapsed_sec: 5,
  }, { open: true });
  assert.match(r.html, /id="mix-status-box"/);
  assert.doesNotMatch(r.html, /loading-bar-card loading-kind-mix/);
  assert.doesNotMatch(r.html, /Mix is still working/);
  assert.match(r.html, /mix_running/);
  const statusAt = r.html.indexOf('id="mix-status-box"');
  const actionsAt = r.html.indexOf('id="btn-mix-start"');
  assert.ok(statusAt !== -1 && actionsAt !== -1);
  assert.ok(statusAt < actionsAt);
  assert.match(indexHtml, /id="loading-progress-root"/);
  assert.match(stylesCss, /@keyframes loading-orbit/);
  assert.match(stylesCss, /@keyframes loading-sheen/);
  assert.match(stylesCss, /@keyframes loading-pip/);
  assert.match(stylesCss, /prefers-reduced-motion/);
});

test("servicesAreReady requires Tor, Neutrino, and JoinMarket, and the shell has a startup gate", () => {
  assert.equal(DashboardView.servicesAreReady({
    tor_ready: true,
    neutrino_ready: true,
    jm_ready: true,
  }), true);
  assert.equal(DashboardView.servicesAreReady({
    tor_ready: true,
    neutrino_ready: true,
    jm_ready: false,
  }), false);
  assert.equal(DashboardView.servicesAreReady({
    tor_ready: true,
    neutrino_ready: false,
    jm_ready: true,
  }), false);
  assert.equal(DashboardView.servicesAreReady(null), false);
  assert.match(indexHtml, /id="startup-gate"/);
  assert.match(indexHtml, /id="btn-startup-retry"/);
  assert.match(indexHtml, /id="sync-password"/);
  assert.match(stylesCss, /body\.services-loading/);
  assert.match(appJs, /function runStartupSync/);
  assert.match(appJs, /warmupBackends/);
  assert.match(appJs, /requireServicesReady/);
});


test("mix panel shows live order book summary and expandable offers", () => {
  const preview = {
    source_mixdepth: 0,
    destination_mixdepth: 1,
    destination_label: "Fresh receive address in Mixdepth 1 (allocated when Mix starts)",
    amount_sats: 100000,
    sweep: false,
    counterparties: 4,
    selected_utxo_count: 0,
    fees: {
      project_fee_sats: 0,
      counterparties: 4,
      amount_sats: 100000,
      is_sweep: false,
      illustrative_maker_fee_low_sats: 40,
      illustrative_maker_fee_high_sats: 800,
      summary: "You pay JoinMarket maker fees to about 4 counterparties (not to this wallet).",
      details: [],
    },
    network: "signet",
    notes: [],
    orderbook: {
      available: true,
      source: "watcher",
      offer_count: 3,
      maker_count: 2,
      matching_offer_count: 2,
      matching_maker_count: 2,
      requested_counterparties: 4,
      enough_makers: false,
      live_fee_low_sats: 20,
      live_fee_high_sats: 500,
      fee_basis: "live",
      summary: "Live book: only 2 makers match 100000 sats (2 offers). You asked for 4 — Confirm Mix is not auto-reduced.",
      details: ["Source: watcher (loopback only).", "Project / operator fee: 0 sats."],
      offers: [
        {
          counterparty: "makerA",
          ordertype: "sw0reloffer",
          minsize: 10000,
          maxsize: 5000000,
          cjfee_display: "0.0002 rel",
          estimated_fee_sats: 20,
          has_bond: true,
        },
      ],
      project_fee_sats: 0,
    },
  };
  const r = DashboardView.renderMixPanel(preview, { phase: "idle", message: "Idle" }, { open: true });
  assert.match(r.html, /Live order book/);
  assert.match(r.html, /only 2 makers/i);
  assert.match(r.html, /not auto-reduced|never auto-reduced/i);
  assert.match(r.html, /Not enough usable makers/i);
  assert.match(r.html, /data-enough-makers="false"/);
  assert.match(r.html, /Offer details/);
  assert.match(r.html, /makerA/);
  assert.equal(r.projectFeeSats, 0);
  assert.equal(r.thinBook, true);
  assert.equal(r.confirmEnabled, false);
  assert.match(r.html, /id="btn-mix-start"[^>]*disabled/);
});

test("mix panel shows unavailable order book without inventing offers", () => {
  const preview = {
    source_mixdepth: 0,
    destination_mixdepth: 1,
    destination_label: "Fresh receive",
    amount_sats: 100000,
    sweep: false,
    counterparties: 4,
    selected_utxo_count: 0,
    fees: {
      project_fee_sats: 0,
      counterparties: 4,
      amount_sats: 100000,
      is_sweep: false,
      illustrative_maker_fee_low_sats: 40,
      illustrative_maker_fee_high_sats: 800,
      summary: "fees",
      details: [],
    },
    network: "signet",
    notes: [],
    orderbook: {
      available: false,
      source: "unavailable",
      offer_count: 0,
      maker_count: 0,
      matching_offer_count: 0,
      matching_maker_count: 0,
      requested_counterparties: 4,
      enough_makers: false,
      live_fee_low_sats: null,
      live_fee_high_sats: null,
      fee_basis: "unavailable",
      summary: "Live order book unavailable (watcher or Tor not ready).",
      details: ["This wallet never invents offers when the book is empty."],
      offers: [],
      project_fee_sats: 0,
    },
  };
  const r = DashboardView.renderMixPanel(preview, null, { open: true });
  assert.match(r.html, /unavailable/i);
  assert.match(r.html, /never invents offers|No live offers/i);
  assert.doesNotMatch(r.html, /makerA|sw0reloffer/);
});

test("Expert Mix requires privacy ack UI when makers are adjustable", () => {
  const easy = DashboardView.renderMixPanel(null, null, { open: true, mode: "easy" });
  assert.match(easy.html, /Settings choice; default 4/);
  assert.doesNotMatch(easy.html, /id="mix-privacy-ack"/);
  const expert = DashboardView.renderMixPanel(null, null, { open: true, mode: "expert" });
  assert.match(expert.html, /id="mix-counterparties"/);
  assert.match(expert.html, /id="mix-privacy-ack"/);
  assert.match(expert.html, /Privacy warning/i);
});


test("enough usable makers keeps Confirm Mix enabled", () => {
  const preview = {
    source_mixdepth: 1,
    destination_mixdepth: 2,
    destination_label: "Fresh receive",
    amount_sats: 0,
    sweep: true,
    counterparties: 4,
    selected_utxo_count: 0,
    fees: {
      project_fee_sats: 0,
      counterparties: 4,
      amount_sats: 0,
      is_sweep: true,
      illustrative_maker_fee_low_sats: 0,
      illustrative_maker_fee_high_sats: 0,
      summary: "fees",
      details: [],
    },
    network: "signet",
    notes: [],
    orderbook: {
      available: true,
      source: "watcher",
      offer_count: 6,
      maker_count: 6,
      matching_offer_count: 4,
      matching_maker_count: 4,
      requested_counterparties: 4,
      enough_makers: true,
      live_fee_low_sats: null,
      live_fee_high_sats: null,
      fee_basis: "illustrative",
      summary: "Usable for Confirm: 4 makers / 4 offers.",
      details: [],
      offers: [],
      project_fee_sats: 0,
    },
  };
  const r = DashboardView.renderMixPanel(preview, null, { open: true });
  assert.equal(r.thinBook, false);
  assert.equal(r.confirmEnabled, true);
  assert.doesNotMatch(r.html, /data-enough-makers="false"/);
  assert.doesNotMatch(r.html, /id="btn-mix-start"[^>]*disabled/);
});

test("app.js refuses Confirm when preview reports thin usable book", () => {
  assert.match(appJs, /reason: "thin_orderbook"/);
  assert.match(appJs, /enough_makers === false/);
  assert.match(appJs, /never auto-reduced/i);
});

test("Easy Send steers away from leftover merges with Needs care copy", () => {
  const focus = {
    mixdepth: 1,
    reason: "Prefer spending from Mixdepth 1 — cleaner coins after Mix. Leave Needs care leftovers separate.",
  };
  const s = DashboardView.renderSendPanel({ mode: "easy", preferFocus: focus });
  assert.equal(s.mode, "easy");
  assert.match(s.html, /Needs care/);
  assert.match(s.html, /cleaner|Needs care/i);
  assert.match(s.html, /prefer-send-focus/);
  assert.match(s.html, /Pocket 1/);
  assert.doesNotMatch(s.html, /Mixdepth 1 — cleaner/);
  assert.equal(s.broadcasts, true);
  assert.doesNotMatch(s.html, /bad bank/i);
});

test("Easy Mix notes leftover Needs care after Mix", () => {
  const r = DashboardView.renderMixPanel(
    {
      source_mixdepth: 0,
      destination_mixdepth: 1,
      amount_sats: 0,
      counterparties: 4,
      fees: { project_fee_sats: 0, summary: "approx", details: [] },
      orderbook: { available: false, maker_count: 0, offer_count: 0 },
    },
    null,
    { open: true, mode: "easy" }
  );
  assert.match(r.html, /leftover-mix-note/);
  assert.match(r.html, /Needs care/);
  assert.match(r.html, /never combine/i);
  assert.doesNotMatch(r.html, /bad bank/i);
  // default makers stay 4
  assert.match(r.html, /value="4"/);
});

test("app.js wires real Send preview and confirm", () => {
  assert.match(appJs, /preview_send/);
  assert.match(appJs, /start_send/);
  assert.match(appJs, /Confirm Send|confirmSendFlow/);
  assert.match(appJs, /privacyAck/);
});

test("Confirm Mix is disabled until a successful fee preview is shown", () => {
  const r = DashboardView.renderMixPanel(null, null, { open: true });
  assert.equal(r.confirmEnabled, false);
  assert.equal(r.confirmReason, "preview_required");
  assert.match(r.html, /id="btn-mix-start"[^>]*disabled/);
  assert.match(r.html, /data-confirm-reason="preview_required"/);
  assert.match(r.html, /Nothing is mixed until you confirm/);
});

test("Confirm Mix needs the preview to match the current mix settings", () => {
  const preview = {
    source_mixdepth: 0,
    destination_mixdepth: 1,
    destination_label: "Fresh receive",
    amount_sats: 50000,
    sweep: false,
    counterparties: 4,
    fees: { project_fee_sats: 0, summary: "maker fees", details: [] },
    orderbook: { available: true, enough_makers: true },
  };
  const same = DashboardView.renderMixPanel(preview, null, {
    open: true,
    form: { mixdepth: 0, amount_sats: 50000, counterparties: 4 },
  });
  assert.equal(same.confirmEnabled, true);
  assert.equal(same.confirmReason, "");
  assert.doesNotMatch(same.html, /id="btn-mix-start"[^>]*disabled/);

  for (const form of [
    { mixdepth: 0, amount_sats: 60000, counterparties: 4 },
    { mixdepth: 1, amount_sats: 50000, counterparties: 4 },
    { mixdepth: 0, amount_sats: 50000, counterparties: 5 },
  ]) {
    const r = DashboardView.renderMixPanel(preview, null, { open: true, mode: "expert", form });
    assert.equal(r.confirmEnabled, false, JSON.stringify(form));
    assert.equal(r.confirmReason, "preview_stale");
    assert.match(r.html, /id="btn-mix-start"[^>]*disabled/);
    assert.match(r.html, /mix-preview-stale/);
  }

  // The live form values are kept in the inputs on re-render.
  const edited = DashboardView.renderMixPanel(preview, null, {
    open: true,
    form: { mixdepth: 0, amount_sats: 60000, counterparties: 4 },
  });
  assert.match(edited.html, /id="mix-amount"[^>]*value="0\.0006"/); // BTC is the default unit

  assert.equal(DashboardView.mixPreviewMatchesSettings(preview, null), true);
  assert.deepEqual(DashboardView.mixPreviewSettings({ source_mixdepth: 2 }), {
    mixdepth: 2,
    amount_sats: 0,
    counterparties: 4,
  });
});

test("thin usable book still blocks Confirm Mix after a matching preview", () => {
  const preview = {
    source_mixdepth: 0,
    amount_sats: 1000,
    counterparties: 4,
    fees: { project_fee_sats: 0, summary: "maker fees", details: [] },
    orderbook: { available: true, enough_makers: false },
  };
  const r = DashboardView.renderMixPanel(preview, null, {
    open: true,
    form: { mixdepth: 0, amount_sats: 1000, counterparties: 4 },
  });
  assert.equal(r.confirmEnabled, false);
  assert.equal(r.confirmReason, "thin_orderbook");
});

test("app.js auto-refreshes a stale preview on Confirm, requires a second explicit confirm, and re-applies the gate", () => {
  assert.match(appJs, /function mixConfirmGate/);
  assert.match(appJs, /Preview fees first, then confirm\./);
  assert.match(appJs, /previewMixFlow\(\{ auto: true, keepNotice: true \}\)/);
  assert.match(appJs, /fee preview was refreshed[\s\S]*press Confirm Mix again/);
  assert.doesNotMatch(
    appJs,
    /if \(!lastMixPreview\) \{\s*lastMixPreview = await call\("preview_mix"/
  );
  assert.match(appJs, /Re-apply the preview gate instead of blindly re-enabling Confirm/);
});

test("balance pill is not Synced for starting / syncing / waiting status text", () => {
  for (const text of [
    "local wallet unlocked — starting Tor, Neutrino, and JoinMarket",
    "local wallet created — starting Tor, Neutrino, and JoinMarket",
    "Neutrino syncing… headers 280000 / filters 279990, 3 peers",
    "local view — waiting for Neutrino chain data",
    "",
  ]) {
    const view = Object.assign(sampleBalance(), { sync_status: text });
    const r = DashboardView.renderBalanceCard(view);
    assert.equal(r.synced, false, text);
    assert.doesNotMatch(r.html, />Synced</, text);
  }
  const syncedView = Object.assign(sampleBalance(), {
    sync_status: "Neutrino synced at height 280000 (filters 280000), 3 peers",
  });
  const ok = DashboardView.renderBalanceCard(syncedView);
  assert.equal(ok.synced, true);
  assert.match(ok.html, />Synced</);
});

test("balance pill is not Synced while wallet services are starting", () => {
  const syncedView = Object.assign(sampleBalance(), {
    sync_status: "Neutrino synced at height 280000 (filters 280000), 3 peers; synced via jmwalletd",
  });
  const starting = DashboardView.renderBalanceCard(syncedView, { servicesReady: false });
  assert.equal(starting.synced, false);
  assert.match(starting.html, /balance-sync-pill sync-pending/);
  assert.match(starting.html, />Starting</);
  assert.doesNotMatch(starting.html, />Synced</);

  const card = DashboardView.renderBalanceCard(syncedView, {
    servicesReady: true,
    startingCardUp: true,
  });
  assert.equal(card.synced, false);
  assert.doesNotMatch(card.html, />Synced</);

  const ready = DashboardView.renderBalanceCard(syncedView, { servicesReady: true });
  assert.equal(ready.synced, true);
  assert.match(ready.html, />Synced</);
});

test("app.js repaints the balance pill when services or the loading card change", () => {
  assert.match(appJs, /function repaintBalancePill/);
  assert.match(appJs, /function startupCardUp/);
  assert.match(appJs, /servicesReady: servicesReady/);
});

test("successful Send refreshes balance and coin list from returned wallet state", () => {
  assert.match(appJs, /async function refreshAfterSend/);
  assert.match(appJs, /await refreshAfterSend\(result\)/);
  assert.doesNotMatch(
    appJs,
    /paintSendPanel\(\);\s*try \{\s*const bal = await call\("current_balance"\);/
  );
  const panel = DashboardView.renderSendPanel({
    result: {
      txid: "ab".repeat(32),
      refresh_note: "Showing coins from the last Sync. The chain view may not include this payment yet — press Sync to refresh.",
    },
  });
  assert.match(panel.html, /send-refresh-note/);
  assert.match(panel.html, /press Sync to refresh/);
});


test("renderActivityList shows real receives and hides empty invent", () => {
  const empty = DashboardView.renderActivityList({ items: [], notes: ["no history"] });
  assert.equal(empty.itemCount, 0);
  assert.match(empty.html, /No activity yet/i);
  assert.match(empty.html, /no history/);

  const list = DashboardView.renderActivityList({
    items: [
      {
        txid: "0f58a0fbe470f28c9d18128f82e17a3f50a2861799a5760bf6f031f78c908278",
        direction: "receive",
        amount_sats: 754564,
        confirmed: true,
        height: 334410,
        status: "Confirmed",
        addresses: ["tb1qexample"],
      },
    ],
    notes: ["hidden 16 replaced mempool transaction(s)"],
  });
  assert.equal(list.itemCount, 1);
  assert.match(list.html, /Received/);
  assert.match(list.html, /754,564 sats|754564/);
  assert.match(list.html, /Confirmed/);
  assert.match(list.html, /hidden 16/);
  assert.doesNotMatch(list.html, /No activity yet/i);
});

test("mixdepth card does not guess Unconfirmed when only available is below balance", () => {
  const view = {
    total_sats: 801370,
    available_sats: 789025,
    sync_status: "synced",
    hygiene_policy: "policy",
    mixdepths: [
      {
        mixdepth: 0,
        badge: "MD0",
        label: "Mixdepth 0",
        balance_sats: 801370,
        available_sats: 789025,
        receive_address: "tb1qexample",
        hygiene_note: "keep separate",
        warnings: [],
      },
      ...[1, 2, 3, 4].map((i) => ({
        mixdepth: i,
        badge: "MD" + i,
        label: "Mixdepth " + i,
        balance_sats: 0,
        available_sats: 0,
        receive_address: "",
        hygiene_note: "keep",
        warnings: [],
      })),
    ],
  };
  const r = DashboardView.renderMixdepthSummaries(view);
  assert.match(r.html, /Part unavailable/);
  assert.doesNotMatch(r.html, /data-mixdepth="0"[\s\S]*Confirmed/);
});

test("Mix maker minimum is 2 because JoinMarket rejects 1, including on Signet", () => {
  assert.equal(DashboardView.mixMinCounterparties("signet"), 2);
  assert.equal(DashboardView.mixMinCounterparties("bitcoin"), 2);
  assert.equal(DashboardView.mixMinCounterparties(""), 2);
  const signet = DashboardView.renderMixPanel(null, null, {
    open: true,
    mode: "expert",
    network: "signet",
  });
  assert.match(signet.html, /id="mix-counterparties"[^>]*min="2"/);
  assert.doesNotMatch(signet.html, /Signet test: you may set Makers to 1/i);
  const main = DashboardView.renderMixPanel(null, null, {
    open: true,
    mode: "expert",
    network: "bitcoin",
  });
  assert.match(main.html, /id="mix-counterparties"[^>]*min="2"/);
  assert.doesNotMatch(main.html, /Signet test: you may set Makers to 1/i);
});

test("compact Receive card keeps denser home spacing", () => {
  assert.match(stylesCss, /\.recv-card[\s\S]*grid-template-columns:\s*auto/);
  assert.match(stylesCss, /\.recv-qr svg[\s\S]*width:\s*108px/);
  assert.match(appJs, /refreshOpenReceiveAfterSync/);
  assert.match(appJs, /openVelumWebsite/);
  assert.match(appJs, /VELUM_SITE_URL/);
});

test("Mix form starts from the Settings maker choice", () => {
  const easy = DashboardView.renderMixPanel(null, null, { open: true, mode: "easy", preferredMakers: 2 });
  assert.match(easy.html, /id="mix-counterparties"[^>]*value="2"/);
  assert.match(easy.html, /id="mix-privacy-ack"/);
  const expert = DashboardView.renderMixPanel(null, null, { open: true, mode: "expert", preferredMakers: 3 });
  assert.match(expert.html, /id="mix-counterparties"[^>]*value="3"/);
  const kept = DashboardView.renderMixPanel(null, null, {
    open: true,
    mode: "expert",
    preferredMakers: 2,
    form: { mixdepth: 0, amount_sats: 0, counterparties: 5 },
  });
  assert.match(kept.html, /id="mix-counterparties"[^>]*value="5"/);
});

test("sync pill is a clickable tip-catch-up control", () => {
  const syncedView = Object.assign(sampleBalance(), {
    sync_status: "Neutrino synced at height 280000 (filters 280000), 3 peers",
  });
  const ok = DashboardView.renderBalanceCard(syncedView, { servicesReady: true });
  assert.match(ok.html, /id="btn-sync-pill"/);
  assert.match(ok.html, /<button type="button" class="balance-sync-pill/);
  assert.match(appJs, /async function refreshChainTip/);
  assert.match(appJs, /call\("refresh_wallet_tip"\)/);
  assert.match(appJs, /syncPill\.onclick/);
  assert.match(appJs, /startTipCatchupPoll/);
  assert.match(appJs, /tipCatchupPollBlocked/);
  assert.match(appJs, /Mix finished — updating balances/);
  assert.match(appJs, /refreshAfterSend/);
  assert.match(appJs, /refreshChainTip\(\{ quiet: true \}\)/);
});


test("clarifyMixFailure reports exhausted PoDLE commitments even when daemon appends taker_utxo_age hint", () => {
  const err =
    "No fresh PoDLE commitments remain on eligible UTXOs in mixdepth 1. " +
    "CoinJoin requires UTXOs with at least 5 confirmation(s) (taker_utxo_age setting). " +
    "Wait for more confirmations or lower taker_utxo_age in your config.";
  const out = DashboardView.clarifyMixFailure("Mix failed", err);
  assert.match(out, /privacy-proof retries/i);
  assert.match(out, /another pocket/i);
  assert.doesNotMatch(out, /5 confirmations/i);
});

test("clarifyMixFailure keeps 5-confirmations guidance for genuine confirmation-age errors", () => {
  const err =
    "No eligible UTXOs in mixdepth 2 (1 UTXOs: 1 below 5 confirmation(s) (taker_utxo_age))";
  const out = DashboardView.clarifyMixFailure("Mix failed", err);
  assert.match(out, /5 confirmations/i);
});

/**
 * Compact Mix telemetry, persistent global Mix indicator, and History stripes.
 * Reuses the existing in-memory DOM harness; no network or wallet backend.
 */
import vm from "node:vm";
import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { fileURLToPath } from "node:url";

const ui = new URL("../", import.meta.url);
const read = (f) => readFileSync(new URL(f, ui), "utf8");
const require = createRequire(import.meta.url);
const DashboardView = require(fileURLToPath(new URL("dashboard-view.js", ui)));
const TumblerView = require(fileURLToPath(new URL("tumbler-view.js", ui)));
const HistoryView = require(fileURLToPath(new URL("history-view.js", ui)));
const css = read("styles.css");
const indexHtml = read("index.html");
const appJs = read("app.js");

const harnessSource = read("test/coins-actions.test.mjs");
const harnessEnd = harnessSource.indexOf("function assertSentTo(");
assert.ok(harnessEnd > 0);
const harness = vm.runInNewContext(
  harnessSource.slice(0, harnessEnd)
    .replace(/^import .*;\s*$/gm, "")
    .replace(/import\.meta\.url/g, JSON.stringify(new URL("test/coins-actions.test.mjs", ui).href)) +
    "\nharness;",
  { readFileSync, vm, assert, URL, console, structuredClone, setTimeout, clearTimeout, setImmediate },
);

const route = { from: "Pocket 0", to: "Pocket 1", amount: "300,000 sats", makers: "4 makers" };
const pipeline = (html) => [...html.matchAll(/class="mix-pipeline-step" data-flow-step="([^"]+)" data-flow-index="\d" data-pipeline="([^"]+)"/g)]
  .map((m) => m[2]);

function plan(status = "running", currentStatus = "running") {
  return {
    plan_id: "p1", status, current_phase: 1, destination_mixdepth: 3, stale: false,
    phases: [
      { kind: "taker_coinjoin", status: "completed", mixdepth: 0, amount: 300000, counterparty_count: 4 },
      { kind: "taker_coinjoin", status: currentStatus, mixdepth: 1, amount: 299000, counterparty_count: 4, wait_seconds: 3600 },
      { kind: "taker_coinjoin", status: "pending", mixdepth: 2, amount: 298000, counterparty_count: 4 },
    ],
  };
}

test("compact Single Mix pipeline reflects starting, running, completed, stopped and error states", () => {
  const starting = DashboardView.renderMixStageAnimation({ phase: "starting", elapsed_sec: 0 }, { route });
  assert.deepEqual(pipeline(starting.html), ["active", "pending", "pending", "pending"]);
  assert.match(starting.html, /STEP 01 \/ 04/);
  assert.match(starting.html, /Elapsed 0:00/);

  const running = DashboardView.renderMixStageAnimation(
    { phase: "running", stage: "signing", elapsed_sec: 65 }, { route });
  assert.deepEqual(pipeline(running.html), ["done", "done", "active", "pending"]);
  assert.equal((running.html.match(/mix-pipeline-track [a-z-]+ is-live/g) || []).length, 1);
  assert.match(running.html, /STEP 03 \/ 04/);
  assert.match(running.html, /4 makers/);
  assert.match(running.html, /Elapsed 1:05/);

  const completed = DashboardView.renderMixStageAnimation({ phase: "complete", elapsed_sec: 90 });
  assert.deepEqual(pipeline(completed.html), ["done", "done", "done", "done"]);
  assert.doesNotMatch(completed.html, /is-live|mix-pipeline-ring/);

  for (const phase of ["failed", "cancelled", "unknown", "idle"]) {
    const r = DashboardView.renderMixStageAnimation({ phase, error: "<b>failed</b>" });
    assert.deepEqual(pipeline(r.html), ["pending", "pending", "pending", "pending"], phase);
    assert.doesNotMatch(r.html, /is-live|mix-pipeline-ring/, phase);
    assert.match(r.html, /class="mix-animation mix-telemetry /, phase);
  }
  const failed = DashboardView.renderMixStageAnimation({ phase: "failed", error: "<b>failed</b>" });
  assert.match(failed.html, /mix-animation-error" role="alert">&lt;b&gt;failed&lt;\/b&gt;/);
});

test("compact Auto-Mix pipeline covers running, waiting, completed, stopped, failed and interrupted plans", () => {
  const running = TumblerView.renderAutoMixHero(plan());
  assert.deepEqual(pipeline(running.html), ["done", "active", "pending", "pending"]);
  assert.match(running.html, /automix-hero mix-telemetry/);
  assert.match(running.html, /Round 2 of 3/);
  assert.match(running.html, /1 of 3 mix rounds finished/);

  const waiting = TumblerView.renderAutoMixHero(plan("running", "awaiting_confirmation"));
  assert.equal(waiting.state, "waiting");
  assert.deepEqual(pipeline(waiting.html), ["done", "done", "done", "active"]);
  assert.match(waiting.html, /Waiting for confirmation/);

  const scheduled = TumblerView.renderAutoMixHero(plan("running", "waiting"));
  assert.deepEqual(pipeline(scheduled.html), ["active", "pending", "pending", "pending"]);

  const completed = TumblerView.renderAutoMixHero(plan("completed", "completed"));
  assert.deepEqual(pipeline(completed.html), ["done", "done", "done", "done"]);

  for (const p of [plan("cancelled"), plan("failed"), { ...plan(), stale: true }]) {
    const r = TumblerView.renderAutoMixHero(p);
    assert.doesNotMatch(r.html, /is-live|mix-pipeline-ring/);
  }
  const failed = TumblerView.renderAutoMixHero({ ...plan("failed"), error: "round failed" });
  assert.match(failed.html, /automix-hero-error" role="alert">round failed/);

  const section = css.slice(css.indexOf("/* ---- Compact Mix / Auto-Mix telemetry strip ---- */"));
  assert.match(section, /body \.mix-telemetry \.mix-pipeline-track\.is-live \.mix-pipeline-packet/);
  assert.match(section, /@media \(prefers-reduced-motion: reduce\)[\s\S]*\.global-mix-dot,[\s\S]*\.nav-mix-live-dot[\s\S]*animation: none/);
});

async function open(t, mode = "easy") {
  const h = await harness(t, mode);
  await h.flush(); h.run('walletUnlockedUi = true;');
  h.run('$("global-mix-status").onclick = openActiveMixStatus; syncGlobalMixStatus();');
  return h;
}

function visible(h) {
  const pill = h.$("global-mix-status");
  const dot = h.$("nav-mix-live-dot");
  const nav = h.document.querySelector('[data-nav="mix"]');
  const shown = !pill.hidden;
  assert.equal(pill.classList.contains("hidden"), !shown);
  assert.equal(dot.hidden, !shown);
  assert.equal(dot.classList.contains("hidden"), !shown);
  assert.equal(nav.classList.contains("nav-mix-live"), shown);
  return shown;
}

test("global Mix indicator sits beside network status and starts hidden", async (t) => {
  assert.match(indexHtml, /<div class="topbar-right">\s*<button type="button" id="global-mix-status"[\s\S]*?<\/button>\s*<div class="network-status-block"/);
  assert.match(appJs, /\$\("global-mix-status"\) && \(\$\("global-mix-status"\)\.onclick = openActiveMixStatus\)/);
  const h = await open(t);
  assert.equal(visible(h), false);
  assert.equal(h.$("global-mix-status-label").textContent, "");
});

for (const mode of ["easy", "expert"]) {
  test(mode + ": Single Mix indicator follows status, opens Mix, and clears on every terminal state", async (t) => {
    const h = await open(t, mode);
    for (const terminal of ["complete", "cancelled", "failed", "unknown", "idle"]) {
      h.state.handlers.mix_status = () => ({ phase: "running", stage: "negotiating", message: "Negotiating" });
      await h.run("refreshMixStatusOnOpen()");
      h.run("stopMixPoll()");
      assert.equal(visible(h), true);
      assert.equal(h.$("global-mix-status-label").textContent, "Mixing · Peers (2/4)");

      h.run('showWalletView("history")');
      await h.flush();
      assert.equal(visible(h), true, "indicator persists on History");

      h.state.scrolled.length = 0;
      await h.click("#global-mix-status");
      assert.equal(h.view(), "mix");
      assert.equal(h.run("mixChoice"), "single");
      assert.equal(h.$("mix-panel-root").classList.contains("hidden"), false);
      assert.ok(h.state.scrolled.includes("mix-animation"));

      h.run("stopMixPoll()");
      h.state.handlers.mix_status = () => ({ phase: terminal, message: terminal });
      await h.run("refreshMixStatusOnOpen()");
      assert.equal(visible(h), false, terminal);
      assert.equal(h.$("global-mix-status-label").textContent, "");
    }

    h.run('lastMixStatus = { phase: "starting" }; renderMixPanelRoot();');
    assert.equal(h.$("global-mix-status-label").textContent, "Mixing · Starting");
    h.run('lastMixStatus = { phase: "running", stage: "signing" }; renderMixPanelRoot();');
    assert.equal(h.$("global-mix-status-label").textContent, "Mixing · Signing (3/4)");
    h.run("resetWalletUiState()");
    assert.equal(visible(h), false);
    assert.equal(h.$("global-mix-status-label").textContent, "");
  });

  test(mode + ": Auto-Mix indicator includes waiting rounds and clears when the plan ends", async (t) => {
    const h = await open(t, mode);
    let current = plan("running", "awaiting_confirmation");
    h.state.handlers.tumbler_status = () => structuredClone(current);
    await h.run("refreshTumblerStatus()");
    assert.equal(visible(h), true);
    assert.equal(h.$("global-mix-status-label").textContent, "Auto-Mix · Round 2/3");
    assert.match(h.$("global-mix-status").getAttribute("title"), /waiting for confirmations/);

    h.run('showWalletView("history")');
    await h.flush();
    current = plan("running", "running");
    await h.run("refreshTumblerStatus()");
    assert.equal(visible(h), true);

    h.state.scrolled.length = 0;
    await h.click("#global-mix-status");
    assert.equal(h.view(), "mix");
    assert.equal(h.run("mixChoice"), "auto");
    assert.equal(h.$("auto-mix-root").classList.contains("hidden"), false);
    assert.ok(h.state.scrolled.includes("tumbler-hero"));

    h.run('showWalletView("history")'); await h.flush();
    for (const terminal of ["completed", "cancelled", "failed", "pending"]) {
      current = plan();
      await h.run("refreshTumblerStatus()");
      assert.equal(visible(h), true);
      current = plan(terminal);
      await h.run("refreshTumblerStatus()");
      assert.equal(visible(h), false, terminal);
    }

    current = { ...plan(), stale: true };
    await h.run("refreshTumblerStatus()");
    assert.equal(visible(h), false, "interrupted plan");

    current = plan();
    await h.run("refreshTumblerStatus()");
    assert.equal(visible(h), true);
    h.run("resetWalletUiState()");
    assert.equal(visible(h), false);
    assert.equal(h.$("global-mix-status-label").textContent, "");
  });
}

test("History stripes count transactions only and keep Easy TXID rows with their transaction", () => {
  const now = Date.UTC(2026, 0, 3, 12);
  const items = [
    { txid: "a".repeat(64), direction: "receive", amount_sats: 5000, confirmations: 6, timestamp: now / 1000 },
    { txid: "b".repeat(64), direction: "mix", amount_sats: 4000, confirmations: 6, timestamp: now / 1000 - 60 },
    { txid: "", direction: "send", amount_sats: 3000, confirmations: 6, timestamp: now / 1000 - 86400 },
    { txid: "d".repeat(64), direction: "receive", amount_sats: 2000, confirmations: 6, timestamp: now / 1000 - 86460 },
  ];
  for (const mode of ["easy", "expert"]) {
    for (const filter of ["all", "incoming"]) {
      const html = HistoryView.renderHistory({ items, mode, filter, now }).html;
      const rows = [...html.matchAll(/<tr class="([^"]+)"[^>]*>/g)].map((m) => m[1].split(/\s+/));
      let count = 0;
      let previous = null;
      for (const classes of rows) {
        if (classes.includes("history-row")) {
          const expected = count % 2 === 0 ? "history-stripe-odd" : "history-stripe-even";
          assert.ok(classes.includes(expected), mode + " " + filter + " row " + count);
          previous = expected;
          count++;
        } else if (classes.includes("history-txid-row")) {
          assert.ok(classes.includes(previous));
        } else if (classes.includes("history-date-group")) {
          assert.equal(classes.some((c) => c.startsWith("history-stripe-")), false);
        }
      }
      assert.equal(count, filter === "all" ? 4 : 2);
    }
  }
  assert.match(css, /#history-root \.history-table tbody tr\.history-stripe-odd \{ background: var\(--history-odd\); \}/);
  assert.match(css, /#history-root \.history-table tbody tr\.history-stripe-even \{ background: var\(--history-even\); \}/);
  assert.match(css, /body\.theme-light #history-root \.history-table/);
  assert.match(css, /#history-root \.history-table tbody tr:is\(\.history-row, \.history-txid-row\):hover/);
  assert.match(css, /border-bottom: 1px solid var\(--history-divider\)/);
});

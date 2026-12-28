import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { test } from "node:test";

const uiDir = join(dirname(fileURLToPath(import.meta.url)), "..");
const require = createRequire(import.meta.url);
const DashboardView = require(join(uiDir, "dashboard-view.js"));
const HistoryView = require(join(uiDir, "history-view.js"));

function transfer(overrides = {}) {
  return {
    txid: "a".repeat(64),
    direction: "self_transfer",
    amount_sats: 20000,
    confirmed: false,
    confirmations: 0,
    height: 0,
    status: "Pending (0 confirmations)",
    addresses: [],
    mixdepths: [0, 3],
    label: "Internal transfer (Pocket 3 → Pocket 0)",
    ...overrides,
  };
}

test("dashboard Recent Activity shows internal transfers and their pockets", () => {
  for (const mode of ["easy", "expert"]) {
    for (const confirmed of [false, true]) {
      const item = transfer(confirmed ? { confirmed: true, confirmations: 1, height: 100, status: "Confirmed" } : {});
      const { html } = DashboardView.renderActivityList({ items: [item] }, { mode, limit: 8 });
      assert.match(html, /tx-type-transfer/);
      assert.match(html, /activity-row activity-mix/);
      assert.match(html, /Internal transfer/);
      assert.match(html, /⇄/);
      assert.ok(html.includes("<strong class=\"activity-title\">Internal transfer (Pocket 3 → Pocket 0)</strong>"));
      assert.match(html, /⇄20,000 sats/);
      assert.doesNotMatch(html, /Outgoing|tx-type-outgoing|−20,000/);
    }
  }
});

test("dashboard Recent Activity handles transfer fallback, same-pocket transfers, and hidden amounts", () => {
  const fallback = DashboardView.renderActivityList({ items: [transfer({ label: null })] }).html;
  assert.ok(fallback.includes('<strong class="activity-title">Internal transfer</strong>'));

  const same = DashboardView.renderActivityList({
    items: [transfer({ label: "Internal transfer (Pocket 3)", mixdepths: [3] })],
  }).html;
  assert.ok(same.includes("Internal transfer (Pocket 3)"));

  const hidden = DashboardView.renderActivityList({ items: [transfer()] }, { amountsHidden: true }).html;
  assert.ok(hidden.includes("Internal transfer (Pocket 3 → Pocket 0)"));
  assert.doesNotMatch(hidden, /20,000|0[.]00020000|data-amount-sats/);
});

test("dashboard Recent Activity renders fidelity bonds and escapes activity labels", () => {
  const bond = DashboardView.renderActivityList({
    items: [transfer({ direction: "bond", label: "Fidelity bond (from Pocket 3)" })],
  }).html;
  assert.match(bond, /Fidelity bond/);
  assert.match(bond, /◆/);
  assert.ok(bond.includes("Fidelity bond (from Pocket 3)"));
  assert.match(bond, /−20,000 sats/);

  const unsafe = DashboardView.renderActivityList({
    items: [transfer({ label: '<img src=x onerror="alert(1)">' })],
  }).html;
  assert.doesNotMatch(unsafe, /<img/);
  assert.ok(unsafe.includes("&lt;img src=x onerror=&quot;alert(1)&quot;&gt;"));

  const plain = DashboardView.renderActivityList({
    items: [transfer({ direction: "send", label: null })],
  }).html;
  assert.match(plain, /Outgoing/);
  assert.ok(plain.includes('<strong class="activity-title">Sent</strong>'));
});

test("History shows internal transfers with matching styling and preserves filters", () => {
  const item = transfer();
  for (const mode of ["easy", "expert"]) {
    const { html } = HistoryView.renderHistory({ items: [item], mode });
    assert.match(html, /tx-type-transfer/);
    assert.match(html, /⇄/);
    assert.ok(html.includes("Internal transfer (Pocket 3 → Pocket 0)"));
  }
  for (const filter of ["all", "outgoing", "pending"]) {
    assert.equal(HistoryView.filterHistoryItems([item], { filter }).length, 1, filter);
  }
  for (const filter of ["incoming", "mix"]) {
    assert.equal(HistoryView.filterHistoryItems([item], { filter }).length, 0, filter);
  }
  assert.equal(HistoryView.filterHistoryItems([item], { query: "Pocket 3 → Pocket 0" }).length, 1);

  const css = readFileSync(join(uiDir, "styles.css"), "utf8");
  assert.match(css, /[.]tx-type-transfer[ ]*[{][^}]*color:[ ]*var[(]--accent-strong[)]/);
  assert.match(css, /[.]tx-amount-transfer strong[ ]*[{][^}]*color:[ ]*var[(]--accent-strong[)]/);
});

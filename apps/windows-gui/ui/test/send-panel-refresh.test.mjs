/**
 * Node tests: an open Send panel follows coin-list refreshes.
 *
 * Loads the real ui/ scripts into a small stub DOM (no browser, no Tauri) and
 * drives refreshCoins / refreshAfterSend through a fake IPC.
 * Run: node --test apps/windows-gui/ui/test/send-panel-refresh.test.mjs
 */
import vm from "node:vm";
import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { dirname, join } from "node:path";

const uiDir = join(dirname(fileURLToPath(import.meta.url)), "..");
const staticIds = new Set(
  [...readFileSync(join(uiDir, "index.html"), "utf8").matchAll(/\sid="([^"]+)"/g)].map((m) => m[1])
);

function decode(s) {
  return String(s)
    .replace(/&quot;/g, '"')
    .replace(/&lt;/g, "<")
    .replace(/&gt;/g, ">")
    .replace(/&amp;/g, "&");
}

function makeDom() {
  const byId = new Map();
  const fromHtml = new Map();

  function indexHtml(html) {
    const re = /<(input|select|textarea|button|div|span|p|label)\b([^>]*)>/g;
    let m;
    while ((m = re.exec(html))) {
      const attrs = {};
      const ar = /([\w-]+)(?:="([^"]*)")?/g;
      let a;
      while ((a = ar.exec(m[2]))) attrs[a[1]] = a[2] === undefined ? "" : decode(a[2]);
      if (!attrs.id) continue;
      const e = mk(attrs.id);
      e.attrs = attrs;
      if ("value" in attrs) e.value = attrs.value;
      if (m[1] === "select") {
        const rest = html.slice(re.lastIndex);
        const end = rest.indexOf("</select>");
        const body = rest.slice(0, end < 0 ? undefined : end);
        const sel = /<option value="([^"]*)"[^>]*\sselected/.exec(body) || /<option value="([^"]*)"/.exec(body);
        if (sel) e.value = decode(sel[1]);
      }
      fromHtml.set(attrs.id, e);
    }
  }

  function mk(id) {
    const e = {
      id,
      _html: "",
      textContent: "",
      value: "",
      checked: false,
      disabled: false,
      style: {},
      dataset: {},
      attrs: {},
      classList: {
        _s: new Set(),
        add(c) { this._s.add(c); },
        remove(c) { this._s.delete(c); },
        toggle(c, f) {
          if (f === undefined) f = !this._s.has(c);
          if (f) this._s.add(c);
          else this._s.delete(c);
          return f;
        },
        contains(c) { return this._s.has(c); },
      },
      setAttribute(k, v) { this.attrs[k] = v; },
      getAttribute(k) { return k in this.attrs ? this.attrs[k] : null; },
      removeAttribute(k) { delete this.attrs[k]; },
      addEventListener() {},
      removeEventListener() {},
      appendChild() {},
      focus() {},
      querySelector() { return null; },
      querySelectorAll() { return []; },
      closest() { return null; },
      contains() { return false; },
    };
    Object.defineProperty(e, "innerHTML", {
      get() { return this._html; },
      set(v) {
        this._html = String(v);
        indexHtml(this._html);
      },
    });
    return e;
  }

  const document = {
    getElementById(id) {
      if (fromHtml.has(id)) return fromHtml.get(id);
      if (!staticIds.has(id)) return null;
      if (!byId.has(id)) byId.set(id, mk(id));
      return byId.get(id);
    },
    querySelector() { return null; },
    querySelectorAll() { return []; },
    createElement(t) { return mk(t); },
    body: mk("body"),
    documentElement: mk("html"),
    addEventListener() {},
  };
  document.getElementById("send-panel-root").classList.add("hidden");
  return document;
}

function loadApp() {
  const document = makeDom();
  const state = { coins: null, handlers: {} };
  const window = {
    document,
    addEventListener() {},
    localStorage: { getItem() { return null; }, setItem() {}, removeItem() {} },
    __TAURI__: {
      core: {
        invoke: async (cmd) => {
          if (state.handlers[cmd]) return state.handlers[cmd]();
          if (cmd === "list_coins_by_mixdepth") return state.coins;
          if (cmd === "session_status") return { wallet_exists: true, unlocked: false };
          return {};
        },
      },
    },
    matchMedia() { return { matches: false, addEventListener() {} }; },
    setTimeout,
    clearTimeout,
    setInterval,
    clearInterval,
  };
  window.window = window;
  const ctx = vm.createContext(Object.assign(window, { console, navigator: {} }));
  for (const f of [
    "form-helpers.js",
    "brand-art.js",
    "ui-prefs.js",
    "setup-view.js",
    "qrcode.js",
    "coins-view.js",
    "dashboard-view.js",
    "orderbook-view.js",
  ]) {
    vm.runInContext(readFileSync(join(uiDir, f), "utf8"), ctx, { filename: f });
  }
  // Skip the automatic boot() so the test controls every refresh.
  const src = readFileSync(join(uiDir, "app.js"), "utf8").replace(/\nboot\(\);\s*$/, "\n");
  vm.runInContext(src, ctx, { filename: "app.js" });
  return { ctx, document, state };
}

const SPENT = "47d79b6e6debf31d793be2982b31bfaadd7c816a3402f93dcea577e87320945a:0";
const beforeSend = {
  mixdepths: [
    {
      mixdepth: 0,
      spendable_sats: 778663,
      total_sats: 778663,
      coins: [{ utxo: SPENT, value_sats: 778663, chain: "change", confirmations: 3 }],
    },
    { mixdepth: 1, spendable_sats: 0, total_sats: 0, coins: [] },
  ],
};
const afterSend = {
  mixdepths: [
    {
      mixdepth: 0,
      spendable_sats: 768517,
      total_sats: 768517,
      coins: [
        {
          utxo: "b65f701ea03d53ed502bb632756d6e878835947c5cfb36ed9a4aec7c9bce918f:1",
          value_sats: 768517,
          chain: "change",
          confirmations: 1,
        },
      ],
    },
    {
      mixdepth: 1,
      spendable_sats: 10000,
      total_sats: 10000,
      coins: [
        {
          utxo: "b65f701ea03d53ed502bb632756d6e878835947c5cfb36ed9a4aec7c9bce918f:0",
          value_sats: 10000,
          chain: "receive",
          confirmations: 1,
        },
      ],
    },
  ],
};

function pockets(html) {
  return html.match(/Pocket \d · (?:Deposit \/ Unmixed|Mixed) — [\d,]+ sats/g) || [];
}

test("Sync repaints an open Send panel from the fresh coin list and keeps typed fields", async () => {
  const { ctx, document, state } = loadApp();
  state.coins = beforeSend;
  await ctx.refreshCoins();
  ctx.openSendPanel();
  const root = document.getElementById("send-panel-root");
  assert.deepEqual(pockets(root.innerHTML), ["Pocket 0 · Deposit / Unmixed — 778,663 sats", "Pocket 1 · Mixed — 0 sats"]);
  assert.ok(root.innerHTML.includes(SPENT), "Needs care offers the coin before it is spent");

  document.getElementById("send-destination").value = "tb1qexampledestination";
  document.getElementById("send-amount").value = "1234";
  document.getElementById("send-password").value = "typed-password";

  // Startup / manual Sync path.
  state.coins = afterSend;
  await ctx.refreshCoins();
  const html = root.innerHTML;
  assert.deepEqual(pockets(html), ["Pocket 0 · Deposit / Unmixed — 768,517 sats", "Pocket 1 · Mixed — 10,000 sats"]);
  assert.ok(!html.includes(SPENT), "spent coin must not remain offered in Needs care");
  assert.equal(document.getElementById("send-destination").value, "tb1qexampledestination");
  assert.equal(document.getElementById("send-amount").value, "1234");
  // Passwords are never retained across a repaint (audit E13).
  assert.equal(document.getElementById("send-password").value, "");
});

test("refreshAfterSend repaints the open Send panel and drops a spent selected coin", async () => {
  const { ctx, document, state } = loadApp();
  state.coins = beforeSend;
  await ctx.refreshCoins();
  ctx.openSendPanel();
  const root = document.getElementById("send-panel-root");
  vm.runInContext(`pendingSendUtxoIds = [${JSON.stringify(SPENT)}]; lastSendPreview = { amount_sats: 1 };`, ctx);
  ctx.paintSendPanel();
  assert.match(root.innerHTML, /selected coin/);

  await ctx.refreshAfterSend({ txid: "b65f", coins: afterSend });
  const html = root.innerHTML;
  assert.deepEqual(pockets(html), ["Pocket 0 · Deposit / Unmixed — 768,517 sats", "Pocket 1 · Mixed — 10,000 sats"]);
  assert.ok(!html.includes(SPENT), "spent coin must not remain selectable");
  assert.doesNotMatch(html, /selected coin/);
  assert.equal(vm.runInContext("pendingSendUtxoIds", ctx), null);
  assert.equal(vm.runInContext("lastSendPreview", ctx), null);
});

test("a coin refresh does not open a closed Send panel", async () => {
  const { ctx, document, state } = loadApp();
  const root = document.getElementById("send-panel-root");
  state.coins = afterSend;
  await ctx.refreshCoins();
  assert.ok(root.classList.contains("hidden"));
  assert.equal(root.innerHTML, "");
});

test("a failed coin refresh leaves the open Send panel as it was", async () => {
  const { ctx, document, state } = loadApp();
  state.coins = beforeSend;
  await ctx.refreshCoins();
  ctx.openSendPanel();
  const root = document.getElementById("send-panel-root");
  state.handlers.list_coins_by_mixdepth = () => { throw new Error("offline"); };
  await ctx.refreshCoins();
  assert.deepEqual(pockets(root.innerHTML), ["Pocket 0 · Deposit / Unmixed — 778,663 sats", "Pocket 1 · Mixed — 0 sats"]);
});

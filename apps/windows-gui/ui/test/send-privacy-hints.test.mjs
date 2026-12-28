/**
 * Node tests: Send privacy suggestions and warnings.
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
      addEventListener(type, fn) { (this.listeners ||= {})[type] = (this.listeners[type] || []).concat(fn); },
      fire(type) { for (const fn of (this.listeners || {})[type] || []) fn({ type, target: this }); },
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
  const state = { coins: null, handlers: {}, calls: [] };
  const window = {
    document,
    addEventListener() {},
    localStorage: { getItem() { return null; }, setItem() {}, removeItem() {} },
    __TAURI__: {
      core: {
        invoke: async (cmd) => {
            state.calls.push(cmd);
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


function coin(id, value, chain = "receive", extra = {}) {
  return Object.assign({ utxo: id, value_sats: value, address: "addr-" + id, chain, confirmations: 6 }, extra);
}
function view(groups) {
  return { mixdepths: Object.entries(groups).map(([md, coins]) => ({
    mixdepth: Number(md),
    spendable_sats: coins.reduce((n, c) => n + c.value_sats, 0),
    total_sats: coins.reduce((n, c) => n + c.value_sats, 0),
    coins,
  })) };
}
function setup(coins, md = 1, selected = null) {
  const app = loadApp();
  app.ctx.__coins = coins;
  app.ctx.__selected = selected;
  vm.runInContext(
    "lastCoinsView = __coins; pendingSendUtxoIds = __selected; sendPocketTouched = true; sendAmountUnit = 'sats';" +
    "document.getElementById('send-panel-root').classList.remove('hidden');", app.ctx);
  app.ctx.paintSendPanel();
  app.document.getElementById("send-mixdepth").value = String(md);
  app.ctx.paintSendPanel();
  return app;
}
function hints(app) {
  const live = app.document.getElementById("send-privacy-hints").innerHTML;
  if (live || app.edited) return live;
  const html = app.document.getElementById("send-panel-root").innerHTML;
  const start = html.indexOf('<div id="send-privacy-hints"');
  const end = html.indexOf('<input type="hidden" id="send-amount-unit"', start);
  return start >= 0 ? html.slice(start, end) : "";
}
function typeAmount(app, value) {
  const el = app.document.getElementById("send-amount");
  el.value = String(value);
  el.fire("input");
  app.edited = true;
  return hints(app);
}

test("changeless suggestion appears for a near-total pocket amount and updates while typing", () => {
  const app = setup(view({ 1: [coin("a", 1000000)] }));
  assert.doesNotMatch(hints(app), /btn-send-avoid-change/);
  assert.doesNotMatch(typeAmount(app, 100000), /btn-send-avoid-change/);
  const h = typeAmount(app, 960000);
  assert.match(h, /Avoid change \(sweep pocket\)/);
  assert.match(h, /privacy-leaking leftover coin/);
  assert.equal(vm.runInContext("sendSweep", app.ctx), false, "suggestion never forces a sweep");
  for (const value of ["", "invalid", 0, 1000001]) {
    assert.doesNotMatch(typeAmount(app, value), /btn-send-avoid-change/);
  }
});

test("changeless suggestion uses the 25,000 sat threshold and BTC units", () => {
  const app = setup(view({ 1: [coin("a", 100000)] }));
  assert.doesNotMatch(typeAmount(app, 74999), /btn-send-avoid-change/);
  assert.match(typeAmount(app, 75000), /btn-send-avoid-change/);
  vm.runInContext("sendAmountUnit = 'btc';", app.ctx);
  app.document.getElementById("send-amount-unit").value = "btc";
  assert.match(typeAmount(app, "0.0009"), /btn-send-avoid-change/);
});

test("clicking the changeless suggestion selects Max without sending and hides the hint", () => {
  const app = setup(view({ 1: [coin("a", 600000), coin("b", 400000)] }));
  app.document.getElementById("send-destination").value = "tb1qexampledestination";
  typeAmount(app, 980000);
  vm.runInContext("lastSendPreview = { amount_sats: 980000 }; lastSendSnapshot = { old: true };", app.ctx);
  app.document.getElementById("btn-send-avoid-change").onclick();
  assert.equal(vm.runInContext("sendSweep", app.ctx), true);
  assert.equal(app.document.getElementById("send-amount").value, "1000000");
  assert.equal(app.document.getElementById("send-destination").value, "tb1qexampledestination");
  assert.equal(vm.runInContext("lastSendSnapshot", app.ctx), null);
  assert.doesNotMatch(hints(app), /btn-send-avoid-change/);
  assert.deepEqual(app.state.calls.filter((c) => /send|broadcast/.test(c)), []);
  assert.match(typeAmount(app, 990000), /btn-send-avoid-change/);
});

test("selected coins use their own total and Max preserves the selection", () => {
  const app = setup(view({ 1: [coin("a", 300000), coin("b", 200000), coin("c", 5000000)] }), 1, ["a", "b"]);
  assert.doesNotMatch(typeAmount(app, 100000), /btn-send-avoid-change/);
  assert.match(typeAmount(app, 490000), /Use Max to avoid change/);
  app.document.getElementById("btn-send-avoid-change").onclick();
  assert.equal(vm.runInContext("sendSweep", app.ctx), true);
  assert.deepEqual(Array.from(vm.runInContext("selectedUtxoIds()", app.ctx)), ["a", "b"]);
  assert.doesNotMatch(hints(app), /btn-send-avoid-change/);
});

test("changeless suggestion respects Max groups, payment links, and completed sends", () => {
  const coins = view({ 1: [
    coin("a", 1000000),
    coin("change", 200000, "change"),
    coin("frozen", 9000000, "receive", { frozen: true }),
  ] });
  const D = setup(coins).ctx.DashboardView;
  const base = { coinsView: coins, mixdepth: 1, amount_sats: 980000 };
  assert.equal(D.analyzeSendPrivacy(base).suggestChangeless, true);
  assert.equal(D.analyzeSendPrivacy(base).sweepTotalSats, 1000000);
  for (const extra of [
    { sweep: true },
    { destination: "bitcoin:tb1qexample?amount=0.0098" },
    { result: { txid: "x" } },
    { unknownOutcome: true },
    { preview: { dust_change_folded_to_fee: true } },
    { amount_sats: 190000 },
  ]) {
    assert.equal(D.analyzeSendPrivacy({ ...base, ...extra }).suggestChangeless, false);
  }
  assert.equal(D.analyzeSendPrivacy({ coinsView: view({ 1: [] }), mixdepth: 1, amount_sats: 1000 }).suggestChangeless, false);
});

test("selected mixed and unmixed coins show a privacy warning before sending", () => {
  const app = setup(view({ 0: [coin("u", 400000)], 1: [coin("m", 600000)] }), 1, ["m", "u"]);
  const h = hints(app);
  assert.match(h, /id="send-merge-warning"/);
  assert.match(h, /class="privacy-warning send-merge-warning"/);
  assert.match(h, /Merging mixed and unmixed coins can link their history on-chain/);
  assert.match(h, /Mix first, or send from one privacy group/);
  const html = app.document.getElementById("send-panel-root").innerHTML;
  assert.ok(html.indexOf('id="send-merge-warning"') < html.indexOf('id="btn-send-preview"'));
});

test("toxic change combined with mixed coins warns, including automatic pocket selection", () => {
  const coins = view({ 1: [coin("m", 600000), coin("c", 5000, "change")] });
  const selected = setup(coins, 1, ["m", "c"]);
  assert.match(hints(selected), /leftover change/);

  const auto = setup(coins, 1);
  assert.doesNotMatch(hints(auto), /send-merge-warning/);
  assert.doesNotMatch(typeAmount(auto, 100000), /send-merge-warning/);
  assert.match(typeAmount(auto, 602000), /send-merge-warning/);
  assert.doesNotMatch(typeAmount(auto, 100000), /send-merge-warning/);
});

test("clean-only, unmixed-only, and single-coin sends show no merge warning", () => {
  const clean = setup(view({ 1: [coin("a", 600000), coin("b", 400000)] }), 1, ["a", "b"]);
  assert.doesNotMatch(hints(clean), /send-merge-warning/);
  assert.doesNotMatch(typeAmount(clean, 800000), /send-merge-warning/);

  const unmixed = setup(view({ 0: [coin("a", 600000), coin("b", 400000)] }), 0, ["a", "b"]);
  assert.doesNotMatch(typeAmount(unmixed, 800000), /send-merge-warning/);

  const single = setup(view({ 1: [coin("c", 5000, "change"), coin("m", 600000)] }), 1, ["m"]);
  assert.doesNotMatch(typeAmount(single, 100000), /send-merge-warning/);

  const separate = setup(view({ 1: [coin("c", 50000, "change"), coin("m", 600000)] }), 1);
  separate.document.getElementById("btn-send-max").onclick();
  assert.doesNotMatch(hints(separate), /send-merge-warning/);
});

test("current preview inputs determine the merge warning; stale previews do not", () => {
  const coins = view({ 1: [coin("m", 600000), coin("c", 5000, "change")] });
  const D = setup(coins).ctx.DashboardView;
  const base = { coinsView: coins, mixdepth: 1, amount_sats: 100000, preview: { selected_utxo_ids: ["m", "c"] } };
  assert.match(D.analyzeSendPrivacy(base).mergeWarning, /on-chain/);
  assert.equal(D.analyzeSendPrivacy({ ...base, previewCurrent: false }).mergeWarning, "");
});

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { test } from "node:test";
import vm from "node:vm";

const uiDir = join(dirname(fileURLToPath(import.meta.url)), "..");
const require = createRequire(import.meta.url);
const CoinsView = require(join(uiDir, "coins-view.js"));
const TumblerView = require(join(uiDir, "tumbler-view.js"));
const HistoryView = require(join(uiDir, "history-view.js"));
const DashboardView = require(join(uiDir, "dashboard-view.js"));
const appJs = readFileSync(join(uiDir, "app.js"), "utf8");
const indexHtml = readFileSync(join(uiDir, "index.html"), "utf8");

function extractFunction(name) {
  const m = new RegExp("(?:async\\s+)?function\\s+" + name + "\\s*\\(").exec(appJs);
  assert.ok(m, "Function not found: " + name);
  let depth = 0;
  const open = appJs.indexOf("{", m.index);
  for (let i = open; i < appJs.length; i++) {
    if (appJs[i] === "{") depth++;
    else if (appJs[i] === "}" && --depth === 0) return appJs.slice(m.index, i + 1);
  }
  throw new Error("Unbalanced function: " + name);
}

const UTXO = "a".repeat(64) + ":0";
function coinView(label) {
  return {
    synced: true,
    mixdepths: [{
      mixdepth: 0,
      coins: [{
        utxo: UTXO, value_sats: 100000, address: "tb1qexampleaddress0000000000000000000000",
        chain: "receive", confirmations: 6, frozen: false, label: label || "",
      }],
    }],
  };
}

function decode(s) {
  return s.replace(/&quot;/g, '"').replace(/&#39;/g, "'")
    .replace(/&lt;/g, "<").replace(/&gt;/g, ">").replace(/&amp;/g, "&");
}

// Minimal DOM tree built from the real Coins renderer output.
function harness(initialLabel) {
  let ctx;
  class El {
    constructor(tag, attrs = {}) {
      this.tag = tag;
      this.attrs = attrs;
      this.children = [];
      this.parent = null;
      this.listeners = {};
      this.dataset = {};
      this.id = attrs.id || "";
      this.value = attrs.value || "";
      this.selectionStart = 0;
      this.selectionEnd = 0;
      this._html = "";
    }
    getAttribute(k) { return Object.prototype.hasOwnProperty.call(this.attrs, k) ? this.attrs[k] : null; }
    hasClass(c) { return (this.attrs.class || "").split(/\s+/).includes(c); }
    addEventListener(type, fn) { (this.listeners[type] ||= []).push(fn); }
    focus() { document.activeElement = this; this.focusCount = (this.focusCount || 0) + 1; }
    setSelectionRange(a, b) { this.selectionStart = a; this.selectionEnd = b; }
    closest(selector) {
      for (let n = this; n; n = n.parent) if (matches(n, selector)) return n;
      return null;
    }
    querySelectorAll(selector) {
      const out = [];
      const walk = (n) => {
        for (const c of n.children) {
          if (selector.split(",").some((s) => matches(c, s.trim()))) out.push(c);
          walk(c);
        }
      };
      walk(this);
      return out;
    }
    get innerHTML() { return this._html; }
    set innerHTML(html) {
      this._html = html;
      this.children = [];
      const stack = [this];
      for (const m of html.matchAll(/<\/?([a-zA-Z][\w-]*)([^>]*)>/g)) {
        const tag = m[1].toLowerCase();
        if (m[0].startsWith("</")) {
          for (let i = stack.length - 1; i > 0; i--) {
            if (stack[i].tag === tag) { stack.length = i; break; }
          }
          continue;
        }
        const attrs = {};
        for (const a of m[2].matchAll(/([\w-]+)(?:="([^"]*)")?/g)) attrs[a[1]] = decode(a[2] || "");
        const el = new El(tag, attrs);
        el.parent = stack[stack.length - 1];
        el.parent.children.push(el);
        if (!["input", "br", "img", "hr"].includes(tag) && !m[0].endsWith("/>")) stack.push(el);
      }
    }
  }
  function matches(el, selector) {
    if (selector === "[data-action]") return el.getAttribute("data-action") != null;
    const attr = /^\[([\w-]+)="([^"]*)"\]$/.exec(selector);
    if (attr) return el.getAttribute(attr[1]) === attr[2];
    if (selector.startsWith(".")) return el.hasClass(selector.slice(1));
    if (selector.startsWith("#")) return el.id === selector.slice(1);
    return false;
  }
  const root = new El("div", { id: "coins-list" });
  const document = {
    activeElement: null,
    querySelectorAll(selector) { return root.querySelectorAll(selector); },
  };
  const storage = new Map();
  ctx = vm.createContext({
    document,
    window: { CoinsView },
    CoinsView,
    localStorage: {
      getItem: (k) => storage.has(k) ? storage.get(k) : null,
      setItem: (k, v) => storage.set(k, String(v)),
    },
    coinsState: { filter: "all", sort: "recommended", collapsed: {}, search: "", expanded: {}, editingLabel: "" },
    lastCoinsView: coinView(initialLabel),
    currentMode: () => "easy",
    $: (id) => id === "coins-list" ? root : root.querySelectorAll("#" + id)[0] || null,
    bindCoinActions: () => ctx.bindCoinLabelActions(),
    bindCoinSelectionGuards() {},
    paintCombineBar() {},
    bindTxidLinks() {},
  });
  for (const name of ["loadCoinLabels", "saveCoinLabel", "paintCoinsList",
    "handleCoinLabelAction", "bindCoinLabelActions", "bindCoinsToolbar"]) {
    vm.runInContext(extractFunction(name), ctx);
  }
  ctx.bindCoinsToolbar();
  ctx.paintCoinsList(ctx.lastCoinsView);

  function dispatch(target, type, extra = {}) {
    const ev = Object.assign({
      target, type, stopped: false, defaultPrevented: false,
      stopPropagation() { this.stopped = true; },
      preventDefault() { this.defaultPrevented = true; },
    }, extra);
    for (let n = target; n && !ev.stopped; n = n.parent) {
      const prop = n["on" + type];
      if (typeof prop === "function") prop.call(n, ev);
      for (const fn of n.listeners[type] || []) fn.call(n, ev);
    }
    return ev;
  }
  return {
    ctx, root, document, storage,
    find: (s) => root.querySelectorAll(s)[0] || null,
    click: (s) => {
      const el = typeof s === "string" ? root.querySelectorAll(s)[0] : s;
      assert.ok(el, "missing element " + s);
      return dispatch(el, "click");
    },
    key: (key) => dispatch(ctx.$("coins-label-input"), "keydown", { key }),
  };
}

test("Coins renders real buttons for adding and editing labels", () => {
  const plain = CoinsView.renderCoinsTab(coinView(), {}).html;
  assert.match(plain, /<button type="button" class="coins-label-placeholder" data-action="edit-coin-label" data-utxo="a+:0" title="Add a private label to this coin" aria-label="Add a label to this coin: [^"]+">Add a label…<\/button>/);
  const labeled = CoinsView.renderCoinsTab(coinView('<b>Savings</b>'), {}).html;
  assert.match(labeled, /<button type="button" class="coins-label-text" data-action="edit-coin-label"/);
  assert.match(labeled, /&lt;b&gt;Savings&lt;\/b&gt;/);
  assert.doesNotMatch(labeled, /<b>Savings<\/b>/);
});

test("adding a label opens and focuses an inline editor without toggling the drawer", () => {
  const h = harness();
  const ev = h.click(".coins-label-placeholder");
  assert.equal(ev.stopped, true);
  assert.equal(!!h.ctx.coinsState.expanded[UTXO], false);
  assert.equal(h.find(".coins-drawer"), null);
  const input = h.ctx.$("coins-label-input");
  assert.ok(input);
  assert.equal(h.document.activeElement, input);
  assert.ok(input.closest(".coins-label-cell"));

  const inputClick = h.click(input);
  assert.equal(inputClick.stopped, true);
  assert.equal(!!h.ctx.coinsState.expanded[UTXO], false);

  input.value = "  First deposit  ";
  h.ctx.paintCoinsList(h.ctx.lastCoinsView);
  assert.equal(h.ctx.$("coins-label-input").value, "  First deposit  ");
  assert.equal(h.document.activeElement, h.ctx.$("coins-label-input"));

  const enter = h.key("Enter");
  assert.equal(enter.defaultPrevented, true);
  assert.equal(h.ctx.loadCoinLabels()[UTXO], "First deposit");
  assert.equal(h.storage.has("privacyWallet.coinLabels"), false);
  assert.equal(h.ctx.$("coins-label-input"), null);
  assert.ok(h.find(".coins-label-text"));
  assert.equal(!!h.ctx.coinsState.expanded[UTXO], false);
});

test("existing labels can be edited and Escape cancels while preserving an open drawer", () => {
  const h = harness("Existing");
  h.click(".coins-pocket-tag");
  assert.equal(h.ctx.coinsState.expanded[UTXO], true);

  const ev = h.click(".coins-label-text");
  assert.equal(ev.stopped, true);
  assert.equal(h.ctx.coinsState.expanded[UTXO], true);
  assert.equal(h.root.querySelectorAll("#coins-label-input").length, 1);
  assert.equal(h.ctx.$("coins-label-input").value, "Existing");
  assert.equal(h.document.activeElement, h.ctx.$("coins-label-input"));

  h.ctx.$("coins-label-input").value = "Discard me";
  h.key("Escape");
  assert.equal(h.ctx.$("coins-label-input"), null);
  assert.equal(h.storage.has("privacyWallet.coinLabels"), false);
  assert.equal(h.ctx.coinsState.expanded[UTXO], true);

  h.click(h.root.querySelectorAll('[data-action="edit-coin-label"]').find((el) => el.closest(".coins-drawer")));
  h.ctx.$("coins-label-input").value = "Saved";
  h.click('[data-action="save-coin-label"]');
  assert.equal(h.ctx.loadCoinLabels()[UTXO], "Saved");
  assert.equal(h.storage.has("privacyWallet.coinLabels"), false);

  h.click(".coins-label-text");
  h.click('[data-action="cancel-coin-label"]');
  assert.equal(h.ctx.$("coins-label-input"), null);
  assert.equal(h.ctx.loadCoinLabels()[UTXO], "Saved");
});

test("delegated label handler also stops propagation", () => {
  const h = harness();
  const button = h.find(".coins-label-placeholder");
  button.onclick = null;
  const ev = h.click(button);
  assert.equal(ev.stopped, true);
  assert.equal(h.document.activeElement, h.ctx.$("coins-label-input"));
  assert.equal(!!h.ctx.coinsState.expanded[UTXO], false);
});

test("Auto-Mix is first and default, and Single Mix remains selectable", () => {
  const auto = indexHtml.indexOf('id="btn-mix-auto"');
  const single = indexHtml.indexOf('id="btn-mix-single"');
  assert.ok(auto > 0 && single > auto);
  assert.match(indexHtml, /id="btn-mix-auto" class="mix-choice-card active" aria-pressed="true"/);
  assert.match(indexHtml, /id="btn-mix-single" class="mix-choice-card" aria-pressed="false"/);
  assert.match(appJs, /let mixChoice = "auto";/);

  const elements = new Map();
  function element(id) {
    if (!elements.has(id)) {
      const classes = new Set();
      elements.set(id, {
        id, value: "", attrs: {},
        classList: {
          add(c) { classes.add(c); }, remove(c) { classes.delete(c); },
          contains(c) { return classes.has(c); },
          toggle(c, on) { if (on) classes.add(c); else classes.delete(c); },
        },
        setAttribute(k, v) { this.attrs[k] = v; },
      });
    }
    return elements.get(id);
  }
  const noop = () => {};
  const ctx = vm.createContext({
    $: element,
    document: { querySelectorAll: () => [] },
    currentWalletView: "dashboard",
    mixChoice: "auto",
    lastRenderedMixChoice: null,
    mixPocketOverride: null,
    mixSweep: false,
    lastMixSnapshot: null,
    lastMixPreview: null,
    closeAllContextMenus: noop, closeDetailsDialog: noop, closeActionPanels: noop,
    hideRecoveryPhrase: noop, hideMakerPanel: noop, invalidateSendPreview: noop,
    setHeroActionHighlight: noop,
    refreshTumblerStatus: async () => {},
    refreshMixStatusOnOpen: async () => {},
    refreshOrderbookMinimum: async () => {},
    renderActivityPlaces: async () => {},
    paintHistory: noop,
    renderAutoMixRoot: noop,
    renderMixPanelRoot() { element("mix-panel-root").classList.remove("hidden"); },
  });
  for (const name of ["showWalletView", "renderMixTab", "openMixPanel"]) {
    vm.runInContext(extractFunction(name), ctx);
  }
  const handlers = appJs.slice(
    appJs.indexOf('$("btn-mix-single") &&'),
    appJs.indexOf('$("btn-top-settings") &&'),
  );
  vm.runInContext(handlers, ctx);

  element("view-mix").classList.add("hidden");
  ctx.showWalletView("mix");
  assert.equal(ctx.mixChoice, "auto");
  assert.equal(element("auto-mix-root").classList.contains("hidden"), false);

  element("btn-mix-single").onclick();
  assert.equal(ctx.mixChoice, "single");
  assert.equal(element("mix-panel-root").classList.contains("hidden"), false);
  assert.equal(element("auto-mix-root").classList.contains("hidden"), true);
  assert.equal(element("btn-mix-single").attrs["aria-pressed"], "true");

  element("btn-mix-auto").onclick();
  assert.equal(ctx.mixChoice, "auto");

  ctx.openMixPanel(2);
  assert.equal(ctx.mixChoice, "single");
  assert.equal(ctx.mixPocketOverride, 2);

  ctx.showWalletView("dashboard");
  ctx.showWalletView("mix");
  assert.equal(ctx.mixChoice, "auto");

  ctx.openMixPanel();
  assert.equal(ctx.mixChoice, "auto");
});

test("Auto-Mix explains the beginner recommendation", () => {
  for (const mode of ["easy", "expert"]) {
    const html = TumblerView.renderAutoMix({ mode }).html;
    assert.match(html, /Auto-Mix is the recommended hands-free choice for most beginners/);
    assert.match(html, /Single Mix<\/strong> when you want a quick one-round mix/);
  }
});

test("Recent Activity and History show dates and retain block fallback", () => {
  const now = new Date(2026, 11, 26, 15, 0).getTime();
  const dated = {
    txid: "a".repeat(64), direction: "receive", amount_sats: 1000,
    confirmed: true, height: 200, confirmations: 2,
    timestamp: Math.floor(new Date(2026, 11, 26, 14, 30).getTime() / 1000),
  };
  const undated = {
    txid: "b".repeat(64), direction: "receive", amount_sats: 2000,
    confirmed: true, height: 100, confirmations: 102,
  };
  const dashboard = DashboardView.renderActivityList({ items: [dated, undated] }, { now }).html;
  const history = HistoryView.renderHistory({ items: [dated, undated], now }).html;
  for (const html of [dashboard, history]) {
    assert.match(html, /Today · 14:30/);
    assert.match(html, /Block 100/);
  }
});

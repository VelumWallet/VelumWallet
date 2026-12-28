import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { test } from "node:test";
import vm from "node:vm";

// Maker & Fidelity Bonds is an Expert-only sidebar tab (27 Dec 2026):
// hidden in Easy Mode, visible in Expert Mode, and leaving Expert Mode while
// on it returns to Wallet Overview so nobody is stranded on a hidden tab.

const uiDir = join(dirname(fileURLToPath(import.meta.url)), "..");
const require = createRequire(import.meta.url);
const CoinsView = require(join(uiDir, "coins-view.js"));
const appJs = readFileSync(join(uiDir, "app.js"), "utf8");
const indexHtml = readFileSync(join(uiDir, "index.html"), "utf8");
const stylesCss = readFileSync(join(uiDir, "styles.css"), "utf8");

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

function makerNavTag() {
  const m = /<button[^>]*data-nav="maker"[^>]*>/.exec(indexHtml);
  assert.ok(m, "maker nav button missing");
  return m[0];
}

test("maker nav tab carries expert-only and Easy Mode hides expert-only elements", () => {
  assert.match(makerNavTag(), /class="nav-item expert-only"/);
  assert.match(stylesCss, /body\.mode-easy \.expert-only\s*\{\s*display:\s*none\s*!important;\s*\}/);
  // Other sidebar tabs stay available in Easy Mode.
  for (const nav of ["dashboard", "mix", "mixdepths", "orderbook", "history", "settings"]) {
    const tag = new RegExp('<button[^>]*data-nav="' + nav + '"[^>]*>').exec(indexHtml);
    assert.ok(tag, nav + " nav missing");
    assert.doesNotMatch(tag[0], /expert-only/, nav + " should stay visible in Easy Mode");
  }
});

test("maker nav tab is visible in Expert Mode (expert-only is only hidden by mode-easy)", () => {
  const rules = stylesCss.match(/[^{}]*\.expert-only[^{}]*\{[^}]*display:\s*none[^}]*\}/g) || [];
  assert.ok(rules.length >= 1);
  for (const rule of rules) {
    assert.match(rule, /mode-easy/, "expert-only hidden outside Easy Mode: " + rule.trim());
  }
  assert.match(indexHtml, /id="view-maker"/);
  assert.match(indexHtml, /id="maker-tab-root"/);
});

function harness(initialMode) {
  const elements = new Map();
  function element(id) {
    if (!elements.has(id)) {
      const classes = new Set(id.startsWith("view-") && id !== "view-dashboard" ? ["hidden"] : []);
      elements.set(id, {
        id, textContent: "", attrs: {},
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
  const navs = ["dashboard", "mix", "mixdepths", "orderbook", "maker", "history", "settings"].map((n) => ({
    nav: n, classes: new Set(), attrs: {},
    getAttribute(k) { return k === "data-nav" ? n : this.attrs[k]; },
    setAttribute(k, v) { this.attrs[k] = v; },
    classList: null,
  }));
  for (const b of navs) {
    b.classList = {
      toggle(c, on) { if (on) b.classes.add(c); else b.classes.delete(c); },
      contains(c) { return b.classes.has(c); },
    };
  }
  let mode = initialMode;
  const modeButtons = ["easy", "expert"].map((m) => ({
    onclick: null,
    getAttribute: (k) => (k === "data-mode-choice" ? m : null),
  }));
  const noop = () => {};
  const ctx = vm.createContext({
    $: element,
    document: {
      querySelectorAll(sel) {
        if (sel === ".nav-item[data-nav]") return navs;
        if (sel === "[data-mode-choice]") return modeButtons;
        return [];
      },
    },
    window: { get UiPrefs() { return ctx.UiPrefs; } }, UiPrefs: { setMode(m) { mode = m; }, getMode() { return mode; } },
    currentMode: () => mode,
    currentWalletView: "dashboard",
    mixChoice: "auto",
    expertPrivacyAcked: false,
    cancelCoinsSendCheck: noop,
    lastCoinsView: null, lastActivityView: null, lastBalanceView: null,
    closeAllContextMenus: noop, closeDetailsDialog: noop, closeActionPanels: noop,
    hideRecoveryPhrase: noop, applyUiPrefs: noop, paintHistory: noop,
    renderActivityPlaces: async () => {}, renderBalance: noop, updatePrivacyStatusLine: noop,
    refreshOrderbook: async () => {}, refreshCoins: async () => {}, renderMixTab: noop,
    openSendPanel: noop, renderMakerTab: noop, refreshMakerTab: async () => {},
    refreshTumblerStatus: async () => {}, refreshMixStatusOnOpen: async () => {},
    refreshOrderbookMinimum: async () => {}, syncPrefsControls: noop,
    paintSettingsPrefsExtras: noop, paintRescanBirthday: noop, refreshBackendBanner: async () => {},
    renderActivityPlacesSafe: noop,
  });
  vm.runInContext(extractFunction("showWalletView"), ctx);
  const start = appJs.indexOf('document.querySelectorAll("[data-mode-choice]").forEach((btn) => {\n    btn.onclick');
  assert.ok(start >= 0, "mode choice handler not found");
  const end = appJs.indexOf("\n  });\n", start);
  vm.runInContext(appJs.slice(start, end + "\n  });".length), ctx);
  const visible = () => ["dashboard", "mix", "mixdepths", "orderbook", "maker", "history", "settings"]
    .filter((v) => !element("view-" + v).classList.contains("hidden"));
  return {
    ctx, element, visible,
    setMode(m) { modeButtons.find((b) => b.getAttribute("data-mode-choice") === m).onclick(); },
    activeNav: () => navs.filter((b) => b.classes.has("active")).map((b) => b.nav),
  };
}

test("Expert Mode can open the Maker tab", () => {
  const h = harness("expert");
  h.ctx.showWalletView("maker");
  assert.deepEqual(h.visible(), ["maker"]);
  assert.equal(h.ctx.currentWalletView, "maker");
  assert.deepEqual(h.activeNav(), ["maker"]);
});

test("Easy Mode gates navigation to the Maker tab and lands on Wallet Overview", () => {
  const h = harness("easy");
  h.ctx.showWalletView("maker");
  assert.deepEqual(h.visible(), ["dashboard"]);
  assert.equal(h.ctx.currentWalletView, "dashboard");
  assert.deepEqual(h.activeNav(), ["dashboard"]);
  // Other views are unaffected in Easy Mode.
  h.ctx.showWalletView("orderbook");
  assert.deepEqual(h.visible(), ["orderbook"]);
});

test("switching Expert -> Easy while on the Maker tab redirects to Wallet Overview", () => {
  const h = harness("expert");
  h.ctx.showWalletView("maker");
  assert.deepEqual(h.visible(), ["maker"]);
  h.setMode("easy");
  assert.deepEqual(h.visible(), ["dashboard"]);
  assert.equal(h.ctx.currentWalletView, "dashboard");
  assert.deepEqual(h.activeNav(), ["dashboard"]);
  // Back in Expert Mode the Maker tab opens again.
  h.setMode("expert");
  h.ctx.showWalletView("maker");
  assert.deepEqual(h.visible(), ["maker"]);
});

test("switching Expert -> Easy on another tab keeps that tab", () => {
  const h = harness("expert");
  h.ctx.showWalletView("history");
  h.setMode("easy");
  assert.deepEqual(h.visible(), ["history"]);
});

test("bond coin Maker shortcut is offered only in Expert Mode", () => {
  const view = {
    synced: true,
    mixdepths: [{
      mixdepth: 0,
      coins: [{
        utxo: "b".repeat(64) + ":0", txid: "b".repeat(64), vout: 0, value_sats: 50000,
        confirmations: 6, address: "tb1qexample", is_fidelity_bond: true, bond_expired: false,
        frozen: false, mixdepth: 0,
      }],
    }],
  };
  const expert = CoinsView.renderCoinsTab(view, { mode: "expert" });
  const easy = CoinsView.renderCoinsTab(view, { mode: "easy" });
  const expertHtml = typeof expert === "string" ? expert : expert.html;
  const easyHtml = typeof easy === "string" ? easy : easy.html;
  assert.match(expertHtml, /data-action="open-maker-tab"/);
  assert.doesNotMatch(easyHtml, /data-action="open-maker-tab"/);
});


/**
 * Coins tab interaction regressions: real app.js, real renderers, and a
 * bubbling DOM. No network or wallet backend is used.
 */
import vm from "node:vm";
import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

const ui = new URL("../", import.meta.url);
const read = (f) => readFileSync(new URL(f, ui), "utf8");
const indexHtml = read("index.html");
const sources = Object.fromEntries([
  "form-helpers.js", "brand-art.js", "ui-prefs.js", "setup-view.js", "qrcode.js",
  "privacy-progress.js", "coins-view.js", "dashboard-view.js", "orderbook-view.js",
  "tumbler-view.js", "context-menu.js", "history-view.js", "maker-view.js", "app.js",
].map((f) => [f, read(f)]));

const U = (n) => String(n).repeat(64) + ":0";
const decode = (s) => String(s).replace(/&quot;/g, '"').replace(/&#39;/g, "'")
  .replace(/&lt;/g, "<").replace(/&gt;/g, ">").replace(/&amp;/g, "&");

function fixture() {
  const coin = (n, extra = {}) => ({
    utxo: U(n), value_sats: 200000 + n * 1000,
    address: "tb1qexampleaddress000000000000000000000" + n,
    chain: "receive", confirmations: 6, frozen: false, ...extra,
  });
  return {
    synced: true,
    mixdepths: [
      { mixdepth: 0, coins: [coin(1), coin(2), coin(3, { chain: "change" }), coin(4, { confirmations: 0 })] },
      { mixdepth: 1, coins: [coin(5), coin(6, { frozen: true }), coin(7, { is_fidelity_bond: true })] },
      { mixdepth: 2, coins: [] }, { mixdepth: 3, coins: [] }, { mixdepth: 4, coins: [] },
    ],
  };
}

function matchCompound(el, s) {
  if (!el || !el.attrs) return false;
  let rest = s;
  const tag = /^[a-zA-Z][\w-]*/.exec(rest);
  if (tag) {
    if (el.tagName.toLowerCase() !== tag[0].toLowerCase()) return false;
    rest = rest.slice(tag[0].length);
  }
  while (rest) {
    let m;
    if ((m = /^#([\w-]+)/.exec(rest))) {
      if (el.id !== m[1]) return false;
    } else if ((m = /^\.([\w-]+)/.exec(rest))) {
      if (!el.classList.contains(m[1])) return false;
    } else if ((m = /^\[([\w-]+)(?:([*^$]?=)(?:"([^"]*)"|'([^']*)'|([^\]]*)))?\]/.exec(rest))) {
      const v = el.getAttribute(m[1]);
      if (v == null) return false;
      const want = m[3] ?? m[4] ?? m[5];
      if (m[2] === "=" && v !== want) return false;
      if (m[2] === "*=" && !v.includes(want)) return false;
      if (m[2] === "^=" && !v.startsWith(want)) return false;
      if (m[2] === "$=" && !v.endsWith(want)) return false;
    } else if ((m = /^:checked/.exec(rest))) {
      if (!el.checked) return false;
    } else if ((m = /^:disabled/.exec(rest))) {
      if (!el.disabled) return false;
    } else if ((m = /^:not\(([^)]*)\)/.exec(rest))) {
      if (matches(el, m[1])) return false;
    } else if ((m = /^:empty/.exec(rest))) {
      if (el.children.length || el._text) return false;
    } else {
      return false;
    }
    rest = rest.slice(m[0].length);
  }
  return true;
}

function matches(el, selector) {
  return String(selector).split(",").some((part) => {
    const tokens = part.trim().replace(/\s*>\s*/g, " > ").split(/\s+/).filter(Boolean);
    if (!tokens.length || !matchCompound(el, tokens[tokens.length - 1])) return false;
    let node = el;
    for (let i = tokens.length - 2; i >= 0; i--) {
      if (tokens[i] === ">") {
        i--;
        node = node.parentNode;
        if (!node || !matchCompound(node, tokens[i])) return false;
      } else {
        let p = node.parentNode;
        while (p && !matchCompound(p, tokens[i])) p = p.parentNode;
        if (!p) return false;
        node = p;
      }
    }
    return true;
  });
}

async function harness(t, mode = "easy") {
  const state = {
    view: fixture(), calls: [], copied: [], labels: {}, handlers: {}, scrolled: [], errors: [],
  };
  const docListeners = {};
  let document;

  class El {
    constructor(tag = "div", attrs = {}) {
      this.tagName = tag.toUpperCase();
      this.attrs = { ...attrs };
      this.children = [];
      this.parentNode = null;
      this.listeners = {};
      this.dataset = {};
      this.style = {};
      this._text = "";
      this._html = "";
      this._value = attrs.value ?? "";
      this.checked = "checked" in attrs;
      this.hidden = "hidden" in attrs;
      this.selectionStart = 0;
      this.selectionEnd = 0;
      const el = this;
      this.classList = {
        contains: (c) => el.className.split(/\s+/).includes(c),
        add: (...cs) => { for (const c of cs) if (!el.classList.contains(c)) el.className = (el.className + " " + c).trim(); },
        remove: (...cs) => { el.className = el.className.split(/\s+/).filter((c) => c && !cs.includes(c)).join(" "); },
        toggle: (c, force) => {
          const on = force === undefined ? !el.classList.contains(c) : !!force;
          if (on) el.classList.add(c); else el.classList.remove(c);
          return on;
        },
      };
    }
    get id() { return this.attrs.id || ""; }
    set id(v) { this.attrs.id = String(v); }
    get className() { return this.attrs.class || ""; }
    set className(v) { this.attrs.class = String(v); }
    get type() { return this.attrs.type || ""; }
    set type(v) { this.attrs.type = String(v); }
    get disabled() { return "disabled" in this.attrs; }
    set disabled(v) { if (v) this.attrs.disabled = ""; else delete this.attrs.disabled; }
    get value() {
      if (this.tagName === "SELECT" && !this._selectSet) {
        const opts = this.querySelectorAll("option");
        const o = opts.find((x) => "selected" in x.attrs) || opts[0];
        return o ? o.value : "";
      }
      return this._value;
    }
    set value(v) { this._value = String(v); this._selectSet = true; }
    get parentElement() { return this.parentNode; }
    get firstChild() { return this.children[0] || null; }
    get attributes() { return Object.entries(this.attrs).map(([name, value]) => ({ name, value })); }
    get ownerDocument() { return document; }
    get isConnected() { for (let n = this; n; n = n.parentNode) if (n === document.documentElement) return true; return false; }
    getAttribute(k) { return Object.prototype.hasOwnProperty.call(this.attrs, k) ? String(this.attrs[k]) : null; }
    setAttribute(k, v) { this.attrs[k] = String(v); }
    removeAttribute(k) { delete this.attrs[k]; }
    hasAttribute(k) { return Object.prototype.hasOwnProperty.call(this.attrs, k); }
    toggleAttribute(k, force) {
      const on = force === undefined ? !this.hasAttribute(k) : !!force;
      if (on) this.setAttribute(k, ""); else this.removeAttribute(k);
      return on;
    }
    get textContent() { return this._text + this.children.map((c) => c.textContent).join(""); }
    set textContent(v) {
      this.children.forEach((c) => { c.parentNode = null; });
      this.children = [];
      this._text = String(v ?? "");
      this._html = this._text;
    }
    get innerHTML() { return this._html; }
    set innerHTML(v) {
      this.children.forEach((c) => { c.parentNode = null; });
      this.children = [];
      this._text = "";
      this._html = String(v ?? "");
      parse(this, this._html);
    }
    appendChild(c) {
      if (c.parentNode) c.parentNode.removeChild(c);
      c.parentNode = this;
      this.children.push(c);
      return c;
    }
    append(...cs) { cs.forEach((c) => this.appendChild(c)); }
    insertBefore(c, ref) {
      if (!ref) return this.appendChild(c);
      if (c.parentNode) c.parentNode.removeChild(c);
      c.parentNode = this;
      this.children.splice(this.children.indexOf(ref), 0, c);
      return c;
    }
    removeChild(c) {
      this.children = this.children.filter((x) => x !== c);
      c.parentNode = null;
      return c;
    }
    remove() { if (this.parentNode) this.parentNode.removeChild(this); }
    contains(c) { for (let n = c; n; n = n.parentNode) if (n === this) return true; return false; }
    descendants() { return this.children.flatMap((c) => [c, ...c.descendants()]); }
    querySelectorAll(s) { return this.descendants().filter((c) => matches(c, s)); }
    querySelector(s) { return this.descendants().find((c) => matches(c, s)) || null; }
    closest(s) { for (let n = this; n; n = n.parentNode) if (matches(n, s)) return n; return null; }
    matches(s) { return matches(this, s); }
    addEventListener(type, fn) { (this.listeners[type] ||= []).push(fn); }
    removeEventListener(type, fn) { this.listeners[type] = (this.listeners[type] || []).filter((f) => f !== fn); }
    focus() { document.activeElement = this; }
    blur() { if (document.activeElement === this) document.activeElement = null; }
    select() {}
    setSelectionRange(a, b) { this.selectionStart = a; this.selectionEnd = b; }
    scrollIntoView() { state.scrolled.push(this.id || this.className); }
    getBoundingClientRect() { return { top: 0, left: 0, right: 0, bottom: 0, width: 0, height: 0 }; }
    click() { return dispatch(this, "click"); }
  }

  function parse(root, html) {
    const stack = [root];
    const clean = html.replace(/<!--[\s\S]*?-->/g, "").replace(/<script\b[^>]*>[\s\S]*?<\/script>/gi, "");
    for (const m of clean.matchAll(/<\/?([a-zA-Z][\w-]*)((?:[^>"']|"[^"]*"|'[^']*')*)>|([^<]+)/g)) {
      if (m[3] != null) {
        const text = decode(m[3]);
        if (text.trim()) stack[stack.length - 1]._text += text;
        continue;
      }
      const tag = m[1].toLowerCase();
      if (m[0].startsWith("</")) {
        for (let i = stack.length - 1; i > 0; i--) {
          if (stack[i].tagName.toLowerCase() === tag) { stack.length = i; break; }
        }
        continue;
      }
      const attrs = {};
      for (const a of m[2].matchAll(/([^\s=\/]+)(?:\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s>]+)))?/g)) {
        attrs[a[1]] = decode(a[2] ?? a[3] ?? a[4] ?? "");
      }
      const el = new El(tag, attrs);
      stack[stack.length - 1].appendChild(el);
      if (!["input", "br", "img", "hr", "meta", "link", "source", "wbr"].includes(tag) && !m[0].endsWith("/>")) {
        stack.push(el);
      }
    }
  }

  const promises = [];
  function dispatch(target, type, extra = {}) {
    if (type === "click" && target.disabled) return null;
    if (type === "click" && target.tagName === "INPUT" && target.type === "checkbox") {
      target.checked = !target.checked;
    }
    const ev = Object.assign({
      type, target, stopped: false, defaultPrevented: false, clientX: 0, clientY: 0,
      stopPropagation() { this.stopped = true; },
      stopImmediatePropagation() { this.stopped = true; },
      preventDefault() { this.defaultPrevented = true; },
    }, extra);
    const track = (r) => { if (r && typeof r.then === "function") promises.push(r); };
    for (let n = target; n && !ev.stopped; n = n.parentNode) {
      if (typeof n["on" + type] === "function") track(n["on" + type].call(n, ev));
      for (const fn of [...(n.listeners[type] || [])]) {
        track(fn.call(n, ev));
        if (ev.stopped) break;
      }
    }
    if (!ev.stopped) for (const fn of docListeners[type] || []) track(fn.call(document, ev));
    if (type === "click" && target.tagName === "INPUT" && target.type === "checkbox") {
      dispatch(target, "change");
    }
    return ev;
  }

  const documentElement = new El("html");
  const body = new El("body", { class: "unlocked" });
  documentElement.appendChild(body);
  parse(body, indexHtml.slice(indexHtml.indexOf("<body"), indexHtml.lastIndexOf("</body>")));
  document = {
    documentElement, body, activeElement: null, hidden: false,
    getElementById: (id) => documentElement.descendants().find((e) => e.id === id) || null,
    querySelectorAll: (s) => documentElement.querySelectorAll(s),
    querySelector: (s) => documentElement.querySelector(s),
    createElement: (tag) => new El(tag),
    createTextNode: (text) => { const e = new El("#text"); e.textContent = text; return e; },
    addEventListener: (type, fn) => { (docListeners[type] ||= []).push(fn); },
    removeEventListener: (type, fn) => { docListeners[type] = (docListeners[type] || []).filter((f) => f !== fn); },
    contains: (e) => documentElement.contains(e),
  };
  document.defaultView = null;

  const allCoins = () => state.view.mixdepths.flatMap((g) => g.coins.map((c) => ({ c, md: g.mixdepth })));
  async function invoke(cmd, args = {}) {
    state.calls.push({ cmd, args: JSON.parse(JSON.stringify(args ?? {})) });
    if (state.handlers[cmd]) return state.handlers[cmd](args);
    if (cmd === "list_coins_by_mixdepth") return structuredClone(state.view);
    if (cmd === "get_coin_labels" || cmd === "import_coin_labels") return { ...state.labels };
    if (cmd === "set_coin_label") {
      if (args.label) state.labels[args.utxo] = args.label; else delete state.labels[args.utxo];
      return { ...state.labels };
    }
    if (cmd === "freeze_coin" || cmd === "unfreeze_coin") {
      const f = allCoins().find((x) => x.c.utxo === args.utxo);
      f.c.frozen = cmd === "freeze_coin";
      return f.c.frozen ? "Frozen." : "Unfrozen.";
    }
    if (cmd === "check_spend") {
      const sel = allCoins().filter((x) => args.utxoIds.includes(x.c.utxo));
      const mds = [...new Set(sel.map((x) => x.md))];
      return {
        allowed: mds.length === 1 && !sel.some((x) => x.c.frozen),
        mixdepth: mds.length === 1 ? mds[0] : null,
        total_sats: sel.reduce((sum, x) => sum + x.c.value_sats, 0),
        blocks: [],
        warnings: sel.some((x) => x.c.confirmations === 0)
          ? [{ code: "unconfirmed_coin", severity: "warning", message: "Warning: some selected coins are unconfirmed." }]
          : [],
      };
    }
    if (cmd === "hygiene_report") {
      return { synced: true, blocks: [], warnings: [{ code: "address_reuse", message: "Review this address." }] };
    }
    if (cmd === "session_status") return { unlocked: false, wallets: [] };
    return null;
  }

  const storage = new Map();
  if (mode === "expert") storage.set("privacyWallet.uiMode", "expert");
  const localStorage = {
    getItem: (k) => storage.has(k) ? storage.get(k) : null,
    setItem: (k, v) => storage.set(k, String(v)),
    removeItem: (k) => storage.delete(k),
  };
  const timers = new Set();
  const window = {
    document, localStorage, __TAURI__: { core: { invoke } },
    addEventListener() {}, removeEventListener() {},
    matchMedia: () => ({ matches: false, addEventListener() {}, removeEventListener() {} }),
    setTimeout: (fn, ms) => {
      const id = setTimeout(() => { timers.delete(id); fn(); }, ms);
      id.unref?.();
      timers.add(id);
      return id;
    },
    clearTimeout: (id) => { clearTimeout(id); timers.delete(id); },
    setInterval: () => 0, clearInterval() {},
    alert: (m) => state.errors.push(String(m)),
    confirm: () => true,
    innerWidth: 1280, innerHeight: 900,
    scrollTo() {},
  };
  window.window = window;
  document.defaultView = window;
  const ctx = vm.createContext(Object.assign(window, {
    console, structuredClone,
    navigator: { clipboard: { writeText: async (v) => { state.copied.push(v); } } },
  }));
  for (const [f, src] of Object.entries(sources)) {
    vm.runInContext(f === "app.js" ? src.replace(/\nboot\(\);\s*$/, "\n") : src, ctx, { filename: f });
  }
  const run = (code) => vm.runInContext(code, ctx);
  const flush = async () => {
    for (let i = 0; i < 4; i++) await new Promise((r) => setImmediate(r));
    while (promises.length) await Promise.all(promises.splice(0));
  };
  t.after(() => { for (const id of timers) clearTimeout(id); });

  run("bindCoinsToolbar(); attachAllContextMenus(); bindPrefsControls();");
  run("servicesReady = true; walletUnlockedUi = true;");
  ctx.__view = structuredClone(state.view);
  run('currentWalletView = "mixdepths"; lastCoinsView = __view;');
  for (const v of ["dashboard", "mix", "mixdepths", "orderbook", "maker", "history", "settings"]) {
    document.getElementById("view-" + v)?.classList.toggle("hidden", v !== "mixdepths");
  }
  run("paintCoinsList(lastCoinsView)");

  const $ = (id) => document.getElementById(id);
  const row = (n) => document.querySelectorAll("#coins-list .coins-row-wrap").find((r) => r.getAttribute("data-utxo") === U(n));
  const h = {
    ctx, run, state, document, $, row, flush, dispatch,
    async click(target) {
      const el = typeof target === "string" ? document.querySelector(target) : target;
      assert.ok(el, "missing element: " + target);
      dispatch(el, "click");
      await flush();
    },
    async select(...ns) {
      for (const n of ns) {
        const cb = row(n).querySelector(".coin-check");
        if (!cb.checked) await h.click(cb);
      }
    },
    forceSelect(...ns) {
      for (const cb of document.querySelectorAll(".coin-check")) {
        cb.checked = ns.some((n) => cb.getAttribute("data-utxo") === U(n));
      }
      run("paintCombineBar()");
    },
    async coins() {
      run('showWalletView("mixdepths")');
      await flush();
    },
    view: () => run("currentWalletView"),
    calls: (cmd) => state.calls.filter((c) => c.cmd === cmd),
    sendIds: () => Array.from(run("sendFormValues().utxo_ids")),
  };
  return h;
}

function assertSentTo(h, md, ns) {
  assert.equal(h.view(), "dashboard");
  assert.equal(h.$("view-dashboard").classList.contains("hidden"), false);
  assert.equal(h.$("view-mixdepths").classList.contains("hidden"), true);
  assert.equal(h.$("send-panel-root").classList.contains("hidden"), false);
  assert.equal(h.$("send-mixdepth").value, String(md));
  assert.deepEqual(h.sendIds(), ns.map(U));
  assert.equal(h.run("sendFormValues().mixdepth"), md);
  assert.match(h.$("send-source-chip").textContent, new RegExp((md === 0 ? "Pocket 0|Mixdepth 0" : "(Pocket|Mixdepth) " + md)));
  assert.equal(h.calls("start_send").length, 0, "opening Send must not broadcast");
}

for (const mode of ["easy", "expert"]) {
  test(mode + ": Send selected opens Send for a Pocket 0 coin", async (t) => {
    const h = await harness(t, mode);
    // A previous Send form on another pocket must not override Pocket 0.
    h.run('showWalletView("dashboard"); openSendPanel(); $("send-mixdepth").value = "1";');
    await h.coins();
    await h.select(1);
    assert.equal(h.$("btn-send-selected").disabled, false);
    await h.click("#btn-send-selected");
    assertSentTo(h, 0, [1]);
    assert.deepEqual(h.calls("check_spend").at(-1).args, { utxoIds: [U(1)] });
    assert.match(h.$("send-panel-root").textContent, /Other coins in this pocket are not used/);
  });

  test(mode + ": Send selected carries multiple coins from the same pocket", async (t) => {
    const h = await harness(t, mode);
    await h.select(1, 2);
    await h.click("#btn-send-selected");
    assert.equal(h.view(), "dashboard");
    assert.equal(h.$("send-mixdepth").value, "0");
    assert.deepEqual(h.sendIds().sort(), [U(1), U(2)].sort());
  });

  test(mode + ": Send selected opens the correct nonzero pocket", async (t) => {
    const h = await harness(t, mode);
    await h.select(5);
    await h.click("#btn-send-selected");
    assertSentTo(h, 1, [5]);
  });
}

test("Easy mode blocks cross-pocket and mixed-privacy selections visibly", async (t) => {
  const h = await harness(t, "easy");
  await h.select(1);
  await h.click(h.row(5).querySelector(".coin-check"));
  assert.equal(h.row(5).querySelector(".coin-check").checked, false);
  assert.match(h.$("spend-check-result").textContent, /Blocked in Easy mode/);

  for (const combo of [[1, 5], [1, 3]]) {
    h.state.scrolled.length = 0;
    h.forceSelect(...combo);
    // Even a programmatic activation must enforce the privacy guard.
    await h.$("btn-send-selected").onclick();
    assert.equal(h.view(), "mixdepths");
    assert.match(h.$("spend-check-result").textContent, /Blocked in Easy mode/);
    assert.ok(h.state.scrolled.includes("spend-check-result"));
  }
});

test("Easy mode blocks unconfirmed coins and partial reuse reported as warnings", async (t) => {
  const h = await harness(t, "easy");
  await h.select(4);
  await h.click("#btn-send-selected");
  assert.equal(h.view(), "mixdepths");
  assert.match(h.$("spend-check-result").textContent, /Blocked \(Easy mode\)/);

  await h.click("#btn-clear-selection-bar");
  h.state.handlers.check_spend = () => ({
    allowed: true, mixdepth: 0, total_sats: 201000, blocks: [],
    warnings: [{ code: "address_reuse", message: "Warning: this address holds several coins." }],
  });
  await h.select(1);
  await h.click("#btn-send-selected");
  assert.equal(h.view(), "mixdepths");
  assert.match(h.$("spend-check-result").textContent, /Blocked \(Easy mode\)/);
});

for (const mode of ["easy", "expert"]) {
  test(mode + ": frozen coins and backend failures never open Send", async (t) => {
    const h = await harness(t, mode);
    await h.select(6);
    await h.click("#btn-send-selected");
    assert.equal(h.view(), "mixdepths");
    assert.match(h.$("spend-check-result").textContent, /Frozen coins cannot be spent/);

    await h.click("#btn-clear-selection-bar");
    await h.select(1);
    h.state.handlers.check_spend = () => ({
      allowed: false, mixdepth: 0, total_sats: 201000,
      blocks: [{ code: "invalid_selection", message: "Blocked by backend." }], warnings: [],
    });
    await h.click("#btn-send-selected");
    assert.equal(h.view(), "mixdepths");
    assert.match(h.$("spend-check-result").textContent, /Blocked by backend/);

    h.state.handlers.check_spend = () => { throw new Error("Check unavailable"); };
    await h.click("#btn-send-selected");
    assert.equal(h.view(), "mixdepths");
    assert.match(h.$("spend-check-result").textContent, /Check unavailable/);

    h.state.handlers.check_spend = () => null;
    await h.click("#btn-send-selected");
    assert.equal(h.view(), "mixdepths");
    assert.match(h.$("spend-check-result").textContent, /did not return a privacy check/);
  });
}

test("Expert warnings require acknowledgement before continuing to Send", async (t) => {
  const h = await harness(t, "expert");
  await h.select(1, 3);
  await h.click("#btn-send-selected");
  assert.equal(h.view(), "mixdepths");
  assert.ok(h.$("expert-privacy-gate"));
  assert.ok(h.state.scrolled.includes("spend-check-result"));
  assert.equal(h.$("btn-coins-continue-send").disabled, true);
  await h.$("btn-coins-continue-send").onclick();
  assert.equal(h.view(), "mixdepths");

  await h.click("#expert-privacy-ack");
  assert.equal(h.$("btn-coins-continue-send").disabled, false);
  await h.click("#btn-coins-continue-send");
  assert.equal(h.view(), "dashboard");
  assert.equal(h.$("send-mixdepth").value, "0");
  assert.deepEqual(h.sendIds().sort(), [U(1), U(3)].sort());
});

test("Expert mode still blocks spending across different pockets", async (t) => {
  const h = await harness(t, "expert");
  await h.select(1, 5);
  await h.click("#btn-send-selected");
  assert.equal(h.view(), "mixdepths");
  assert.match(h.$("spend-check-result").textContent, /different pockets/);
});

test("changing or clearing the selection cancels a pending Send check", async (t) => {
  for (const action of ["clear", "change", "leave", "lock"]) {
    const h = await harness(t);
    await h.select(1);
    let release;
    h.state.handlers.check_spend = () => new Promise((r) => { release = r; });
    h.$("btn-send-selected").click();
    await new Promise((r) => setImmediate(r));
    if (action === "clear") h.$("btn-clear-selection-bar").click();
    if (action === "change") h.row(2).querySelector(".coin-check").click();
    if (action === "leave") h.run('showWalletView("settings")');
    if (action === "lock") h.run("resetWalletUiState()");
    release({ allowed: true, mixdepth: 0, total_sats: 201000, blocks: [], warnings: [] });
    await h.flush();
    assert.notEqual(h.view(), "dashboard", action);
    assert.equal(h.$("send-panel-root").classList.contains("hidden"), true, action);
  }
});

test("a new Coins selection replaces an earlier row-specific Send choice", async (t) => {
  const h = await harness(t);
  await h.click(h.row(5).querySelector(".btn-send-one"));
  assertSentTo(h, 1, [5]);
  await h.coins();
  await h.click(h.row(5).querySelector(".coin-check"));
  await h.select(1);
  assert.deepEqual(h.sendIds(), [U(1)]);
  await h.click("#btn-send-selected");
  assertSentTo(h, 0, [1]);
});

for (const mode of ["easy", "expert"]) {
  test(mode + ": details arrow opens and closes coin details before and after locking", async (t) => {
    const h = await harness(t, mode);
    for (let cycle = 0; cycle < 2; cycle++) {
      const arrow = h.row(1).querySelector(".coins-chevron-btn");
      assert.equal(arrow.getAttribute("aria-label"), "Show coin details");
      await h.click(arrow);
      assert.ok(h.row(1).querySelector(".coins-drawer"));
      assert.equal(h.row(1).querySelector(".coins-chevron-btn").getAttribute("aria-expanded"), "true");
      assert.equal(h.document.activeElement, h.row(1).querySelector(".coins-chevron-btn"));
      await h.click(h.row(1).querySelector(".coins-chevron-btn"));
      assert.equal(h.row(1).querySelector(".coins-drawer"), null);
      await h.click(h.row(1).querySelector(".coins-amount-cell"));
      assert.ok(h.row(1).querySelector(".coins-drawer"));

      h.run("resetWalletUiState()");
      h.ctx.__view = structuredClone(h.state.view);
      await h.coins();
      h.run("lastCoinsView = __view; paintCoinsList(lastCoinsView)");
      assert.equal(h.document.querySelectorAll(".coins-drawer").length, 0);
    }
  });

  test(mode + ": every row Send, Mix, freeze, and unfreeze action works", async (t) => {
    const h = await harness(t, mode);
    await h.click(h.row(5).querySelector(".btn-send-one"));
    assertSentTo(h, 1, [5]);
    await h.coins();

    await h.click(h.row(1).querySelector(".btn-mix-pocket"));
    assert.equal(h.view(), "mix");
    assert.equal(h.run("mixChoice"), "single");
    assert.equal(h.run("mixPocketOverride"), 0);
    assert.equal(h.$("mix-mixdepth").value, "0");
    await h.coins();

    await h.click(h.row(1).querySelector('[data-action="freeze-coin"]'));
    assert.equal(h.state.view.mixdepths[0].coins[0].frozen, true);
    await h.click(h.row(1).querySelector('[data-action="unfreeze-coin"]'));
    assert.equal(h.state.view.mixdepths[0].coins[0].frozen, false);

    await h.click(h.row(6).querySelector(".btn-unfreeze"));
    assert.equal(h.state.view.mixdepths[1].coins[1].frozen, false);

    // Expanded details expose the secondary Send and Mix actions.
    await h.click(h.row(1).querySelector(".coins-chevron-btn"));
    await h.click(h.row(1).querySelector(".coins-drawer .btn-send-one"));
    assertSentTo(h, 0, [1]);
    await h.coins();
    await h.click(h.row(5).querySelector(".coins-chevron-btn"));
    await h.click(h.row(5).querySelector(".coins-drawer .btn-mix-pocket"));
    assert.equal(h.view(), "mix");
    assert.equal(h.$("mix-mixdepth").value, "1");
    await h.coins();

    const waiting = h.row(4).querySelector(".coins-actions-cell button");
    assert.equal(waiting.disabled, true);
    assert.match(waiting.getAttribute("title"), /confirmation/);
    assert.equal(h.row(7).querySelector(".coin-check").disabled, true);
    if (mode === "expert") {
      await h.click(h.row(7).querySelector('[data-action="open-maker-tab"]'));
      assert.equal(h.view(), "maker");
    } else {
      assert.equal(h.row(7).querySelector('[data-action="open-maker-tab"]'), null);
    }
  });
}

test("labels can be added, saved, cancelled, and edited with the keyboard", async (t) => {
  const h = await harness(t);
  await h.click(h.row(1).querySelector('[data-action="edit-coin-label"]'));
  h.$("coins-label-input").value = "Savings";
  await h.click(h.row(1).querySelector('[data-action="save-coin-label"]'));
  assert.equal(h.state.labels[U(1)], "Savings");
  assert.match(h.row(1).textContent, /Savings/);
  assert.equal(h.row(1).querySelector(".coins-drawer"), null);

  await h.click(h.row(1).querySelector('[data-action="edit-coin-label"]'));
  h.$("coins-label-input").value = "Discarded";
  await h.click(h.row(1).querySelector('[data-action="cancel-coin-label"]'));
  assert.match(h.row(1).textContent, /Savings/);

  await h.click(h.row(1).querySelector(".coins-chevron-btn"));
  await h.click(h.row(1).querySelector('.coins-drawer [data-action="edit-coin-label"]'));
  const input = h.$("coins-label-input");
  input.value = "Long term";
  h.dispatch(input, "keydown", { key: "Enter" });
  await h.flush();
  assert.equal(h.state.labels[U(1)], "Long term");

  h.state.handlers.set_coin_label = () => { throw new Error("Label storage failed"); };
  await h.click(h.row(1).querySelector('.coins-label-cell [data-action="edit-coin-label"]'));
  h.$("coins-label-input").value = "Unsaved";
  await h.click(h.row(1).querySelector('[data-action="save-coin-label"]'));
  assert.match(h.$("coins-error").textContent, /Label storage failed/);
});

test("detail copy buttons copy the transaction, address, and outpoint", async (t) => {
  const h = await harness(t);
  await h.click(h.row(1).querySelector(".coins-chevron-btn"));
  for (const label of ["Copy transaction ID", "Copy coin address", "Copy coin outpoint"]) {
    await h.click(h.row(1).querySelectorAll("[data-copy]").find((b) => b.getAttribute("aria-label") === label));
  }
  assert.deepEqual(h.state.copied, [
    U(1).split(":")[0],
    h.state.view.mixdepths[0].coins[0].address,
    U(1),
  ]);
  assert.ok(h.row(1).querySelector(".coins-drawer"), "copying keeps details open");
});

test("header actions, filter pills, search, and bottom selection bar work", async (t) => {
  const h = await harness(t, "expert");
  const before = h.calls("list_coins_by_mixdepth").length;
  await h.click('[data-action="coins-refresh"]');
  assert.equal(h.calls("list_coins_by_mixdepth").length, before + 1);

  await h.click('[data-action="coins-hygiene"]');
  assert.equal(h.calls("hygiene_report").length, 1);
  assert.match(h.$("hygiene-panel").textContent, /Review this address/);

  const expected = { private: [5], unmixed: [1, 2, 3], confirming: [4], frozen: [6], all: [1, 2, 3, 4, 5, 6, 7] };
  for (const [filter, ns] of Object.entries(expected)) {
    await h.click('.coins-pill[data-filter="' + filter + '"]');
    const actual = h.document.querySelectorAll("#coins-list .coins-row-wrap").map((r) => r.getAttribute("data-utxo")).sort();
    assert.deepEqual(actual, ns.map(U).sort(), filter);
  }

  const search = h.$("coins-search");
  search.value = "Pocket 1";
  h.dispatch(search, "input");
  assert.equal(h.document.querySelectorAll("#coins-list .coins-row-wrap").length, 3);
  const search2 = h.$("coins-search");
  search2.value = "";
  h.dispatch(search2, "input");

  await h.select(1, 2);
  await h.click("#btn-clear-selection-bar");
  assert.equal(h.document.querySelectorAll(".coin-check:checked").length, 0);
  assert.equal(h.$("combine-bar-root").children.length, 0);

  await h.select(1, 2);
  await h.click("#btn-freeze-selected");
  assert.deepEqual(h.calls("freeze_coin").map((c) => c.args.utxo).sort(), [U(1), U(2)].sort());
  assert.ok(h.row(1).querySelector(".btn-unfreeze"));

  await h.click('[data-action="mix-unmixed"]');
  assert.equal(h.view(), "mix");
  assert.equal(h.$("mix-mixdepth").value, "0");
});

test("freezing during an earlier refresh still shows the updated coin", async (t) => {
  const h = await harness(t);
  let release;
  const stale = structuredClone(h.state.view);
  h.state.handlers.list_coins_by_mixdepth = () => {
    delete h.state.handlers.list_coins_by_mixdepth;
    return new Promise((r) => { release = () => r(stale); });
  };
  const first = h.run("refreshCoins()");
  h.row(1).querySelector('[data-action="freeze-coin"]').click();
  for (let i = 0; i < 4; i++) await new Promise((r) => setImmediate(r));
  release();
  await first;
  await h.flush();
  assert.ok(h.row(1).querySelector(".btn-unfreeze"));
});

test("right-click menu works on current coin rows and respects fidelity bonds", async (t) => {
  const h = await harness(t);
  h.dispatch(h.row(1).querySelector(".coins-amount-cell"), "contextmenu");
  const send = h.document.querySelector('[data-action="send-this-coin"]');
  assert.ok(send);
  await h.click(send);
  assertSentTo(h, 0, [1]);
  await h.coins();

  h.dispatch(h.row(7).querySelector(".coins-amount-cell"), "contextmenu");
  assert.equal(h.document.querySelector('[data-action="send-this-coin"]').disabled, true);
  assert.equal(h.document.querySelector('[data-action="mix-from-pocket"]').disabled, true);
});

test("controls remain usable after rerendering, switching modes, and returning to Coins", async (t) => {
  const h = await harness(t);
  for (const mode of ["expert", "easy", "expert"]) {
    const btn = h.document.querySelector('[data-mode-choice="' + mode + '"]');
    await h.click(btn);
    await h.coins();
    await h.click(h.row(1).querySelector(".coins-chevron-btn"));
    assert.equal(h.document.querySelectorAll(".coins-drawer").length, 1);
    await h.click(h.row(1).querySelector(".coins-chevron-btn"));
    assert.equal(h.document.querySelectorAll(".coins-drawer").length, 0);
  }
  await h.select(1);
  await h.click("#btn-send-selected");
  assertSentTo(h, 0, [1]);
});

test("every rendered Coins control has an accessible description and a handler", async (t) => {
  const handled = new Set([
    "coins-filter", "freeze-coin", "unfreeze-coin", "toggle-coin-drawer",
    "edit-coin-label", "save-coin-label", "cancel-coin-label", "mix-unmixed",
    "coins-refresh", "coins-hygiene", "open-maker-tab",
  ]);
  for (const mode of ["easy", "expert"]) {
    const h = await harness(t, mode);
    h.ctx.__expanded = Object.fromEntries([1, 2, 3, 4, 5, 6, 7].map((n) => [U(n), true]));
    h.run("coinsState.expanded = __expanded; paintCoinsList(lastCoinsView)");
    await h.select(1);
    const controls = [
      ...h.$("coins-list").querySelectorAll("button, input, select"),
      ...h.$("combine-bar-root").querySelectorAll("button"),
    ];
    assert.ok(controls.length > 30);
    for (const el of controls) {
      const desc = el.tagName + " " + (el.getAttribute("class") || "") + " " + el.textContent;
      assert.ok(el.getAttribute("aria-label") || el.getAttribute("title"), "missing accessible description: " + desc);
      if (el.disabled) continue;
      const action = el.getAttribute("data-action");
      if (action) assert.ok(handled.has(action), "unhandled action: " + action);
      const bound = handled.has(action) || typeof el.onclick === "function" ||
        typeof el.onchange === "function" || el.id === "coins-search";
      assert.ok(bound, "control without handler: " + desc);
    }
  }
});

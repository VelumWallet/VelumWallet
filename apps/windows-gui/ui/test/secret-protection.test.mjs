/**
 * Node tests: conditional clipboard clearing and screen-capture protection.
 * Uses the real app.js implementation with a small DOM and fake timers.
 */
import vm from "node:vm";
import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

const app = readFileSync(new URL("../app.js", import.meta.url), "utf8");
const start = app.indexOf("// ----- Recovery phrase clipboard and screen-capture protection");
const endMarker = "/** Clickable txids open through the validated backend explorer command. */";
const stop = app.indexOf(endMarker, start);
assert.ok(start >= 0 && stop > start, "secret protection code is present");
const source = app.slice(start, stop);

const SEED = "abandon ability able about above absent absorb abstract absurd abuse access accident";
const ADDRESS = "tb1qexampledestination";

function matches(el, selector) {
  return selector.split(",").some((part) => {
    const s = part.trim();
    if (s.startsWith("#")) return el.id === s.slice(1);
    if (s.startsWith(".")) return el.className.split(/\s+/).includes(s.slice(1));
    const attr = /^\[([^\]]+)\]$/.exec(s);
    if (attr) return attr[1] in el.attrs;
    return false;
  });
}

function setup(options = {}) {
  const state = {
    now: 0, clip: "", calls: [], timers: new Map(), nextTimer: 1,
    selected: "", native: options.native !== false, supported: options.supported !== false,
    failClear: false, screenGate: null,
  };
  class El {
    constructor(tag = "div", id = "") {
      this.tagName = tag.toUpperCase();
      this.id = id;
      this.children = [];
      this.parentElement = null;
      this.attrs = {};
      this.dataset = {};
      this.className = "";
      this.hidden = false;
      this._text = "";
      this.value = "";
      this.type = "";
      const el = this;
      this.classList = {
        contains(c) { return el.className.split(/\s+/).includes(c); },
        add(c) { if (!this.contains(c)) el.className = (el.className + " " + c).trim(); },
        remove(c) { el.className = el.className.split(/\s+/).filter((x) => x && x !== c).join(" "); },
      };
    }
    get textContent() { return this._text + this.children.map((c) => c.textContent).join(""); }
    set textContent(v) { this.children = []; this._text = String(v); }
    get firstChild() { return this.children[0] || null; }
    get nextSibling() {
      if (!this.parentElement) return null;
      const siblings = this.parentElement.children;
      return siblings[siblings.indexOf(this) + 1] || null;
    }
    appendChild(c) {
      c.remove();
      c.parentElement = this;
      this.children.push(c);
      return c;
    }
    insertBefore(c, ref) {
      c.remove();
      c.parentElement = this;
      const i = this.children.indexOf(ref);
      if (i < 0) this.children.push(c); else this.children.splice(i, 0, c);
      return c;
    }
    remove() {
      if (!this.parentElement) return;
      const p = this.parentElement;
      p.children = p.children.filter((c) => c !== this);
      this.parentElement = null;
    }
    setAttribute(k, v) { this.attrs[k] = String(v); }
    getAttribute(k) { return k in this.attrs ? this.attrs[k] : null; }
    descendants() { return this.children.flatMap((c) => [c, ...c.descendants()]); }
    querySelectorAll(s) { return this.descendants().filter((c) => matches(c, s)); }
    querySelector(s) { return this.querySelectorAll(s)[0] || null; }
    closest(s) {
      for (let n = this; n; n = n.parentElement) if (matches(n, s)) return n;
      return null;
    }
  }
  const body = new El("body");
  function add(parent, tag, id, cls = "", text = "") {
    const e = new El(tag, id);
    e.className = cls;
    e.textContent = text;
    parent.appendChild(e);
    return e;
  }
  const once = add(body, "section", "mnemonic-once", "hidden");
  const words = add(once, "p", "", "mnemonic-words", SEED);
  const done = add(once, "div", "", "row");
  const reveal = add(body, "div", "recovery-phrase-reveal", "hidden");
  const recoveryWords = add(reveal, "ol", "recovery-phrase-words", "", SEED);
  add(reveal, "div", "", "row");
  const label = add(body, "label", "");
  const row = add(label, "span", "", "secret-input-row");
  const input = add(row, "input", "recover-phrase");
  input.type = "password";
  input.value = SEED;
  input.selectionStart = 0;
  input.selectionEnd = SEED.length;
  const ordinary = add(body, "p", "ordinary", "", ADDRESS);

  const listeners = { document: {}, window: {} };
  const listen = (where) => (type, fn) => {
    (listeners[where][type] ||= []).push(fn);
  };
  const document = {
    body,
    createElement: (tag) => new El(tag),
    querySelectorAll: (s) => body.querySelectorAll(s),
    querySelector: (s) => body.querySelector(s),
    addEventListener: listen("document"),
  };
  const $ = (id) => body.querySelector("#" + id);
  const window = {
    addEventListener: listen("window"),
    getSelection: () => ({ toString: () => state.selected, rangeCount: 0 }),
  };
  const navigator = {
    clipboard: {
      async writeText(t) { state.clip = String(t); },
      async readText() {
        if (state.failClear) throw new Error("busy");
        return state.clip;
      },
    },
  };
  async function invoke(cmd, args = {}) {
    state.calls.push({ cmd, args });
    if (cmd === "set_screen_capture_protection") {
      if (state.screenGate) await state.screenGate;
      if (options.throwScreen) throw new Error("unsupported");
      return state.supported ? args.enabled : false;
    }
    if (cmd === "track_sensitive_clipboard") {
      state.tracked = args.text;
      return null;
    }
    if (cmd === "clear_sensitive_clipboard") {
      if (!state.native) return null;
      if (state.failClear) throw new Error("busy");
      if (state.clip === args.expected) {
        state.clip = "";
        state.tracked = null;
        return true;
      }
      return false;
    }
    throw new Error("unexpected command " + cmd);
  }
  const ctx = vm.createContext({
    document, window, navigator, $, console, Promise,
    invoke: options.browser ? null : invoke,
    setTimeout(fn, ms) {
      const id = state.nextTimer++;
      state.timers.set(id, { fn, at: state.now + ms });
      return id;
    },
    clearTimeout(id) { state.timers.delete(id); },
    clearMnemonicOnce() { once.classList.add("hidden"); },
    hideRecoveryPhrase() { reveal.classList.add("hidden"); },
  });
  vm.runInContext(source, ctx);
  ctx.bindSecretProtection();

  const flush = async () => {
    for (let i = 0; i < 30; i++) await Promise.resolve();
  };
  async function advance(ms) {
    await flush();
    const until = state.now + ms;
    for (;;) {
      const due = [...state.timers.entries()]
        .filter(([, t]) => t.at <= until)
        .sort((a, b) => a[1].at - b[1].at)[0];
      if (!due) break;
      state.timers.delete(due[0]);
      state.now = due[1].at;
      due[1].fn();
      await flush();
    }
    state.now = until;
    await flush();
  }
  function copy(target, text = SEED, type = "copy") {
    state.selected = text;
    let data = null;
    const ev = {
      type, target, defaultPrevented: false,
      clipboardData: { setData(kind, value) { if (kind === "text/plain") data = value; } },
      preventDefault() { this.defaultPrevented = true; },
    };
    for (const fn of listeners.document[type] || []) fn(ev);
    state.clip = data === null ? text : data;
    return ev;
  }
  function fireWindow(type) {
    for (const fn of listeners.window[type] || []) fn({ type });
  }
  const notes = () => body.querySelectorAll(".sensitive-clipboard-note");
  const badges = () => body.querySelectorAll(".screen-capture-badge");
  const screenCalls = () => state.calls.filter((c) => c.cmd === "set_screen_capture_protection").map((c) => c.args.enabled);
  return { ctx, state, once, words, done, reveal, recoveryWords, input, label, ordinary,
    flush, advance, copy, fireWindow, notes, badges, screenCalls };
}

test("manual recovery phrase copy clears after 45 seconds and shows a notice", async () => {
  const a = setup();
  a.once.classList.remove("hidden");
  const ev = a.copy(a.words);
  assert.equal(ev.defaultPrevented, true);
  assert.equal(a.state.clip, SEED);
  assert.equal(a.notes().length, 1);
  assert.equal(a.notes()[0].textContent, "Copied — clipboard will auto-clear in 45s.");
  assert.equal(a.words.nextSibling, a.notes()[0], "notice sits directly below the words");
  await a.advance(44999);
  assert.equal(a.state.clip, SEED);
  await a.advance(1);
  assert.equal(a.state.clip, "");
  assert.equal(a.notes().length, 0);
});

test("copying again restarts the 45-second timer", async () => {
  const a = setup();
  a.copy(a.recoveryWords);
  await a.advance(30000);
  a.copy(a.recoveryWords);
  assert.equal(a.notes().length, 1);
  await a.advance(30000);
  assert.equal(a.state.clip, SEED);
  await a.advance(15000);
  assert.equal(a.state.clip, "");
});

test("clipboard content replaced by another application is preserved", async () => {
  for (const native of [true, false]) {
    const a = setup({ native });
    a.copy(a.words);
    a.state.clip = "other content";
    await a.advance(45000);
    assert.equal(a.state.clip, "other content");
    assert.equal(a.notes().length, 0);
  }
});

test("normal receiving addresses are never automatically cleared", async () => {
  const a = setup();
  await a.ctx.copyTextToClipboardOrThrow(ADDRESS);
  await a.advance(120000);
  assert.equal(a.state.clip, ADDRESS);
  assert.equal(a.notes().length, 0);

  a.copy(a.words);
  await a.ctx.copyTextToClipboardOrThrow(ADDRESS);
  await a.advance(120000);
  assert.equal(a.state.clip, ADDRESS);

  a.copy(a.words);
  a.copy(a.ordinary, ADDRESS);
  await a.advance(120000);
  assert.equal(a.state.clip, ADDRESS);
});

test("sensitive copy buttons clear, while ordinary copy buttons keep their content", async () => {
  const a = setup();
  const button = (sensitive) => {
    const b = a.ctx.document.createElement("button");
    b.setAttribute("data-copy", sensitive ? SEED : ADDRESS);
    if (sensitive) b.setAttribute("data-copy-sensitive", "true");
    a.ctx.document.body.appendChild(b);
    return b;
  };
  const secret = button(true);
  const normal = button(false);
  a.ctx.bindCopyButtons(a.ctx.document);
  await secret.onclick();
  assert.equal(a.state.clip, SEED);
  await a.advance(45000);
  assert.equal(a.state.clip, "");
  await normal.onclick();
  await a.advance(120000);
  assert.equal(a.state.clip, ADDRESS);
});

test("cutting from the recovery input tracks only the selected text", async () => {
  const a = setup();
  a.input.type = "text";
  a.input.selectionStart = 0;
  a.input.selectionEnd = 7;
  a.copy(a.input, "ignored", "cut");
  assert.equal(a.state.clip, "abandon");
  assert.equal(a.input.value, SEED.slice(7));
  assert.equal(a.notes()[0].parentElement, a.label);
  await a.advance(45000);
  assert.equal(a.state.clip, "");
});

test("lock, tray close, and page hide clear sensitive clipboard content immediately", async () => {
  for (const action of ["lock", "tray", "pagehide"]) {
    const a = setup();
    a.once.classList.remove("hidden");
    await a.ctx.syncScreenCaptureProtection();
    a.copy(a.words);
    if (action === "lock") {
      a.once.classList.add("hidden");
      await a.ctx.endSensitiveSession();
    } else if (action === "tray") {
      a.ctx.window.velumWindowClosed();
    } else {
      a.fireWindow("pagehide");
    }
    await a.flush();
    assert.equal(a.state.clip, "", action);
    assert.equal(a.notes().length, 0, action);
    assert.equal(a.state.timers.size, 0, action);
    assert.equal(a.badges().length, 0, action);
  }
});

test("busy clipboard is retried without blindly overwriting content", async () => {
  const a = setup();
  a.copy(a.words);
  a.state.failClear = true;
  await a.advance(45000);
  assert.equal(a.state.clip, SEED);
  a.state.failClear = false;
  await a.advance(5000);
  assert.equal(a.state.clip, "");

  const b = setup({ browser: true });
  b.copy(b.words);
  await b.advance(45000);
  assert.equal(b.state.clip, "");
});

test("screen protection is active only while a recovery phrase is visible", async () => {
  const a = setup();
  await a.ctx.syncScreenCaptureProtection();
  assert.deepEqual(a.screenCalls(), []);
  assert.equal(a.badges().length, 0);

  const finish = await a.ctx.beginSecretReveal();
  assert.deepEqual(a.screenCalls(), [true]);
  a.once.classList.remove("hidden");
  await a.ctx.syncScreenCaptureProtection();
  finish();
  await a.flush();
  assert.equal(a.badges().length, 1);
  assert.equal(a.badges()[0].nextSibling, a.words);

  a.reveal.classList.remove("hidden");
  await a.ctx.syncScreenCaptureProtection();
  assert.equal(a.badges().length, 2);
  a.once.classList.add("hidden");
  await a.ctx.syncScreenCaptureProtection();
  assert.deepEqual(a.screenCalls(), [true]);
  a.reveal.classList.add("hidden");
  await a.ctx.syncScreenCaptureProtection();
  assert.deepEqual(a.screenCalls(), [true, false]);
  assert.equal(a.badges().length, 0);

  a.input.type = "text";
  await a.ctx.syncScreenCaptureProtection();
  assert.equal(a.badges()[0].parentElement, a.label);
  a.input.type = "password";
  await a.ctx.syncScreenCaptureProtection();
  assert.deepEqual(a.screenCalls(), [true, false, true, false]);
});

test("unsupported screen protection leaves the wallet usable and shows no badge", async () => {
  for (const options of [{ supported: false }, { throwScreen: true }, { browser: true }]) {
    const a = setup(options);
    a.once.classList.remove("hidden");
    await a.ctx.syncScreenCaptureProtection();
    assert.equal(a.badges().length, 0);
    a.once.classList.add("hidden");
    await a.ctx.syncScreenCaptureProtection();
  }
});

test("rapid reveal and hide serialize screen protection changes", async () => {
  const a = setup();
  let release;
  a.state.screenGate = new Promise((r) => { release = r; });
  a.once.classList.remove("hidden");
  a.ctx.syncScreenCaptureProtection();
  await a.flush();
  a.once.classList.add("hidden");
  const last = a.ctx.syncScreenCaptureProtection();
  a.state.screenGate = null;
  release();
  await last;
  assert.deepEqual(a.screenCalls(), [true, false]);
  assert.equal(a.badges().length, 0);
});

test("wallet lock and reset paths clear sensitive clipboard state", () => {
  const reset = app.slice(app.indexOf("function resetWalletUiState()"), app.indexOf("function resetWalletUiState()") + 6000);
  assert.match(reset, /closeAllContextMenus\(\); closeDetailsDialog\(\); clearSecretDom\(\); hideRecoveryPhrase\(\);\s*endSensitiveSession\(\);/);
  assert.ok((app.match(/endSensitiveSession\(\);/g) || []).length >= 4);
});

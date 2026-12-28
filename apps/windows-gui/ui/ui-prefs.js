/**
 * Persisted UI preferences: Easy/Expert mode, Dark/Light theme, and design
 * style (Copper = default Velum copper-and-brown, Teal = earlier charcoal/teal).
 * localStorage when available; in-memory fallback for Node tests.
 * Applies document data-theme / data-mode and body theme-* / mode-* classes.
 */
(function (root) {
  "use strict";

  var MODE_KEY = "privacyWallet.uiMode";
  var THEME_KEY = "privacyWallet.theme";
  var STYLE_KEY = "privacyWallet.style";
  var MAKERS_KEY = "privacyWallet.mixMakers";
  var NOTIFICATIONS_KEY = "privacyWallet.notifications";
  var COINS_HIDE_EMPTY_KEY = "privacyWallet.coinsHideEmpty";
  var HIDE_AMOUNTS_KEY = "privacyWallet.hideAmounts";
  var DEFAULT_MAKERS = 4;
  var MIN_MAKERS = 2;
  var MAX_MAKERS = 20;
  /** Memory fallback when localStorage is missing (Node tests). */
  var memory = { mode: "easy", theme: "dark", style: "copper", makers: "4", notifications: "on", coinsHideEmpty: "off", hideAmounts: "off" };

  function readStore(key) {
    try {
      if (typeof localStorage !== "undefined" && localStorage) {
        var v = localStorage.getItem(key);
        if (v != null && v !== "") return v;
      }
    } catch (_) {}
    if (key === MODE_KEY) return memory.mode;
    if (key === THEME_KEY) return memory.theme;
    if (key === STYLE_KEY) return memory.style;
    if (key === MAKERS_KEY) return memory.makers;
    if (key === NOTIFICATIONS_KEY) return memory.notifications;
    if (key === COINS_HIDE_EMPTY_KEY) return memory.coinsHideEmpty;
    if (key === HIDE_AMOUNTS_KEY) return memory.hideAmounts;
    return null;
  }

  function writeStore(key, value) {
    if (key === MODE_KEY) memory.mode = value;
    if (key === THEME_KEY) memory.theme = value;
    if (key === STYLE_KEY) memory.style = value;
    if (key === MAKERS_KEY) memory.makers = value;
    if (key === NOTIFICATIONS_KEY) memory.notifications = value;
    if (key === COINS_HIDE_EMPTY_KEY) memory.coinsHideEmpty = value;
    if (key === HIDE_AMOUNTS_KEY) memory.hideAmounts = value;
    try {
      if (typeof localStorage !== "undefined" && localStorage) {
        localStorage.setItem(key, value);
        return true;
      }
    } catch (_) {}
    return false;
  }

  function normalizeMode(v) {
    var s = String(v || "").toLowerCase();
    return s === "expert" ? "expert" : "easy";
  }

  function normalizeTheme(v) {
    var s = String(v || "").toLowerCase();
    // Fresh installs default to Dark/Copper; a saved "light" is preserved.
    return s === "light" ? "light" : "dark";
  }

  function normalizeStyle(v) {
    var s = String(v || "").toLowerCase();
    return s === "teal" ? "teal" : "copper";
  }

  /** Preferred Mix maker count. Default 4. JoinMarket rejects 1, so the floor is 2. */
  function normalizeMakers(v) {
    var n = parseInt(v, 10);
    if (!isFinite(n)) return DEFAULT_MAKERS;
    if (n < MIN_MAKERS) return MIN_MAKERS;
    if (n > MAX_MAKERS) return MAX_MAKERS;
    return n;
  }

  function getMakers() {
    var raw = readStore(MAKERS_KEY);
    if (raw == null || raw === "") return DEFAULT_MAKERS;
    return normalizeMakers(raw);
  }

  function setMakers(v) {
    var n = normalizeMakers(v);
    writeStore(MAKERS_KEY, String(n));
    syncMakerControls();
    return n;
  }

  function syncMakerControls(d) {
    d = d || (typeof document !== "undefined" ? document : null);
    if (!d || !d.querySelectorAll) return;
    var makers = getMakers();
    d.querySelectorAll("[data-makers-choice]").forEach(function (btn) {
      var on = Number(btn.getAttribute("data-makers-choice")) === makers;
      btn.classList.toggle("active", on);
      btn.setAttribute("aria-pressed", on ? "true" : "false");
    });
    var custom = d.getElementById ? d.getElementById("settings-makers-custom") : null;
    if (custom && String(custom.value) !== String(makers)) custom.value = String(makers);
    var current = d.getElementById ? d.getElementById("settings-makers-current") : null;
    if (current) {
      current.textContent =
        "Current choice: " + makers + " makers" +
        (makers === DEFAULT_MAKERS ? " (the default)." : " — Mix will ask you to acknowledge the privacy trade-off.");
    }
  }


  /** Windows tray notifications (Req 6): default ON, stored like other prefs. */
  function normalizeNotifications(v) {
    if (v === false || v === "off" || v === "false" || v === "0" || v === 0) return false;
    return true;
  }

  function getNotificationsEnabled() {
    var raw = readStore(NOTIFICATIONS_KEY);
    if (raw == null || raw === "") return true;
    return normalizeNotifications(raw);
  }

  function setNotificationsEnabled(enabled) {
    var on = normalizeNotifications(enabled);
    writeStore(NOTIFICATIONS_KEY, on ? "on" : "off");
    syncNotificationControls();
    return on;
  }

  /** Coins "Hide empty pockets" toggle: a plain boolean, no wallet data. */
  function normalizeCoinsHideEmpty(v) {
    return v === true || v === "on" || v === "true" || v === "1" || v === 1;
  }

  function getCoinsHideEmpty() {
    var raw = readStore(COINS_HIDE_EMPTY_KEY);
    if (raw == null || raw === "") return false;
    return normalizeCoinsHideEmpty(raw);
  }

  function setCoinsHideEmpty(enabled) {
    var on = normalizeCoinsHideEmpty(enabled);
    writeStore(COINS_HIDE_EMPTY_KEY, on ? "on" : "off");
    return on;
  }

  function getHideAmounts() { var raw = readStore(HIDE_AMOUNTS_KEY); return raw === "on" || raw === "true" || raw === "1"; }
  function setHideAmounts(enabled) { var on = !!enabled; writeStore(HIDE_AMOUNTS_KEY, on ? "on" : "off"); return on; }
  function syncNotificationControls(d) {
    d = d || (typeof document !== "undefined" ? document : null);
    if (!d || !d.querySelectorAll) return;
    var on = getNotificationsEnabled();
    d.querySelectorAll("[data-notifications-toggle]").forEach(function (el) {
      if (el.type === "checkbox") el.checked = on;
      el.setAttribute("aria-checked", on ? "true" : "false");
    });
    var box = d.getElementById ? d.getElementById("settings-notifications") : null;
    if (box && box.type === "checkbox") box.checked = on;
  }

  /** One-line description under the Settings mode switch (Req 5). */
  function modeDescription(mode) {
    return normalizeMode(mode) === "expert"
      ? "Expert: dense coin control, full technical details, and advanced Mix and Auto-Mix options."
      : "Easy: calm guided screens with plain language — the same wallet and safety rules, less jargon.";
  }

  function renderModeDescriptions(mode) {
    var m = normalizeMode(mode || getMode());
    return (
      '<p class="hint mode-description" id="mode-description" data-mode="' + m + '">' +
      modeDescription(m) + "</p>"
    );
  }

  /** Settings notifications toggle markup (coordinator wires the change). */
  function renderNotificationsToggle(enabled) {
    var on = enabled == null ? getNotificationsEnabled() : normalizeNotifications(enabled);
    return (
      '<div class="prefs-block notifications-block">' +
      "<h3>Notifications</h3>" +
      '<label class="confirm notifications-toggle"><input type="checkbox" id="settings-notifications" data-notifications-toggle data-action="toggle-notifications"' +
      (on ? " checked" : "") +
      ' aria-checked="' + (on ? "true" : "false") + '" /> <span>Show notifications</span></label>' +
      '<p class="hint settings-hint">Arrivals, confirmations, sends, and Mix start/finish — also from the tray. Never addresses or transaction ids.</p>' +
      "</div>"
    );
  }

  function getMode() {
    return normalizeMode(readStore(MODE_KEY));
  }

  function getStyle() {
    return normalizeStyle(readStore(STYLE_KEY));
  }

  function getTheme() {
    return normalizeTheme(readStore(THEME_KEY));
  }

  function isExpert() {
    return getMode() === "expert";
  }

  function isEasy() {
    return getMode() === "easy";
  }

  function syncPrefsButtons(d, mode, theme) {
    if (!d || !d.querySelectorAll) return;
    d.querySelectorAll("[data-theme-choice]").forEach(function (btn) {
      var on = btn.getAttribute("data-theme-choice") === theme;
      btn.classList.toggle("active", on);
      btn.setAttribute("aria-pressed", on ? "true" : "false");
    });
    d.querySelectorAll("[data-mode-choice]").forEach(function (btn) {
      var on = btn.getAttribute("data-mode-choice") === mode;
      btn.classList.toggle("active", on);
      btn.setAttribute("aria-pressed", on ? "true" : "false");
    });
    var style = getStyle();
    d.querySelectorAll("[data-style-choice]").forEach(function (btn) {
      var on = btn.getAttribute("data-style-choice") === style;
      btn.classList.toggle("active", on);
      btn.setAttribute("aria-pressed", on ? "true" : "false");
    });
  }

  function applyDocumentAttrs(doc) {
    var d = doc || (typeof document !== "undefined" ? document : null);
    var mode = getMode();
    var theme = getTheme();
    var style = getStyle();
    if (!d || !d.documentElement) {
      syncNativeTitleBar(theme);
      return { mode: mode, theme: theme, style: style };
    }

    d.documentElement.setAttribute("data-theme", theme);
    d.documentElement.setAttribute("data-style", style);
    d.documentElement.setAttribute("data-mode", mode);
    d.documentElement.setAttribute("data-ui-mode", mode);
    try {
      d.documentElement.style.colorScheme = theme === "light" ? "light" : "dark";
    } catch (_) {}

    if (d.body) {
      d.body.setAttribute("data-theme", theme);
      d.body.setAttribute("data-style", style);
      d.body.setAttribute("data-mode", mode);
      d.body.setAttribute("data-ui-mode", mode);
      d.body.classList.remove(
        "theme-dark",
        "theme-light",
        "mode-easy",
        "mode-expert",
        "style-copper",
        "style-teal"
      );
      d.body.classList.add(theme === "light" ? "theme-light" : "theme-dark");
      d.body.classList.add(mode === "expert" ? "mode-expert" : "mode-easy");
      d.body.classList.add(style === "teal" ? "style-teal" : "style-copper");
    }

    syncPrefsButtons(d, mode, theme);
    syncMakerControls(d);
    syncNotificationControls(d);
    syncNativeTitleBar(theme);
    return { mode: mode, theme: theme, style: style };
  }

  /** Alias used by app.js */
  function applyToDocument(doc) {
    return applyDocumentAttrs(doc);
  }

  function setMode(mode) {
    var m = normalizeMode(mode);
    writeStore(MODE_KEY, m);
    applyDocumentAttrs();
    return m;
  }

  /**
   * Best-effort: match the native Windows title bar to the app theme and design
   * style. setTheme switches the dark/light caption mode; the
   * set_title_bar_theme command tints the caption, text, and border to the
   * Copper/Teal + Dark/Light colours. Called on load and on every Theme or
   * Design style change.
   */
  function syncNativeTitleBar(theme) {
    var th = normalizeTheme(theme || getTheme());
    var st = getStyle();
    // No global Tauri bridge is exposed to the page (withGlobalTauri is
    // off); the only IPC used here is the invoke function the runtime
    // injects for app commands. Caption, text, and border colour for the
    // Copper/Teal + Dark/Light choice are set by the Rust command, which
    // also switches the immersive dark/light caption mode.
    try {
      var w = typeof window !== "undefined" ? window : null;
      var invoke =
        w && w.__TAURI_INTERNALS__ && typeof w.__TAURI_INTERNALS__.invoke === "function"
          ? w.__TAURI_INTERNALS__.invoke
          : w && w.__TAURI__ && w.__TAURI__.core && typeof w.__TAURI__.core.invoke === "function"
            ? w.__TAURI__.core.invoke
            : null;
      if (invoke) {
        var r = invoke("set_title_bar_theme", { theme: th, style: st });
        if (r && typeof r.catch === "function") r.catch(function () {});
      }
    } catch (_) {}
  }

  function setTheme(theme) {
    var t = normalizeTheme(theme);
    writeStore(THEME_KEY, t);
    applyDocumentAttrs();
    syncNativeTitleBar(t);
    return t;
  }

  function setStyle(style) {
    var st = normalizeStyle(style);
    writeStore(STYLE_KEY, st);
    applyDocumentAttrs();
    return st;
  }

  function resetForTests(opts) {
    opts = opts || {};
    memory.theme = normalizeTheme(opts.theme || "dark");
    memory.mode = normalizeMode(opts.mode || "easy");
    memory.style = normalizeStyle(opts.style || "copper");
    memory.makers = String(opts.makers != null ? normalizeMakers(opts.makers) : DEFAULT_MAKERS);
    memory.notifications = opts.notifications != null
      ? (normalizeNotifications(opts.notifications) ? "on" : "off")
      : "on";
    memory.coinsHideEmpty = opts.coinsHideEmpty != null
      ? (normalizeCoinsHideEmpty(opts.coinsHideEmpty) ? "on" : "off")
      : "off";
    try {
      if (typeof localStorage !== "undefined" && localStorage) {
        localStorage.setItem(THEME_KEY, memory.theme);
        localStorage.setItem(MODE_KEY, memory.mode);
        localStorage.setItem(STYLE_KEY, memory.style);
        localStorage.setItem(MAKERS_KEY, memory.makers);
        localStorage.setItem(NOTIFICATIONS_KEY, memory.notifications);
        localStorage.setItem(COINS_HIDE_EMPTY_KEY, memory.coinsHideEmpty);
      }
    } catch (_) {}
  }

  /** Optional rendered panel (Settings markup may already be static in index.html). */
  function renderPrefsPanel(prefs) {
    prefs = prefs || {};
    var mode = normalizeMode(prefs.mode || getMode());
    var theme = normalizeTheme(prefs.theme || getTheme());
    var html =
      '<section class="card quiet-card prefs-card" id="prefs-panel">' +
      '<h2 class="section-title">Appearance &amp; experience</h2>' +
      '<p class="hint">Choices stay on this device. Same wallet and keys in Easy or Expert.</p>' +
      '<div class="prefs-grid">' +
      '<div class="prefs-block"><h3>Theme</h3>' +
      '<div class="prefs-seg" role="group" aria-label="Theme">' +
      '<button type="button" data-theme-choice="dark"' +
      (theme === "dark" ? ' class="active" aria-pressed="true"' : ' aria-pressed="false"') +
      ">Dark</button>" +
      '<button type="button" data-theme-choice="light"' +
      (theme === "light" ? ' class="active" aria-pressed="true"' : ' aria-pressed="false"') +
      ">Light</button></div></div>" +
      '<div class="prefs-block"><h3>Mode</h3>' +
      '<div class="prefs-seg" role="group" aria-label="UX mode">' +
      '<button type="button" data-mode-choice="easy"' +
      (mode === "easy" ? ' class="active" aria-pressed="true"' : ' aria-pressed="false"') +
      ">Easy</button>" +
      '<button type="button" data-mode-choice="expert"' +
      (mode === "expert" ? ' class="active" aria-pressed="true"' : ' aria-pressed="false"') +
      ">Expert</button></div>" +
      renderModeDescriptions(mode) +
      "</div>" +
      renderNotificationsToggle(prefs.notifications) +
      "</div></section>";
    return { html: html, mode: mode, theme: theme, notifications: getNotificationsEnabled() };
  }

  var UiPrefs = {
    MODE_KEY: MODE_KEY,
    THEME_KEY: THEME_KEY,
    STYLE_KEY: STYLE_KEY,
    MAKERS_KEY: MAKERS_KEY,
    NOTIFICATIONS_KEY: NOTIFICATIONS_KEY,
    COINS_HIDE_EMPTY_KEY: COINS_HIDE_EMPTY_KEY,
    HIDE_AMOUNTS_KEY: HIDE_AMOUNTS_KEY,
    getHideAmounts: getHideAmounts,
    setHideAmounts: setHideAmounts,
    getCoinsHideEmpty: getCoinsHideEmpty,
    setCoinsHideEmpty: setCoinsHideEmpty,
    normalizeCoinsHideEmpty: normalizeCoinsHideEmpty,
    getNotificationsEnabled: getNotificationsEnabled,
    setNotificationsEnabled: setNotificationsEnabled,
    normalizeNotifications: normalizeNotifications,
    syncNotificationControls: syncNotificationControls,
    modeDescription: modeDescription,
    renderModeDescriptions: renderModeDescriptions,
    renderNotificationsToggle: renderNotificationsToggle,
    DEFAULT_MAKERS: DEFAULT_MAKERS,
    getMakers: getMakers,
    setMakers: setMakers,
    normalizeMakers: normalizeMakers,
    getMode: getMode,
    setMode: setMode,
    getTheme: getTheme,
    setTheme: setTheme,
    isExpert: isExpert,
    isEasy: isEasy,
    getStyle: getStyle,
    setStyle: setStyle,
    normalizeMode: normalizeMode,
    normalizeTheme: normalizeTheme,
    normalizeStyle: normalizeStyle,
    applyDocumentAttrs: applyDocumentAttrs,
    syncNativeTitleBar: syncNativeTitleBar,
    applyToDocument: applyToDocument,
    renderPrefsPanel: renderPrefsPanel,
    resetForTests: resetForTests,
  };

  if (typeof module !== "undefined" && module.exports) {
    module.exports = UiPrefs;
  }
  root.UiPrefs = UiPrefs;
})(typeof globalThis !== "undefined" ? globalThis : this);

// Commands reject with a plain string (older ones) or a structured GuiError
// object {kind, code, message, hygiene, retryable, fail_closed}.
// CoinsView (coins-view.js) renders structured payloads for the Coins screen.
// SetupView (setup-view.js) decides first-run / locked / unlocked chrome.
// DashboardView (dashboard-view.js) renders the Wallet balance / mixdepth rows.

function errText(e) {
  if (window.CoinsView) return CoinsView.renderGuiError(e).text;
  if (window.FormHelpers && FormHelpers.truncateErrorText) {
    if (e && typeof e === "object" && typeof e.message === "string") {
      return FormHelpers.truncateErrorText((e.fail_closed ? "[blocked: Tor required] " : "") + e.message);
    }
    return FormHelpers.truncateErrorText(String(e));
  }
  if (e && typeof e === "object" && typeof e.message === "string") {
    return (e.fail_closed ? "[blocked: Tor required] " : "") + e.message;
  }
  return String(e);
}

// withGlobalTauri is off: no global bridge object is exposed to the page.
// The runtime still injects the invoke function used for app commands;
// fall back to the global bridge only in dev builds that enable it.
const invoke =
  window.__TAURI_INTERNALS__?.invoke || window.__TAURI__?.core?.invoke;

function escHtml(s) {
  if (window.FormHelpers) return FormHelpers.esc(s);
  return String(s == null ? "" : s)
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;")
    .replace(/'/g, "&#39;");
}

/** UI-only: hide amounts on the balance card. Never invents values. */
let amountsHidden = (() => { try {
  if (window.UiPrefs && UiPrefs.getHideAmounts) return !!UiPrefs.getHideAmounts();
  return typeof localStorage !== "undefined" && localStorage.getItem("privacyWallet.hideAmounts") === "on";
} catch (_) { return false; } })();
/** @type {any} */
let lastMixPreview = null;
/** @type {any} */
let lastMixStatus = null;
// When the current Single Mix started (client clock) for the elapsed display.
let mixRunStartedAt = null;
let mixStartInFlight = false;
      setBtnLoading($("btn-mix-confirm"), false);
/** @type {ReturnType<typeof setInterval> | null} */
let loadingTimer = null;
/** @type {ReturnType<typeof setInterval> | null} */
let mixPollTimer = null;
/** @type {null | { title: string, detail: string, percent: number | null, startedAt: number, done?: boolean, error?: boolean }} */
let loadingState = null;
/** Wallet actions stay off until Tor, Neutrino, and JoinMarket finish loading. */
let servicesReady = false;
let startupSyncInFlight = false;
/** Bumped on Lock so a startup sync from the previous wallet cannot paint its result onto the next one. */
let startupEpoch = 0;
/** A newer unlock asked to start services while the previous wallet's startup sync was still running. */
let pendingStartup = null;
/** Expert privacy-ack for the current dry-run warnings. */
let lastCoinsView = null;
/** Decrypted per-wallet coin labels held in memory only (cleared on lock). */
let coinLabelsCache = {};
let coinLabelsLoaded = false;
let expertPrivacyAcked = false;
let lastMakerStatus = null;
let lastMakerExplainer = "";
let makerPrivacyAcked = false;
/** @type {any} */
let lastSendPreview = null;
/** Snapshot of the exact form values lastSendPreview was computed for. */
let lastSendSnapshot = null;
/** True only after the explicit Max control (never from a typed 0). */
let sendSweep = false;
/** Snapshot of the exact form values lastMixPreview was computed for. */
let lastMixSnapshot = null;
let mixSweep = false;
let sendAmountUnit = "btc";
let mixAmountUnit = "btc";
let mixChoice = "auto"; // "auto" | "single"
let tumblerPlan = null;
let tumblerAcked = false;
let tumblerStopConfirm = false;
let tumblerPollTimer = null;
let lastOrderbookView = null;
let mixPocketOverride = null;
let autoPreviewTimer = null;
let mixPreviewInFlight = false;
let sendPreviewInFlight = false;
let tumblerActionInFlight = false;

function setBtnLoading(btn, loading, loadingLabel) {
  if (!btn) return;
  if (loading) {
    if (!btn.dataset.origHtml) btn.dataset.origHtml = btn.innerHTML;
    btn.disabled = true;
    btn.classList.add("is-loading");
    btn.innerHTML = '<span class="btn-spinner" aria-hidden="true"></span>' + escHtml(loadingLabel || "Working…");
  } else {
    btn.classList.remove("is-loading");
    if (btn.dataset.origHtml) {
      btn.innerHTML = btn.dataset.origHtml;
      delete btn.dataset.origHtml;
    }
    btn.disabled = false;
  }
}

function updateSendConfirmButtonInPlace() {
  const btn = $("btn-send-confirm");
  if (!btn) return;
  const blocked = !!(lastSendPreview && lastSendPreview.check && lastSendPreview.check.allowed === false);
  const needsAck = !!(lastSendPreview && lastSendPreview.requires_privacy_ack);
  const canConfirm = !!lastSendPreview && !blocked && (!needsAck || sendPrivacyAcked) && !sendUnknownOutcome && !sendInFlight;
  btn.disabled = !canConfirm;
  const hint = $("send-confirm-reason");
  if (hint) {
    hint.textContent = canConfirm ? "" : (needsAck && !sendPrivacyAcked ? "Tick the acknowledgement box above to confirm." : hint.textContent);
  }
}
let mixConfirmRefreshing = false;
/** Inline notice shown beside Confirm after a stale-preview refresh. */
let mixConfirmNotice = "";
/** User dismissed the finished/failed Mix status card. */
let mixStatusDismissed = false;
let lastRenderedMixChoice = null;
/** @type {any} */
let lastSendResult = null;
let sendPrivacyAcked = false;
// Easy Send starts on the preferred cleaner pocket until the user picks one.
let sendPocketTouched = false;
let sendInFlight = false;
/** @type {string[] | null} */
let pendingSendUtxoIds = null;
let coinsSendCheckSeq = 0;
let coinsSendAck = null;
/** Mixdepth shown in an open Receive panel (for Sync refresh). */
let lastReceiveMixdepth = 0;
/** Last recent_activity payload, shared by Wallet preview and History. */
let lastActivityView = null;
let historyState = { filter: "all", query: "", sort: { key: "date", dir: "desc" } };
let coinsState = { filter: "all", sort: "recommended", collapsed: {}, search: "", expanded: {}, editingLabel: "" };
coinsState.hideEmpty = loadCoinsHideEmptyPref();
coinsState.sortDirection = null;
let recoverBirthdayState = { choice: "6m", customDate: "", customHeight: "", error: "" };
let rescanBirthdayState = { choice: "6m", customDate: "", customHeight: "", error: "" };
let sendFeeState = { choice: "normal", customSatVb: "" };
let broadcastModalDismissed = false;
let broadcastModalTxid = "";
let broadcastReturnFocusId = "";
let broadcastInerted = [];
let makerFilteredAck = { required: false, checked: false, message: "", previewMessage: "" };
let tumblerWarnings = [];
let tumblerPlanStaleSettings = false;
let tumblerInvalidateInFlight = false;
let orderbookState = { refreshing: false, lastUpdatedAt: null, refreshError: "", sort: null };
let autoMixState = { pace: "standard", targetMixdepth: 4, advanced: {}, advancedOpen: null };
let syncProgressTimer = null;
let syncProgressInFlight = false;
let lastSyncProgress = null;
let contextMenuHandles = [];
let currentWalletView = "dashboard";
/** bumped on lock/switch; async flows capture and drop stale results. */
let walletEpoch = 0;
let lastAppliedScreen = null;
let mixPollSeq = 0, mixPollInFlight = false;
let tumblerPollSeq = 0, tumblerPollInFlight = false;
let coinsRefreshSeq = 0, coinsRefreshInFlight = false;
let coinsRefreshDone = null;
let activitySeq = 0, activityInFlight = false;
let receiveSeq = 0, receiveInFlight = false;
let orderbookSeq = 0;
let loadingGeneration = 0;
let sendUnknownOutcome = false;
let mixDestAcked = false;
let tumblerDestAcked = false;
let makerActionInFlight = false;
let makerRefreshSeq = 0;
let activityStaleError = "";
let coinsStaleError = "";
let makerStaleError = "";
let detailsReturnFocus = null;
function epochNow() { return walletEpoch; }
function epochStale(epoch) { return epoch !== walletEpoch; }
function isCommandMissingError(e) {
  const t = errText(e).toLowerCase();
  const code = e && typeof e === "object" ? String(e.code || "").toLowerCase() : "";
  return code === "command_not_found" || code === "unknown_command" ||
    /command .*not found|unknown command|not implemented|no such command/.test(t);
}
function isUnknownSendOutcome(e) {
  if (!e) return false;
  const code = typeof e === "object" ? String(e.code || e.kind || "").toLowerCase() : "";
  const t = errText(e).toLowerCase();
  return e.unknown_outcome === true || e.outcome_unknown === true ||
    /unknown.?outcome|outcome.?unknown|broadcast.?unknown|ambiguous/.test(code) ||
    /outcome unknown|may have been broadcast|do not resend|broadcast outcome/.test(t);
}
function confirmClearnet(what) {
  return window.confirm(what + " opens in your default browser outside Tor (clearnet). " +
    "The site and your network can see the request. Continue?");
}
async function openTxInExplorer(txid) {
  if (!/^[0-9a-fA-F]{64}$/.test(String(txid || ""))) return;
  if (!confirmClearnet("Opening this transaction in the block explorer")) return;
  await call("open_tx_in_explorer", { txid: String(txid) });
}
function showUnlockedError(msg) {
  let el = $("unlocked-error");
  if (!el) {
    el = document.createElement("div");
    el.id = "unlocked-error"; el.className = "form-error unlocked-error";
    el.setAttribute("role", "alert");
    const main = document.querySelector(".shell-main") || document.body;
    main.insertBefore(el, main.firstChild);
  }
  el.textContent = msg || "";
  el.classList.toggle("hidden", !msg);
}

function $(id) { return document.getElementById(id); }

/** Shown-once / revealed seed phrases hide themselves after this long. */
const MNEMONIC_ONCE_HIDE_MS = 120000;
const RECOVERY_REVEAL_HIDE_MS = 60000;
/** Idle auto-lock (UI side). The backend lock_wallet call is what actually
 * locks; a backend-side idle lock is still needed because this timer only
 * runs while the WebView is alive. Deferred while a Mix/Maker/Send or the
 * startup sync is in flight so it cannot kill a CoinJoin mid-round. */
const AUTO_LOCK_IDLE_MS = 15 * 60 * 1000;
let mnemonicHideTimer = null;
let recoveryHideTimer = null;
let autoLockTimer = null;
let lastActivityAt = Date.now();
let walletUnlockedUi = false;


// ----- Recovery phrase clipboard and screen-capture protection -------------
const SENSITIVE_CLIPBOARD_MS = 45000;
let sensitiveClipboard = null;
let clipboardQueue = Promise.resolve();
let screenProtectionDesired = false;
let screenProtectionActive = false;
let screenProtectionPending = 0;
let screenProtectionQueue = Promise.resolve();
let screenProtectionRevision = 0;

function queueClipboardOperation(fn) {
  const next = clipboardQueue.then(fn, fn);
  clipboardQueue = next.catch(() => {});
  return next;
}

function trackNativeSensitiveClipboard(text) {
  if (!invoke) return Promise.resolve();
  return Promise.resolve()
    .then(() => invoke("track_sensitive_clipboard", { text: text || null }))
    .catch(() => {});
}

function removeSensitiveClipboardNotes() {
  document.querySelectorAll(".sensitive-clipboard-note").forEach((el) => {
    if (el.remove) el.remove();
  });
}

function forgetSensitiveClipboard() {
  if (sensitiveClipboard && sensitiveClipboard.timer) {
    clearTimeout(sensitiveClipboard.timer);
  }
  const had = !!sensitiveClipboard;
  sensitiveClipboard = null;
  removeSensitiveClipboardNotes();
  if (had) queueClipboardOperation(() => trackNativeSensitiveClipboard(null));
}

function showSensitiveClipboardNote(anchor, message) {
  removeSensitiveClipboardNotes();
  if (!anchor || !document.createElement) return;
  // A copy may finish after the one-time recovery screen has been cleared.
  if (anchor.id === "mnemonic-once" && anchor.classList && anchor.classList.contains("hidden")) return;
  let host = anchor;
  if (anchor.id === "recover-phrase") {
    const row = anchor.parentElement || anchor;
    host = row.parentElement || row;
  }
  if (anchor.id === "recovery-phrase-words") host = $("recovery-phrase-reveal") || anchor;
  const note = document.createElement("p");
  note.className = "hint sensitive-clipboard-note";
  note.setAttribute("role", "status");
  note.textContent = message;
  const words = anchor.id === "mnemonic-once" && anchor.querySelector
    ? anchor.querySelector(".mnemonic-words")
    : anchor.id === "recovery-phrase-words" ? anchor : null;
  if (words && words.parentElement === host && words.nextSibling && host.insertBefore) {
    host.insertBefore(note, words.nextSibling);
  } else if (host.appendChild) {
    host.appendChild(note);
  }
}

/** Clear only if the clipboard still holds this secret. Never clear blindly. */
async function clearSensitiveClipboardIfUnchanged(text) {
  if (invoke) {
    try {
      const native = await invoke("clear_sensitive_clipboard", { expected: text });
      if (native === true || native === false) return native;
    } catch (_) {
      // Fall back to the web clipboard; still compare before clearing.
    }
  }
  if (!navigator.clipboard || !navigator.clipboard.readText || !navigator.clipboard.writeText) {
    throw new Error("clipboard unavailable");
  }
  const now = await navigator.clipboard.readText();
  if (now === text) {
    await navigator.clipboard.writeText("");
    return true;
  }
  return false;
}

function clearPendingSensitiveClipboard() {
  const entry = sensitiveClipboard;
  if (!entry) return Promise.resolve(false);
  if (entry.timer) clearTimeout(entry.timer);
  entry.timer = null;
  return queueClipboardOperation(async () => {
    // A later copy replaced or cancelled this entry.
    if (sensitiveClipboard !== entry) return false;
    try {
      const cleared = await clearSensitiveClipboardIfUnchanged(entry.text);
      if (sensitiveClipboard === entry) {
        sensitiveClipboard = null;
        removeSensitiveClipboardNotes();
      }
      await trackNativeSensitiveClipboard(sensitiveClipboard ? sensitiveClipboard.text : null);
      return cleared;
    } catch (_) {
      // Clipboard may be busy or unreadable while the window is unfocused.
      // Keep the conditional clear pending; never overwrite unknown content.
      if (sensitiveClipboard === entry) {
        entry.expired = true;
        if (entry.retries < 3) {
          entry.retries += 1;
          entry.timer = setTimeout(() => { clearPendingSensitiveClipboard(); }, 5000);
        }
      }
      return false;
    }
  });
}

function scheduleSensitiveClipboardClear(text, anchor) {
  const value = String(text == null ? "" : text);
  if (!value) return;
  if (sensitiveClipboard && sensitiveClipboard.timer) clearTimeout(sensitiveClipboard.timer);
  const entry = { text: value, timer: null, retries: 0, expired: false };
  sensitiveClipboard = entry;
  entry.timer = setTimeout(() => {
    if (sensitiveClipboard === entry) clearPendingSensitiveClipboard();
  }, SENSITIVE_CLIPBOARD_MS);
  queueClipboardOperation(() => trackNativeSensitiveClipboard(value));
  showSensitiveClipboardNote(anchor, "Copied — clipboard will auto-clear in 45s.");
}

function sensitiveCopySource(ev) {
  const target = ev && ev.target;
  const selector = "#mnemonic-once, #recovery-phrase-words, #recover-phrase, [data-sensitive-copy]";
  if (target && (target.id === "recover-phrase" ||
      ((target.tagName === "INPUT" || target.tagName === "TEXTAREA") &&
       target.closest && target.closest(selector)))) {
    let text = "";
    try {
      const value = String(target.value || "");
      text = typeof target.selectionStart === "number"
        ? value.slice(target.selectionStart, target.selectionEnd) : "";
    } catch (_) {}
    return { container: target, text: text, input: true };
  }
  const selection = typeof window.getSelection === "function" ? window.getSelection()
    : typeof document.getSelection === "function" ? document.getSelection() : null;
  const text = selection ? String(selection.toString() || "") : "";
  if (!text) return null;
  const containers = Array.from(document.querySelectorAll(selector));
  for (const container of containers) {
    let intersects = !!(target && target.closest && target.closest(selector) === container);
    if (!intersects && selection.rangeCount) {
      for (let i = 0; i < selection.rangeCount; i++) {
        try {
          const range = selection.getRangeAt(i);
          if (range.intersectsNode && range.intersectsNode(container)) intersects = true;
        } catch (_) {}
      }
    }
    if (intersects) return { container: container, text: text, input: false };
  }
  return { container: null, text: text, input: false };
}

function handleSecretCopyEvent(ev) {
  if (!ev || ev.defaultPrevented) return;
  const source = sensitiveCopySource(ev);
  if (!source) return;
  if (source.container) {
    if (!source.text) return;
    if (ev.type === "cut" && !source.input) return;
    if (ev.clipboardData && typeof ev.clipboardData.setData === "function") {
      // Plain text only, and exactly the text the timer will compare against.
      ev.clipboardData.setData("text/plain", source.text);
      ev.preventDefault();
      if (ev.type === "cut" && source.input) {
        const input = source.container;
        if (!input.readOnly && !input.disabled) {
          const start = input.selectionStart, end = input.selectionEnd;
          input.value = input.value.slice(0, start) + input.value.slice(end);
          if (input.setSelectionRange) input.setSelectionRange(start, start);
        }
      }
    }
    let copiedText = source.text;
    if (source.container.id === "mnemonic-once" && ev.clipboardData &&
        typeof ev.clipboardData.setData === "function") {
      const words = source.container.querySelector(".mnemonic-words");
      const selection = typeof window.getSelection === "function" ? window.getSelection() : null;
      if (words && selection && selection.rangeCount) {
        const range = selection.getRangeAt(0);
        const contains = (node) => !!node && (node === words || (words.contains && words.contains(node)));
        if (contains(range.startContainer) && contains(range.endContainer)) {
          copiedText = source.text.trim().replace(/\s+/g, " ");
          if (copiedText) ev.clipboardData.setData("text/plain", copiedText);
          else copiedText = source.text;
        }
      }
    }
    scheduleSensitiveClipboardClear(copiedText, source.container);
  } else if (source.text && sensitiveClipboard) {
    // The user copied ordinary content, which must remain available.
    forgetSensitiveClipboard();
  }
}

async function writeClipboardText(text) {
  if (navigator.clipboard && navigator.clipboard.writeText) {
    await navigator.clipboard.writeText(text);
  } else {
    const ta = document.createElement("textarea");
    ta.value = text;
    document.body.appendChild(ta);
    ta.select();
    document.execCommand("copy");
    ta.remove();
  }
}

function secretElementShown(el) {
  if (!el) return false;
  let node = el;
  while (node) {
    if (node.hidden || (node.classList && node.classList.contains("hidden"))) return false;
    node = node.parentElement || null;
  }
  return true;
}

function visibleSecretContainers() {
  const out = [];
  const once = $("mnemonic-once");
  if (secretElementShown(once)) {
    const words = once.querySelector && once.querySelector(".mnemonic-words");
    if (words && String(words.textContent || "").trim()) out.push(once);
  }
  const reveal = $("recovery-phrase-reveal");
  const words = $("recovery-phrase-words");
  if (secretElementShown(reveal) && words &&
      (words.firstChild || String(words.textContent || "").trim())) {
    out.push(reveal);
  }
  const recover = $("recover-phrase");
  if (recover && recover.type === "text" && secretElementShown(recover)) {
    const row = recover.parentElement || recover;
    out.push(row.parentElement || row);
  }
  return out;
}

function renderScreenProtectionBadges() {
  const containers = screenProtectionActive ? visibleSecretContainers() : [];
  document.querySelectorAll(".screen-capture-badge").forEach((badge) => {
    if (!containers.includes(badge.parentElement) && badge.remove) badge.remove();
  });
  containers.forEach((container) => {
    const existing = container.querySelector && container.querySelector(".screen-capture-badge");
    if (existing) return;
    const badge = document.createElement("span");
    badge.className = "screen-capture-badge hint";
    badge.setAttribute("role", "status");
    badge.textContent = "Screen-capture protection active";
    const words = container.id === "mnemonic-once" ? container.querySelector(".mnemonic-words")
      : container.id === "recovery-phrase-reveal" ? $("recovery-phrase-words") : null;
    if (words && words.parentElement === container && container.insertBefore) {
      container.insertBefore(badge, words);
    } else {
      container.appendChild(badge);
    }
  });
}

/** Serialize native changes so a slow enable can never undo a later disable. */
function syncScreenCaptureProtection() {
  const desired = screenProtectionPending > 0 || visibleSecretContainers().length > 0;
  if (desired === screenProtectionDesired) {
    renderScreenProtectionBadges();
    return screenProtectionQueue;
  }
  screenProtectionDesired = desired;
  const revision = ++screenProtectionRevision;
  if (!desired) {
    screenProtectionActive = false;
    renderScreenProtectionBadges();
  }
  screenProtectionQueue = screenProtectionQueue.then(async () => {
    let active = false;
    try {
      if (invoke) {
        active = (await invoke("set_screen_capture_protection", { enabled: desired })) === true;
      }
    } catch (_) {
      active = false; // Unsupported protection must not interrupt the wallet.
    }
    if (revision === screenProtectionRevision) {
      screenProtectionActive = desired && active;
      renderScreenProtectionBadges();
    }
  }).catch(() => {});
  return screenProtectionQueue;
}

/** Enable protection before fetching a phrase that will be displayed. */
async function beginSecretReveal() {
  screenProtectionPending += 1;
  await syncScreenCaptureProtection();
  let ended = false;
  return function endSecretReveal() {
    if (ended) return;
    ended = true;
    screenProtectionPending = Math.max(0, screenProtectionPending - 1);
    syncScreenCaptureProtection();
  };
}

function endSensitiveSession() {
  const cleared = clearPendingSensitiveClipboard();
  syncScreenCaptureProtection();
  return cleared;
}

let secretProtectionBound = false;
function bindSecretProtection() {
  if (secretProtectionBound) return;
  secretProtectionBound = true;
  document.addEventListener("copy", handleSecretCopyEvent);
  document.addEventListener("cut", handleSecretCopyEvent);
  window.addEventListener("pagehide", () => {
    clearMnemonicOnce();
    hideRecoveryPhrase();
    endSensitiveSession();
  });
  window.addEventListener("focus", () => {
    if (sensitiveClipboard && sensitiveClipboard.expired) clearPendingSensitiveClipboard();
  });
  window.velumWindowClosed = () => {
    clearMnemonicOnce();
    hideRecoveryPhrase();
    const recover = $("recover-phrase");
    if (recover && recover.type === "text") {
      recover.type = "password";
      const btn = $("btn-recover-phrase-toggle");
      if (btn) {
        btn.textContent = "Show";
        btn.setAttribute("aria-pressed", "false");
        btn.setAttribute("aria-label", "Show recovery phrase");
      }
    }
    endSensitiveSession();
  };
  // Catch any other navigation that hides a parent of a seed screen.
  if (typeof MutationObserver === "function" && document.body) {
    const observer = new MutationObserver(() => {
      const desired = screenProtectionPending > 0 || visibleSecretContainers().length > 0;
      if (desired !== screenProtectionDesired) syncScreenCaptureProtection();
    });
    observer.observe(document.body, {
      subtree: true, childList: true, attributes: true,
      attributeFilter: ["class", "hidden", "type"],
    });
  }
}

/** Bind every [data-copy] button under root. Only sensitive copies auto-clear. */
function bindCopyButtons(root) {
  const scope = root && root.querySelectorAll ? root : document;
  scope.querySelectorAll("[data-copy]").forEach((btn) => {
    if (btn.dataset && btn.dataset.copyBound) return;
    if (btn.dataset) btn.dataset.copyBound = "1";
    btn.onclick = async (ev) => {
      // Copy buttons can sit inside a coin-select label; never toggle it.
      if (ev) { ev.preventDefault(); ev.stopPropagation(); }
      const text = btn.getAttribute("data-copy") || "";
      if (!text) return;
      const original = btn.textContent;
      const sensitive = btn.getAttribute("data-copy-sensitive") === "true" ||
        !!(btn.closest && btn.closest("#mnemonic-once, #recovery-phrase-reveal, [data-sensitive-copy]"));
      try {
        await copyTextToClipboardOrThrow(text, sensitive, btn);
        btn.textContent = "Copied";
        setTimeout(() => { btn.textContent = original; }, 1200);
      } catch (_) {
        btn.textContent = "Copy failed";
        setTimeout(() => { btn.textContent = original; }, 1600);
      }
    };
  });
}

function copyTextToClipboardOrThrow(text, sensitive, anchor) {
  return queueClipboardOperation(async () => {
    let copiedNatively = false;
    if (sensitive && invoke) {
      try {
        const res = await invoke("copy_sensitive_clipboard", { text });
        if (res === true) copiedNatively = true;
      } catch (_) {
        // Fall back to web clipboard if native helper is unavailable.
      }
    }
    if (!copiedNatively) {
      await writeClipboardText(text);
    }
    if (sensitive) {
      scheduleSensitiveClipboardClear(text, anchor);
    } else {
      forgetSensitiveClipboard();
    }
  });
}

/** Clickable txids open through the validated backend explorer command. */
function bindTxidLinks(root) {
  const scope = root && root.querySelectorAll ? root : document;
  scope.querySelectorAll("[data-open-txid]").forEach((btn) => {
    if (btn.dataset && btn.dataset.txidBound) return;
    if (btn.dataset) btn.dataset.txidBound = "1";
    btn.onclick = async (ev) => {
      if (ev) { ev.preventDefault(); ev.stopPropagation(); }
      const txid = btn.getAttribute("data-open-txid") || "";
      // Invalid ids never become links; double-check before any IPC.
      if (!/^[0-9a-fA-F]{64}$/.test(txid)) return;
      try {
        await openTxInExplorer(txid);
      } catch (e) {
        window.alert("Could not open the explorer: " + errText(e));
      }
    };
  });
}

/** Copy text. Receiving addresses and other ordinary content stay on the clipboard. */
async function copyTextToClipboard(text, sensitive = false, anchor = null) {
  const value = String(text == null ? "" : text);
  if (!value) return false;
  try {
    await copyTextToClipboardOrThrow(value, sensitive === true, anchor);
    return true;
  } catch (_) {
    return false;
  }
}

function closeAllContextMenus() {
  contextMenuHandles.forEach((h) => { try { h.close(); } catch (_) {} });
}

/** Small dismissible details dialog for coin / activity rows. */
function setInert(el, on) {
  if (!el) return;
  try { el.inert = !!on; } catch (_) {}
  if (on) el.setAttribute("inert", ""); else el.removeAttribute("inert");
}
function trapTab(ev, container) {
  if (ev.key !== "Tab" || !container) return;
  const items = Array.from(container.querySelectorAll(
    "button:not([disabled]), input:not([disabled]), select, textarea, a[href], [tabindex]:not([tabindex='-1'])"))
    .filter((el) => !el.classList.contains("hidden"));
  if (!items.length) return;
  const first = items[0], last = items[items.length - 1];
  if (ev.shiftKey && document.activeElement === first) { ev.preventDefault(); last.focus(); }
  else if (!ev.shiftKey && document.activeElement === last) { ev.preventDefault(); first.focus(); }
}
function showDetailsDialog(title, rows) {
  detailsReturnFocus = document.activeElement || null;
  closeDetailsDialog();
  const backdrop = document.createElement("div");
  backdrop.className = "modal-backdrop details-backdrop";
  backdrop.id = "details-backdrop";
  const card = document.createElement("div");
  card.className = "modal-card details-dialog";
  card.setAttribute("role", "dialog");
  card.setAttribute("aria-modal", "true");
  card.setAttribute("aria-label", title);
  let html = "<h2>" + escHtml(title) + "</h2><dl class=\"details-list\">";
  (rows || []).forEach((row) => {
    if (!row || row[1] == null || row[1] === "") return;
    html += "<div class=\"details-row\"><dt>" + escHtml(row[0]) + "</dt><dd>" +
      escHtml(row[1]) + "</dd></div>";
  });
  html += "</dl><div class=\"row compact-row\"><button type=\"button\" id=\"btn-details-close\">Close</button></div>";
  card.innerHTML = html;
  backdrop.appendChild(card);
  backdrop.addEventListener("click", (ev) => {
    if (ev.target === backdrop) closeDetailsDialog();
  });
  document.body.appendChild(backdrop);
  setInert($("wallet-home"), true);
  backdrop.addEventListener("keydown", (ev) => trapTab(ev, card));
  const close = $("btn-details-close");
  if (close) {
    close.onclick = () => closeDetailsDialog();
    close.focus();
  }
}

function closeDetailsDialog() {
  const el = $("details-backdrop");
  if (el && el.parentNode) el.parentNode.removeChild(el);
  setInert($("wallet-home"), false);
  if (detailsReturnFocus && typeof detailsReturnFocus.focus === "function" &&
      document.contains && document.contains(detailsReturnFocus)) {
    try { detailsReturnFocus.focus(); } catch (_) {}
  }
  detailsReturnFocus = null;
}

function findCoinByUtxo(utxo) {
  for (const group of (lastCoinsView && lastCoinsView.mixdepths) || []) {
    for (const c of group.coins || []) {
      if (String(c.utxo) === String(utxo)) return { coin: c, mixdepth: group.mixdepth };
    }
  }
  return null;
}

function openSendFromPocket(mixdepth, utxo) {
  pendingSendUtxoIds = utxo ? [utxo] : null;
  document.querySelectorAll(".coin-check").forEach((el) => {
    el.checked = !!utxo && el.getAttribute("data-utxo") === utxo;
  });
  expertPrivacyAcked = false;
  invalidateSendPreview();
  showWalletView("dashboard");
  openSendPanel();
  sendPocketTouched = true;
  if ($("send-mixdepth")) $("send-mixdepth").value = String(Number(mixdepth) || 0);
  paintSendPanel();
}

async function freezeOrUnfreezeCoin(utxo, freeze) {
  if (!utxo) return;
  const epoch = walletEpoch;
  try {
    const note = await call(freeze ? "freeze_coin" : "unfreeze_coin", { utxo: utxo });
    if (epoch !== walletEpoch) return;
    cancelCoinsSendCheck();
    if ($("spend-check-result")) $("spend-check-result").innerHTML = "";
    invalidateSendPreview();
    await refreshCoinsAfterChange();
    if (epoch === walletEpoch && $("coins-error") && !$("coins-error").innerHTML) {
      $("coins-error").textContent = String(note || (freeze ? "Frozen." : "Unfrozen."));
    }
  } catch (e) {
    if (epoch !== walletEpoch) return;
    if ($("coins-error")) {
      showError("coins-error", e);
      revealCoinsFeedback("coins-error");
    } else window.alert(errText(e));
  }
}

/** Every context-menu action from context-menu.js, wired to real flows. */
async function handleContextMenuAction(action, data) {
  data = data || {};
  const md = Number(data.mixdepth || 0);
  const utxo = data.utxo || "";
  const txid = data.txid || (utxo ? String(utxo).split(":")[0] : "");
  switch (action) {
    case "mix-from-pocket":
    case "mix-pocket":
      openMixPanel(md);
      break;
    case "send-this-coin":
      if (utxo && currentWalletView === "mixdepths") {
        cancelCoinsSendCheck();
        pendingSendUtxoIds = null;
        document.querySelectorAll(".coin-check").forEach((el) => {
          el.checked = el.getAttribute("data-utxo") === utxo;
        });
        expertPrivacyAcked = false;
        invalidateSendPreview();
        paintCombineBar();
        await openSendForSelectedCoins();
      } else {
        openSendFromPocket(md, utxo);
      }
      break;
    case "send-from-pocket":
    case "send-pocket":
      openSendFromPocket(md, null);
      break;
    case "freeze-coin":
      await freezeOrUnfreezeCoin(utxo, true);
      break;
    case "unfreeze-coin":
      await freezeOrUnfreezeCoin(utxo, false);
      break;
    case "copy-address":
    case "copy-txid":
    case "copy-amount":
      if (!(await copyTextToClipboard(data.copy || ""))) window.alert("Copy failed — select and copy it manually.");
      break;
    case "open-txid-explorer":
      if (/^[0-9a-fA-F]{64}$/.test(String(txid))) {
        try {
          await openTxInExplorer(String(txid));
        } catch (e) {
          window.alert("Could not open the explorer: " + errText(e));
        }
      }
      break;
    case "receive-pocket":
      showWalletView("dashboard");
      await showCurrentReceive(md);
      break;
    case "new-address":
      await newReceiveFor(md);
      break;
    case "view-coin-details": {
      const found = findCoinByUtxo(utxo);
      const c = found ? found.coin : {};
      showDetailsDialog("Coin details", [
        ["Pocket", found ? String(found.mixdepth) : String(md)],
        ["Amount", c.value_sats != null ? Number(c.value_sats).toLocaleString("en-US") + " sats" : ""],
        ["Confirmations", c.confirmations != null ? String(c.confirmations) : ""],
        ["Frozen", c.frozen ? "Yes" : "No"],
        ["Address", c.address || data.address || ""],
        ["Outpoint", utxo],
        ["Derivation path", c.derivation_path || ""],
      ]);
      break;
    }
    case "view-activity-details": {
      const items = (lastActivityView && lastActivityView.items) || [];
      const it = items.find((x) => String(x.txid || "") === String(txid)) || {};
      const pockets = Array.isArray(it.mixdepths) ? it.mixdepths.join(", ") : "";
      showDetailsDialog("Transaction details", [
        ["Type", it.direction || ""],
        ["Amount", it.amount_sats != null
          ? Math.abs(Number(it.amount_sats) || 0).toLocaleString("en-US") + " sats" : ""],
        ["Confirmations", it.confirmations != null ? String(it.confirmations) : ""],
        ["Block", it.height ? Number(it.height).toLocaleString("en-US") : ""],
        ["Pocket(s)", pockets],
        ["Fee", it.fee_sats != null ? Number(it.fee_sats).toLocaleString("en-US") + " sats" : ""],
        ["Transaction ID", txid],
      ]);
      break;
    }
    default:
      break;
  }
}

/** Attach context menus once to the persistent Coins/Activity/History roots. */
function attachAllContextMenus() {
  if (!window.ContextMenu || contextMenuHandles.length) return;
  ["coins-list", "activity-preview", "history-root", "activity-full"].forEach((id) => {
    const root = $(id);
    if (!root) return;
    contextMenuHandles.push(ContextMenu.attachContextMenus(root, {
      onAction: (action, data) => { handleContextMenuAction(action, data).catch(() => {}); },
    }));
  });
}

/** Birthday picker state -> backend BirthdayChoice object. */
function birthdayPayload(state) {
  const choice = state && state.choice;
  if (choice === "7d") return { kind: "last_7_days" };
  if (choice === "30d") return { kind: "last_30_days" };
  if (choice === "full") return { kind: "full_history" };
  if (choice === "custom") {
    const height = String(state.customHeight || "").trim();
    if (height) return { kind: "custom_height", height: Number(height) };
    return { kind: "custom_date", date: String(state.customDate || "").trim() };
  }
  return { kind: "last_6_months" };
}

function readBirthdayInputs(prefix, state) {
  const dateEl = $(prefix + "-birthday-date");
  const heightEl = $(prefix + "-birthday-height");
  if (dateEl) state.customDate = dateEl.value;
  if (heightEl) state.customHeight = heightEl.value;
  const checked = document.querySelector(
    "input[name=\"" + prefix + "-birthday\"]:checked");
  if (checked) state.choice = checked.value;
  return state;
}

function paintBirthdayPicker(rootId, prefix, state, renderFn) {
  const root = $(rootId);
  if (!root || !window.SetupView) return;
  const render = renderFn || SetupView.renderBirthdayPicker;
  root.innerHTML = render({
    choice: state.choice,
    customDate: state.customDate,
    customHeight: state.customHeight,
    mode: currentMode(),
    network: lastSessionStatus && lastSessionStatus.network,
    error: state.error || "",
  }).html;
  root.querySelectorAll("[data-birthday-choice]").forEach((input) => {
    input.addEventListener("change", () => {
      readBirthdayInputs(prefix, state);
      state.choice = input.value;
      state.error = "";
      paintBirthdayPicker(rootId, prefix, state, renderFn);
    });
  });
  root.querySelectorAll("[data-birthday-date], [data-birthday-height]").forEach((input) => {
    input.addEventListener("input", () => readBirthdayInputs(prefix, state));
    input.addEventListener("change", () => readBirthdayInputs(prefix, state));
  });
}

function paintRecoverBirthday() {
  if ($("recover-birthday-date")) readBirthdayInputs("recover", recoverBirthdayState);
  paintBirthdayPicker("recover-birthday-root", "recover", recoverBirthdayState,
    window.SetupView && SetupView.renderBirthdayPicker);
}

function scannedFromHint() {
  const st = lastSessionStatus || {};
  const height = st.birthday_height != null ? Number(st.birthday_height) : null;
  if (st.recovery_scan_pending) {
    return height
      ? "History is being scanned from block " + height.toLocaleString("en-US") +
        ". If older coins are missing, rescan further back once that scan finishes."
      : "A recovery history scan is still pending. If older coins are missing, rescan further back once it finishes.";
  }
  if (height) {
    return "This wallet's history was scanned from block " +
      height.toLocaleString("en-US") + ". Rescanning can only move that start earlier.";
  }
  return "Rescanning can only widen the scanned history, never narrow it.";
}

function paintRescanBirthday() {
  if ($("rescan-birthday-date")) readBirthdayInputs("rescan", rescanBirthdayState);
  paintBirthdayPicker("rescan-birthday-root", "rescan", rescanBirthdayState,
    window.SetupView && SetupView.renderRescanPicker);
  const hint = $("rescan-scanned-from");
  if (hint) hint.textContent = scannedFromHint();
}

async function rescanOlderHistoryFlow() {
  const status = $("rescan-status");
  const btn = $("btn-rescan-older");
  readBirthdayInputs("rescan", rescanBirthdayState);
  const network = lastSessionStatus && lastSessionStatus.network;
  if (window.SetupView) {
    const check = SetupView.validateBirthday({
      choice: rescanBirthdayState.choice,
      customDate: rescanBirthdayState.customDate,
      customHeight: rescanBirthdayState.customHeight,
      network: network,
    });
    if (!check.ok) {
      rescanBirthdayState.error = check.errors[0];
      paintRescanBirthday();
      return;
    }
  }
  rescanBirthdayState.error = "";
  const pwEl = $("rescan-password");
  const password = pwEl ? pwEl.value : "";
  if (!password) {
    if (status) status.textContent = "Enter the wallet password to rescan older history.";
    return;
  }
  if (btn) btn.disabled = true;
  startLoading({
    kind: "sync",
    title: "Syncing the wallet",
    detail: "Scanning further back through blockchain history. This can take a while over Tor — it is not stuck.",
  });
  try {
    const result = await call("rescan_older_history", {
      password: password,
      birthday: birthdayPayload(rescanBirthdayState),
    });
    if (pwEl) pwEl.value = "";
    if (result && result.scan_start_height != null && lastSessionStatus) {
      lastSessionStatus.birthday_height = result.scan_start_height;
      lastSessionStatus.recovery_scan_pending = false;
    }
    if (result && result.report) applySyncReport(result.report);
    try { await refreshCoins(); } catch (_) {}
    try { await renderActivityPlaces(); } catch (_) {}
    paintRescanBirthday();
    if (status) {
      status.textContent = "History rescanned from block " +
        Number(result && result.scan_start_height || 0).toLocaleString("en-US") + ".";
    }
    finishLoading(true, "Wallet is ready", "Older history has been scanned.");
  } catch (e) {
    if (pwEl) pwEl.value = "";
    finishLoading(false, "Rescan did not finish", errText(e));
    if (status) status.textContent = errText(e);
  } finally {
    if (btn) btn.disabled = false;
  }
}

/** Full History tab from the last activity payload. */
function paintHistory() {
  const root = $("history-root");
  if (!root || !window.HistoryView) return;
  const items = (lastActivityView && lastActivityView.items) || [];
  root.innerHTML = HistoryView.renderHistory({
    items: items,
    mode: currentMode(),
    filter: historyState.filter,
    query: historyState.query,
    sort: historyState.sort,
    amountsHidden: amountsHidden,
    staleError: activityStaleError,
  }).html;
  bindCopyButtons(root);
  bindTxidLinks(root);
}

function bindHistoryControls() {
  const root = $("history-root");
  if (!root || root.dataset.historyBound) return;
  root.dataset.historyBound = "1";
  root.addEventListener("click", (ev) => {
    const el = ev.target && ev.target.closest
      ? ev.target.closest("[data-action]") : null;
    if (!el) return;
    const action = el.getAttribute("data-action");
    if (action === "history-filter") {
      historyState.filter = el.getAttribute("data-filter") || "all";
      paintHistory();
    } else if (action === "history-sort") {
      const key = el.getAttribute("data-sort-key") || "date";
      if (historyState.sort.key === key) {
        historyState.sort.dir = historyState.sort.dir === "asc" ? "desc" : "asc";
      } else {
        historyState.sort = { key: key, dir: key === "date" ? "desc" : "asc" };
      }
      paintHistory();
    } else if (action === "history-clear-filters") {
      historyState.filter = "all";
      historyState.query = "";
      paintHistory();
    }
  });
  root.addEventListener("input", (ev) => {
    const el = ev.target;
    if (!el || el.id !== "history-search") return;
    historyState.query = el.value;
    const caret = el.selectionStart;
    paintHistory();
    const next = $("history-search");
    if (next) {
      next.focus();
      try { next.setSelectionRange(caret, caret); } catch (_) {}
    }
  });
}


// ---- Mix reliability helpers (pure; extracted by ux-v3-app tests) ----
// Material fee change after an automatic stale-preview refresh: the
// maker+network(+project) fee total or the amount arriving in the next
// pocket moved by more than max(1000 sats, 1% of the previous value).
// Anything larger must be reviewed and confirmed again by the user.
const MIX_FEE_MATERIAL_ABS_SATS = 1000;
const MIX_FEE_MATERIAL_REL = 0.01;

function mixPreviewFeeTotals(preview) {
  const fees = preview && preview.fees;
  if (!fees) return null;
  const num = (v) => (v == null || !isFinite(Number(v)) ? null : Number(v));
  const maker = num(fees.worst_case_maker_fee_total_sats) != null
    ? num(fees.worst_case_maker_fee_total_sats)
    : num(fees.illustrative_maker_fee_high_sats) != null
      ? num(fees.illustrative_maker_fee_high_sats)
      : num(fees.illustrative_maker_fee_low_sats);
  const network = num(fees.miner_fee_bound_sats);
  const project = num(fees.project_fee_sats) || 0;
  if (maker == null && network == null) return null;
  const totalFees = (maker || 0) + (network || 0) + project;
  const amount = num(fees.amount_sats) != null
    ? num(fees.amount_sats) : num(preview.amount_sats);
  let receive = num(fees.receive_sats) != null
    ? num(fees.receive_sats) : num(preview.receive_sats);
  if (receive == null && amount != null) {
    // Non-sweep: the full amount lands in the next pocket, fees come from
    // change. Sweep: fees are deducted from the swept amount.
    receive = fees.is_sweep || preview.sweep
      ? Math.max(0, amount - totalFees) : amount;
  }
  return { makerSats: maker, networkSats: network, totalFeesSats: totalFees,
           amountSats: amount, receiveSats: receive };
}

function mixFeeChangeIsMaterial(oldPreview, newPreview) {
  const before = mixPreviewFeeTotals(oldPreview);
  const after = mixPreviewFeeTotals(newPreview);
  if (!before || !after) return true;
  const moved = (a, b) => {
    if (a == null || b == null) return a !== b;
    const tolerance = Math.max(
      MIX_FEE_MATERIAL_ABS_SATS, Math.abs(a) * MIX_FEE_MATERIAL_REL);
    return Math.abs(b - a) > tolerance;
  };
  return moved(before.totalFeesSats, after.totalFeesSats) ||
    moved(before.receiveSats, after.receiveSats);
}

/** Exact inline reason shown beside Confirm Mix for every gate cause. */
function mixConfirmReasonText(reason, ctx) {
  ctx = ctx || {};
  const makers = ctx.makers != null ? ctx.makers : 4;
  switch (reason) {
    case "password_empty": return "Enter your wallet password to confirm.";
    case "preview_required": return "Preview fees first, then confirm.";
    case "preview_stale":
      return "Settings changed since the preview — Confirm will refresh the fees first.";
    case "thin_orderbook":
      return "Not enough makers available (need " + makers + ", found " +
        (ctx.found != null ? ctx.found : 0) + ").";
    case "amount_below_minimum":
      return "Amount is below the minimum" +
        (ctx.minSats != null ? " (" + Number(ctx.minSats).toLocaleString("en-US") + " sats)" : "") +
        " for the makers available.";
    case "amount_invalid": return "Enter a valid Mix amount first.";
    case "ack_required":
      return "Tick the maker-count confirmation box to confirm.";
    case "dest_ack_required":
      return "Tick the destination warning box (final pocket mixes into Pocket 0) to confirm.";
    case "in_flight": return "Working — please wait for the current step to finish.";
    case "services_not_ready":
      return "Waiting for Tor, Neutrino, and JoinMarket to finish loading.";
    case "mix_running": return "A Mix is already running.";
    case "tumbler_running": return "Auto-Mix is running — stop it before a Single Mix.";
    case "maker_running": return "A Maker Offer is running — stop it before Mix.";
    default: return "Ready to confirm.";
  }
}

/**
 * Capture a password field's value + focus/caret so a repaint can restore
 * them. The value lives only in this transient object during the repaint;
 * it is never logged or stored.
 */
function captureSecretFieldState(el, activeEl) {
  if (!el) return null;
  const focused = !!activeEl && activeEl === el;
  return {
    value: el.value || "",
    focused: focused,
    selectionStart: focused && typeof el.selectionStart === "number"
      ? el.selectionStart : null,
    selectionEnd: focused && typeof el.selectionEnd === "number"
      ? el.selectionEnd : null,
  };
}

function restoreSecretFieldState(el, saved) {
  if (!el || !saved) return;
  el.value = saved.value || "";
  if (saved.focused && typeof el.focus === "function") {
    el.focus();
    if (saved.selectionStart != null &&
        typeof el.setSelectionRange === "function") {
      try {
        el.setSelectionRange(saved.selectionStart,
          saved.selectionEnd != null ? saved.selectionEnd : saved.selectionStart);
      } catch (_) {}
    }
  }
}
// ---- end Mix reliability helpers ----

function loadCoinsHideEmptyPref() {
  try {
    if (window.UiPrefs && typeof UiPrefs.getCoinsHideEmpty === "function") {
      return !!UiPrefs.getCoinsHideEmpty();
    }
    return typeof localStorage !== "undefined" && !!localStorage &&
      localStorage.getItem("privacyWallet.coinsHideEmpty") === "on";
  } catch (_) {
    return false;
  }
}

function saveCoinsHideEmptyPref(on) {
  try {
    if (window.UiPrefs && typeof UiPrefs.setCoinsHideEmpty === "function") {
      UiPrefs.setCoinsHideEmpty(!!on);
    } else if (typeof localStorage !== "undefined" && localStorage) {
      localStorage.setItem("privacyWallet.coinsHideEmpty", on ? "on" : "off");
    }
  } catch (_) {}
}

function loadCoinLabels() {
  const cache = (typeof coinLabelsCache !== "undefined" && coinLabelsCache)
    ? coinLabelsCache
    : (loadCoinLabels._cache || (loadCoinLabels._cache = {}));
  return Object.assign({}, cache);
}

async function syncCoinLabelsFromBackend(epoch) {
  if (typeof invoke === "undefined" || !invoke) return;
  try {
    let legacy = null;
    try {
      if (typeof localStorage !== "undefined" && localStorage) {
        const raw = localStorage.getItem("privacyWallet.coinLabels");
        if (raw) {
          const parsed = JSON.parse(raw);
          if (parsed && typeof parsed === "object") legacy = parsed;
        }
      }
    } catch (_) {}

    let map;
    if (legacy && Object.keys(legacy).length > 0) {
      map = await invoke("import_coin_labels", { labels: legacy });
      try {
        if (typeof localStorage !== "undefined" && localStorage) {
          localStorage.removeItem("privacyWallet.coinLabels");
        }
      } catch (_) {}
    } else {
      map = await invoke("get_coin_labels");
      try {
        if (typeof localStorage !== "undefined" && localStorage) {
          localStorage.removeItem("privacyWallet.coinLabels");
        }
      } catch (_) {}
    }
    if (epoch !== undefined && epochStale(epoch)) return;
    coinLabelsCache = (map && typeof map === "object") ? map : {};
    loadCoinLabels._cache = coinLabelsCache;
    coinLabelsLoaded = true;
  } catch (_) {}
}

function saveCoinLabel(utxo, label) {
  if (!utxo) return;
  const cache = (typeof coinLabelsCache !== "undefined" && coinLabelsCache)
    ? coinLabelsCache
    : (loadCoinLabels._cache || (loadCoinLabels._cache = {}));
  const clean = String(label || "").trim().slice(0, 80);
  if (clean) cache[utxo] = clean;
  else delete cache[utxo];
  if (typeof coinLabelsLoaded !== "undefined") coinLabelsLoaded = true;
  if (typeof invoke !== "undefined" && invoke) {
    const epoch = typeof walletEpoch !== "undefined" ? walletEpoch : undefined;
    Promise.resolve()
      .then(() => invoke("set_coin_label", { utxo, label: clean }))
      .then((map) => {
        if (typeof walletEpoch !== "undefined" && epoch !== walletEpoch) return;
        if (map && typeof map === "object") {
          coinLabelsCache = map;
          loadCoinLabels._cache = map;
        }
      })
      .catch((e) => {
        if (typeof walletEpoch !== "undefined" && epoch !== walletEpoch) return;
        if ($("coins-error")) {
          showError("coins-error", e);
          revealCoinsFeedback("coins-error");
        }
      });
  }
}

/** Coins list paint preserving selection, search focus, + toolbar state. */
function paintCoinsList(view) {
  if (!window.CoinsView || !$("coins-list")) return;
  const keptSelection = Array.from(document.querySelectorAll(".coin-check:checked")).map(
    (el) => el.getAttribute("data-utxo")
  );
  const activeEl = document.activeElement;
  const restoreSearch = activeEl && activeEl.id === "coins-search"
    ? { start: activeEl.selectionStart, end: activeEl.selectionEnd }
    : null;
  const previousLabel = $("coins-label-input");
  const labelDraft = previousLabel && coinsState.editingLabel &&
      previousLabel.getAttribute("data-utxo") === coinsState.editingLabel
    ? {
        value: previousLabel.value,
        start: previousLabel.selectionStart,
        end: previousLabel.selectionEnd,
        focused: activeEl === previousLabel,
      }
    : null;
  const renderer = typeof CoinsView.renderCoinsTab === "function"
    ? CoinsView.renderCoinsTab
    : CoinsView.renderCoinList;
  $("coins-list").innerHTML = renderer(view, {
    mode: currentMode(),
    filter: coinsState.filter,
    sort: coinsState.sort,
    sortDirection: coinsState.sortDirection,
    hideEmpty: !!coinsState.hideEmpty,
    collapsed: coinsState.collapsed,
    search: coinsState.search || "",
    expanded: coinsState.expanded || {},
    editingLabel: coinsState.editingLabel || "",
    labels: loadCoinLabels(),
    selected: keptSelection.filter(Boolean).map(String),
  }).html;
  if (keptSelection.length) {
    const keep = new Set(keptSelection.filter(Boolean).map(String));
    document.querySelectorAll(".coin-check").forEach((el) => {
      if (keep.has(String(el.getAttribute("data-utxo") || ""))) el.checked = true;
    });
  }
  if (labelDraft && $("coins-label-input")) {
    const inp = $("coins-label-input");
    inp.value = labelDraft.value;
    if (labelDraft.focused) {
      inp.focus();
      if (labelDraft.start != null && typeof inp.setSelectionRange === "function") {
        try { inp.setSelectionRange(labelDraft.start, labelDraft.end); } catch (_) {}
      }
    }
  }
  if (restoreSearch && $("coins-search")) {
    const inp = $("coins-search");
    inp.focus();
    if (restoreSearch.start != null && typeof inp.setSelectionRange === "function") {
      try { inp.setSelectionRange(restoreSearch.start, restoreSearch.end); } catch (_) {}
    }
  } else if (!labelDraft && coinsState.editingLabel && $("coins-label-input")) {
    $("coins-label-input").focus();
  }
  bindCoinActions();
  bindCoinSelectionGuards();
  paintCombineBar();
  bindTxidLinks(document);
}

function handleCoinLabelAction(ev, el) {
  ev.stopPropagation();
  const action = el.getAttribute("data-action");
  const utxo = el.getAttribute("data-utxo");
  if (action === "edit-coin-label") {
    if (!utxo) return;
    // Edit directly in the label cell without changing the detail drawer.
    coinsState.editingLabel = utxo;
    if (lastCoinsView) paintCoinsList(lastCoinsView);
    const inp = $("coins-label-input");
    if (inp) inp.focus();
    return;
  }
  if (action === "save-coin-label") {
    const inp = $("coins-label-input");
    if (utxo && inp) saveCoinLabel(utxo, inp.value);
  }
  coinsState.editingLabel = "";
  if (lastCoinsView) paintCoinsList(lastCoinsView);
}

function bindCoinLabelActions() {
  const root = $("coins-list");
  if (!root || typeof root.querySelectorAll !== "function") return;
  root.querySelectorAll(
    '[data-action="edit-coin-label"], [data-action="save-coin-label"], [data-action="cancel-coin-label"]'
  ).forEach((el) => {
    el.onclick = (ev) => handleCoinLabelAction(ev, el);
  });
  root.querySelectorAll(".coins-label-editor").forEach((editor) => {
    editor.onclick = (ev) => ev.stopPropagation();
  });
}

function bindCoinsToolbar() {
  const root = $("coins-list");
  if (!root || root.dataset.coinsToolbarBound) return;
  root.dataset.coinsToolbarBound = "1";
  root.addEventListener("click", (ev) => {
    const el = ev.target && ev.target.closest
      ? ev.target.closest("[data-action]") : null;
    if (!el) return;
    const action = el.getAttribute("data-action");
    if (action === "coins-filter") {
      coinsState.filter = el.getAttribute("data-filter") || "all";
      if (lastCoinsView) paintCoinsList(lastCoinsView);
    } else if (action === "toggle-pocket-collapse") {
      const md = el.getAttribute("data-mixdepth");
      coinsState.collapsed[md] = !coinsState.collapsed[md];
      if (lastCoinsView) paintCoinsList(lastCoinsView);
    } else if (action === "coins-sort-header") {
      const key = el.getAttribute("data-sort");
      if (["amount", "confirmations", "status", "label"].includes(key)) {
        // Second click on the active header reverses direction; the
        // header carries both its default and next direction.
        coinsState.sortDirection = coinsState.sort === key
          ? (el.getAttribute("data-next-direction") || coinsState.sortDirection)
          : (el.getAttribute("data-sort-direction") || null);
        coinsState.sort = key;
        if (lastCoinsView) paintCoinsList(lastCoinsView);
      }
    } else if (action === "freeze-coin") {
      freezeOrUnfreezeCoin(el.getAttribute("data-utxo"), true).catch(() => {});
    } else if (action === "unfreeze-coin") {
      freezeOrUnfreezeCoin(el.getAttribute("data-utxo"), false).catch(() => {});
    } else if (action === "toggle-coin-drawer") {
      const utxo = el.getAttribute("data-utxo");
      if (utxo) {
        if (!coinsState.expanded || typeof coinsState.expanded !== "object") coinsState.expanded = {};
        coinsState.expanded[utxo] = !coinsState.expanded[utxo];
        const restoreFocus = el.classList && el.classList.contains("coins-chevron-btn");
        if (lastCoinsView) paintCoinsList(lastCoinsView);
        if (restoreFocus) {
          const next = Array.from(root.querySelectorAll(".coins-chevron-btn"))
            .find((b) => b.getAttribute("data-utxo") === utxo);
          if (next) {
            try { next.focus({ preventScroll: true }); } catch (_) { next.focus(); }
          }
        }
      }
    } else if (action === "edit-coin-label" || action === "save-coin-label" ||
        action === "cancel-coin-label") {
      handleCoinLabelAction(ev, el);
    } else if (action === "mix-unmixed") {
      const md = Number(el.getAttribute("data-mixdepth") || 0);
      openMixPanel(md);
    } else if (action === "coins-refresh") {
      refreshCoins().catch(() => {});
    } else if (action === "coins-hygiene") {
      refreshHygiene().then(() => revealCoinsFeedback("hygiene-panel"));
    } else if (action === "open-maker-tab") {
      showWalletView("maker");
    }
  });
  root.addEventListener("input", (ev) => {
    const el = ev.target;
    if (el && el.id === "coins-search") {
      coinsState.search = el.value || "";
      if (lastCoinsView) paintCoinsList(lastCoinsView);
    }
  });
  root.addEventListener("keydown", (ev) => {
    const el = ev.target;
    if (el && el.id === "coins-label-input") {
      if (ev.isComposing) return;
      if (ev.key === "Enter") {
        ev.preventDefault();
        const utxo = el.getAttribute("data-utxo");
        if (utxo) saveCoinLabel(utxo, el.value);
        coinsState.editingLabel = "";
        if (lastCoinsView) paintCoinsList(lastCoinsView);
      } else if (ev.key === "Escape") {
        ev.preventDefault();
        coinsState.editingLabel = "";
        if (lastCoinsView) paintCoinsList(lastCoinsView);
      }
    }
  });
  root.addEventListener("change", (ev) => {
    const el = ev.target;
    if (el && el.id === "coins-sort") {
      coinsState.sort = el.value;
      coinsState.sortDirection = null;
      if (lastCoinsView) paintCoinsList(lastCoinsView);
    } else if (el && (el.id === "coins-hide-empty" ||
        el.getAttribute && el.getAttribute("data-action") === "coins-hide-empty")) {
      coinsState.hideEmpty = !!el.checked;
      saveCoinsHideEmptyPref(coinsState.hideEmpty);
      if (lastCoinsView) paintCoinsList(lastCoinsView);
    }
  });
}

/** Mirror notification / hide-amounts prefs to Rust (best effort). */
function mirrorNotificationsEnabled() {
  const enabled = window.UiPrefs && UiPrefs.getNotificationsEnabled
    ? UiPrefs.getNotificationsEnabled() : true;
  call("set_notifications_enabled", { enabled: !!enabled }).catch(() => {});
}

function mirrorHideAmounts() {
  call("set_hide_amounts", { hideAmounts: !!amountsHidden }).catch(() => {});
}

function paintSettingsPrefsExtras() {
  const descRoot = $("mode-descriptions-root");
  if (descRoot && window.UiPrefs && UiPrefs.renderModeDescriptions) {
    descRoot.innerHTML = UiPrefs.renderModeDescriptions(currentMode());
  }
  const notifRoot = $("notifications-settings-root");
  if (notifRoot && window.UiPrefs && UiPrefs.renderNotificationsToggle) {
    notifRoot.innerHTML = UiPrefs.renderNotificationsToggle();
    const box = $("settings-notifications");
    if (box) {
      box.onchange = () => {
        if (window.UiPrefs && UiPrefs.setNotificationsEnabled) {
          UiPrefs.setNotificationsEnabled(!!box.checked);
        }
        box.setAttribute("aria-checked", box.checked ? "true" : "false");
        mirrorNotificationsEnabled();
      };
    }
  }
}

/** Backend phase names -> dashboard-view scan phases. */
function normalizeSyncProgress(progress) {
  if (!progress || typeof progress !== "object") return null;
  const phase = String(progress.phase || "").toLowerCase();
  if (phase === "idle") return null;
  const mapped = Object.assign({}, progress);
  if (phase === "downloading_filters") mapped.phase = "filters";
  else if (phase === "scanning_history") mapped.phase = "scan";
  else if (phase === "starting" || phase === "finishing") mapped.phase = "sync";
  if (!mapped.in_progress && phase !== "error") return null;
  return mapped;
}

function paintSyncPillProgress() {
  const pill = $("btn-sync-pill");
  if (!pill || !window.DashboardView || !DashboardView.renderSyncPillProgress) return;
  const existing = pill.querySelector(".sync-pill-progress");
  if (existing) existing.remove();
  if (!lastSyncProgress || !loadingState || loadingState.done) return;
  const rendered = DashboardView.renderSyncPillProgress(lastSyncProgress);
  if (rendered.html) pill.insertAdjacentHTML("beforeend", " " + rendered.html);
}

function stopSyncProgressPolling() {
  if (syncProgressTimer) {
    clearInterval(syncProgressTimer);
    syncProgressTimer = null;
  }
}

function startSyncProgressPolling() {
  stopSyncProgressPolling();
  const tick = async () => {
    if (syncProgressInFlight) return;
    if (!loadingState || loadingState.done || loadingState.error) {
      stopSyncProgressPolling();
      return;
    }
    syncProgressInFlight = true;
    try {
      const progress = normalizeSyncProgress(await call("sync_progress"));
      if (progress && loadingState && !loadingState.done) {
        lastSyncProgress = progress;
        loadingState.progress = progress;
        paintLoading();
        paintSyncPillProgress();
      }
    } catch (_) {
      // Progress is best-effort; the sync call reports real errors.
    } finally {
      syncProgressInFlight = false;
    }
  };
  syncProgressTimer = setInterval(tick, 1500);
  setTimeout(tick, 400);
}

/** Send fee choice -> backend SendFeeChoice object (null when invalid). */
function sendFeePayload(vals) {
  const choice = (vals && vals.fee_choice) || sendFeeState.choice || "normal";
  if (choice === "custom") {
    const resolved = window.FormHelpers
      ? FormHelpers.resolveFeeChoice("custom", vals && vals.fee_custom_sat_vb)
      : null;
    if (!resolved || !resolved.ok) return null;
    return { kind: "custom", sat_per_vb: resolved.satPerVb };
  }
  if (choice === "economy" || choice === "fast" || choice === "normal") {
    return { kind: choice };
  }
  return { kind: "normal" };
}

function noteSessionStatus(status) {
  if (!status || typeof status !== "object") return;
  if (status.send_outcome_unknown === true) {
    sendUnknownOutcome = true;
  } else if (status.unlocked && status.send_outcome_unknown === false) {
    // Only an unlocked status can clear the flag: a locked status does
    // not know, so the flag persists across lock until reconciled.
    sendUnknownOutcome = false;
  }
}

function clearBroadcastInert() {
  broadcastInerted.forEach((el) => setInert(el, false));
  broadcastInerted = [];
}

/** True modal: inert every background subtree that does not contain the dialog. */
function syncBroadcastModal() {
  const backdrop = $("send-broadcast-backdrop");
  const modal = $("send-broadcast-modal");
  if (!backdrop || !modal || broadcastModalDismissed) {
    if (broadcastModalTxid) { broadcastModalTxid = ""; clearBroadcastInert(); }
    return;
  }
  const txid = lastSendResult && lastSendResult.txid ? String(lastSendResult.txid) : "open";
  const newlyOpened = broadcastModalTxid !== txid;
  if (newlyOpened) {
    const active = document.activeElement;
    broadcastReturnFocusId = active && active.id && !modal.contains(active) ? active.id : "";
    broadcastModalTxid = txid;
  }
  clearBroadcastInert();
  let node = backdrop;
  while (node && node.parentElement && node !== document.body) {
    const parent = node.parentElement;
    Array.from(parent.children || []).forEach((sibling) => {
      if (sibling !== node) { setInert(sibling, true); broadcastInerted.push(sibling); }
    });
    node = parent;
  }
  backdrop.addEventListener("keydown", (ev) => {
    if (ev.key === "Escape") { ev.preventDefault(); dismissBroadcastModal(); return; }
    trapTab(ev, modal);
  });
  // Repaints of the same modal never steal focus; only a newly opened
  // modal moves focus to Done.
  if (newlyOpened) {
    const done = $("btn-send-broadcast-done");
    if (done) done.focus();
  }
}

function dismissBroadcastModal() {
  const returnFocusId = broadcastReturnFocusId;
  broadcastModalDismissed = true;
  broadcastModalTxid = "";
  broadcastReturnFocusId = "";
  clearBroadcastInert();
  lastSendResult = null;
  lastSendPreview = null;
  lastSendSnapshot = null;
  sendSweep = false;
  sendPrivacyAcked = false;
  pendingSendUtxoIds = null;
  document.querySelectorAll(".coin-check").forEach((el) => { el.checked = false; });
  if ($("send-password")) $("send-password").value = "";
  paintSendPanel();
  const dest = $("send-destination");
  if (dest) dest.value = "";
  const amt = $("send-amount");
  if (amt) amt.value = "";
  if ($("send-password")) $("send-password").value = "";
  paintCombineBar();
  const back = (returnFocusId && $(returnFocusId)) || $("btn-send-preview") || $("send-destination");
  if (back && typeof back.focus === "function") { try { back.focus(); } catch (_) {} }
}

function clearMnemonicOnce() {
  if (mnemonicHideTimer) {
    clearTimeout(mnemonicHideTimer);
    mnemonicHideTimer = null;
  }
  const el = $("mnemonic-once");
  if (el) {
    el.classList.add("hidden");
    el.innerHTML = "";
    delete el.dataset.keep;
  }
  syncScreenCaptureProtection();
}

/** Remove seed phrases and every password value from the DOM. */
function clearSecretDom() {
  if (mnemonicHideTimer) {
    clearTimeout(mnemonicHideTimer);
    mnemonicHideTimer = null;
  }
  if (recoveryHideTimer) {
    clearTimeout(recoveryHideTimer);
    recoveryHideTimer = null;
  }
  if (window.FormHelpers) FormHelpers.clearSeedFields(document);
  else {
    ["recover-phrase", "unlock-password", "password", "recover-password",
     "send-password", "mix-password", "maker-password",
     "tumbler-password"].forEach((id) => {
      if ($(id)) $(id).value = "";
    });
    clearMnemonicOnce();
  }
  // Auto-Mix password clears on lock even if the helper list changes.
  if ($("tumbler-password")) $("tumbler-password").value = "";
  if (typeof hideRecoveryPhrase === "function") hideRecoveryPhrase();
  syncScreenCaptureProtection();
}


/** clear every wallet-scoped variable + DOM root on lock/switch. */
function resetWalletUiState() {
  walletEpoch += 1;
  startupEpoch += 1;
  mixPollSeq += 1; tumblerPollSeq += 1; coinsRefreshSeq += 1;
  activitySeq += 1; receiveSeq += 1; orderbookSeq += 1; makerRefreshSeq += 1;
  stopMixPoll(); stopTumblerPoll(); stopTipCatchupPoll(); stopSyncProgressPolling();
  if (autoPreviewTimer) { clearTimeout(autoPreviewTimer); autoPreviewTimer = null; }
  pendingStartup = null;
  lastMixPreview = null; lastMixSnapshot = null; lastMixStatus = null;
  mixSweep = false; mixRunStartedAt = null; mixStartInFlight = false;
  mixPreviewInFlight = false; mixConfirmRefreshing = false; mixConfirmNotice = "";
  mixStatusDismissed = false; mixPocketOverride = null; mixDestAcked = false;
  lastSendPreview = null; lastSendSnapshot = null; lastSendResult = null;
  sendSweep = false; sendPrivacyAcked = false; sendPocketTouched = false;
  sendInFlight = false; pendingSendUtxoIds = null;
  // sendUnknownOutcome deliberately survives lock/reset: it clears only
  // when an unlocked session status reports it reconciled.
  broadcastModalDismissed = false; broadcastModalTxid = ""; broadcastReturnFocusId = "";
  clearBroadcastInert();
  makerActionInFlight = false;
  makerFilteredAck = { required: false, checked: false, message: "", previewMessage: "" };
  tumblerPlan = null; tumblerAcked = false; tumblerStopConfirm = false; tumblerDestAcked = false;
  tumblerWarnings = []; tumblerPlanStaleSettings = false;
  autoMixState = { pace: "standard", targetMixdepth: 4, advanced: {}, advancedOpen: null };
  lastOrderbookView = null;
  orderbookState = { refreshing: false, lastUpdatedAt: null, refreshError: "", sort: null };
  lastCoinsView = null; lastActivityView = null; lastBalanceView = undefined;
  coinLabelsCache = {}; loadCoinLabels._cache = coinLabelsCache; coinLabelsLoaded = false;
  lastMakerStatus = null; lastMakerExplainer = ""; makerPrivacyAcked = false;
  expertPrivacyAcked = false; activityStaleError = ""; coinsStaleError = ""; makerStaleError = "";
  historyState = { filter: "all", query: "", sort: { key: "date", dir: "desc" } };
  coinsState = { filter: "all", sort: "recommended", collapsed: {}, search: "", expanded: {}, editingLabel: "" };
  coinsSendCheckSeq += 1;
  coinsSendAck = null;
  coinsState.hideEmpty = loadCoinsHideEmptyPref(); coinsState.sortDirection = null;
  lastSyncProgress = null; lastRenderedMixChoice = null; mixChoice = "auto";
  try {
    makerCreatedBond = null; lastBondSummary = null; lastYieldgenReport = null;
    makerFundConfirm = null;
    makerHardlockConfirmed = false; makerBondMessage = ""; makerBondError = "";
    makerRecoverMessage = ""; makerRecoverError = ""; makerSelectedMonths = 3;
    makerTabMode = "bonded";
    makerCalcInput = { bondBtc: "0.05", lockMonths: 3, liquidBtc: "0.10", feePct: "0.002", activity: "typical" };
  } catch (_) { /* maker lets not yet initialised during early boot */ }
  closeAllContextMenus(); closeDetailsDialog(); clearSecretDom(); hideRecoveryPhrase();
  endSensitiveSession();
  hideLoading(); showStartupGate(false); setStartupError(""); showUnlockedError("");
  servicesReady = false; setWalletUsable(false);
  ["maker-tab-root","auto-mix-root","mix-panel-root","send-panel-root","recv-quick",
   "orderbook-root","balance-card-root","mixdepth-list","privacy-progress-root",
   "hygiene-panel","coins-list","coins-error","spend-check-result","combine-bar-root",
   "activity-preview","activity-full","history-root","backend-banner","maker-panel-root"]
   .forEach((id) => { const el = $(id); if (el) el.innerHTML = ""; });
  ["send-panel-root","recv-quick","mix-panel-root","auto-mix-root","maker-panel-root"]
   .forEach((id) => { const el = $(id); if (el) el.classList.add("hidden"); });
  document.querySelectorAll("input[type='checkbox']").forEach((el) => {
    if (/ack|confirm|hardlock/i.test(el.id || "")) el.checked = false;
  });
  document.querySelectorAll(".coin-check").forEach((el) => { el.checked = false; });
  if ($("totals")) $("totals").textContent = "";
  if ($("sync-status")) $("sync-status").textContent = "";
  if ($("hygiene-policy")) $("hygiene-policy").textContent = "";
  autoMixStarting = false;
  if (typeof syncGlobalMixStatus === "function") syncGlobalMixStatus();
}

function noteUserActivity() {
  lastActivityAt = Date.now();
}

function autoLockBlocked() {
  if (!walletUnlockedUi) return true;
  if (sendInFlight || mixStartInFlight || startupSyncInFlight) return true;
  const phase = lastMixStatus && lastMixStatus.phase;
  if (window.DashboardView && DashboardView.isActiveMixPhase(phase)) return true;
  if (lastMakerStatus && (lastMakerStatus.offering ||
      lastMakerStatus.phase === "offering" || lastMakerStatus.phase === "starting")) return true;
  if (tumblerPlan && tumblerPlan.status === "running" && !tumblerPlan.stale) return true;
  return false;
}

function scheduleAutoLock() {
  if (autoLockTimer) {
    clearTimeout(autoLockTimer);
    autoLockTimer = null;
  }
  if (!walletUnlockedUi) return;
  const remaining = Math.max(
    1000,
    AUTO_LOCK_IDLE_MS - (Date.now() - lastActivityAt)
  );
  autoLockTimer = setTimeout(() => {
    autoLockTimer = null;
    const idle = window.FormHelpers
      ? FormHelpers.isIdleExpired(lastActivityAt, Date.now(), AUTO_LOCK_IDLE_MS)
      : Date.now() - lastActivityAt >= AUTO_LOCK_IDLE_MS;
    if (!idle) {
      scheduleAutoLock();
      return;
    }
    if (autoLockBlocked()) {
      // Re-check shortly; never interrupt a running Mix/Maker/Send.
      autoLockTimer = setTimeout(scheduleAutoLock, 60000);
      return;
    }
    lockWalletFlow().catch(() => {});
  }, remaining);
}

function startAutoLockWatch() {
  walletUnlockedUi = true;
  noteUserActivity();
  scheduleAutoLock();
}

function stopAutoLockWatch() {
  walletUnlockedUi = false;
  if (autoLockTimer) {
    clearTimeout(autoLockTimer);
    autoLockTimer = null;
  }
}

function currentMode() {
  return window.UiPrefs ? UiPrefs.getMode() : "easy";
}

function currentTheme() {
  return window.UiPrefs ? UiPrefs.getTheme() : "light";
}

function paintModeChip() {
  const chip = $("mode-chip");
  if (!chip) return;
  const mode = currentMode();
  chip.textContent = mode === "expert" ? "Expert" : "Easy";
  chip.classList.toggle("expert", mode === "expert");
  chip.title = "UX mode — change in Settings";
}

function syncPrefsControls() {
  const theme = currentTheme();
  const mode = currentMode();
  document.querySelectorAll("[data-theme-choice]").forEach((btn) => {
    btn.classList.toggle("active", btn.getAttribute("data-theme-choice") === theme);
  });
  document.querySelectorAll("[data-mode-choice]").forEach((btn) => {
    btn.classList.toggle("active", btn.getAttribute("data-mode-choice") === mode);
  });
  paintModeChip();
}

function applyUiPrefs() {
  if (window.UiPrefs) UiPrefs.applyToDocument(document);
  syncPrefsControls();
  paintSettingsPrefsExtras();
  paintRecoverBirthday();
  paintRescanBirthday();
  if ($("coins-lead-root") && window.CoinsView && CoinsView.renderCoinsLead) {
    $("coins-lead-root").innerHTML = CoinsView.renderCoinsLead(currentMode()).html;
  }
}

function selectedCoinMeta() {
  return Array.from(document.querySelectorAll(".coin-check:checked")).map((el) => ({
    utxo: el.getAttribute("data-utxo"),
    mixdepth: el.getAttribute("data-mixdepth"),
    tone: el.getAttribute("data-hygiene-tone") || "good",
    chain: el.getAttribute("data-chain") || "receive",
    care: el.getAttribute("data-care") || "",
    value_sats: Number(el.getAttribute("data-value-sats")) || 0,
    privacyBucket: el.getAttribute("data-privacy-bucket") || "",
  }));
}

function paintCombineBar() {
  const root = $("combine-bar-root");
  if (!root || !window.CoinsView) return;
  const meta = selectedCoinMeta();
  const bar = typeof CoinsView.renderCoinsSelectionBar === "function"
    ? CoinsView.renderCoinsSelectionBar(meta, currentMode())
    : CoinsView.renderCombineBar(meta, currentMode());
  root.innerHTML = bar.html;
  const clear = $("btn-clear-selection-bar");
  if (clear) {
    clear.onclick = () => {
      cancelCoinsSendCheck();
      document.querySelectorAll(".coin-check").forEach((el) => { el.checked = false; });
      expertPrivacyAcked = false;
      makerPrivacyAcked = false;
      pendingSendUtxoIds = null;
      invalidateSendPreview();
      if ($("spend-check-result")) $("spend-check-result").innerHTML = "";
      paintCombineBar();
    };
  }
  const freezeSel = $("btn-freeze-selected");
  if (freezeSel) {
    freezeSel.onclick = async () => {
      const utxos = meta.map((m) => m.utxo).filter(Boolean);
      for (const u of utxos) {
        await freezeOrUnfreezeCoin(u, true).catch(() => {});
      }
    };
  }
  const sendSel = $("btn-send-selected");
  if (sendSel) {
    sendSel.onclick = () => openSendForSelectedCoins();
  }
}

function bindCoinSelectionGuards() {
  document.querySelectorAll(".coin-check").forEach((el) => {
    el.onchange = () => {
      cancelCoinsSendCheck();
      // A changed Coins selection replaces any earlier row-specific Send choice.
      pendingSendUtxoIds = null;
      if ($("spend-check-result")) $("spend-check-result").innerHTML = "";
      expertPrivacyAcked = false;
      invalidateSendPreview();
      if (currentMode() === "easy" && window.CoinsView && CoinsView.easySelectionGuard) {
        const all = Array.from(document.querySelectorAll(".coin-check"));
        const guard = CoinsView.easySelectionGuard(all.filter((c) => c.checked), el);
        if (!guard.allowed) {
          el.checked = false;
          const box = $("spend-check-result");
          if (box) {
            const why =
              (window.CoinsView && CoinsView.easyRestrictionMessage
                ? CoinsView.easyRestrictionMessage(guard.code)
                : null) ||
              guard.reason ||
              "Selection blocked in Easy mode.";
            box.innerHTML =
              '<div class="selection-safety hard-block" role="status">' +
              "<p><strong>Blocked in Easy mode</strong></p>" +
              '<p class="hint">Why: ' +
              escHtml(why) +
              "</p>" +
              (guard.code
                ? '<p class="hint"><code>' + escHtml(guard.code) + "</code></p>"
                : "") +
              "</div>";
            revealCoinsFeedback();
          }
        }
      }
      paintCombineBar();
    };
  });
  document.querySelectorAll(".btn-send-one").forEach((btn) => {
    btn.onclick = () => {
      const utxo = btn.getAttribute("data-utxo");
      if (!utxo) return;
      cancelCoinsSendCheck();
      pendingSendUtxoIds = null;
      document.querySelectorAll(".coin-check").forEach((el) => {
        el.checked = el.getAttribute("data-utxo") === utxo;
      });
      expertPrivacyAcked = false;
      invalidateSendPreview();
      paintCombineBar();
      return openSendForSelectedCoins();
    };
  });
}



/** Loading roots: unlocked shell + setup card (Create / Recover / Unlock waits). */
function loadingRoots() {
  return ["loading-progress-root", "setup-loading-progress-root"]
    .map((id) => $(id))
    .filter((el) => !!el);
}

function paintLoading() {
  const roots = loadingRoots();
  if (!roots.length || !loadingState || !window.DashboardView) return;
  const elapsedSec = Math.floor((Date.now() - loadingState.startedAt) / 1000);
  const html = DashboardView.renderLoadingBar({
    kind: loadingState.kind,
    title: loadingState.title,
    detail: loadingState.detail,
    percent: loadingState.percent,
    progress: loadingState.progress || null,
    elapsedSec: elapsedSec,
    done: !!loadingState.done,
    error: !!loadingState.error,
  }).html;
  roots.forEach((root) => {
    // Avoid duplicate ids when the same card is rendered in both roots.
    root.innerHTML =
      root.id === "loading-progress-root" ? html : html.replace(' id="loading-bar"', "");
    root.classList.remove("hidden");
    root.hidden = false;
  });
  syncMixElapsedDisplay(elapsedSec);
}

/**
 * Keep the center Mix card's elapsed timer ticking every second in exact sync
 * with the top live banner (never freezes on DOM reuse or stale poll values).
 */
function syncMixElapsedDisplay(overrideSec) {
  const anim = $("mix-animation");
  if (!anim) return;
  const active = anim.getAttribute("data-mix-active") === "true";
  if (!active) return;
  const el = anim.querySelector ? anim.querySelector(".mix-live-elapsed") : null;
  if (!el) return;
  const baseTs = (loadingState && loadingState.kind === "mix" && loadingState.startedAt)
    ? loadingState.startedAt
    : mixRunStartedAt;
  const sec = overrideSec != null
    ? Math.max(0, Math.floor(Number(overrideSec) || 0))
    : baseTs
      ? Math.max(0, Math.floor((Date.now() - baseTs) / 1000))
      : null;
  if (sec == null) return;
  if (lastMixStatus && window.DashboardView && DashboardView.isActiveMixPhase(lastMixStatus.phase)) {
    lastMixStatus.elapsed_sec = sec;
  }
  const fmt = window.DashboardView && typeof DashboardView.mixFormatElapsed === "function"
    ? DashboardView.mixFormatElapsed(sec)
    : Math.floor(sec / 60) + ":" + String(sec % 60).padStart(2, "0");
  el.textContent = "Elapsed " + fmt;
}

function startLoading(opts) {
  opts = opts || {};
  loadingGeneration += 1;
  if (loadingTimer) {
    clearInterval(loadingTimer);
    loadingTimer = null;
  }
  loadingState = {
    kind: opts.kind || null,
    title: opts.title || "Loading",
    detail: opts.detail || "This can take a few minutes. The wallet is working, not stuck.",
    percent: opts.percent != null ? opts.percent : null,
    startedAt: Date.now(),
    done: false,
    error: false,
  };
  paintLoading();
  loadingTimer = setInterval(paintLoading, 1000);
  if (loadingState.kind === "sync" ||
      /starting wallet services|syncing the wallet|scanning/i.test(loadingState.title)) {
    startSyncProgressPolling();
  } else {
    stopSyncProgressPolling();
  }
  if (typeof repaintBalancePill === "function") repaintBalancePill();
}

function updateLoading(patch) {
  if (!loadingState) return;
  Object.assign(loadingState, patch || {});
  paintLoading();
}

function hideLoading() {
  loadingGeneration += 1;
  stopSyncProgressPolling();
  lastSyncProgress = null;
  if (loadingTimer) {
    clearInterval(loadingTimer);
    loadingTimer = null;
  }
  loadingState = null;
  loadingRoots().forEach((root) => {
    root.innerHTML = "";
    root.classList.add("hidden");
    root.hidden = true;
  });
  if (typeof repaintBalancePill === "function") repaintBalancePill();
}

function finishLoading(ok, title, detail) {
  if (!loadingState) {
    startLoading({ title: title, detail: detail, percent: ok ? 100 : null });
  }
  updateLoading({
    done: !!ok,
    error: !ok,
    title: title,
    detail: detail,
    percent: ok ? 100 : loadingState && loadingState.percent,
  });
  stopSyncProgressPolling();
  if (loadingTimer) {
    clearInterval(loadingTimer);
    loadingTimer = null;
  }
  const gen = loadingGeneration;
  setTimeout(() => { if (gen === loadingGeneration) hideLoading(); }, 2800);
}

function servicesReportReady(report) {
  return window.DashboardView
    ? DashboardView.servicesAreReady(report)
    : !!(report && report.tor_ready && report.neutrino_ready && report.jm_ready);
}

function setStartupError(msg) {
  const el = $("startup-gate-error");
  const form = $("startup-retry-form");
  if (el) {
    if (!msg) {
      el.classList.add("hidden");
      el.textContent = "";
    } else {
      el.classList.remove("hidden");
      el.textContent = msg;
    }
  }
  if (form) {
    if (msg) form.classList.remove("hidden");
    else form.classList.add("hidden");
  }
}

function showStartupGate(show) {
  document.body.classList.toggle("services-loading", !!show);
  // gated wallet views are inert (not just pointer-events:none).
  document.querySelectorAll(".wallet-view").forEach((el) => setInert(el, !!show));
  const nav = document.querySelector(".shell-nav, .sidebar-nav, nav");
  if (nav) setInert(nav, !!show);
  const gate = $("startup-gate");
  if (gate) {
    gate.classList.toggle("hidden", !show);
    gate.hidden = !show;
  }
}

/**
 * Highlight the action that matches the open home panel.
 * When nothing is open, all actions stay equal secondary buttons.
 */
function setHeroActionHighlight(which) {
  const map = {
    mix: "btn-mix",
    receive: "btn-receive",
    send: "btn-send",
    offer: "btn-offer",
  };
  const activeKey = which || "mix";
  Object.keys(map).forEach((key) => {
    const el = $(map[key]);
    if (!el) return;
    const primary = activeKey === key;
    const pressed = !!which && which === key;
    el.classList.toggle("action-primary", primary);
    el.classList.toggle("action-secondary", !primary);
    el.setAttribute("aria-pressed", pressed ? "true" : "false");
  });
}

function setWalletUsable(usable) {
  const changed = servicesReady !== !!usable;
  servicesReady = !!usable;
  ["btn-mix", "btn-receive", "btn-send", "btn-offer"].forEach((id) => {
    const el = $(id);
    if (el) el.disabled = !usable;
  });
  // Keep the balance sync pill consistent with the starting card.
  if (changed && lastBalanceView !== undefined) repaintBalancePill();
  if (changed && $("btn-mix-start")) applyMixConfirmGate();
}

/** True while the "Starting wallet services" / syncing loading card is up (not finished). */
function startupCardUp() {
  if (!loadingState || loadingState.done) return false;
  if (loadingState.kind === "sync") return true;
  return /starting wallet services|syncing the wallet/i.test(String(loadingState.title || ""));
}

function repaintBalancePill() {
  if (lastBalanceView === undefined) return;
  const cardRoot = $("balance-card-root");
  if (!cardRoot || !window.DashboardView) return;
  cardRoot.innerHTML = DashboardView.renderBalanceCard(lastBalanceView, {
    amountsHidden: amountsHidden,
    servicesReady: servicesReady,
    startingCardUp: startupCardUp(),
  }).html;
  const toggle = $("btn-toggle-balance");
  if (toggle) {
    toggle.onclick = () => {
      amountsHidden = !amountsHidden;
      mirrorHideAmounts();
      renderBalance(lastBalanceView);
    };
  }
  const syncPill = $("btn-sync-pill");
  if (syncPill) {
    syncPill.onclick = () => { refreshChainTip({ quiet: false }).catch(() => {}); };
  }
  paintSyncPillProgress();
}

function markWalletReady() {
  setWalletUsable(true);
  showStartupGate(false);
  setStartupError("");
  startTipCatchupPoll();
  // Discover a Mix that was already running before the user opens the Mix tab.
  if (typeof refreshMixStatusOnOpen === "function" && walletUnlockedUi) {
    refreshMixStatusOnOpen().catch(() => {});
  }
  if (typeof refreshTumblerStatus === "function" && walletUnlockedUi) {
    refreshTumblerStatus().catch(() => {});
  }
}

function markWalletNotReady(reason, opts) {
  setWalletUsable(false);
  stopTipCatchupPoll();
  const showGate = !opts || opts.showGate !== false;
  showStartupGate(showGate);
  if (reason && showGate) setStartupError(reason);
  else if (!showGate) setStartupError("");
}

function syncPasswordFromFields() {
  return (
    ($("startup-retry-password") && $("startup-retry-password").value) ||
    ($("sync-password") && $("sync-password").value) ||
    ($("unlock-password") && $("unlock-password").value) ||
    ($("password") && $("password").value) ||
    ($("recover-password") && $("recover-password").value) ||
    ""
  );
}

function clearSyncPasswordFields() {
  ["startup-retry-password", "sync-password", "unlock-password", "password", "recover-password", "recovery-phrase-password"].forEach((id) => {
    const el = $(id);
    if (el) el.value = "";
  });
}

function applySyncReport(report) {
  if (report && report.balance) renderBalance(report.balance);
  const pre = $("backend-status");
  if (pre && report) {
    pre.textContent = JSON.stringify({
      tor_ready: report.tor_ready,
      neutrino_ready: report.neutrino_ready,
      jm_ready: report.jm_ready,
      notes: report.notes,
    }, null, 2);
  }
}

async function runStartupSync(password, opts) {
  const fromSettings = !!(opts && opts.fromSettings);
  if (startupSyncInFlight) {
    // Do not drop this request. Locking one wallet and opening another while
    // the first startup sync is still running used to skip the new wallet's
    // sync, then the old sync finished with "wallet is locked".
    pendingStartup = { password: password || "", opts: opts || null };
    return null;
  }
  const epoch = startupEpoch;
  startupSyncInFlight = true;
  setWalletUsable(false);
  showStartupGate(true);
  setStartupError("");
  startLoading({
    kind: "sync",
    title: fromSettings ? "Syncing the wallet" : "Starting wallet services",
    detail: "Starting Tor, Neutrino, and JoinMarket, then scanning for coins. This can take a few minutes — it is not stuck.",
  });
  try {
    const report = await call("sync_wallet", { password: password || "" });
    if (epoch !== startupEpoch) return report;
    applySyncReport(report);
    await refreshBackendBanner();
    await refreshCoins();
    await refreshHygiene();
    await renderActivityPlaces();
    await refreshOpenReceiveAfterSync();
    const ready = servicesReportReady(report);
    const detail = (report.notes && report.notes.length)
      ? report.notes[report.notes.length - 1]
      : (ready
        ? "Tor, Neutrino, and JoinMarket are ready. You can Mix and spend."
        : "One or more services are not ready yet.");
    finishLoading(ready, ready ? "Wallet is ready" : "Services did not finish", detail);
    if (ready) {
      markWalletReady();
    } else {
      const missing = [];
      if (!report.tor_ready) missing.push("Tor");
      if (!report.neutrino_ready) missing.push("Neutrino");
      if (!report.jm_ready) missing.push("JoinMarket");
      markWalletNotReady(
        (missing.length ? missing.join(", ") + " did not finish loading. " : "") +
        "Enter your password and retry so Mix and balances can come online."
      );
    }
    return report;
  } catch (e) {
    if (epoch !== startupEpoch) throw e;
    const msg = errText(e);
    finishLoading(false, "Services did not finish", msg);
    markWalletNotReady(msg + " Enter your password and retry to finish starting the wallet.");
    throw e;
  } finally {
    startupSyncInFlight = false;
    clearSyncPasswordFields();
    const queued = pendingStartup;
    pendingStartup = null;
    if (queued) {
      runStartupSync(queued.password, queued.opts).catch(() => {});
    }
  }
}

function warmupBackends() {
  call("start_backends", { startJm: true }).catch(() => {});
}

function requireServicesReady() {
  if (servicesReady) return true;
  if (!document.body.classList.contains("services-loading")) {
    showStartupGate(true);
  }
  setStartupError("Wait until Tor, Neutrino, and JoinMarket finish loading. Then you will have full control of the wallet.");
  return false;
}


/** True while a passwordless tip catch-up is running (Mix/Send/pill). */
let tipCatchupInFlight = false;
let tipCatchupTimer = null;

function stopTipCatchupPoll() {
  if (tipCatchupTimer) {
    clearInterval(tipCatchupTimer);
    tipCatchupTimer = null;
  }
}

function tipCatchupPollBlocked() {
  // Quiet 90s poll must not fight an in-progress Mix, Send, Settings Sync,
  // armed Mix/Send confirmation preview, or another tip catch-up. Explicit
  // post-Mix/Send refreshChainTip calls bypass this (they are not started
  // from the interval).
  if (tipCatchupInFlight) return true;
  if (sendInFlight || sendPreviewInFlight) return true;
  if (mixStartInFlight || mixPreviewInFlight) return true;
  if (makerActionInFlight || tumblerActionInFlight) return true;
  if (mixPollTimer) return true;
  if (lastMixSnapshot || lastSendSnapshot) return true;
  if (loadingState && !loadingState.done) return true;
  // Defer 90s repaint if user has typed into an open Send / Maker / Auto-Mix form
  if (($("send-destination") && $("send-destination").value.trim()) ||
      ($("send-amount") && $("send-amount").value.trim()) ||
      ($("send-password") && $("send-password").value) ||
      ($("mix-password") && $("mix-password").value) ||
      ($("maker-tab-password") && $("maker-tab-password").value) ||
      ($("tumbler-password") && $("tumbler-password").value)) return true;
  // defer the 90s repaint while the user is typing/focused in a
  // panel or has coin details expanded; next tick retries.
  const ae = document.activeElement;
  if (ae && /^(INPUT|TEXTAREA|SELECT)$/.test(ae.tagName || "") &&
      ae.closest && ae.closest("#view-dashboard, #view-mix, #view-mixdepths, #view-maker, #auto-mix-root")) return true;
  if (document.querySelector("details.coin-details[open], details.needs-care-panel[open]")) return true;
  return false;
}

function startTipCatchupPoll() {
  stopTipCatchupPoll();
  // Neutrino auto-sync-watched is off; catch the tip up periodically so
  // confirmed Mix/Send results appear without Settings Sync.
  tipCatchupTimer = setInterval(() => {
    if (tipCatchupPollBlocked()) return;
    refreshChainTip({ quiet: true }).catch(() => {});
  }, 90000);
}

/**
 * Passwordless Neutrino tip catch-up for an unlocked wallet.
 * Updates balances/coins/activity from the chain without the Settings password.
 */
async function refreshChainTip(opts) {
  opts = opts || {};
  if (tipCatchupInFlight) return null;
  if (!servicesReady) return null;
  tipCatchupInFlight = true;
  try {
    if (!opts.quiet) {
      startLoading({
        kind: "sync",
        title: "Updating balances",
        detail: "Catching Neutrino up to new blocks so Mix and Send show correctly.",
      });
    }
    const report = await call("refresh_wallet_tip");
    applySyncReport(report);
    try { noteSessionStatus(await call("session_status")); } catch (_) {}
    try { await refreshCoins(); } catch (_) {}
    try { await refreshHygiene(); } catch (_) {}
    try { await renderActivityPlaces(); } catch (_) {}
    try { await refreshOpenReceiveAfterSync(); } catch (_) {}
    try { await refreshTumblerStatus(); } catch (_) {}
    if ($("view-mix") && !$("view-mix").classList.contains("hidden") && !lastMixSnapshot) {
      try { await refreshOrderbookMinimum(); } catch (_) {}
    }
    if (!opts.quiet) {
      const detail =
        report && report.notes && report.notes.length
          ? report.notes[report.notes.length - 1]
          : "Balances updated from the chain.";
      finishLoading(true, "Balances updated", detail);
    }
    return report;
  } catch (e) {
    if (!opts.quiet) {
      finishLoading(
        false,
        "Could not update balances yet",
        errText(e) + " Use Settings → Sync with your password if this keeps failing."
      );
    }
    throw e;
  } finally {
    tipCatchupInFlight = false;
  }
}
function stopMixPoll() {
  mixPollSeq += 1;
  if (mixPollTimer) {
    clearInterval(mixPollTimer);
    mixPollTimer = null;
  }
}

/**
 * Opening the Mix tab re-reads the real Mix status once, so a run started
 * earlier (or still running after a restart) shows its live stage instead
 * of a stale idle panel. Polling only (re)starts for an active phase;
 * terminal phases just repaint, never re-announce a finished run.
 */
async function refreshMixStatusOnOpen() {
  if (mixStartInFlight || mixPollTimer) return;
  const epoch = walletEpoch;
  const status = await call("mix_status");
  if (!status || epochStale(epoch)) return;
  lastMixStatus = status;
  if (typeof syncGlobalMixStatus === "function") syncGlobalMixStatus();
  if (mixChoice === "single") renderMixPanelRoot({ inPlace: true });
  const active = window.DashboardView
    ? DashboardView.isActiveMixPhase(status.phase)
    : ["starting", "running", "broadcasting"].includes(String(status.phase || ""));
  if (active && !mixPollTimer) startMixStatusPoll();
}

function startMixStatusPoll() {
  stopMixPoll();
  const pollEpoch = walletEpoch;
  mixPollTimer = setInterval(async () => {
    if (mixPollInFlight) return;
    mixPollInFlight = true;
    const seq = ++mixPollSeq;
    try {
      const status = await call("mix_status");
      if (epochStale(pollEpoch) || seq !== mixPollSeq) return;
      lastMixStatus = status;
      if (typeof syncGlobalMixStatus === "function") syncGlobalMixStatus();
      if (lastMixStatus && !window.DashboardView?.isActiveMixPhase?.(lastMixStatus.phase) &&
          ["complete","completed","failed","cancelled","stopped"].includes(String(lastMixStatus.phase||"").toLowerCase())) {
        mixRunStartedAt = null; // elapsed timer stops immediately on terminal phase
      }
      if (lastMixStatus) {
        const startTs = (loadingState && loadingState.kind === "mix" && loadingState.startedAt)
          ? loadingState.startedAt
          : mixRunStartedAt;
        if (startTs && window.DashboardView && DashboardView.isActiveMixPhase(lastMixStatus.phase)) {
          lastMixStatus.elapsed_sec = Math.max(0, Math.floor((Date.now() - startTs) / 1000));
        } else if (lastMixStatus.elapsed_sec == null && loadingState) {
          lastMixStatus.elapsed_sec = Math.max(0, Math.floor((Date.now() - loadingState.startedAt) / 1000));
        }
      }
      renderMixPanelRoot({ inPlace: true });
      const phase = lastMixStatus && lastMixStatus.phase;
      if (window.DashboardView && DashboardView.isActiveMixPhase(phase)) {
        updateLoading({
          kind: "mix",
          title: "Mix is still working",
          detail: (lastMixStatus && lastMixStatus.message) || "Waiting for JoinMarket to finish. This can take a few minutes — it is not stuck.",
        });
      } else {
        stopMixPoll();
        const ok = phase === "complete";
        if (ok) {
          // A finished run must not leave Confirm Mix armed on the old preview.
          lastMixPreview = null;
          lastMixSnapshot = null;
          mixSweep = false;
          renderMixPanelRoot({ inPlace: true, preserveSecrets: false });
          updateLoading({
            kind: "sync",
            title: "Mix finished — updating balances",
            detail: "Catching Neutrino up so the Mix shows on Home without Settings Sync.",
          });
          // Immediately paint current session balance & coins so Overview
          // reflects the completed Mix even before Neutrino tip catch-up finishes.
          try { renderBalance(await call("current_balance")); } catch (_) {}
          try { await refreshCoins(); } catch (_) {}
          try { await renderActivityPlaces(); } catch (_) {}
          try {
            await refreshChainTip({ quiet: true });
            try { renderBalance(await call("current_balance")); } catch (_) {}
            finishLoading(
              true,
              "Mix finished",
              (lastMixStatus && lastMixStatus.message) || "Balances updated from the chain."
            );
          } catch (e) {
            finishLoading(
              true,
              "Mix finished",
              "Mix completed, but balances still need a refresh. " + errText(e)
            );
          }
        } else {
          // A finished run must not leave Confirm Mix armed on the old preview.
          lastMixPreview = null;
          lastMixSnapshot = null;
          renderMixPanelRoot({ inPlace: true, preserveSecrets: false });
          finishLoading(
            false,
            "Mix did not complete",
            window.DashboardView && typeof DashboardView.clarifyMixFailure === "function"
              ? DashboardView.clarifyMixFailure(
                  lastMixStatus && lastMixStatus.message,
                  lastMixStatus && lastMixStatus.error
                )
              : (lastMixStatus && (lastMixStatus.message || lastMixStatus.error)) || ""
          );
        }
      }
    } catch (_e) {
      // Keep the bar moving; a single status poll failure is not the end of the run.
    } finally { mixPollInFlight = false; }
  }, 2000);
}

async function call(cmd, args = {}) {
  if (!invoke) {
    const msg = "Tauri IPC unavailable (open inside the desktop app).";
    if ($("backend-status")) $("backend-status").textContent = msg;
    throw new Error(msg);
  }
  const timeoutMs = window.FormHelpers ? FormHelpers.ipcTimeoutMs(cmd) : 30000;
  let timer = null;
  try {
    return await Promise.race([
      invoke(cmd, args),
      new Promise((_, reject) => {
        timer = setTimeout(() => {
          reject(new Error(
            "The wallet did not answer in time (" + cmd + "). " +
            "The operation may still be running in the background — check status before retrying, " +
            "especially before repeating a Send or Mix."
          ));
        }, timeoutMs);
      }),
    ]);
  } finally {
    if (timer) clearTimeout(timer);
  }
}

function showError(targetId, err) {
  const el = $(targetId);
  if (!el) return;
  if (
    window.ErrorGuide &&
    (targetId === "mix-error" || targetId === "send-error" || targetId === "tumbler-error")
  ) {
    const area = targetId === "send-error" ? "send" : targetId === "tumbler-error" ? "automix" : "mix";
    const mdEl = area === "send" ? $("send-mixdepth") : $("mix-mixdepth");
    const mdVal = mdEl ? Number(mdEl.value) : null;
    el.innerHTML = window.ErrorGuide.renderBlockingErrorHtml(err, {
      area,
      mixdepth: Number.isFinite(mdVal) ? mdVal : 0,
    });
    return;
  }
  if (window.CoinsView) el.innerHTML = CoinsView.renderGuiError(err).html;
  else el.textContent = errText(err);
}

function setSetupError(msg) {
  const el = $("setup-error");
  if (!el) return;
  if (!msg) {
    el.classList.add("hidden");
    el.textContent = "";
    return;
  }
  el.classList.remove("hidden");
  el.textContent = msg;
}

function setNetworkBadge(network) {
  const el = $("network-badge");
  const shellName = $("shell-network-name");
  const name = window.SetupView ? SetupView.networkDisplayName(network) : "";
  if (el) {
    if (!name) {
      el.className = "network-badge hidden";
      el.textContent = "";
    } else {
      el.className = SetupView.networkBadgeClass(network);
      el.textContent = name;
    }
  }
  if (shellName) {
    shellName.textContent = name || "—";
  }
}

let lastSessionStatus = null;
let setupFormMode = null; // null | "create" | "recover"

function applyScreen(status) {
  lastSessionStatus = status || null;
  noteSessionStatus(status);
  const screen = window.SetupView ? SetupView.screenFor(status) : "first-run";
  document.body.classList.remove("first-run", "chooser", "locked", "unlocked", "setup-form");
  if (setupFormMode && (screen === "chooser" || screen === "first-run")) {
    document.body.classList.add("setup-form");
    if (screen === "first-run") document.body.classList.add("first-run");
  } else {
    document.body.classList.add(screen);
    setupFormMode = null;
  }
  if (status && (status.unlocked || status.selected_wallet)) {
    setNetworkBadge(status.network);
  } else {
    setNetworkBadge("");
  }
  if (screen === "chooser" && !setupFormMode) {
    renderWalletChooser(status);
  }
  if ((screen === "locked" || (status && status.selected_wallet)) && window.SetupView && !setupFormMode) {
    const headline = $("unlock-headline");
    const hint = $("unlock-network-hint");
    if (headline) headline.textContent = SetupView.lockedHeadline(status);
    if (hint) {
      const wname = status && status.selected_wallet;
      const name = SetupView.networkDisplayName(status && status.network);
      if (wname && name) {
        hint.textContent = "“" + wname + "” is on " + name + ". Enter its password to continue.";
      } else if (wname) {
        hint.textContent = "Enter the password for “" + wname + "”.";
      } else if (name) {
        hint.textContent = "This wallet is on " + name + ". Enter its password to continue.";
      } else {
        hint.textContent = "Enter the password for the wallet stored on this device.";
      }
    }
    const replaceWrap = $("replace-confirm-wrap");
    if (replaceWrap) replaceWrap.classList.remove("hidden");
    if ($("recover-wallet-name") && status && status.selected_wallet) {
      $("recover-wallet-name").value = status.selected_wallet;
    }
  }
  if (screen === "first-run" || setupFormMode === "create" || setupFormMode === "recover") {
    const replaceWrap = $("replace-confirm-wrap");
    const creatingNew = setupFormMode === "create" || setupFormMode === "recover" || screen === "first-run";
    if (replaceWrap && setupFormMode !== "recover" && screen === "first-run") {
      replaceWrap.classList.add("hidden");
      const rec = $("replace-confirm");
      if (rec) rec.checked = false;
    }
    const backCreate = $("setup-form-back-wrap");
    const backRecover = $("recover-form-back-wrap");
    const fromChooser = !!(status && status.wallets && status.wallets.length);
    if (backCreate) backCreate.classList.toggle("hidden", !fromChooser);
    if (backRecover) backRecover.classList.toggle("hidden", !fromChooser);
    if (creatingNew && $("wallet-name") && !$("wallet-name").value) {
      $("wallet-name").value = fromChooser ? "" : "default";
      $("wallet-name").placeholder = fromChooser ? "e.g. travel" : "default";
    }
    if (creatingNew && $("recover-wallet-name") && setupFormMode === "recover" && !$("recover-wallet-name").value) {
      $("recover-wallet-name").value = "";
      $("recover-wallet-name").placeholder = fromChooser ? "e.g. imported" : "default";
    }
  }
  if (screen !== "unlocked") {
    // Locked / chooser / setup: no wallet-scoped state or secrets remain.
    // Only reset on a real transition away from unlocked; re-applying the
    // initial locked screen must not bump the epoch and discard refreshes.
    stopAutoLockWatch();
    if (lastAppliedScreen === "unlocked") resetWalletUiState();
    clearSecretDom();
  }
  lastAppliedScreen = screen;
  syncScreenCaptureProtection();
  if (screen === "unlocked") {
    startAutoLockWatch();
    showWalletView("dashboard");
    renderActivityPlaces();
  }
}

function renderWalletChooser(status) {
  const list = $("wallet-list");
  const headline = $("chooser-headline");
  if (headline && window.SetupView) {
    headline.textContent = SetupView.chooserHeadline(status);
  }
  if (!list) return;
  const wallets = (status && status.wallets) || [];
  if (!wallets.length) {
    list.innerHTML = "<p class=\"hint\">No wallets found on this device.</p>";
    return;
  }
  list.innerHTML = wallets
    .map((w) => {
      const net = window.SetupView ? SetupView.networkDisplayName(w.network) : (w.network || "");
      const badgeCls = window.SetupView ? SetupView.networkBadgeClass(w.network) : "network-badge practice";
      const pockets = Number(w.mixdepth_count) || 0;
      return (
        "<button type=\"button\" class=\"wallet-list-item\" data-wallet-name=\"" +
        escHtml(w.name) +
        "\" role=\"listitem\">" +
        "<span class=\"wl-main\"><span class=\"wl-name\">" +
        escHtml(w.name) +
        "</span>" +
        (pockets ? "<span class=\"wl-meta\">" + escHtml(String(pockets)) + " privacy pockets</span>" : "") +
        "</span>" +
        "<span class=\"" + escHtml(badgeCls.replace(" hidden", "")) + "\">" +
        escHtml(net || "Unknown network") +
        "</span>" +
        "</button>"
      );
    })
    .join("");
  list.querySelectorAll("[data-wallet-name]").forEach((btn) => {
    btn.onclick = () => selectWalletAndUnlock(btn.getAttribute("data-wallet-name"));
  });
}

async function selectWalletAndUnlock(name) {
  setSetupError("");
  try {
    const st = await call("select_wallet", { name: name });
    setupFormMode = null;
    applyScreen(st);
    if ($("unlock-password")) $("unlock-password").focus();
  } catch (e) {
    setSetupError(errText(e));
  }
}

async function backToChooser() {
  setSetupError("");
  clearSecretDom();
  setupFormMode = null;
  try {
    const st = await call("clear_wallet_selection");
    applyScreen(st);
  } catch (_) {
    applyScreen(lastSessionStatus || { wallet_exists: true, unlocked: false, wallets: [], selected_wallet: null });
  }
  if ($("panel-recover")) $("panel-recover").classList.add("hidden");
  if ($("panel-create")) $("panel-create").classList.remove("hidden");
}

function openSetupFormFromChooser(mode) {
  setSetupError("");
  setupFormMode = mode;
  document.body.classList.remove("chooser", "locked", "unlocked", "first-run");
  document.body.classList.add("setup-form");
  const backCreate = $("setup-form-back-wrap");
  const backRecover = $("recover-form-back-wrap");
  if (backCreate) backCreate.classList.remove("hidden");
  if (backRecover) backRecover.classList.remove("hidden");
  if (mode === "create") {
    showCreatePanel();
    if ($("wallet-name")) {
      $("wallet-name").value = "";
      $("wallet-name").placeholder = "e.g. travel";
      $("wallet-name").focus();
    }
  } else {
    showRecoverPanel(false);
    if ($("replace-confirm-wrap")) $("replace-confirm-wrap").classList.add("hidden");
    if ($("replace-confirm")) $("replace-confirm").checked = false;
    if ($("recover-wallet-name")) {
      $("recover-wallet-name").value = "";
      $("recover-wallet-name").placeholder = "e.g. imported";
      $("recover-wallet-name").focus();
    }
  }
}

function currentWalletNameInput(kind) {
  if (kind === "recover") {
    return ($("recover-wallet-name") && $("recover-wallet-name").value) || "";
  }
  return ($("wallet-name") && $("wallet-name").value) || "";
}

function nameExistsOnDevice(name) {
  if (!window.SetupView) return false;
  const wallets = (lastSessionStatus && lastSessionStatus.wallets) || [];
  return SetupView.walletExistsInList(wallets, name);
}

function closeActionPanels(keepMix) {
  if (!keepMix) hideMixPanel();
  hideMakerPanel();
  invalidateSendPreview();
  lastSendPreview = null;
  sendSweep = false;
  const sendRoot = $("send-panel-root");
  if (sendRoot) {
    sendRoot.classList.add("hidden");
    sendRoot.innerHTML = "";
  }
  const recv = $("recv-quick");
  if (recv) recv.classList.add("hidden");
  setHeroActionHighlight(null);
}

function showWalletView(name, mixMode) {
  // Maker & Fidelity Bonds is an Expert-only tab: in Easy Mode any request to
  // open it (sidebar, Offer button, bond coin action) lands on Wallet Overview
  // instead, so the user is never stranded on a hidden tab.
  if (name === "maker" && currentMode() !== "expert") name = "dashboard";
  closeAllContextMenus();
  closeDetailsDialog();
  currentWalletView = name;
  closeActionPanels(name === "mix");
  if (name !== "settings") hideRecoveryPhrase();
  if (name === "mix") {
    const mixView = $("view-mix");
    if (mixMode === "single" || mixMode === "auto") mixChoice = mixMode;
    else if (!mixView || mixView.classList.contains("hidden")) mixChoice = "auto";
  }
  const views = ["dashboard", "mix", "mixdepths", "orderbook", "maker", "history", "settings"];
  for (const v of views) {
    const el = $("view-" + v);
    if (!el) continue;
    if (v === name) el.classList.remove("hidden");
    else el.classList.add("hidden");
  }
  document.querySelectorAll(".nav-item[data-nav]").forEach((btn) => {
    const active = btn.getAttribute("data-nav") === name;
    btn.classList.toggle("active", active);
    btn.setAttribute("aria-selected", active ? "true" : "false");
  });
  const title = $("shell-view-title");
  const back = $("btn-back-wallet");
  if (name === "mix") {
    if (title) {
      title.textContent = "Mix";
      title.classList.remove("hidden");
    }
    if (back) back.classList.remove("hidden");
    renderMixTab();
    refreshTumblerStatus().catch(() => {});
    refreshMixStatusOnOpen().catch(() => {});
    refreshOrderbookMinimum().catch(() => {});
  } else if (name === "mixdepths") {
    if (title) {
      title.textContent = currentMode() === "easy" ? "Privacy pockets" : "Mixdepths";
      title.classList.remove("hidden");
    }
    if (back) back.classList.remove("hidden");
    refreshCoins().catch(() => {});
  } else if (name === "orderbook") {
    if (title) {
      title.textContent = "Orderbook";
      title.classList.remove("hidden");
    }
    if (back) back.classList.remove("hidden");
    refreshOrderbook().catch(() => {});
  } else if (name === "maker") {
    if (title) {
      title.textContent = "Maker";
      title.classList.remove("hidden");
    }
    if (back) back.classList.remove("hidden");
    // Render only current-epoch state (empty after lock/switch reset),
    // then refresh; never paint a previous wallet's bond.
    renderMakerTab();
    refreshMakerTab().catch(() => {});
  } else if (name === "history") {
    if (title) {
      title.textContent = "History";
      title.classList.remove("hidden");
    }
    if (back) back.classList.remove("hidden");
    paintHistory();
    renderActivityPlaces().catch(() => {});
  } else if (name === "settings") {
    if (title) {
      title.textContent = "Settings";
      title.classList.remove("hidden");
    }
    if (back) back.classList.remove("hidden");
    syncPrefsControls();
    paintSettingsPrefsExtras();
    paintRescanBirthday();
    refreshBackendBanner().catch(() => {});
  } else {
    // Dashboard: keep a page title in the command bar so the top strip is never blank.
    if (title) {
      title.textContent = "Wallet";
      title.classList.remove("hidden");
    }
    if (back) back.classList.add("hidden");
  }
}

async function renderActivityPlaces() {
  if (!window.DashboardView) return;
  if (activityInFlight) return;
  activityInFlight = true;
  const epoch = walletEpoch; const seq = ++activitySeq;
  let html = "";
  try {
    const view = await call("recent_activity");
    if (epochStale(epoch) || seq !== activitySeq) return;
    lastActivityView = view || { items: [] };
    activityStaleError = "";
    html = DashboardView.renderActivityList(lastActivityView, {
      mode: currentMode(), limit: 8, showViewAll: true, amountsHidden: amountsHidden,
    }).html;
  } catch (e) {
    if (epochStale(epoch) || seq !== activitySeq) return;
    activityStaleError = errText(e);
    const stale = lastActivityView && lastActivityView.items && lastActivityView.items.length
      ? DashboardView.renderActivityList(lastActivityView, {
          mode: currentMode(), limit: 8, showViewAll: true, amountsHidden: amountsHidden }).html
      : DashboardView.renderActivityEmpty().html;
    html = '<div class="gui-error activity-error" role="alert">Could not load activity: ' +
      escHtml(activityStaleError) + ' <button type="button" class="secondary compact" data-action="retry-activity">Retry</button>' +
      (lastActivityView && lastActivityView.items && lastActivityView.items.length
        ? '<p class="hint">Showing last known activity (stale).</p>' : "") + "</div>" + stale;
  } finally { activityInFlight = false; }
  if ($("activity-preview")) $("activity-preview").innerHTML = html;
  paintHistory();
  bindCopyButtons(document);
  bindTxidLinks(document);
}

/** @type {any} Last balance view rendered (for pill repaint on service state changes). */
let lastBalanceView = undefined;

function renderBalance(view) {
  lastBalanceView = view;
  // Keep legacy hidden fields updated for any older callers / debugging.
  if ($("sync-status")) $("sync-status").textContent = (view && view.sync_status) || "";
  if ($("totals")) {
    $("totals").textContent = view
      ? `Total: ${view.total_sats} sats · Available: ${view.available_sats} sats`
      : "";
  }
  if ($("hygiene-policy")) {
    $("hygiene-policy").textContent = (view && view.hygiene_policy) || "";
  }

  const cardRoot = $("balance-card-root");
  const listRoot = $("mixdepth-list");
  if (window.DashboardView) {
    if (cardRoot) {
      cardRoot.innerHTML = DashboardView.renderBalanceCard(view, {
        amountsHidden: amountsHidden,
        servicesReady: servicesReady,
        startingCardUp: startupCardUp(),
      }).html;
      const toggle = $("btn-toggle-balance");
      if (toggle) {
        toggle.onclick = () => {
          amountsHidden = !amountsHidden;
          mirrorHideAmounts();
          renderBalance(view);
        };
      }
      paintSyncPillProgress();
      const syncPill = $("btn-sync-pill");
      if (syncPill) {
        syncPill.onclick = () => {
          refreshChainTip({ quiet: false }).catch(() => {});
        };
      }
    }
    if (listRoot) {
      listRoot.innerHTML = DashboardView.renderMixdepthSummaries(view, {
        mode: currentMode(),
        coinsView: lastCoinsView,
        amountsHidden: amountsHidden,
      }).html;
    }
    document.querySelectorAll(".md-summary-card, .md-summary-row, .md-summary").forEach((card) => {
      card.style.cursor = "pointer";
      card.onclick = () => {
        showWalletView("mixdepths");
      };
    });
    return;
  }

  // Fallback if dashboard helpers failed to load.
  if (!listRoot) return;
  listRoot.innerHTML = "";
  for (const md of (view && view.mixdepths) || []) {
    const el = document.createElement("div");
    el.className = "mixdepth";
    el.innerHTML = `
      <div><span class="badge">${escHtml(md.badge || ("MD" + md.mixdepth))}</span><strong>${escHtml(md.label || ("Mixdepth " + md.mixdepth))}</strong></div>
      <div>${escHtml(md.balance_sats)} sats (available ${escHtml(md.available_sats)})</div>
      <div class="addr">${escHtml(md.receive_address || "(no address yet)")}</div>
      <p class="hygiene-note">${escHtml(md.hygiene_note || "Keep this mixdepth separate.")}</p>
    `;
    listRoot.appendChild(el);
  }
}

function showMnemonicOnce(mnemonic) {
  const el = $("mnemonic-once");
  if (!el) return;
  if (mnemonicHideTimer) clearTimeout(mnemonicHideTimer);
  el.dataset.keep = "1";
  el.classList.remove("hidden");
  el.innerHTML =
    "<div class=\"mnemonic-header\">" +
      "<span class=\"mnemonic-header-icon\" aria-hidden=\"true\"><svg width=\"24\" height=\"24\" viewBox=\"0 0 24 24\" fill=\"none\"><path d=\"M12 3 20 6.5v5.2c0 4.6-3.2 7.8-8 9.8-4.8-2-8-5.2-8-9.8V6.5L12 3Z\" stroke=\"currentColor\" stroke-width=\"1.6\" stroke-linejoin=\"round\"/><path d=\"m8.5 12 2.3 2.3 4.8-4.8\" stroke=\"currentColor\" stroke-width=\"1.6\" stroke-linecap=\"round\" stroke-linejoin=\"round\"/></svg></span>" +
      "<div class=\"mnemonic-heading\"><div class=\"mnemonic-eyebrow\">Create wallet · Back up your keys</div>" +
      "<h2>Write this recovery phrase down now</h2>" +
      "<p class=\"hint mnemonic-intro\">Shown once. This screen hides after 2 minutes, or sooner if you lock the wallet.</p></div>" +
      "<span class=\"mnemonic-count\"></span>" +
    "</div>" +
    "<div class=\"mnemonic-security\"><strong>Keep an offline backup</strong>" +
      "<p>Write every word in order on paper or metal and keep it private. <strong>Anyone with these words can spend the wallet.</strong></p></div>" +
    "<span class=\"mnemonic-clipboard-badge\">Clipboard auto-clears 45 seconds after copying</span>" +
    "<p class=\"mnemonic-words\" role=\"list\" aria-label=\"Recovery phrase words\"></p>" +
    "<div class=\"row mnemonic-actions\">" +
      "<button type=\"button\" id=\"btn-mnemonic-copy\" class=\"secondary\"><svg width=\"16\" height=\"16\" viewBox=\"0 0 20 20\" fill=\"none\" aria-hidden=\"true\"><rect x=\"7\" y=\"7\" width=\"9.5\" height=\"10\" rx=\"1.5\" stroke=\"currentColor\" stroke-width=\"1.5\"/><path d=\"M12.5 7V4.5A1.5 1.5 0 0 0 11 3H5a1.5 1.5 0 0 0-1.5 1.5V12A1.5 1.5 0 0 0 5 13.5h2\" stroke=\"currentColor\" stroke-width=\"1.5\"/></svg><span class=\"mnemonic-copy-label\">Copy seed phrase</span></button>" +
      "<button type=\"button\" id=\"btn-mnemonic-done\">I've written it down</button>" +
    "</div>";
  const wordsEl = el.querySelector(".mnemonic-words");
  const phrase = String(mnemonic == null ? "" : mnemonic);
  const parts = phrase.trim().split(/\s+/).filter(Boolean);
  parts.forEach((word, index) => {
    if (index) wordsEl.appendChild(document.createTextNode(" "));
    const item = document.createElement("span");
    item.className = "mnemonic-word";
    item.setAttribute("role", "listitem");
    item.textContent = word;
    wordsEl.appendChild(item);
  });
  wordsEl.dataset.count = String(parts.length);
  el.querySelector(".mnemonic-count").textContent = parts.length + " words";
  syncScreenCaptureProtection();
  mnemonicHideTimer = setTimeout(clearMnemonicOnce, MNEMONIC_ONCE_HIDE_MS);
  const done = $("btn-mnemonic-done");
  if (done) {
    done.onclick = () => clearMnemonicOnce();
  }
  const copy = $("btn-mnemonic-copy");
  if (copy) {
    let feedbackTimer = null;
    copy.onclick = async () => {
      if (copy.disabled || !wordsEl.isConnected || el.classList.contains("hidden")) return;
      const text = wordsEl.textContent;
      if (!text) return;
      if (feedbackTimer) clearTimeout(feedbackTimer);
      copy.disabled = true;
      const label = copy.querySelector(".mnemonic-copy-label");
      label.textContent = "Copying…";
      let ok = false;
      try {
        await copyTextToClipboardOrThrow(text, true, el);
        ok = true;
      } catch (_) {}
      if (!copy.isConnected) return;
      copy.disabled = false;
      copy.dataset.state = ok ? "copied" : "failed";
      label.textContent = ok ? "Copied" : "Copy failed — try again";
      if (!ok) showSensitiveClipboardNote(el, "Could not copy the seed phrase. Write the words down or try again.");
      feedbackTimer = setTimeout(() => {
        if (!copy.isConnected) return;
        delete copy.dataset.state;
        label.textContent = "Copy seed phrase";
      }, 2000);
    };
  }
}

async function enterUnlocked(res, password) {
  applyScreen({
    wallet_exists: true,
    unlocked: true,
    selected_wallet: res.name || (lastSessionStatus && lastSessionStatus.selected_wallet) || null,
    wallets: (lastSessionStatus && lastSessionStatus.wallets) || [],
    network: res.network || (res.balance && res.balance.network) || "",
    birthday_height: res.birthday_height != null ? res.birthday_height
      : lastSessionStatus && lastSessionStatus.birthday_height,
    recovery_scan_pending: !!res.recovery_scan_pending,
  });
  setWalletUsable(false);
  showStartupGate(true);
  if (res.balance) renderBalance(res.balance);
  try { await refreshCoins(); } catch (_) { /* scan completes during startup sync */ }
  try { await refreshTumblerStatus(); } catch (_) { /* reconciled again on Mix tab */ }
  try { await refreshBackendBanner(); } catch (_) { /* backends may still be starting */ }
  if (password) {
    try {
      await runStartupSync(password);
    } catch (_) {
      /* gate stays up with the error and a retry field */
    }
  } else {
    markWalletNotReady("Enter your password to finish starting Tor, Neutrino, and JoinMarket.");
  }
}

function toggleMainnetConfirm(selectId, wrapId) {
  const select = $(selectId);
  const wrap = $(wrapId);
  if (!select || !wrap || !window.SetupView) return;
  if (SetupView.requiresMainnetConfirmation(select.value)) wrap.classList.remove("hidden");
  else {
    wrap.classList.add("hidden");
    const box = wrap.querySelector("input[type=checkbox]");
    if (box) box.checked = false;
  }
}

function showRecoverPanel(fromLocked) {
  $("panel-recover").classList.remove("hidden");
  if ($("panel-create")) $("panel-create").classList.add("hidden");
  const createTab = $("tab-create");
  const recoverTab = $("tab-recover");
  if (createTab) {
    createTab.classList.remove("active");
    createTab.setAttribute("aria-selected", "false");
  }
  if (recoverTab) {
    recoverTab.classList.add("active");
    recoverTab.setAttribute("aria-selected", "true");
  }
  if (fromLocked && $("replace-confirm-wrap")) {
    $("replace-confirm-wrap").classList.remove("hidden");
  }
  $("panel-recover").scrollIntoView({ block: "nearest" });
}

function showCreatePanel() {
  // Leaving the recover form: the typed phrase must not stay in the DOM.
  if ($("recover-phrase")) {
    $("recover-phrase").value = "";
    $("recover-phrase").type = "password";
  }
  if ($("btn-recover-phrase-toggle")) {
    $("btn-recover-phrase-toggle").textContent = "Show";
    $("btn-recover-phrase-toggle").setAttribute("aria-pressed", "false");
    $("btn-recover-phrase-toggle").setAttribute("aria-label", "Show recovery phrase");
  }
  $("panel-recover").classList.add("hidden");
  if ($("panel-create")) $("panel-create").classList.remove("hidden");
  const createTab = $("tab-create");
  const recoverTab = $("tab-recover");
  if (createTab) {
    createTab.classList.add("active");
    createTab.setAttribute("aria-selected", "true");
  }
  if (recoverTab) {
    recoverTab.classList.remove("active");
    recoverTab.setAttribute("aria-selected", "false");
  }
}

async function refreshBackendBanner() {
  const epoch = walletEpoch;
  try {
    const status = await call("backend_status");
    if (epochStale(epoch)) return;
    if (window.CoinsView) {
      $("backend-banner").innerHTML = CoinsView.renderBackendStatus(status).html;
    }
    const pre = $("backend-status");
    if (pre) {
      pre.textContent = status.summary || JSON.stringify(status, null, 2);
    }
  } catch (e) {
    showError("backend-banner", e);
    if ($("backend-status")) $("backend-status").textContent = errText(e);
  }
}

function sortedOrderbookView(view) {
  if (!view || !orderbookState.sort || !Array.isArray(view.offers)) return view;
  const key = orderbookState.sort.key;
  const dir = orderbookState.sort.dir === "desc" ? -1 : 1;
  const offers = view.offers.slice().sort((a, b) => {
    const av = key === "bond" ? (a.has_bond ? 1 : 0) : Number(a[key]) || 0;
    const bv = key === "bond" ? (b.has_bond ? 1 : 0) : Number(b[key]) || 0;
    return (av - bv) * dir;
  });
  return Object.assign({}, view, { offers: offers });
}

function paintOrderbook(view) {
  const root = $("orderbook-root");
  if (!root || !window.OrderbookView) return;
  root.innerHTML = OrderbookView.renderOrderbook(sortedOrderbookView(view), {
    mode: currentMode(),
    refreshing: orderbookState.refreshing,
    lastUpdatedAt: orderbookState.lastUpdatedAt,
    refreshError: orderbookState.refreshError,
    sort: orderbookState.sort,
  }).html;
  bindCopyButtons(root);
}

async function refreshOrderbook() {
  const root = $("orderbook-root");
  if (!root || !window.OrderbookView) return;
  if (orderbookState.refreshing) return;
  orderbookState.refreshing = true;
  orderbookState.refreshError = "";
  paintOrderbook(lastOrderbookView);
  const epoch = walletEpoch; const seq = ++orderbookSeq;
  try {
    const view = await call("browse_orderbook");
    if (epochStale(epoch) || seq !== orderbookSeq) return;
    lastOrderbookView = view;
    orderbookState.lastUpdatedAt = Date.now();
    orderbookState.refreshError = "";
  } catch (e) {
    if (epochStale(epoch) || seq !== orderbookSeq) return;
    const msg = errText(e);
    orderbookState.refreshError = msg;
    if (!lastOrderbookView) {
      lastOrderbookView = {
        available: false,
        source: "unavailable",
        offer_count: 0,
        maker_count: 0,
        listed_capacity_sats: 0,
        fee_range_display: "unavailable",
        bonded_offer_count: 0,
        headline: "Order book not ready yet",
        detail: msg || "Could not load the local order book. Tor or the watcher may still be starting.",
        offers: [],
        project_fee_sats: 0,
        updated_hint: "Loopback only — no public order-book endpoint.",
      };
    }
  } finally {
    orderbookState.refreshing = false;
    if (!epochStale(epoch) && seq === orderbookSeq) paintOrderbook(lastOrderbookView);
  }
}

/** Delegated Order Book refresh + sort: wired once, works on every render. */
function bindOrderbookControls() {
  const root = $("orderbook-root");
  if (!root || root.dataset.orderbookBound) return;
  root.dataset.orderbookBound = "1";
  root.addEventListener("click", (ev) => {
    const el = ev.target && ev.target.closest
      ? ev.target.closest("[data-action='refresh-orderbook'], .ob-sort") : null;
    if (!el) return;
    if (el.getAttribute("data-action") === "refresh-orderbook") {
      refreshOrderbook().catch(() => {});
      return;
    }
    const key = el.getAttribute("data-sort");
    if (!key) return;
    if (orderbookState.sort && orderbookState.sort.key === key) {
      orderbookState.sort.dir = orderbookState.sort.dir === "asc" ? "desc" : "asc";
    } else {
      orderbookState.sort = { key: key, dir: "asc" };
    }
    paintOrderbook(lastOrderbookView);
  });
}

function liveMixMinimumSats() {
  if (lastMixPreview && lastMixPreview.orderbook && window.DashboardView) {
    const fromPreview = DashboardView.smallestMakerMinimum(lastMixPreview.orderbook.offers);
    if (fromPreview != null) return fromPreview;
  }
  if (lastOrderbookView && lastOrderbookView.available && window.DashboardView) {
    return DashboardView.smallestMakerMinimum(lastOrderbookView.offers);
  }
  return null;
}

async function refreshOrderbookMinimum() {
  const before = liveMixMinimumSats();
  const view = await call("browse_orderbook");
  lastOrderbookView = view;
  // Re-render only when the minimum actually changed; the repaint itself
  // preserves the typed password and focus (renderMixPanelRoot).
  if (liveMixMinimumSats() !== before &&
      $("view-mix") && !$("view-mix").classList.contains("hidden") && mixChoice === "single") {
    renderMixPanelRoot();
  }
  return view;
}

function updatePrivacyStatusLine(view) {
  const el = $("privacy-progress-root");
  if (!el || !window.PrivacyProgress) return;
  el.innerHTML = PrivacyProgress.renderDashboard(view || lastCoinsView, currentMode()).html;
}

async function refreshCoins() {
  if (!$("coins-error")) return;
  if (coinsRefreshInFlight) return;
  coinsRefreshInFlight = true;
  let finishRefresh;
  coinsRefreshDone = new Promise((resolve) => { finishRefresh = resolve; });
  const epoch = walletEpoch; const seq = ++coinsRefreshSeq;
  try {
    const [view] = await Promise.all([
      call("list_coins_by_mixdepth"),
      syncCoinLabelsFromBackend(epoch),
    ]);
    if (epochStale(epoch) || seq !== coinsRefreshSeq) return;
    coinsStaleError = "";
    $("coins-error").innerHTML = "";
    lastCoinsView = view;
    onCoinsViewRefreshed();
    updatePrivacyStatusLine(view);
    if (lastBalanceView && window.DashboardView) renderBalance(lastBalanceView);
    if (window.CoinsView) {
      const problems = CoinsView.assertSeparated(view, (view.mixdepths || []).length);
      if (problems.length) {
        $("coins-error").innerHTML = CoinsView.renderGuiError({
          kind: "internal",
          code: "coin_list_invariant",
          message: problems.join("; "),
          hygiene: null,
          retryable: false,
          fail_closed: false,
        }).html;
      }
      if ($("coins-lead-root") && CoinsView.renderCoinsLead) {
        $("coins-lead-root").innerHTML = CoinsView.renderCoinsLead(currentMode()).html;
      }
      paintCoinsList(view);
    } else {
      $("coins-list").textContent = JSON.stringify(view, null, 2);
    }
  } catch (e) {
    if (epochStale(epoch) || seq !== coinsRefreshSeq) return;
    coinsStaleError = errText(e);
    $("coins-error").innerHTML = '<div class="gui-error" role="alert">Could not load coins: ' +
      escHtml(coinsStaleError) + ' <button type="button" class="secondary compact" data-action="retry-coins">Retry</button>' +
      (lastCoinsView ? '<p class="hint">Showing last known coins (stale).</p>' : "") + "</div>";
  } finally {
    coinsRefreshInFlight = false;
    coinsRefreshDone = null;
    finishRefresh();
  }
}

/** Fetch a fresh list after a change, even if an earlier refresh is running. */
async function refreshCoinsAfterChange() {
  const epoch = walletEpoch;
  while (coinsRefreshInFlight && coinsRefreshDone) {
    await coinsRefreshDone;
    if (epoch !== walletEpoch) return;
  }
  if (epoch !== walletEpoch) return;
  return refreshCoins();
}

async function refreshHygiene() {
  const epoch = walletEpoch;
  try {
    const report = await call("hygiene_report");
    if (epochStale(epoch)) return;
    if (window.CoinsView) {
      $("hygiene-panel").innerHTML = CoinsView.renderHygieneReport(report).html;
    } else {
      $("hygiene-panel").textContent = JSON.stringify(report, null, 2);
    }
  } catch (e) {
    showError("hygiene-panel", e);
  }
}

function selectedUtxoIds() {
  if (pendingSendUtxoIds && pendingSendUtxoIds.length) {
    return pendingSendUtxoIds.slice();
  }
  return Array.from(document.querySelectorAll(".coin-check:checked")).map(
    (el) => el.getAttribute("data-utxo")
  );
}

async function runDrySpendCheck() {
  $("spend-check-result").innerHTML = "";
  try {
    const ids = selectedUtxoIds();
    const meta = selectedCoinMeta();
    if (currentMode() === "easy" && window.CoinsView && CoinsView.renderCombineBar) {
      const bar = CoinsView.renderCombineBar(meta, "easy");
      if (bar.blockedReason) {
        $("spend-check-result").innerHTML =
          '<div class="easy-rail-note" role="status">' + escHtml(bar.blockedReason) + "</div>";
        paintCombineBar();
        return;
      }
    }
    const check = await call("check_spend", { utxoIds: ids });
    if (window.CoinsView) {
      let html = CoinsView.renderSpendCheck(check).html;
      if (currentMode() === "expert" && CoinsView.expertPrivacyWarnings && CoinsView.renderExpertPrivacyGate) {
        const warns = CoinsView.expertPrivacyWarnings(check);
        const gate = CoinsView.renderExpertPrivacyGate(warns, expertPrivacyAcked);
        html += gate.html;
        if (gate.needsAck && !gate.canProceed && check.allowed) {
          html +=
            '<p class="hint">Acknowledge the privacy warning above before treating this selection as OK.</p>';
        }
      }
      $("spend-check-result").innerHTML = html;
      const ack = $("expert-privacy-ack");
      if (ack) {
        ack.onchange = () => {
          expertPrivacyAcked = !!ack.checked;
          runDrySpendCheck();
        };
      }
    } else {
      $("spend-check-result").textContent = JSON.stringify(check, null, 2);
    }
    paintCombineBar();
  } catch (e) {
    showError("spend-check-result", e);
  }
}

function revealCoinsFeedback(id) {
  const box = $(id || "spend-check-result");
  if (!box) return;
  box.hidden = false;
  if (box.classList) box.classList.remove("hidden");
  if (typeof box.scrollIntoView === "function") {
    try { box.scrollIntoView({ block: "center" }); } catch (_) { box.scrollIntoView(); }
  }
}

function cancelCoinsSendCheck() {
  coinsSendCheckSeq += 1;
  coinsSendAck = null;
}

function coinsCheckedIds() {
  return Array.from(document.querySelectorAll(".coin-check:checked"))
    .map((el) => el.getAttribute("data-utxo"))
    .filter(Boolean)
    .map(String);
}

/** Check the Coins selection, then open Send with exactly those coins. */
async function openSendForSelectedCoins(acknowledgedKey) {
  const seq = ++coinsSendCheckSeq;
  const epoch = walletEpoch;
  const mode = currentMode();
  const ids = coinsCheckedIds();
  const key = JSON.stringify([mode, ids]);
  const box = $("spend-check-result");
  if (box) box.innerHTML = "";

  const block = (message, title) => {
    if (box) {
      box.innerHTML =
        '<div class="selection-safety hard-block" role="alert"><p><strong>' +
        escHtml(title || "These coins cannot be sent") + "</strong></p><p>" +
        escHtml(message) + "</p></div>";
    }
    revealCoinsFeedback();
  };
  const current = () =>
    seq === coinsSendCheckSeq &&
    epoch === walletEpoch &&
    currentWalletView === "mixdepths";

  if (!ids.length) {
    block("Select at least one coin to send.", "No coins selected");
    return;
  }
  if (sendInFlight) {
    block("A payment is still being sent. Wait for it to finish before starting another.", "Payment in progress");
    return;
  }

  const found = ids.map((id) => findCoinByUtxo(id));
  if (found.some((f) => !f)) {
    block("Some selected coins are no longer available. Refresh Coins and select them again.");
    return;
  }
  if (found.some((f) => f.coin.frozen)) {
    block("Frozen coins cannot be spent. Unfreeze the coin first, or select different coins.");
    return;
  }
  if (found.some((f) => f.coin.is_fidelity_bond || f.coin.fidelity_bond)) {
    block("Fidelity bond coins cannot be spent in Send. Manage them in the Maker tab in Expert mode.");
    return;
  }
  const pockets = Array.from(new Set(found.map((f) => String(f.mixdepth))));
  if (pockets.length !== 1) {
    block("These coins are in different pockets. Spending them together would link those pockets. Select coins from one pocket only.",
      mode === "expert" ? "Blocked to protect privacy" : "Blocked in Easy mode");
    return;
  }
  const md = Number(pockets[0]);
  if (!Number.isInteger(md) || md < 0) {
    block("The selected coin has no valid pocket. Refresh Coins and try again.");
    return;
  }

  const meta = selectedCoinMeta();
  const safety = CoinsView.evaluateSelectionSafety(meta, mode);
  if (mode !== "expert") {
    const bar = CoinsView.renderCombineBar(meta, "easy");
    const selectionBar = CoinsView.renderCoinsSelectionBar(meta, "easy");
    if (bar.blockedReason || !safety.ok || selectionBar.mixedPrivacyWarning) {
      block(bar.blockedReason ||
        (safety.hardBlocks[0] && CoinsView.easyRestrictionMessage(safety.hardBlocks[0].code)) ||
        CoinsView.easyRestrictionMessage("linked_with_clean"), "Blocked in Easy mode");
      return;
    }
  }

  try {
    const result = await call("check_spend", { utxoIds: ids.slice() });
    if (!current()) return;
    if (currentMode() !== mode || JSON.stringify([currentMode(), coinsCheckedIds()]) !== key) {
      block("Your selection or mode changed. Click Send selected again.", "Selection changed");
      return;
    }
    if (!result || typeof result !== "object") {
      throw new Error("The wallet did not return a privacy check. Try again.");
    }
    // The coin list may have refreshed while the check was running.
    const latest = ids.map((id) => findCoinByUtxo(id));
    if (latest.some((f) => !f || f.coin.frozen || f.coin.is_fidelity_bond ||
        f.coin.fidelity_bond || Number(f.mixdepth) !== md)) {
      block("Some selected coins changed or are no longer spendable. Refresh Coins and select them again.");
      return;
    }

    const check = Object.assign({}, result, {
      blocks: (result.blocks || []).slice(),
      warnings: (result.warnings || []).slice(),
    });
    if (result.mixdepth != null && Number(result.mixdepth) !== md) {
      check.blocks.push({ code: "invalid_selection", message: "The selected coins no longer match this pocket. Refresh Coins and try again." });
    }

    // check_spend returns base warnings; apply the same mode rules as Send.
    const cares = latest.map((f) => {
      const group = ((lastCoinsView && lastCoinsView.mixdepths) || [])
        .find((g) => Number(g.mixdepth) === Number(f.mixdepth));
      return CoinsView.classifyCoinCare(f.coin, group && group.warnings).kind;
    });
    const mixesCare = latest.length > 1 &&
      cares.includes("cleaner") &&
      cares.some((k) => k === "needs_care" || k === "caution");
    if (mixesCare && !check.warnings.some((w) => w.code === "leftover_with_clean")) {
      check.warnings.push({
        code: "leftover_with_clean",
        severity: "warning",
        message: "Warning: combining these coins links leftover or reused coins with cleaner coins.",
      });
    }
    if (mode !== "expert") {
      check.warnings = check.warnings.filter((w) => {
        if (["unconfirmed_coin", "address_reuse", "leftover_with_clean"].includes(String(w.code || ""))) {
          check.blocks.push(Object.assign({}, w, {
            severity: "block",
            message: String(w.message || "This selection is blocked in Easy mode.").replace(/^Warning:/, "Blocked (Easy mode):"),
          }));
          return false;
        }
        return true;
      });
      if (latest.some((f) => !(Number(f.coin.confirmations) > 0)) &&
          !check.blocks.some((b) => b.code === "unconfirmed_coin")) {
        check.blocks.push({ code: "unconfirmed_coin", severity: "block",
          message: "Blocked (Easy mode): wait for the selected coins to confirm before sending." });
      }
    }
    check.allowed = result.allowed === true && check.blocks.length === 0;
    if (!check.allowed) {
      if (box) box.innerHTML = CoinsView.renderSpendCheck(check).html;
      revealCoinsFeedback();
      return;
    }

    if (mode === "expert") {
      const warnings = CoinsView.expertPrivacyWarnings(check);
      for (const w of check.warnings) {
        if (w.code === "leftover_with_clean" && !warnings.some((x) => x.code === w.code)) {
          warnings.push({ severity: "warn", code: w.code, message: w.message, requiresAck: true });
        }
      }
      const acknowledged = acknowledgedKey === key && coinsSendAck === key;
      const gate = CoinsView.renderExpertPrivacyGate(warnings, acknowledged);
      if (gate.needsAck && !gate.canProceed) {
        coinsSendAck = null;
        if (box) {
          box.innerHTML = CoinsView.renderSpendCheck(check).html + gate.html +
            '<p><button type="button" id="btn-coins-continue-send" disabled ' +
            'title="Acknowledge the privacy warning to continue to Send">Continue to Send</button></p>';
          const ack = $("expert-privacy-ack");
          const next = $("btn-coins-continue-send");
          if (ack) {
            ack.onchange = () => {
              if (seq !== coinsSendCheckSeq || epoch !== walletEpoch) return;
              coinsSendAck = ack.checked ? key : null;
              expertPrivacyAcked = !!ack.checked;
              if (next) next.disabled = !ack.checked;
            };
          }
          if (next) {
            next.onclick = () => {
              if (seq !== coinsSendCheckSeq || epoch !== walletEpoch) return;
              if (coinsSendAck !== key) {
                revealCoinsFeedback();
                return;
              }
              return openSendForSelectedCoins(key);
            };
          }
        }
        revealCoinsFeedback();
        return;
      }
    }

    if (sendInFlight) {
      block("A payment is still being sent. Wait for it to finish before starting another.", "Payment in progress");
      return;
    }
    coinsSendAck = null;
    pendingSendUtxoIds = ids.slice();
    invalidateSendPreview();
    showWalletView("dashboard");
    openSendPanel();
    sendPocketTouched = true;
    if ($("send-mixdepth")) $("send-mixdepth").value = String(md);
    paintSendPanel();
    if (box) box.innerHTML = "";
    const sendRoot = $("send-panel-root");
    if (sendRoot && typeof sendRoot.scrollIntoView === "function") {
      try { sendRoot.scrollIntoView({ block: "start" }); } catch (_) {}
    }
  } catch (e) {
    if (!current()) return;
    showError("spend-check-result", e);
    revealCoinsFeedback();
  }
}

function uiMode() {
  try {
    const m = (document.body.getAttribute("data-mode") || "easy").toLowerCase();
    return m === "expert" ? "expert" : "easy";
  } catch (e) {
    return "easy";
  }
}

function paintReceiveInfo(info) {
  let rendered = { html: "" };
  if (window.CoinsView) {
    rendered = CoinsView.renderReceiveAddress(info, { mode: uiMode() });
  } else {
    rendered = { html: JSON.stringify(info, null, 2), address: info && info.address };
  }
  if ($("recv-quick")) {
    $("recv-quick").classList.remove("hidden");
    $("recv-quick").innerHTML = rendered.html;
  }
  setHeroActionHighlight("receive");
  bindReceiveActions(info && info.mixdepth != null ? info.mixdepth : 0);
  return rendered;
}

function bindReceiveActions(mixdepth) {
  // Receive lives only on the wallet home card (#recv-quick); the Coins page
  // never shows a duplicate Receive card. Bind every matching button.
  document.querySelectorAll(".btn-recv-copy").forEach((copyBtn) => {
    copyBtn.onclick = async () => {
      const addr = copyBtn.getAttribute("data-address") || (copyBtn.closest(".recv-card") || document).querySelector(".recv-addr")?.textContent || "";
      const originalLabel = copyBtn.textContent;
      if (await copyTextToClipboard(addr)) {
        copyBtn.textContent = "Copied";
        setTimeout(() => { copyBtn.textContent = originalLabel; }, 1200);
      } else {
        copyBtn.textContent = "Copy failed";
        showError("recv-quick", "Copy failed — select the address and copy it manually.");
        setTimeout(() => { copyBtn.textContent = originalLabel; }, 1600);
      }
    };
  });
  document.querySelectorAll(".btn-recv-new").forEach((newBtn) => {
    newBtn.onclick = () => newReceiveFor(mixdepth);
  });
}

/** Show the current unused receive address (does not burn an index). */
async function showCurrentReceive(mixdepth) {
  const md = Number(mixdepth);
  lastReceiveMixdepth = Number.isFinite(md) ? md : 0;
  const epoch = walletEpoch; const seq = ++receiveSeq;
  receiveInFlight = true;
  document.querySelectorAll(".btn-recv-new").forEach((b) => { b.disabled = true; });
  try {
    const info = await call("current_receive_address", { mixdepth: md });
    if (epochStale(epoch) || seq !== receiveSeq) return;
    paintReceiveInfo(info);
  } catch (e) {
    if (epochStale(epoch) || seq !== receiveSeq) return;
    // fall back ONLY when the peek command itself is missing;
    // any other failure (locked, backend down) must not burn an index.
    if (!isCommandMissingError(e)) {
      if ($("recv-quick")) { $("recv-quick").classList.remove("hidden"); showError("recv-quick", e); }
      return;
    }
    try {
      const addr = await call("receive_address", { mixdepth: md });
      if (epochStale(epoch) || seq !== receiveSeq) return;
      paintReceiveInfo({ mixdepth: md, label: "Mixdepth " + md, address: addr,
        index: "\u2014", derivation_path: "", warnings: [] });
    } catch (e2) {
      if ($("recv-quick")) { $("recv-quick").classList.remove("hidden"); showError("recv-quick", e2); }
    }
  } finally {
    if (seq === receiveSeq) {
      receiveInFlight = false;
      document.querySelectorAll(".btn-recv-new").forEach((b) => { b.disabled = false; });
    }
  }
}

/** Allocate a brand-new receive address (advances index). */
async function newReceiveFor(mixdepth) {
  if (receiveInFlight) return;
  const md = Number(mixdepth);
  lastReceiveMixdepth = Number.isFinite(md) ? md : 0;
  if ($("view-dashboard") && $("view-dashboard").classList.contains("hidden")) {
    showWalletView("dashboard");
  }
  const epoch = walletEpoch; const seq = ++receiveSeq;
  receiveInFlight = true;
  document.querySelectorAll(".btn-recv-new").forEach((b) => { b.disabled = true; });
  try {
    const info = await call("new_receive_address", { mixdepth: md });
    if (epochStale(epoch) || seq !== receiveSeq) return;
    paintReceiveInfo(info);
  } catch (e) {
    if (epochStale(epoch) || seq !== receiveSeq) return;
    if ($("recv-quick")) { $("recv-quick").classList.remove("hidden"); showError("recv-quick", e); }
  } finally {
    if (seq === receiveSeq) {
      receiveInFlight = false;
      document.querySelectorAll(".btn-recv-new").forEach((b) => { b.disabled = false; });
    }
  }
}

function bindCoinActions() {
  bindCoinLabelActions();
  bindCopyButtons(document);
  bindTxidLinks(document);
  document.querySelectorAll(".btn-mix-pocket").forEach((btn) => {
    btn.onclick = () => openMixPanel(Number(btn.getAttribute("data-mixdepth") || 0));
  });
  document.querySelectorAll(".btn-send-pocket").forEach((btn) => {
    btn.onclick = () => {
      const md = Number(btn.getAttribute("data-mixdepth") || 0);
      pendingSendUtxoIds = null;
      showWalletView("dashboard");
      openSendPanel();
      sendPocketTouched = true;
      if ($("send-mixdepth")) $("send-mixdepth").value = String(md);
      paintSendPanel();
    };
  });
  document.querySelectorAll(".btn-new-recv").forEach((btn) => {
    btn.onclick = () => newReceiveFor(btn.getAttribute("data-mixdepth"));
  });
  document.querySelectorAll(".btn-unfreeze").forEach((btn) => {
    btn.onclick = () => freezeOrUnfreezeCoin(btn.getAttribute("data-utxo"), false);
  });
}

function passwordStrengthText(pw) {
  if (!pw) return "";
  if (window.SetupView && SetupView.passwordProblem) {
    const problem = SetupView.passwordProblem(pw);
    if (problem) return problem;
  }
  const len = Array.from(pw).length;
  if (len >= 20) return "Strong length. A memorable phrase like this is a good choice.";
  if (len >= 16) return "Good length. Longer is stronger if you can remember it.";
  return "Meets the rule. A longer phrase would be stronger.";
}

function setupPasswordHints() {
  if (!window.SetupView) return;
  [["password", "password-strength"], ["recover-password", "recover-password-strength"]].forEach(([inputId, outId]) => {
    const input = $(inputId);
    const out = $(outId);
    if (!input || !out || input.dataset.strengthBound) return;
    input.dataset.strengthBound = "1";
    input.addEventListener("input", () => {
      out.textContent = passwordStrengthText(input.value);
    });
  });
  const rule = SetupView.passwordRuleText();
  if ($("password-rule")) $("password-rule").textContent = rule;
  document.querySelectorAll(".recover-password-rule").forEach((el) => {
    el.textContent = rule;
  });
  const nameRule = SetupView.walletNameRuleText();
  if ($("wallet-name-rule")) $("wallet-name-rule").textContent = nameRule;
  document.querySelectorAll(".recover-wallet-name-rule").forEach((el) => {
    el.textContent = nameRule;
  });
}

/**
 * Strict amount parse: { ok, sats, sweep, error }. Invalid / empty /
 * comma-decimal / hex / exponent / sub-satoshi input is an error, never
 * amount 0. sats 0 (sweep) is reachable only via the explicit Max control
 * (opts.sweep), never by typing 0.
 */
function parseAmountInput(raw, unit, opts) {
  if (window.FormHelpers) return FormHelpers.parseAmountToSats(raw, unit, opts);
  return { ok: false, sats: null, sweep: false, error: "Amount parser unavailable." };
}

/** Any edit to the Send form invalidates the preview and its privacy ack. */
function invalidateSendPreview() {
  lastSendSnapshot = null;
  sendPrivacyAcked = false;
  const ack = $("send-privacy-ack");
  if (ack) ack.checked = false;
  const btn = $("btn-send-confirm");
  if (btn && lastSendPreview) {
    btn.disabled = true;
    btn.title = "Send settings changed — press Preview send again";
  }
  if (lastSendPreview && !$("send-preview-stale")) {
    const box = $("send-preview");
    if (box && document.createElement) {
      const note = document.createElement("p");
      note.className = "hint send-preview-stale";
      note.id = "send-preview-stale";
      note.setAttribute("role", "status");
      note.textContent =
        "Send settings changed since this preview. Press Preview send again before you confirm.";
      box.appendChild(note);
    }
  }
}

/**
 * Max/sweep display total: the group the backend sweep would actually
 * use (cleaner preferred when viable, otherwise the needs-care group
 * alone; never combined), not the whole pocket. A backend-provided
 * group total wins when present.
 */
function sendMaxGroup(mixdepth) {
  const md = ((lastCoinsView && lastCoinsView.mixdepths) || [])
    .find((m) => Number(m.mixdepth) === Number(mixdepth));
  if (!md) return { sats: 0, label: "" };
  const backendTotal = [md.send_max_group_total_sats, md.max_group_total_sats, md.group_total_sats]
    .map((v) => (v == null ? null : Number(v)))
    .find((v) => v != null && Number.isFinite(v) && v > 0);
  if (backendTotal != null) {
    return { sats: backendTotal, label: "Max amount is the selected coin group total (" +
      backendTotal.toLocaleString("en-US") + " sats) before the network fee." };
  }
  let cleaner = 0, cleanerCount = 0, care = 0;
  for (const c of md.coins || []) {
    if (!c || c.frozen || c.is_fidelity_bond || c.fidelity_bond) continue;
    if (Number(c.confirmations) <= 0 || !(Number(c.value_sats) > 0)) continue;
    const needsCare = String(c.chain || "").toLowerCase() === "change" || !!c.address_reused;
    if (needsCare) care += Number(c.value_sats) || 0;
    else { cleaner += Number(c.value_sats) || 0; cleanerCount += 1; }
  }
  if (!cleaner && !care) {
    const fallback = Number(md.spendable_sats) > 0 ? Number(md.spendable_sats) : Number(md.total_sats) || 0;
    return { sats: fallback, label: "" };
  }
  // Backend viability at the 1 sat/vB floor: cleaner total must exceed
  // the sweep fee estimate plus dust, else needs-care sweeps alone.
  const feeFloor = 11 + 68 * Math.max(1, Math.min(cleanerCount, 100)) + 31;
  const cleanerViable = cleaner > 0 && cleaner > feeFloor + 546;
  if (cleanerViable || !care) {
    return { sats: cleaner, label: care > 0
      ? "Max uses the cleaner group only (" + cleaner.toLocaleString("en-US") +
        " sats before fees); Needs care coins in this pocket stay separate and are not included."
      : "Max amount is the cleaner group total (" + cleaner.toLocaleString("en-US") + " sats) before the network fee." };
  }
  return { sats: care, label: "Max uses the Needs care group on its own (" +
    care.toLocaleString("en-US") + " sats before fees) because the cleaner group is too small to sweep; the groups are not combined." };
}

function pocketOptionsFromCoins(view) {
  const out = [];
  for (const md of (view && view.mixdepths) || []) {
    let incomingSats = md.incoming_sats != null ? Number(md.incoming_sats) || 0 : null;
    let incomingCount = md.incoming_coin_count != null
      ? Number(md.incoming_coin_count) || 0
      : md.incoming_count != null ? Number(md.incoming_count) || 0 : null;
    if (incomingSats == null || incomingCount == null) {
      let sum = 0;
      let count = 0;
      for (const c of md.coins || []) {
        if (!c || c.frozen) continue;
        if (Number(c.confirmations) === 0 && Number(c.value_sats) > 0) {
          sum += Number(c.value_sats);
          count += 1;
        }
      }
      if (incomingSats == null) incomingSats = sum;
      if (incomingCount == null) incomingCount = count;
    }
    // Exact sweepable = confirmed (>=1 conf), unfrozen, non-bond coins in this pocket
    // (used for Send Max). Mix requires >=5 confirmations (TAKER_UTXO_AGE_CONFIRMATIONS),
    // so also track mix_ready_sats (>=5 conf) and maturing_sats (1..4 conf) separately.
    let sweepable = null;
    let mixReady = null;
    let maturing = 0;
    let maturingMaxConf = 0;
    if (Array.isArray(md.coins) && md.coins.length) {
      sweepable = 0;
      mixReady = 0;
      for (const c of md.coins) {
        if (!c || c.frozen || c.is_fidelity_bond || c.fidelity_bond) continue;
        const val = Number(c.value_sats) || 0;
        const conf = Number(c.confirmations) || 0;
        if (conf <= 0 || val <= 0) continue;
        sweepable += val;
        if (conf >= 5) {
          mixReady += val;
        } else {
          maturing += val;
          if (conf > maturingMaxConf) maturingMaxConf = conf;
        }
      }
    }
    if (!sweepable) {
      sweepable = Number(md.spendable_sats) > 0 ? Number(md.spendable_sats)
        : Number(md.available_sats) > 0 ? Number(md.available_sats)
        : Number(md.total_sats) || 0;
    }
    out.push({
      mixdepth: md.mixdepth,
      spendable_sats: md.spendable_sats != null ? md.spendable_sats : sweepable,
      sweepable_sats: sweepable,
      mix_ready_sats: mixReady != null ? mixReady : (md.spendable_sats != null ? md.spendable_sats : sweepable),
      maturing_sats: maturing,
      maturing_max_conf: maturingMaxConf,
      total_sats: md.total_sats != null ? md.total_sats : 0,
      incoming_sats: incomingSats,
      incoming_count: incomingCount,
      incoming_coin_count: incomingCount,
    });
  }
  return out;
}

function needsCareCoinsFromView(view) {
  const out = [];
  if (!view || !window.CoinsView || !CoinsView.classifyCoinCare) return out;
  for (const md of view.mixdepths || []) {
    for (const c of md.coins || []) {
      const care = CoinsView.classifyCoinCare(c, md.warnings || []);
      if (care && care.kind === "needs_care") {
        out.push({
          utxo: c.utxo,
          mixdepth: md.mixdepth,
          value_sats: c.value_sats != null ? c.value_sats : c.value || 0,
        });
      }
    }
  }
  return out;
}

/**
 * The coin list changed. Drop a Needs-care / selected coin that is no longer
 * in the fresh list (it was spent), and repaint an open Send panel from the
 * fresh lastCoinsView so pocket balances and the Needs care list are current.
 * paintSendPanel keeps the destination, amount text, and unit. It never
 * keeps the typed password: repaints clear it and it must be re-entered.
 */
function isReceivePanelOpen() {
  const q = $("recv-quick");
  if (q && !q.classList.contains("hidden") && String(q.innerHTML || "").trim()) return true;
  return false;
}

function shownReceiveAddress() {
  const el =
    document.querySelector("#recv-quick .recv-addr");
  return el ? String(el.textContent || "").trim() : "";
}

/**
 * If Receive is open and Sync moved past a funded address, repaint the
 * address + QR. Peek only — never allocate a new index here.
 */
async function refreshOpenReceiveAfterSync() {
  if (!isReceivePanelOpen()) return;
  const md = lastReceiveMixdepth != null ? Number(lastReceiveMixdepth) : 0;
  const before = shownReceiveAddress();
  const epoch = walletEpoch;
  try {
    const info = await call("current_receive_address", { mixdepth: md });
    if (epochStale(epoch)) return;
    if (info && info.address && info.address !== before) {
      paintReceiveInfo(info);
    }
  } catch (_) {
    /* keep the on-screen address if peek fails */
  }
}

function onCoinsViewRefreshed() {
  if (pendingSendUtxoIds && pendingSendUtxoIds.length && lastCoinsView) {
    const present = new Set();
    for (const group of lastCoinsView.mixdepths || []) {
      for (const c of group.coins || []) {
        if (c && c.utxo) present.add(String(c.utxo));
      }
    }
    const kept = pendingSendUtxoIds.filter((id) => present.has(String(id)));
    if (kept.length !== pendingSendUtxoIds.length) {
      pendingSendUtxoIds = kept.length ? kept : null;
      // A preview built from a coin that is gone must not stay confirmable.
      lastSendPreview = null;
      lastSendSnapshot = null;
      sendPrivacyAcked = false;
    }
  }
  const root = $("send-panel-root");
  if (!root || !window.DashboardView) return;
  if (root.classList.contains("hidden")) return;
  paintSendPanel();
}

function sendFormValues() {
  const md = $("send-mixdepth");
  const amt = $("send-amount");
  const dest = $("send-destination");
  const pw = $("send-password");
  const unitEl = $("send-amount-unit");
  const unit = unitEl ? String(unitEl.value || sendAmountUnit || "btc") : sendAmountUnit || "btc";
  sendAmountUnit = unit === "sats" ? "sats" : "btc";
  const ids = typeof selectedUtxoIds === "function" ? selectedUtxoIds().filter(Boolean) : [];
  let mixdepth = md ? Number(md.value) || 0 : 0;
  if (ids.length && lastCoinsView && lastCoinsView.mixdepths) {
    for (const group of lastCoinsView.mixdepths) {
      for (const c of group.coins || []) {
        if (c.utxo === ids[0]) {
          mixdepth = group.mixdepth;
          break;
        }
      }
    }
  }
  const rawAmount = amt ? String(amt.value == null ? "" : amt.value) : "";
  const parsed = parseAmountInput(rawAmount, sendAmountUnit, { sweep: sendSweep });
  const feeChecked = document.querySelector("input[data-fee-choice]:checked");
  if (feeChecked) sendFeeState.choice = feeChecked.getAttribute("data-fee-choice");
  const feeCustomEl = $("send-fee-custom");
  if (feeCustomEl) sendFeeState.customSatVb = feeCustomEl.value;
  return {
    destination: dest ? String(dest.value || "").trim() : "",
    amount_sats: parsed.ok ? parsed.sats : null,
    amount_error: parsed.ok ? null : parsed.error,
    amount_raw: rawAmount,
    sweep: sendSweep,
    fee_choice: sendFeeState.choice,
    fee_custom_sat_vb: sendFeeState.customSatVb,
    mixdepth: mixdepth,
    password: pw ? pw.value : "",
    utxo_ids: ids,
    amountUnit: sendAmountUnit,
    mode: currentMode(),
  };
}

function paintSendPanel(extra) {
  const root = $("send-panel-root");
  if (!root || !window.DashboardView) return;
  extra = extra || {};
  const preferFocus =
    currentMode() === "easy" &&
    window.CoinsView &&
    CoinsView.preferEasySendFocus &&
    lastCoinsView
      ? CoinsView.preferEasySendFocus(lastCoinsView)
      : null;
  const vals = sendFormValues();
  let mixdepth = vals.mixdepth;
  if (
    currentMode() === "easy" &&
    !sendPocketTouched &&
    !(vals.utxo_ids && vals.utxo_ids.length) &&
    preferFocus &&
    preferFocus.mixdepth != null &&
    !lastSendPreview
  ) {
    mixdepth = Number(preferFocus.mixdepth);
  }
  const previewCurrent =
    !!lastSendPreview &&
    !!lastSendSnapshot &&
    window.FormHelpers &&
    FormHelpers.sendSnapshotMatches(lastSendSnapshot, Object.assign({}, vals, { mixdepth: mixdepth }));
  const rendered = DashboardView.renderSendPanel({
    mode: currentMode(),
    preferFocus: preferFocus,
    preview: lastSendPreview,
    previewCurrent: previewCurrent,
    result: lastSendResult,
    error: extra.error || "",
    mixdepth: mixdepth,
    amount_sats: vals.amount_sats,
    amountRaw: vals.amount_raw,
    sweep: vals.sweep,
    network: lastSessionStatus && lastSessionStatus.network,
    destination: vals.destination,
    utxoIds: vals.utxo_ids,
    feeChoice: vals.fee_choice,
    feeCustomSatVb: vals.fee_custom_sat_vb,
    broadcastModalDismissed: broadcastModalDismissed,
    privacyAck: sendPrivacyAcked,
    amountUnit: vals.amountUnit || sendAmountUnit,
    unknownOutcome: sendUnknownOutcome,
    maxDisplaySats: sendMaxGroup(mixdepth).sats,
    maxGroupLabel: sendMaxGroup(mixdepth).label,
    pockets: pocketOptionsFromCoins(lastCoinsView),
    coinsView: lastCoinsView,
    sending: sendInFlight,
    needsCareCoins: needsCareCoinsFromView(lastCoinsView),
    selectedTotalSats: (() => {
      if (!vals.utxo_ids || !vals.utxo_ids.length || !lastCoinsView) return null;
      const wanted = new Set(vals.utxo_ids.map(String));
      let total = 0;
      for (const group of lastCoinsView.mixdepths || []) {
        for (const c of group.coins || []) {
          if (wanted.has(String(c.utxo))) total += Number(c.value_sats) || 0;
        }
      }
      return total || null;
    })(),
  });
  const modalFocusId = (() => {
    const modal = $("send-broadcast-modal");
    const active = document.activeElement;
    return modal && active && modal.contains(active) && active.id ? active.id : "";
  })();
  root.innerHTML = rendered.html;
  // The password is deliberately NOT restored across repaints: it must be
  // re-entered for Confirm Send after Preview (and after any refresh).
  bindSendPanelHandlers();
  if (modalFocusId && $("send-broadcast-modal") && $(modalFocusId)) {
    try { $(modalFocusId).focus(); } catch (_) {}
  }
  bindCopyButtons(root);
  bindTxidLinks(root);
}

/** Update advisory hints without repainting the form or losing typed input. */
function refreshSendPrivacyHints() {
  const box = $("send-privacy-hints");
  if (!box || !window.DashboardView || !DashboardView.renderSendPrivacyHints) return;
  const vals = sendFormValues();
  const previewCurrent = !!lastSendPreview && !!lastSendSnapshot && !!window.FormHelpers &&
    FormHelpers.sendSnapshotMatches(lastSendSnapshot, vals);
  box.innerHTML = DashboardView.renderSendPrivacyHints({
    coinsView: lastCoinsView,
    mixdepth: vals.mixdepth,
    amount_sats: vals.amount_sats,
    sweep: vals.sweep,
    utxoIds: vals.utxo_ids,
    destination: vals.destination,
    feeChoice: vals.fee_choice,
    feeCustomSatVb: vals.fee_custom_sat_vb,
    preview: lastSendPreview,
    previewCurrent: previewCurrent,
    result: lastSendResult,
    unknownOutcome: sendUnknownOutcome,
    sending: sendInFlight,
  });
  bindSendAvoidChange();
}

function bindSendAvoidChange() {
  const btn = $("btn-send-avoid-change");
  if (!btn) return;
  btn.onclick = () => {
    if (sendInFlight || sendUnknownOutcome) return;
    // Reuse the explicit Max path. This only changes the form; the user
    // must still preview and confirm the payment.
    const max = $("btn-send-max");
    if (max && !max.disabled && typeof max.onclick === "function") {
      max.onclick();
      const amount = $("send-amount");
      if (amount && amount.focus) amount.focus();
    }
  };
}

function bindSendPanelHandlers() {
  const root = $("send-panel-root");
  if (!root) return;
  bindSendAvoidChange();
  root.querySelectorAll("[data-fee-choice]").forEach((input) => {
    input.addEventListener("change", () => {
      sendFeeState.choice = input.getAttribute("data-fee-choice");
      const customEl = $("send-fee-custom");
      if (customEl) sendFeeState.customSatVb = customEl.value;
      invalidateSendPreview();
      paintSendPanel();
    });
  });
  const feeCustom = $("send-fee-custom");
  if (feeCustom) {
    feeCustom.addEventListener("input", () => {
      sendFeeState.choice = "custom";
      sendFeeState.customSatVb = feeCustom.value;
      invalidateSendPreview();
      refreshSendPrivacyHints();
    });
    feeCustom.addEventListener("change", () => {
      sendFeeState.customSatVb = feeCustom.value;
      paintSendPanel();
    });
  }
  root.querySelectorAll("[data-action='clear-send-selection']").forEach((btn) => {
    btn.onclick = () => {
      pendingSendUtxoIds = null;
      document.querySelectorAll(".coin-check").forEach((el) => { el.checked = false; });
      expertPrivacyAcked = false;
      invalidateSendPreview();
      paintSendPanel();
      paintCombineBar();
    };
  });
  root.querySelectorAll("[data-action='dismiss-broadcast-modal']").forEach((el) => {
    el.addEventListener("click", (ev) => {
      // Backdrop dismiss only when the backdrop itself is clicked;
      // Done button always dismisses. Copy buttons inside keep working.
      if (el.id === "send-broadcast-backdrop" && ev.target !== el) return;
      dismissBroadcastModal();
    });
  });
  syncBroadcastModal();
  const go = $("btn-goto-mixdepths-send");
  if (go) {
    go.onclick = () => {
      root.classList.add("hidden");
      showWalletView("mixdepths");
    };
  }
  const dry = $("btn-send-dry-hint");
  if (dry) {
    dry.onclick = () => {
      root.classList.add("hidden");
      showWalletView("mixdepths");
      runDrySpendCheck();
    };
  }
  const ack = $("send-privacy-ack");
  if (ack) {
    ack.onchange = () => {
      sendPrivacyAcked = !!ack.checked;
      updateSendConfirmButtonInPlace();
    };
  }
  const pocketSel = $("send-mixdepth");
  if (pocketSel) {
    pocketSel.onchange = () => {
      sendPocketTouched = true;
      pendingSendUtxoIds = null; // stale selection from another pocket
      document.querySelectorAll(".coin-check").forEach((el) => { el.checked = false; });
      invalidateSendPreview();
      paintSendPanel(); // Max amount re-populates for the new pocket
    };
  }
  // Typing in destination / amount invalidates the preview + ack at once.
  // Manual amount entry also cancels an earlier Max/sweep choice.
  const destInput = $("send-destination");
  if (destInput) {
    destInput.addEventListener("input", () => {
      invalidateSendPreview();
      refreshSendPrivacyHints();
    });
  }
  const amtInput = $("send-amount");
  if (amtInput) {
    amtInput.addEventListener("input", () => {
      const equiv = $("send-amount-equiv");
      if (equiv && window.DashboardView) {
        const parsed = parseAmountInput(amtInput.value, sendAmountUnit, { sweep: false });
        equiv.textContent = parsed.ok && parsed.sats > 0
          ? "= " + DashboardView.satsWithBtc(parsed.sats)
          : "Type an amount to see it in sats and BTC.";
      }
      if (sendSweep) {
        sendSweep = false;
        const maxBtn = $("btn-send-max");
        if (maxBtn) {
          maxBtn.classList.remove("active");
          maxBtn.setAttribute("aria-pressed", "false");
        }
      }
      invalidateSendPreview();
      refreshSendPrivacyHints();
    });
  }
  const previewBtn = $("btn-send-preview");
  if (previewBtn) {
    previewBtn.onclick = () => previewSendFlow();
  }
  const confirmBtn = $("btn-send-confirm");
  if (confirmBtn) {
    confirmBtn.onclick = () => confirmSendFlow();
  }
  const pasteBtn = $("btn-send-paste");
  if (pasteBtn) {
    pasteBtn.onclick = async () => {
      try {
        let text = "";
        if (navigator.clipboard && navigator.clipboard.readText) {
          text = await navigator.clipboard.readText();
        }
        if ($("send-destination") && text) {
          $("send-destination").value = String(text).trim();
          invalidateSendPreview();
          refreshSendPrivacyHints();
        }
      } catch (e) {
        paintSendPanel({ error: "Could not paste from clipboard." });
      }
    };
  }
  const learn = $("btn-send-learn-more");
  if (learn) {
    learn.onclick = () => {
      const box = $("send-learn-more-text");
      if (box) {
        box.classList.toggle("hidden");
        learn.setAttribute("aria-expanded", box.classList.contains("hidden") ? "false" : "true");
      }
    };
  }
  const unitSats = $("btn-unit-sats");
  const unitBtc = $("btn-unit-btc");
  function switchUnit(next) {
    const vals = sendFormValues();
    const target = next === "sats" ? "sats" : "btc";
    if (target === sendAmountUnit) return;
    sendAmountUnit = target;
    // Unit switch alone preserves the sats amount and a still-valid preview:
    // the snapshot is in sats, so it still matches exactly.
    if (vals.sweep || vals.amount_sats == null) {
      paintSendPanel();
      if (!vals.sweep && $("send-amount")) $("send-amount").value = vals.amount_raw;
      if ($("send-amount-unit")) $("send-amount-unit").value = sendAmountUnit;
      return;
    }
    paintSendPanel();
    if ($("send-amount") && window.FormHelpers) {
      $("send-amount").value = FormHelpers.formatAmountForUnit(vals.amount_sats, sendAmountUnit);
    }
    if ($("send-amount-unit")) $("send-amount-unit").value = sendAmountUnit;
  }
  if (unitSats) unitSats.onclick = () => switchUnit("sats");
  if (unitBtc) unitBtc.onclick = () => switchUnit("btc");
  const maxBtn = $("btn-send-max");
  if (maxBtn) {
    maxBtn.onclick = () => {
      // Explicit Max is the only sweep path. The backend still receives
      // amount 0, but only because this control set sendSweep — a typed
      // 0 or an invalid amount can never reach it.
      sendSweep = true;
      invalidateSendPreview();
      paintSendPanel();
      // Belt-and-braces: #send-amount must show the exact sweepable amount.
      const vals = sendFormValues();
      const sweepable = vals.utxo_ids && vals.utxo_ids.length
        ? null : sendMaxGroup(vals.mixdepth).sats;
      if ($("send-amount") && sweepable > 0 && window.FormHelpers) {
        $("send-amount").value = FormHelpers.formatAmountForUnit(sweepable, sendAmountUnit);
      }
    };
  }
  const reconcileBtn = $("btn-send-reconcile");
  if (reconcileBtn) {
    reconcileBtn.onclick = async () => {
      reconcileBtn.disabled = true;
      try {
        await refreshCoins(); await renderActivityPlaces();
        let backendKnown = false;
        try {
          const st = await call("session_status");
          noteSessionStatus(st);
          backendKnown = !!(st && st.unlocked && st.send_outcome_unknown === false);
        } catch (_) { /* keep the flag */ }
        if (backendKnown && !sendUnknownOutcome && !coinsStaleError && !activityStaleError) {
          paintSendPanel({ error: "Reconciled from wallet history. Check History before creating a new payment." });
        } else if (sendUnknownOutcome) {
          paintSendPanel({ error: "Still could not reconcile — the wallet still reports an unknown send outcome. Do not resend yet." });
        } else {
          paintSendPanel({ error: "Still could not reconcile — do not resend yet." });
        }
      } catch (_) {
        paintSendPanel({ error: "Still could not reconcile — do not resend yet." });
      }
    };
  }
  document.querySelectorAll(".btn-send-needs-care").forEach((btn) => {
    btn.onclick = () => {
      const utxo = btn.getAttribute("data-utxo");
      const md = Number(btn.getAttribute("data-mixdepth") || 0);
      const sats = Number(btn.getAttribute("data-sats") || 0);
      pendingSendUtxoIds = utxo ? [utxo] : null;
      document.querySelectorAll(".coin-check").forEach((el) => {
        el.checked = el.getAttribute("data-utxo") === utxo;
      });
      // Sweep semantics: the whole selected coin minus fee. Never pass
      // sendSweep=false with the exact UTXO sats (no room for the fee).
      sendSweep = true;
      sendPocketTouched = true;
      invalidateSendPreview();
      paintSendPanel();
      if ($("send-mixdepth")) $("send-mixdepth").value = String(md);
      if ($("send-amount") && sats && window.FormHelpers) {
        $("send-amount").value = FormHelpers.formatAmountForUnit(sats, sendAmountUnit);
      }
      if ($("send-amount-unit")) $("send-amount-unit").value = sendAmountUnit;
    };
  });
}

async function previewSendFlow() {
  if (!requireServicesReady()) return;
  if (sendUnknownOutcome) {
    paintSendPanel({ error: "Outcome unknown — do not resend until reconciled." });
    return;
  }
  const vals = sendFormValues();
  if (window.FormHelpers && FormHelpers.parseBip21) {
    const bip = FormHelpers.parseBip21(vals.destination);
    if (bip.error) { paintSendPanel({ error: bip.error }); return; }
    if (bip.isBip21) {
      if (bip.amountSats != null && vals.sweep) {
        paintSendPanel({ error: "The bitcoin: link asks for " +
          bip.amountSats.toLocaleString("en-US") + " sats, but Max/sweep is selected, so that link amount would be ignored. " +
          "Type the amount (or clear Max) to pay the link amount, or remove the amount from the link to sweep." });
        return;
      }
      if (bip.amountSats != null && !vals.sweep && vals.amount_sats != null &&
          bip.amountSats !== vals.amount_sats) {
        paintSendPanel({ error: "The bitcoin: link amount does not match the amount entered. Check both before sending." });
        return;
      }
      vals.destination = bip.address;
      if ($("send-destination")) $("send-destination").value = bip.address;
      if (bip.amountSats != null && !vals.sweep && vals.amount_sats == null) {
        vals.amount_sats = bip.amountSats;
        if ($("send-amount")) $("send-amount").value =
          FormHelpers.formatAmountForUnit(bip.amountSats, sendAmountUnit);
      }
    }
  }
  if (!vals.destination) {
    paintSendPanel({ error: "Enter a destination address." });
    return;
  }
  if (vals.amount_sats == null) {
    lastSendPreview = null;
    lastSendSnapshot = null;
    sendPrivacyAcked = false;
    paintSendPanel({ error: vals.amount_error || "Enter a valid amount." });
    return;
  }
  const fee = sendFeePayload(vals);
  if (!fee) {
    paintSendPanel({ error: "Enter a custom network fee between 1.001 and 200 sat/vB, or choose Economy, Normal, or Fast." });
    return;
  }
  if (sendPreviewInFlight) return;
  sendPreviewInFlight = true;
  setBtnLoading($("btn-send-preview"), true, "Calculating fee…");
  const epoch = walletEpoch;
  try {
    lastSendResult = null;
    broadcastModalDismissed = false;
    const preview = await call("preview_send", {
      destination: vals.destination,
      amountSats: vals.amount_sats,
      mixdepth: vals.mixdepth,
      utxoIds: vals.utxo_ids.length ? vals.utxo_ids : null,
      mode: currentMode(),
      fee: fee,
    });
    if (epochStale(epoch)) return;
    lastSendPreview = preview;
    // Bind Confirm to exactly these values; any later edit invalidates it.
    lastSendSnapshot = window.FormHelpers
      ? FormHelpers.makeSendSnapshot(vals)
      : null;
    sendPrivacyAcked = false;
    paintSendPanel();
  } catch (e) {
    if (epochStale(epoch)) return;
    lastSendPreview = null;
    lastSendSnapshot = null;
    sendPrivacyAcked = false;
    paintSendPanel({ error: errText(e) });
  } finally {
    sendPreviewInFlight = false;
    setBtnLoading($("btn-send-preview"), false);
  }
}

async function confirmSendFlow() {
  if (!requireServicesReady()) return;
  if (sendInFlight) return;
  const vals = sendFormValues();
  if (!vals.destination) {
    paintSendPanel({ error: "Enter a destination address." });
    return;
  }
  if (vals.amount_sats == null) {
    paintSendPanel({ error: vals.amount_error || "Enter a valid amount." });
    return;
  }
  if (!vals.password) {
    paintSendPanel({ error: "Enter the wallet password to confirm Send." });
    return;
  }
  if (!lastSendPreview || !lastSendSnapshot) {
    paintSendPanel({ error: "Preview send first." });
    return;
  }
  if (!window.FormHelpers || !FormHelpers.sendSnapshotMatches(lastSendSnapshot, vals)) {
    invalidateSendPreview();
    paintSendPanel({
      error: "Send settings changed since the preview. Press Preview send again before you confirm.",
    });
    return;
  }
  if (lastSendPreview.requires_privacy_ack && !sendPrivacyAcked) {
    paintSendPanel({ error: "Acknowledge the privacy warning before Confirm Send." });
    return;
  }
  if (sendUnknownOutcome) {
    paintSendPanel({ error: "Outcome unknown — do not resend until reconciled." });
    return;
  }
  sendInFlight = true;
  setBtnLoading($("btn-send-confirm"), true, "Broadcasting transaction…");
  const epoch = walletEpoch;
  const snap = lastSendSnapshot;
  try {
    // Broadcast the previewed snapshot, never fresh form values.
    const result = await call("start_send", {
      password: vals.password,
      destination: snap.destination,
      amountSats: snap.amount_sats,
      mixdepth: snap.mixdepth,
      utxoIds: snap.utxo_ids.length ? snap.utxo_ids.slice() : null,
      mode: snap.mode,
      privacyAck: sendPrivacyAcked,
      fee: sendFeePayload(vals),
    });
    if (epochStale(epoch)) return;
    if (!result || !result.txid) {
      // No txid after submit is ambiguous: disarm and block retry.
      sendUnknownOutcome = true;
      lastSendPreview = null; lastSendSnapshot = null; sendPrivacyAcked = false;
      paintSendPanel({ error: "Outcome unknown — do not resend. No transaction id was returned; the payment may still have broadcast." });
      return;
    }
    lastSendResult = result;
    broadcastModalDismissed = false;
    lastSendPreview = null;
    lastSendSnapshot = null;
    sendSweep = false;
    sendPrivacyAcked = false;
    pendingSendUtxoIds = null;
    if ($("send-password")) $("send-password").value = "";
    paintSendPanel();
    await refreshAfterSend(result);
  } catch (e) {
    if (epochStale(epoch)) return;
    if (isUnknownSendOutcome(e)) {
      sendUnknownOutcome = true;
      lastSendPreview = null; lastSendSnapshot = null; sendPrivacyAcked = false;
      paintSendPanel({ error: "Outcome unknown — do not resend. " + errText(e) });
    } else {
      paintSendPanel({ error: errText(e) });
    }
  } finally {
    sendInFlight = false;
    setBtnLoading($("btn-send-confirm"), false);
  }
}

/**
 * After a successful Send broadcast, refresh the dashboard balance and the
 * Coins list from the wallet state the backend returned with the broadcast
 * (JoinMarket UTXO re-read when available, otherwise the last sync). Falls
 * back to `current_balance` + `list_coins_by_mixdepth`, which read the same
 * cached session state. Never triggers a new chain scan and never claims one.
 */
async function refreshAfterSend(result) {
  let painted = false;
  if (result && result.balance) {
    renderBalance(result.balance);
    painted = true;
  }
  if (!painted) {
    try {
      renderBalance(await call("current_balance"));
    } catch (_) { /* keep the previous balance on screen */ }
  }
  if (result && result.coins && $("coins-error") && window.CoinsView) {
    lastCoinsView = result.coins;
    try {
      paintCoinsList(result.coins);
    } catch (_) {
      try { await refreshCoins(); } catch (_) {}
    }
  } else {
    try { await refreshCoins(); } catch (_) {}
  }
  // The Send result was painted before the coin refresh above; repaint the
  // open Send panel from the fresh coin list (pockets, Needs care).
  onCoinsViewRefreshed();
  try { await renderActivityPlaces(); } catch (_) {}
  try { await refreshHygiene(); } catch (_) {}
  // Catch Neutrino tip so confirmed Send/Mix amounts replace the stale cache.
  try { await refreshChainTip({ quiet: true }); } catch (_) {}
}

function openSendDryRunPanel() {
  openSendPanel();
}

function openSendPanel() {
  const root = $("send-panel-root");
  if (!root || !window.DashboardView) return;
  if ($("mix-panel-root")) {
    $("mix-panel-root").classList.add("hidden");
    $("mix-panel-root").innerHTML = "";
  }
  hideMakerPanel();
  root.classList.remove("hidden");
  lastSendPreview = null;
  lastSendSnapshot = null;
  sendSweep = false;
  lastSendResult = null;
  broadcastModalDismissed = false;
  sendPrivacyAcked = false;
  sendPocketTouched = false;
  paintSendPanel();
  setHeroActionHighlight("send");
}

function preferredMixMakers() {
  if (window.UiPrefs && typeof UiPrefs.getMakers === "function") return UiPrefs.getMakers();
  return 4;
}

function walletPocketIds() {
  const ids = ((lastCoinsView && lastCoinsView.mixdepths) || [])
    .map((m) => Number(m.mixdepth)).filter(Number.isFinite);
  if (ids.length) return ids;
  const bal = ((lastBalanceView && lastBalanceView.mixdepths) || [])
    .map((m) => Number(m.mixdepth)).filter(Number.isFinite);
  return bal.length ? bal : [0, 1, 2, 3, 4];
}
function mixMakerRange() {
  const net = String((lastSessionStatus && lastSessionStatus.network) || "").toLowerCase();
  const min = 2; // JoinMarket rejects 1 maker, including on Signet
  return { min: min, max: 20 };
}
function mixGroupNote(pocketId) {
  const md = ((lastCoinsView && lastCoinsView.mixdepths) || [])
    .find((m) => Number(m.mixdepth) === Number(pocketId));
  if (!md || !window.CoinsView) return "";
  let cleaner = 0, care = 0;
  for (const c of md.coins || []) {
    if (!c || c.frozen || Number(c.confirmations) <= 0) continue;
    const k = CoinsView.classifyCoinCare(c, md.warnings || []).kind;
    if (k === "needs_care") care += Number(c.value_sats) || 0;
    else if (k === "cleaner") cleaner += Number(c.value_sats) || 0;
  }
  if (cleaner > 0 && care > 0) {
    return "This pocket has cleaner coins and Needs care leftovers. Mix uses the cleaner group (" +
      cleaner.toLocaleString("en-US") + " sats) and leaves leftovers separate, so they are not linked back in.";
  }
  if (care > 0 && cleaner === 0) {
    return "This pocket only has Needs care leftovers (" + care.toLocaleString("en-US") +
      " sats). Mixing them again is the way to clean them up.";
  }
  if (Number(pocketId) === 0 && cleaner > 0) {
    return "Pocket 0 is the unmixed deposit pocket. Mixing moves these coins to Pocket 1.";
  }
  return "";
}
function mixFormValues() {
  const md = $("mix-mixdepth");
  const amt = $("mix-amount");
  const cps = $("mix-counterparties");
  const rawAmount = amt ? String(amt.value == null ? "" : amt.value) : "";
  // The unit is owned by mixAmountUnit (set by the BTC / sats buttons).
  // Re-reading the hidden field here reset the choice back to the unit the
  // previous render wrote, so clicking "sats" never switched the unit.
  const parsed = parseAmountInput(rawAmount, mixAmountUnit, { sweep: mixSweep });
  const pocketIds = walletPocketIds();
  const maxPocket = Math.max.apply(null, pocketIds);
  const range = mixMakerRange();
  const mixdepth = window.FormHelpers
    ? FormHelpers.parseBoundedInt(md ? md.value : "0", 0, maxPocket)
    : null;
  const counterparties = window.FormHelpers
    ? FormHelpers.parseBoundedInt(cps ? cps.value : String(preferredMixMakers()), range.min, range.max)
    : null;
  return {
    mixdepth: mixdepth == null ? 0 : mixdepth,
    mixdepth_error: mixdepth == null ? "Choose a pocket from 0 to " + maxPocket + "." : null,
    amount_sats: parsed.ok ? parsed.sats : null,
    amount_error: parsed.ok ? null : parsed.error,
    amount_raw: rawAmount,
    sweep: mixSweep,
    counterparties: counterparties,
    counterparties_raw: cps ? String(cps.value == null ? "" : cps.value) : "",
    counterparties_error:
      counterparties == null ? "Makers must be a whole number from " + range.min + " to " + range.max + "." : null,
    amountUnit: mixAmountUnit,
    utxo_ids: [],
    password: $("mix-password") ? $("mix-password").value : "",
  };
}

/** Any edit to the Mix form invalidates the fee preview snapshot + ack. */
function invalidateMixPreview() {
  lastMixSnapshot = null;
  mixConfirmNotice = "";
  const ack = $("mix-privacy-ack");
  if (ack) ack.checked = false;
}

/**
 * Confirm Mix is allowed only when a successful fee preview exists for the
 * settings currently in the Mix form (mixdepth, amount, maker count).
 */
function mixConfirmGate(form) {
  const previewShown = !!(lastMixPreview && lastMixPreview.fees);
  const liveForm = form || mixFormValuesOrNull();
  const current =
    !!previewShown &&
    !!window.DashboardView &&
    DashboardView.mixPreviewMatchesSettings(lastMixPreview, liveForm) &&
    (!liveForm ||
      (!!lastMixSnapshot &&
        !!window.FormHelpers &&
        FormHelpers.mixSnapshotMatches(lastMixSnapshot, liveForm)));
  const ob = lastMixPreview && lastMixPreview.orderbook;
  const thin = !!(ob && ob.available && ob.enough_makers === false);
  const phase = lastMixStatus && lastMixStatus.phase;
  if (window.DashboardView && DashboardView.isActiveMixPhase(phase)) {
    return { enabled: false, reason: "mix_running" };
  }
  if (tumblerPlan && tumblerPlan.status === "running" && !tumblerPlan.stale) {
    return { enabled: false, reason: "tumbler_running" };
  }
  if (lastMakerStatus && (lastMakerStatus.offering ||
      lastMakerStatus.phase === "offering" || lastMakerStatus.phase === "starting")) {
    return { enabled: false, reason: "maker_running" };
  }
  if (mixStartInFlight || mixPreviewInFlight || mixConfirmRefreshing) {
    return { enabled: false, reason: "in_flight" };
  }
  if (!servicesReady) return { enabled: false, reason: "services_not_ready" };
  if (liveForm && Number(liveForm.mixdepth) >= Math.max.apply(null, walletPocketIds()) && !mixDestAcked) {
    return { enabled: false, reason: "dest_ack_required" };
  }
  if (!previewShown) return { enabled: false, reason: "preview_required" };
  if (liveForm && Number(liveForm.counterparties) !== 4) {
    const ack = $("mix-privacy-ack");
    if (ack && !ack.checked) return { enabled: false, reason: "ack_required" };
  }
  const pw = $("mix-password");
  if (pw && !pw.value) return { enabled: false, reason: "password_empty" };
  // Stale is actionable: Confirm stays clickable and refreshes the
  // preview first instead of dead-ending (see the Confirm handler).
  if (!current) return { enabled: false, reason: "preview_stale", actionable: true };
  const minSats = liveMixMinimumSats();
  if (liveForm && !liveForm.sweep && minSats != null &&
      liveForm.amount_sats != null && liveForm.amount_sats < minSats) {
    return { enabled: false, reason: "amount_below_minimum" };
  }
  if (thin) return { enabled: false, reason: "thin_orderbook" };
  return { enabled: true, reason: "" };
}

function mixFormValuesOrNull() {
  if (!$("mix-mixdepth") && !$("mix-amount") && !$("mix-counterparties")) return null;
  return mixFormValues();
}

function applyMixConfirmGate() {
  const btn = $("btn-mix-start");
  if (!btn) return;
  const gate = mixConfirmGate();
  const form = mixFormValuesOrNull();
  const ob = lastMixPreview && lastMixPreview.orderbook;
  const reasonText = mixConfirmNotice || mixConfirmReasonText(gate.reason, {
    makers: form ? form.counterparties : preferredMixMakers(),
    found: ob && ob.matching_maker_count != null
      ? ob.matching_maker_count : ob ? ob.maker_count : null,
    minSats: liveMixMinimumSats(),
  });
  // A stale preview keeps Confirm clickable: the click refreshes the
  // preview and only continues when fees have not moved materially.
  btn.disabled = !gate.enabled && !gate.actionable;
  if (gate.enabled) {
    btn.removeAttribute("aria-disabled");
    btn.removeAttribute("title");
  } else {
    btn.setAttribute("aria-disabled", "true");
    btn.title = reasonText;
  }
  btn.setAttribute("data-confirm-reason", gate.reason);
  // Show / hide the "settings changed" note without re-rendering the form.
  const stale = $("mix-preview-stale");
  if (gate.reason === "preview_stale") {
    const noteText =
      "Mix settings changed since the last fee preview. Confirm will refresh the fees first.";
    if (stale) {
      stale.textContent = noteText;
    } else {
      const actions = btn.closest ? btn.closest(".mix-actions") : null;
      if (actions && actions.parentNode) {
        const note = document.createElement("p");
        note.className = "hint mix-preview-stale";
        note.id = "mix-preview-stale";
        note.setAttribute("role", "status");
        note.textContent = noteText;
        actions.parentNode.insertBefore(note, actions);
      }
    }
  } else if (stale && stale.parentNode) {
    stale.parentNode.removeChild(stale);
  }
  // The exact disabled reason is always visible beside/under Confirm;
  // create the element if the panel markup did not render one.
  let reasonEl = $("mix-confirm-reason");
  if (!reasonEl) {
    reasonEl = document.createElement("p");
    reasonEl.className = "hint confirm-reason";
    reasonEl.id = "mix-confirm-reason";
    reasonEl.setAttribute("role", "status");
    const actions = btn.closest ? btn.closest(".mix-actions") : null;
    if (actions && actions.parentNode) {
      actions.parentNode.insertBefore(reasonEl, actions.nextSibling);
    } else if (btn.parentNode) {
      btn.parentNode.insertBefore(reasonEl, btn.nextSibling);
    }
  }
  reasonEl.textContent = reasonText;
  reasonEl.hidden = false;
}

function syncMixMakerWarning() {
  const cps = $("mix-counterparties");
  if (!cps || cps.type === "hidden") return;
  const n = Number(cps.value);
  const warn = $("mix-maker-warning");
  if (warn) warn.hidden = !Number.isFinite(n) || n === 4;
  const sumMakers = $("mix-summary-makers");
  if (sumMakers && Number.isFinite(n) && n >= 1) {
    sumMakers.textContent = n + (n === 1 ? " maker" : " makers");
  }
}

function scheduleAutoPreview() {
  // Easy mode only, and only when the form is plainly valid. The preview is
  // still bound to the exact snapshot; Confirm never auto-starts a Mix.
  if (currentMode() !== "easy" || !servicesReady) return;
  if (autoPreviewTimer) clearTimeout(autoPreviewTimer);
  autoPreviewTimer = setTimeout(() => {
    autoPreviewTimer = null;
    const v = mixFormValuesOrNull();
    if (!v || v.amount_error || v.counterparties_error || v.mixdepth_error) return;
    if (!v.sweep && !(v.amount_sats > 0)) return;
    const min = liveMixMinimumSats();
    if (!v.sweep && min != null && v.amount_sats < min) return;
    const phase = lastMixStatus && lastMixStatus.phase;
    if (window.DashboardView && DashboardView.isActiveMixPhase(phase)) return;
    if (tumblerPlan && tumblerPlan.status === "running" && !tumblerPlan.stale) return;
    if (lastMixSnapshot && window.FormHelpers &&
        FormHelpers.mixSnapshotMatches(lastMixSnapshot, v)) return;
    previewMixFlow({ auto: true }).catch(() => {});
  }, 900);
}

function bindMixFormChangeGuard() {
  ["mix-mixdepth", "mix-amount", "mix-counterparties"].forEach((id) => {
    const el = $(id);
    if (!el || el.type === "hidden") return;
    const onEdit = () => {
      if (id === "mix-amount" && mixSweep) {
        mixSweep = false;
        const maxBtn = $("btn-mix-max");
        if (maxBtn) {
          maxBtn.classList.remove("active");
          maxBtn.setAttribute("aria-pressed", "false");
        }
      }
      invalidateMixPreview();
      if (id === "mix-mixdepth") {
        mixPocketOverride = Number(el.value) || 0;
        if (mixSweep) {
          // Max display follows the newly selected pocket.
          renderMixPanelRoot();
          scheduleAutoPreview();
          return;
        }
      }
      applyMixConfirmGate();
      scheduleAutoPreview();
    };
    el.addEventListener("input", onEdit);
    el.addEventListener("change", onEdit);
    if (id === "mix-counterparties") {
      el.addEventListener("input", syncMixMakerWarning);
      el.addEventListener("change", syncMixMakerWarning);
    }
  });
  const pw = $("mix-password");
  if (pw) pw.addEventListener("input", applyMixConfirmGate);
  const ack = $("mix-privacy-ack");
  if (ack) ack.addEventListener("change", applyMixConfirmGate);
}

function scrollMixStatusIntoViewOnce() {
  const box = $("mix-status-box") || $("mix-animation");
  if (box && typeof box.scrollIntoView === "function") {
    box.scrollIntoView({ block: "nearest" });
  }
}

/** Global live indicator: derived only from the current wallet's Mix state. */
let autoMixStarting = false;

function globalMixStatusInfo() {
  if (!walletUnlockedUi) return null;
  const plan = tumblerPlan;
  const planStatus = String((plan && plan.status) || "").toLowerCase();
  const autoActive = !!plan && !plan.stale &&
    ["starting", "running", "waiting"].includes(planStatus);
  if (autoMixStarting || autoActive) {
    const info = plan && window.TumblerView && typeof TumblerView.autoMixStageState === "function"
      ? TumblerView.autoMixStageState(plan, {}) : null;
    let label = autoMixStarting || planStatus === "starting" ? "Auto-Mix · Starting" : "Auto-Mix";
    if (info && info.totalRounds > 0) {
      label = "Auto-Mix · Round " + Math.max(1, info.round) + "/" + info.totalRounds;
    }
    const phases = plan && Array.isArray(plan.phases) ? plan.phases : [];
    const current = phases[Number(plan && plan.current_phase) || 0];
    const cs = String((current && current.status) || "").toLowerCase();
    let detail = "Auto-Mix is running.";
    if (autoMixStarting || planStatus === "starting") detail = "Auto-Mix is starting.";
    else if (planStatus === "waiting" || ["awaiting_confirmation", "confirming", "pending", "waiting", "scheduled"].includes(cs)) {
      detail = cs === "awaiting_confirmation" || cs === "confirming"
        ? "Auto-Mix is waiting for confirmations." : "Auto-Mix is waiting for the next round.";
    }
    return { kind: "auto", label: label, detail: detail };
  }
  const phase = String((lastMixStatus && lastMixStatus.phase) || "").toLowerCase();
  if (["starting", "running", "broadcasting", "stopping"].includes(phase)) {
    if (phase === "stopping") {
      return { kind: "single", label: "Mixing · Stopping", detail: "Waiting for the Mix to stop." };
    }
    if (phase === "starting") {
      return { kind: "single", label: "Mixing · Starting", detail: "Your CoinJoin is starting." };
    }
    const info = window.DashboardView && typeof DashboardView.mixStageState === "function"
      ? DashboardView.mixStageState(lastMixStatus) : { activeStage: phase === "broadcasting" ? 3 : 1 };
    const stage = Math.max(0, Math.min(3, Number(info.activeStage) || 0));
    const names = ["Connecting", "Peers", "Signing", "Broadcast"];
    let detail = "CoinJoin stage " + (stage + 1) + " of 4: " +
      ["Connecting makers", "Negotiating with makers", "Signing", "Broadcasting"][stage] + ".";
    if (lastMixPreview && lastMixPreview.counterparties != null) {
      detail += " " + lastMixPreview.counterparties + " makers.";
    }
    return { kind: "single", label: "Mixing · " + names[stage] + " (" + (stage + 1) + "/4)", detail: detail };
  }
  return null;
}

function syncGlobalMixStatus() {
  const pill = $("global-mix-status");
  const dot = $("nav-mix-live-dot");
  const info = globalMixStatusInfo();
  if (pill) {
    const label = $("global-mix-status-label");
    const text = info ? info.label : "";
    if (label && label.textContent !== text) label.textContent = text;
    pill.hidden = !info;
    pill.classList.toggle("hidden", !info);
    if (info) {
      pill.setAttribute("data-mix-kind", info.kind);
      pill.setAttribute("title", info.detail + " Click to open Mix.");
      pill.setAttribute("aria-label", info.label + ". " + info.detail + " Open Mix progress.");
    } else {
      pill.removeAttribute("data-mix-kind");
      pill.setAttribute("title", "Open Mix progress");
      pill.setAttribute("aria-label", "Open Mix progress");
    }
  }
  if (dot) {
    dot.hidden = !info;
    dot.classList.toggle("hidden", !info);
  }
  document.querySelectorAll('[data-nav="mix"]').forEach((btn) => {
    btn.classList.toggle("nav-mix-live", !!info);
  });
}

function openActiveMixStatus() {
  const info = globalMixStatusInfo();
  if (!info) return;
  showWalletView("mix", info.kind);
  const target = info.kind === "auto"
    ? $("tumbler-hero")
    : ($("mix-animation") || $("mix-status-box"));
  if (target && typeof target.scrollIntoView === "function") {
    const reduced = typeof window.matchMedia === "function" &&
      window.matchMedia("(prefers-reduced-motion: reduce)").matches;
    target.scrollIntoView({ block: "center", behavior: reduced ? "auto" : "smooth" });
  }
}

function renderMixPanelRoot(opts) {
  opts = opts || {};
  const root = $("mix-panel-root");
  if (!root || !window.DashboardView) return;
  const inPlace = !!opts.inPlace;
  // Every repaint preserves the typed password + focus/caret unless the
  // caller explicitly clears it (successful start, leaving, locking).
  const preserveSecrets = opts.preserveSecrets !== false;
  // Poll updates must not yank scroll, restart the animation, or lose
  // typed inputs: capture them and restore after the repaint.
  const shellMain = document.querySelector(".shell-main");
  const savedScroll = inPlace
    ? { y: window.scrollY || 0, main: shellMain ? shellMain.scrollTop : 0 }
    : null;
  const savedAnimation = inPlace ? $("mix-animation") : null;
  const savedAnimationArt = savedAnimation && savedAnimation.querySelector
    ? savedAnimation.querySelector(".mix-animation-art") : null;
  const savedAnimationState = savedAnimation
    ? savedAnimation.getAttribute("data-mix-state") : null;
  const savedAnimationStage = savedAnimation
    ? savedAnimation.getAttribute("data-mix-stage") : null;
  const savedSecret = preserveSecrets
    ? captureSecretFieldState($("mix-password"), document.activeElement)
    : null;
  const savedAck = $("mix-privacy-ack") ? !!$("mix-privacy-ack").checked : false;
  const activeEl = document.activeElement;
  const savedFocus = activeEl && root.contains && root.contains(activeEl) && activeEl.id
    ? captureSecretFieldState(activeEl, activeEl) : null;
  if (savedFocus) savedFocus.id = activeEl.id;
  // A new/running Mix always shows its status card again.
  const statusPhase = lastMixStatus && lastMixStatus.phase;
  if (window.DashboardView && DashboardView.isActiveMixPhase(statusPhase)) {
    mixStatusDismissed = false;
  }
  if (lastMixStatus && window.DashboardView && DashboardView.isActiveMixPhase(lastMixStatus.phase)) {
    const startTs = (loadingState && loadingState.kind === "mix" && loadingState.startedAt)
      ? loadingState.startedAt
      : mixRunStartedAt;
    if (startTs) {
      lastMixStatus.elapsed_sec = Math.max(0, Math.floor((Date.now() - startTs) / 1000));
    }
  }
  // Keep what the user typed across re-renders (form fields below; the
  // password via savedSecret, restored after the repaint).
  const keep = mixFormValuesOrNull();
  if (keep) {
    keep.password = "";
    keep.privacyAck = savedAck;
  }
  root.classList.remove("hidden");
  const network =
    (lastMixPreview && lastMixPreview.network) ||
    (lastSessionStatus && lastSessionStatus.network) ||
    "";
  const pockets = pocketOptionsFromCoins(lastCoinsView);
  const formPocket = keep && keep.mixdepth != null
    ? keep.mixdepth
    : mixPocketOverride != null
      ? mixPocketOverride
      : window.CoinsView && typeof CoinsView.preferMixPocket === "function"
        ? CoinsView.preferMixPocket(lastCoinsView)
        : 0;
  const pocket = pockets.find((p) => Number(p.mixdepth) === Number(formPocket));
  root.innerHTML = DashboardView.renderMixPanel(lastMixPreview, lastMixStatus, {
    open: true,
    mode: currentMode(),
    form: keep,
    network: network,
    preferredMakers: preferredMixMakers(),
    liveMakers: lastOrderbookView && lastOrderbookView.available
      ? (lastOrderbookView.matching_maker_count != null
        ? lastOrderbookView.matching_maker_count
        : lastOrderbookView.maker_count)
      : null,
    preferredMixdepth: formPocket,
    pockets: pockets,
    amountUnit: mixAmountUnit,
    privacyAck: savedAck,
    minMixSats: liveMixMinimumSats(),
    maxDisplaySats: pocket ? Number(pocket.sweepable_sats != null ? pocket.sweepable_sats : pocket.spendable_sats) || 0 : 0,
    minMakers: mixMakerRange().min,
    maxMakers: mixMakerRange().max,
    maxPocket: Math.max.apply(null, walletPocketIds()),
    destAcked: mixDestAcked,
    groupNote: mixGroupNote(formPocket),
    statusDismissed: mixStatusDismissed,
    passwordPresent: !!(savedSecret && savedSecret.value),
    inFlight: !!mixStartInFlight,
  }).html;
  if (keep) {
    if ($("mix-mixdepth")) $("mix-mixdepth").value = String(keep.mixdepth);
    // Sweep: the field shows the selected pocket balance (rendered above),
    // not the stale typed/displayed value from another pocket.
    if ($("mix-amount") && !keep.sweep) $("mix-amount").value = keep.amount_raw;
    if ($("mix-counterparties")) {
      $("mix-counterparties").value = keep.counterparties_raw;
    }
  } else if (mixPocketOverride != null && $("mix-mixdepth")) {
    $("mix-mixdepth").value = String(mixPocketOverride);
  }
  const openSettingsMakers = $("btn-mix-open-settings-makers");
  if (openSettingsMakers) {
    openSettingsMakers.onclick = () => {
      showWalletView("settings");
      const target = $("settings-makers-custom") || $("settings-makers-current");
      if (target && typeof target.scrollIntoView === "function") {
        try { target.scrollIntoView({ block: "center" }); } catch (_) {}
      }
    };
  }
  bindMixPanelActions();
  bindMixFormChangeGuard();
  bindCopyButtons(root);
  bindTxidLinks(root);
  const mixAmt = $("mix-amount");
  if (mixAmt) {
    mixAmt.addEventListener("input", () => {
      const parsed = parseAmountInput(mixAmt.value, mixAmountUnit, { sweep: false });
      const equiv = $("mix-amount-equiv");
      if (equiv && window.DashboardView) {
        equiv.textContent = parsed.ok && parsed.sats > 0
          ? "= " + DashboardView.satsWithBtc(parsed.sats)
          : "Type an amount to see it in sats and BTC.";
      }
      const hint = $("mix-minimum-hint");
      if (hint && window.DashboardView) {
        hint.textContent = DashboardView.mixMinimumHint(
          parsed.ok ? parsed.sats : null, liveMixMinimumSats(), false);
      }
    });
  }
  syncMixMakerWarning();
  if ($("mix-privacy-ack")) $("mix-privacy-ack").checked = savedAck;
  if (savedSecret) {
    restoreSecretFieldState($("mix-password"), savedSecret);
  } else if ($("mix-password")) {
    $("mix-password").value = "";
  }
  applyMixConfirmGate();
  // Restore focus/caret to whichever panel field had it (the password
  // restore above already handled its own focus).
  if (savedFocus && savedFocus.id !== "mix-password" && $(savedFocus.id)) {
    const el = $(savedFocus.id);
    el.focus();
    if (savedFocus.selectionStart != null &&
        typeof el.setSelectionRange === "function" &&
        (el.type === "text" || el.type === "password" || el.tagName === "TEXTAREA")) {
      try {
        el.setSelectionRange(savedFocus.selectionStart,
          savedFocus.selectionEnd != null
            ? savedFocus.selectionEnd : savedFocus.selectionStart);
      } catch (_) {}
    }
  }
  if (inPlace) {
    const freshAnimation = $("mix-animation");
    const freshArt = freshAnimation && freshAnimation.querySelector
      ? freshAnimation.querySelector(".mix-animation-art") : null;
    if (savedAnimationArt && freshArt && freshAnimation &&
        freshAnimation.getAttribute("data-mix-state") === savedAnimationState &&
        freshAnimation.getAttribute("data-mix-stage") === savedAnimationStage &&
        freshArt.parentNode) {
      // Preserve only the SVG art node so CSS keyframes never restart while
      // elapsed timer, badge, explanation, and stage pills stay live.
      freshArt.parentNode.replaceChild(savedAnimationArt, freshArt);
    }
    if (savedScroll) {
      if (shellMain) shellMain.scrollTop = savedScroll.main;
      window.scrollTo(0, savedScroll.y);
    }
  }
  if (typeof syncMixElapsedDisplay === "function") syncMixElapsedDisplay();
  if (typeof syncGlobalMixStatus === "function") syncGlobalMixStatus();
}

async function previewMixFlow(opts) {
  opts = opts || {};
  if (mixPreviewInFlight) return null;
  if (!opts.keepNotice) mixConfirmNotice = "";
  if ($("mix-error")) $("mix-error").innerHTML = "";
  const v = mixFormValues();
  const formError = v.amount_error || v.counterparties_error || v.mixdepth_error;
  if (formError) {
    if (!opts.auto) {
      lastMixPreview = null;
      lastMixSnapshot = null;
      renderMixPanelRoot();
      if ($("mix-error")) {
        showError("mix-error", {
          kind: "invalid_input",
          code: "invalid_input",
          message: formError,
        });
      }
    }
    return null;
  }
  mixPreviewInFlight = true;
  setBtnLoading($("btn-mix-preview"), true, "Fetching live makers over Tor…");
  const epoch = walletEpoch;
  try {
    const preview = await call("preview_mix", {
      mixdepth: v.mixdepth,
      amountSats: v.amount_sats,
      counterparties: v.counterparties,
      utxoIds: null,
    });
    if (epochStale(epoch)) return null;
    // Discard if the form moved on while previewing (auto-preview safety).
    const now = mixFormValuesOrNull();
    if (now && window.FormHelpers) {
      const snap = FormHelpers.makeMixSnapshot(v);
      if (!FormHelpers.mixSnapshotMatches(snap, now)) return null;
    }
    if (!preview || !preview.fees) {
      lastMixPreview = null;
      lastMixSnapshot = null;
      renderMixPanelRoot();
      if ($("mix-error")) {
        showError("mix-error", {
          kind: "invalid_input",
          code: "preview_missing_fees",
          message: "Preview fees did not return a maker-fee disclosure. Try Preview fees again.",
        });
      }
      return null;
    }
    lastMixPreview = preview;
    lastMixSnapshot = window.FormHelpers
      ? FormHelpers.makeMixSnapshot(v)
      : null;
    renderMixPanelRoot();
    return preview;
  } catch (e) {
    lastMixPreview = null;
    lastMixSnapshot = null;
    renderMixPanelRoot();
    if ($("mix-error")) {
      showError("mix-error", e);
      try { $("mix-error").scrollIntoView({ behavior: "smooth", block: "nearest" }); } catch (_) {}
    } else showError("backend-banner", e);
    return null;
  } finally {
    mixPreviewInFlight = false;
    setBtnLoading($("btn-mix-preview"), false);
    // The repaint above ran while the preview was still in flight.
    applyMixConfirmGate();
  }
}

function bindMixPanelActions() {
  const destAck = $("mix-dest-ack");
  if (destAck) destAck.onchange = () => { mixDestAcked = !!destAck.checked; applyMixConfirmGate(); };
  document.querySelectorAll("[data-action='mix-status-dismiss']").forEach((btn) => {
    btn.onclick = () => {
      mixStatusDismissed = true;
      renderMixPanelRoot({ inPlace: true });
    };
  });
  const switchMixUnit = (next) => {
    const target = next === "sats" ? "sats" : "btc";
    if (target === mixAmountUnit) return;
    const vals = mixFormValues();
    mixAmountUnit = target;
    // Preserves sats and any still-valid preview (snapshot is in sats).
    renderMixPanelRoot();
    if (!vals.sweep && vals.amount_sats != null && $("mix-amount") && window.FormHelpers) {
      $("mix-amount").value = FormHelpers.formatAmountForUnit(vals.amount_sats, mixAmountUnit);
    } else if (!vals.sweep && vals.amount_sats == null && $("mix-amount")) {
      $("mix-amount").value = vals.amount_raw;
    }
    if ($("mix-amount-unit")) $("mix-amount-unit").value = mixAmountUnit;
    applyMixConfirmGate();
  };
  const unitBtc = $("btn-mix-unit-btc");
  if (unitBtc) unitBtc.onclick = () => switchMixUnit("btc");
  const unitSats = $("btn-mix-unit-sats");
  if (unitSats) unitSats.onclick = () => switchMixUnit("sats");
  const maxBtn = $("btn-mix-max");
  if (maxBtn) {
    maxBtn.onclick = () => {
      // Explicit Max is the only whole-pocket Mix path. The field fills with
      // the pocket balance for display; the backend still receives sweep.
      mixSweep = true;
      invalidateMixPreview();
      renderMixPanelRoot();
      scheduleAutoPreview();
    };
  }
  const close = $("btn-mix-close");
  if (close) {
    close.onclick = () => {
      hideMixPanel();
      setHeroActionHighlight(null);
      showWalletView("dashboard");
    };
  }
  const previewBtn = $("btn-mix-preview");
  if (previewBtn) {
    previewBtn.onclick = () => previewMixFlow();
  }
  const startBtn = $("btn-mix-start");
  if (startBtn) {
    startBtn.onclick = async () => {
      if (mixStartInFlight || mixConfirmRefreshing) return;
      if ($("mix-error")) $("mix-error").innerHTML = "";
      // Pre-submit blocks show the inline reason and return; only a
      // submitted start that fails marks the Mix run as failed.
      let submitted = false;
      const blockConfirm = (message) => {
        mixConfirmNotice = message;
        applyMixConfirmGate();
        if ($("mix-error")) {
          showError("mix-error", {
            kind: "invalid_input", code: "invalid_input",
            message: message, hygiene: null,
            retryable: true, fail_closed: false,
          });
        }
      };
      try {
        let v = mixFormValues();
        const formError = v.amount_error || v.counterparties_error || v.mixdepth_error;
        if (formError) { blockConfirm(formError); return; }
        if (!v.password) {
          blockConfirm("Enter your wallet password to confirm.");
          return;
        }
        if (Number(v.counterparties) !== 4) {
          const ack = $("mix-privacy-ack");
          if (!ack || !ack.checked) {
            blockConfirm("Tick the maker-count confirmation box to confirm.");
            return;
          }
        }
        let gate = mixConfirmGate(v);
        const snapshotStale = !lastMixSnapshot || !window.FormHelpers ||
          !FormHelpers.mixSnapshotMatches(lastMixSnapshot, v);
        if (gate.reason === "preview_stale" || (snapshotStale && lastMixPreview)) {
          // Stale preview: refresh automatically instead of dead-ending.
          // Continue only when the refreshed fees have not moved
          // materially; otherwise show the new preview and ask again.
          const previousPreview = lastMixPreview;
          mixConfirmRefreshing = true;
          mixConfirmNotice = "Refreshing the fee preview…";
          applyMixConfirmGate();
          let refreshed = null;
          try {
            refreshed = await previewMixFlow({ auto: true, keepNotice: true });
          } finally {
            mixConfirmRefreshing = false;
          }
          mixConfirmNotice = "";
          if (!refreshed || !lastMixPreview || !lastMixPreview.fees) {
            blockConfirm(
              "The fee preview could not be refreshed. Review the preview above, then confirm again.");
            return;
          }
          // a refreshed preview always needs a second explicit
          // Confirm, however small the fee move (sweep size included).
          void mixFeeChangeIsMaterial;
          blockConfirm(
            "The fee preview was refreshed — review the new preview above, then press Confirm Mix again to start.");
          return;
          v = mixFormValues();
          if (!v.password) {
            blockConfirm("Enter your wallet password to confirm.");
            return;
          }
          gate = mixConfirmGate(v);
        }
        if (!gate.enabled) {
          const obNow = lastMixPreview && lastMixPreview.orderbook;
          blockConfirm(mixConfirmReasonText(gate.reason, {
            makers: v.counterparties,
            found: obNow && obNow.matching_maker_count != null
              ? obNow.matching_maker_count : obNow ? obNow.maker_count : null,
            minSats: liveMixMinimumSats(),
          }));
          return;
        }
        const ob = lastMixPreview && lastMixPreview.orderbook;
        if (ob && ob.available && ob.enough_makers === false) {
          blockConfirm(
            window.DashboardView && typeof DashboardView.mixMakerShortfallText === "function"
              ? DashboardView.mixMakerShortfallText(ob, v.counterparties)
              : "Not enough makers available (need " + v.counterparties +
                "). Maker count is never auto-reduced — wait for a thicker book.");
          return;
        }
        mixStartInFlight = true;
      setBtnLoading($("btn-mix-confirm"), true, "Starting CoinJoin…");
        mixRunStartedAt = Date.now();
        mixStatusDismissed = false;
        mixConfirmNotice = "";
        startBtn.disabled = true;
        lastMixStatus = {
          phase: "starting",
          run_id: null,
          txid: null,
          error: null,
          message: "Starting Mix (taker CoinJoin)…",
          elapsed_sec: 0,
        };
        startLoading({
          kind: "mix",
          title: "Starting Mix",
          detail: "Unlocking JoinMarket and starting the CoinJoin. This can take a few minutes — it is not stuck.",
        });
        // The password is being submitted: clear it from the DOM now.
        renderMixPanelRoot({ preserveSecrets: false });
        if ($("btn-mix-start")) $("btn-mix-start").disabled = true;
        // Start exactly the previewed snapshot, never fresh form values.
        const snap = lastMixSnapshot;
        submitted = true;
        const result = await call("start_mix", {
          password: v.password,
          mixdepth: snap.mixdepth,
          amountSats: snap.amount_sats,
          counterparties: snap.counterparties,
          utxoIds: null,
        });
        lastMixPreview = result.preview || lastMixPreview;
        lastMixStatus = result.status;
        if ($("mix-password")) $("mix-password").value = "";
        renderMixPanelRoot({ preserveSecrets: false });
        const phase = lastMixStatus && lastMixStatus.phase;
        if (window.DashboardView && DashboardView.isActiveMixPhase(phase)) {
          updateLoading({
            kind: "mix",
            title: "Mix is still working",
            detail: (lastMixStatus && lastMixStatus.message) || "Waiting for JoinMarket to finish.",
          });
          startMixStatusPoll();
        } else {
          const ok = phase === "complete";
          // A finished run must not leave Confirm Mix armed on the old preview.
          lastMixPreview = null;
          lastMixSnapshot = null;
          renderMixPanelRoot({ preserveSecrets: false });
          if (ok) {
            try { renderBalance(await call("current_balance")); } catch (_) {}
            try { await refreshCoins(); } catch (_) {}
            try { await renderActivityPlaces(); } catch (_) {}
            refreshChainTip({ quiet: true }).catch(() => {});
          }
          finishLoading(
            ok,
            ok ? "Mix finished" : "Mix did not complete",
            !ok && window.DashboardView && typeof DashboardView.clarifyMixFailure === "function"
              ? DashboardView.clarifyMixFailure(
                  lastMixStatus && lastMixStatus.message,
                  lastMixStatus && lastMixStatus.error
                )
              : (lastMixStatus && (lastMixStatus.message || lastMixStatus.error)) || ""
          );
        }
      } catch (e) {
        stopMixPoll();
        mixRunStartedAt = null;
        lastMixStatus = {
          phase: "failed",
          run_id: lastMixStatus && lastMixStatus.run_id,
          txid: null,
          error: errText(e),
          message: errText(e),
        };
        // A failed start must not leave Confirm Mix armed on the old preview.
        lastMixPreview = null;
        lastMixSnapshot = null;
        finishLoading(
          false,
          "Mix did not complete",
          window.DashboardView && typeof DashboardView.clarifyMixFailure === "function"
            ? DashboardView.clarifyMixFailure(errText(e), errText(e))
            : errText(e)
        );
        renderMixPanelRoot({ preserveSecrets: !submitted });
        if ($("mix-error")) showError("mix-error", e);
        else showError("backend-banner", e);
      } finally {
        mixStartInFlight = false;
        mixConfirmRefreshing = false;
        if (typeof syncGlobalMixStatus === "function") syncGlobalMixStatus();
        // Re-apply the preview gate instead of blindly re-enabling Confirm.
        applyMixConfirmGate();
      }
    };
  }
  const statusBtn = $("btn-mix-status");
  if (statusBtn) {
    statusBtn.onclick = async () => {
      if ($("mix-error")) $("mix-error").innerHTML = "";
      try {
        lastMixStatus = await call("mix_status");
        renderMixPanelRoot();
        scrollMixStatusIntoViewOnce();
      } catch (e) {
        if ($("mix-error")) showError("mix-error", e);
      }
    };
  }
  const stopBtn = $("btn-mix-stop");
  if (stopBtn) {
    stopBtn.onclick = async () => {
      if ($("mix-error")) $("mix-error").innerHTML = "";
      try {
        stopMixPoll();
        mixRunStartedAt = null;
        lastMixStatus = await call("stop_mix");
        renderMixPanelRoot();
        finishLoading(false, "Mix stopped", (lastMixStatus && lastMixStatus.message) || "The Mix run was stopped.");
      } catch (e) {
        stopMixPoll();
        if ($("mix-error")) showError("mix-error", e);
      }
    };
  }
}


function hideMakerPanel() {
  const root = $("maker-panel-root");
  if (root) {
    root.classList.add("hidden");
    root.innerHTML = "";
  }
}

function hideMixPanel() {
  const root = $("mix-panel-root");
  if (root) {
    root.classList.add("hidden");
    root.innerHTML = "";
  }
  // A closed panel must not reopen on a fee preview from an earlier maker count.
  const phase = lastMixStatus && lastMixStatus.phase;
  const active = window.DashboardView && DashboardView.isActiveMixPhase(phase);
  if (!active) {
    lastMixPreview = null;
    lastMixSnapshot = null;
    mixSweep = false;
  }
  if (!$("send-panel-root") || $("send-panel-root").classList.contains("hidden")) {
    if (!$("recv-quick") || $("recv-quick").classList.contains("hidden")) {
      if (!$("maker-panel-root") || $("maker-panel-root").classList.contains("hidden")) {
        setHeroActionHighlight(null);
      }
    }
  }
}

function mixIsRunning() {
  const phase = lastMixStatus && lastMixStatus.phase;
  return !!(window.DashboardView && DashboardView.isActiveMixPhase(phase));
}

function makerIsRunning() {
  return !!(lastMakerStatus && (lastMakerStatus.offering ||
    lastMakerStatus.phase === "offering" || lastMakerStatus.phase === "starting"));
}

// Live human-readable duration next to the Expert mean-wait field.
// Display only; the time_lambda_seconds payload is unchanged.
function updateMeanWaitPreview() {
  const out = $("tumbler-adv-time-lambda-preview");
  const input = $("tumbler-adv-time-lambda");
  if (!out || !input || !window.TumblerView || typeof TumblerView.meanWaitPreview !== "function") return;
  out.textContent = TumblerView.meanWaitPreview(input.value, autoMixState.pace);
}

function readAutoMixInputs() {
  const paceChecked = document.querySelector("input[data-pace-preset]:checked");
  if (paceChecked) autoMixState.pace = paceChecked.getAttribute("data-pace-preset");
  const target = $("tumbler-target-mixdepth");
  if (target) autoMixState.targetMixdepth = Number(target.value);
  const advanced = {};
  document.querySelectorAll("[data-advanced]").forEach((el) => {
    const key = el.getAttribute("data-advanced");
    if (el.type === "checkbox") {
      // untouched checkbox = unset (preset decides), never false.
      if (el.dataset && el.dataset.advancedTouched) advanced[key] = !!el.checked;
    } else advanced[key] = el.value;
  });
  const destAck = $("tumbler-dest-ack");
  if (destAck) tumblerDestAcked = !!destAck.checked;
  if (Object.keys(advanced).length) autoMixState.advanced = advanced;
  const advDetails = $("tumbler-advanced");
  if (advDetails) autoMixState.advancedOpen = !!advDetails.open;
  return autoMixState;
}

function renderAutoMixRoot(error, opts) {
  opts = opts || {};
  const root = $("auto-mix-root");
  if (!root || !window.TumblerView) return;
  const inPlace = !!opts.inPlace;
  const shellMain = document.querySelector(".shell-main");
  const savedScroll = inPlace
    ? { y: window.scrollY || 0, main: shellMain ? shellMain.scrollTop : 0 }
    : null;
  const savedHero = inPlace ? $("tumbler-hero") : null;
  const savedHeroState = savedHero ? savedHero.getAttribute("data-automix-state") : null;
  // Every Auto-Mix repaint preserves the typed password + focus/caret
  // unless the caller explicitly clears it (after start, leaving, lock).
  const preserveSecrets = opts.preserveSecrets !== false;
  const savedSecret = preserveSecrets
    ? captureSecretFieldState($("tumbler-password"), document.activeElement)
    : null;
  const activeEl = document.activeElement;
  const savedFocus = activeEl && root.contains && root.contains(activeEl) && activeEl.id
    ? captureSecretFieldState(activeEl, activeEl) : null;
  if (savedFocus) savedFocus.id = activeEl.id;
  readAutoMixInputs();
  if (tumblerPlan && tumblerPlan.destination_mixdepth != null &&
      !document.querySelector("input[data-pace-preset]")) {
    autoMixState.targetMixdepth = Number(tumblerPlan.destination_mixdepth);
  }
  root.innerHTML = TumblerView.renderAutoMix({
    mode: currentMode(),
    plan: tumblerPlan,
    pockets: pocketOptionsFromCoins(lastCoinsView),
    mixRunning: mixIsRunning(),
    makerRunning: makerIsRunning(),
    error: error || "",
    acked: tumblerAcked,
    stopConfirm: tumblerStopConfirm,
    pace: autoMixState.pace,
    targetMixdepth: autoMixState.targetMixdepth,
    advanced: autoMixState.advanced,
    advancedOpen: autoMixState.advancedOpen,
    destAcked: tumblerDestAcked,
    warnings: tumblerWarnings,
    planStaleSettings: tumblerPlanStaleSettings,
    lastStepErrors: tumblerPlan && tumblerPlan.plan_id ? (tumblerLastStepErrors[tumblerPlan.plan_id] || {}) : {},
    refreshResume: tumblerRefreshResume,
  }).html;
  bindAutoMixActions();
  bindCopyButtons(root);
  bindTxidLinks(root);
  if (savedSecret) {
    restoreSecretFieldState($("tumbler-password"), savedSecret);
  } else if ($("tumbler-password")) {
    $("tumbler-password").value = "";
  }
  if (savedFocus && savedFocus.id !== "tumbler-password" && $(savedFocus.id)) {
    const el = $(savedFocus.id);
    el.focus();
    if (savedFocus.selectionStart != null && typeof el.setSelectionRange === "function" &&
        (el.type === "text" || el.tagName === "TEXTAREA")) {
      try {
        el.setSelectionRange(savedFocus.selectionStart,
          savedFocus.selectionEnd != null ? savedFocus.selectionEnd : savedFocus.selectionStart);
      } catch (_) {}
    }
  }
  if (inPlace) {
    const freshHero = $("tumbler-hero");
    if (savedHero && freshHero &&
        freshHero.getAttribute("data-automix-state") === savedHeroState &&
        freshHero.parentNode) {
      // Keep unchanged animation nodes so polling never restarts the motion,
      // but always show the latest round, stage, and route.
      if (savedHero.outerHTML === freshHero.outerHTML) {
        freshHero.parentNode.replaceChild(savedHero, freshHero);
      } else if (savedHero.querySelector && freshHero.querySelector) {
        const oldArt = savedHero.querySelector(".automix-animation");
        const newArt = freshHero.querySelector(".automix-animation");
        if (oldArt && newArt && newArt.parentNode && oldArt.outerHTML === newArt.outerHTML) {
          newArt.parentNode.replaceChild(oldArt, newArt);
        }
      }
    }
    if (savedScroll) {
      if (shellMain) shellMain.scrollTop = savedScroll.main;
      window.scrollTo(0, savedScroll.y);
    }
  }
  if (error) {
    const errEl = $("tumbler-start-error") || $("tumbler-error");
    if (errEl && typeof errEl.scrollIntoView === "function") {
      try { errEl.scrollIntoView({ block: "nearest" }); } catch (_) {}
    }
  }
  if (typeof syncGlobalMixStatus === "function") syncGlobalMixStatus();
}

function stopTumblerPoll() {
  tumblerPollSeq += 1;
  if (tumblerPollTimer) {
    clearInterval(tumblerPollTimer);
    tumblerPollTimer = null;
  }
}

function startTumblerPoll() {
  stopTumblerPoll();
  tumblerPollTimer = setInterval(() => {
    refreshTumblerStatus().catch(() => {});
  }, 10000);
}

/** Restart reconciliation: truthfully show any existing plan. */
async function refreshTumblerStatus() {
  if (tumblerPollInFlight) return tumblerPlan;
  tumblerPollInFlight = true;
  const epoch = walletEpoch; const seq = ++tumblerPollSeq;
  let plan;
  try { plan = await call("tumbler_status"); }
  finally { tumblerPollInFlight = false; }
  if (epochStale(epoch) || seq !== tumblerPollSeq) return tumblerPlan;
  tumblerPlan = plan || null;
  if (tumblerPlan && tumblerPlan.plan_id && Array.isArray(tumblerPlan.phases)) {
    if (!tumblerLastStepErrors[tumblerPlan.plan_id]) tumblerLastStepErrors[tumblerPlan.plan_id] = {};
    tumblerPlan.phases.forEach((ph, idx) => {
      if (ph && ph.error) {
        const sNo = (ph.index != null ? Number(ph.index) : idx) + 1;
        tumblerLastStepErrors[tumblerPlan.plan_id][sNo] = String(ph.error);
      }
    });
  }
  if (typeof syncGlobalMixStatus === "function") syncGlobalMixStatus();
  if (tumblerPlan && tumblerPlan.status === "running" && !tumblerPlan.stale) {
    startTumblerPoll();
  } else {
    stopTumblerPoll();
  }
  if ($("view-mix") && !$("view-mix").classList.contains("hidden") && mixChoice === "auto") {
    renderAutoMixRoot("", { inPlace: true });
  }
  return tumblerPlan;
}

function currentTumblerParameters() {
  readAutoMixInputs();
  let advancedValues = {};
  if (currentMode() === "expert" && window.TumblerView &&
      TumblerView.validateAdvancedSchedule) {
    const check = TumblerView.validateAdvancedSchedule(autoMixState.advanced);
    if (!check.ok) return { error: check.errors[0], parameters: null };
    advancedValues = check.values;
  }
  const paceId = window.TumblerView && TumblerView.normalizePace
    ? TumblerView.normalizePace(autoMixState.pace) : "standard";
  const parameters = window.TumblerView && TumblerView.paceParameters
    ? TumblerView.paceParameters(paceId, advancedValues) : {};
  Object.assign(parameters, advancedValues);
  parameters.schedule_preset = paceId === "maximum-privacy" ? "maximum_privacy" : paceId;
  return { error: "", parameters: parameters };
}

/**
 * Any Auto-Mix settings edit while a plan is pending invalidates the
 * backend plan binding, so Start refuses until the plan is recreated.
 * A missing/failed invalidate command is surfaced, never silently
 * treated as success.
 */
async function invalidateTumblerPlanOnEdit() {
  if (!tumblerPlan || String(tumblerPlan.status || "").toLowerCase() !== "pending") return;
  if (tumblerPlanStaleSettings || tumblerInvalidateInFlight) return;
  tumblerPlanStaleSettings = true;
  tumblerAcked = false;
  tumblerInvalidateInFlight = true;
  const epoch = walletEpoch;
  try {
    await call("tumbler_invalidate_plan_binding");
    if (epochStale(epoch)) return;
    renderAutoMixRoot("", { inPlace: true });
  } catch (e) {
    if (epochStale(epoch)) return;
    renderAutoMixRoot("Auto-Mix settings changed, but the old plan could not be invalidated (" +
      errText(e) + "). Do not start the old plan — discard it and create a new plan preview.",
      { inPlace: true });
  } finally { tumblerInvalidateInFlight = false; }
}

function bindAutoMixActions() {
  document.querySelectorAll("[data-pace-preset]").forEach((input) => {
    input.addEventListener("change", () => {
      autoMixState.pace = input.getAttribute("data-pace-preset");
      readAutoMixInputs();
      renderAutoMixRoot("", { inPlace: true });
      invalidateTumblerPlanOnEdit();
    });
  });
  const targetSel = $("tumbler-target-mixdepth");
  if (targetSel) {
    targetSel.addEventListener("change", () => {
      autoMixState.targetMixdepth = Number(targetSel.value);
      tumblerDestAcked = false;
      renderAutoMixRoot("", { inPlace: true });
      invalidateTumblerPlanOnEdit();
    });
  }
  document.querySelectorAll("[data-advanced]").forEach((el) => {
    el.addEventListener("input", () => {
      readAutoMixInputs();
      if (el.getAttribute("data-advanced") === "time_lambda_seconds") updateMeanWaitPreview();
      invalidateTumblerPlanOnEdit();
    });
    el.addEventListener("change", () => {
      if (el.type === "checkbox" && el.dataset) el.dataset.advancedTouched = "1";
      readAutoMixInputs();
      invalidateTumblerPlanOnEdit();
    });
  });
  const destAckEl = $("tumbler-dest-ack");
  if (destAckEl) destAckEl.onchange = () => { tumblerDestAcked = !!destAckEl.checked; };
  const advDetails = $("tumbler-advanced");
  if (advDetails) {
    advDetails.addEventListener("toggle", () => {
      autoMixState.advancedOpen = !!advDetails.open;
    });
  }
  const ack = $("tumbler-ack");
  if (ack) {
    ack.onchange = () => {
      tumblerAcked = !!ack.checked;
      const startBtn = $("btn-tumbler-start");
      if (startBtn) startBtn.disabled = !tumblerAcked || tumblerPlanStaleSettings || tumblerActionInFlight;
      const pw = $("tumbler-password");
      if (pw && !pw.value) pw.focus();
    };
  }
  const createBtn = $("btn-tumbler-create");
  if (createBtn) {
    createBtn.onclick = async () => {
      if (createBtn.disabled) return;
      createBtn.disabled = true;
      try {
        readAutoMixInputs();
        const pocketIds = walletPocketIds();
        autoMixState.targetMixdepth = Math.max(0, Math.min(
          Math.max.apply(null, pocketIds), Number(autoMixState.targetMixdepth) || 0));
        const eligibleIds = pocketOptionsFromCoins(lastCoinsView)
          .filter((p) => Number(p.sweepable_sats) > 0).map((p) => Number(p.mixdepth));
        const lowest = eligibleIds.length ? Math.min.apply(null, eligibleIds) : null;
        if ((autoMixState.targetMixdepth === 0 ||
            (lowest != null && autoMixState.targetMixdepth <= lowest)) && !tumblerDestAcked) {
          renderAutoMixRoot("Tick the destination warning box first — finished coins would sit with unmixed coins.");
          return;
        }
        const built = currentTumblerParameters();
        if (built.error) { renderAutoMixRoot(built.error); return; }
        const targetMixdepth = Number(autoMixState.targetMixdepth);
        const force = !!(tumblerPlan && tumblerPlan.status !== "running");
        const created = await call("tumbler_create_plan_detailed", {
          parameters: built.parameters,
          force: force,
          targetMixdepth: Number.isFinite(targetMixdepth) ? targetMixdepth : 4,
        });
        if (!created || typeof created !== "object" || !(created.plan || created.status)) {
          throw new Error("Auto-Mix plan creation returned no plan. Nothing was started.");
        }
        tumblerPlan = created.plan || created;
        tumblerWarnings = Array.isArray(created.warnings)
          ? created.warnings.map(String).filter(Boolean) : [];
        if (created.eligibility && created.eligibility.message &&
            created.eligibility.eligible === false) {
          tumblerWarnings.push(String(created.eligibility.message));
        }
        tumblerPlanStaleSettings = false;
        tumblerAcked = false;
        tumblerStopConfirm = false;
        renderAutoMixRoot();
      } catch (e) {
        renderAutoMixRoot(errText(e));
      } finally { if (createBtn) createBtn.disabled = false; }
    };
  }
  const startBtn = $("btn-tumbler-start");
  if (startBtn) {
    startBtn.onclick = async () => {
      const pwEl = $("tumbler-password");
      const password = pwEl ? pwEl.value : "";
      if (!tumblerAcked) {
        renderAutoMixRoot("Tick the confirmation box before starting Auto-Mix.");
        return;
      }
      if (!password) {
        renderAutoMixRoot("Enter your wallet password to start Auto-Mix (used once, not stored).");
        return;
      }
      if (tumblerPlanStaleSettings) {
        renderAutoMixRoot("Settings changed since this plan was created. Create the plan preview again before starting.");
        return;
      }
      const built = currentTumblerParameters();
      if (built.error) { renderAutoMixRoot(built.error); return; }
      if (tumblerActionInFlight) return;
      tumblerActionInFlight = true;
      autoMixStarting = true;
      if (typeof syncGlobalMixStatus === "function") syncGlobalMixStatus();
      const autoStartEpoch = walletEpoch;
      setBtnLoading(startBtn, true, "Starting Auto-Mix…");
      try {
        tumblerPlan = await call("tumbler_start", {
          password: password,
          parameters: built.parameters,
        });
        tumblerAcked = false;
        tumblerWarnings = [];
        renderAutoMixRoot();
        startTumblerPoll();
      } catch (e) {
        renderAutoMixRoot(errText(e));
      } finally {
        tumblerActionInFlight = false;
        if (autoStartEpoch === walletEpoch) autoMixStarting = false;
        if (typeof syncGlobalMixStatus === "function") syncGlobalMixStatus();
        setBtnLoading($("btn-tumbler-start"), false);
        // Never retain the password in the UI after start.
        if ($("tumbler-password")) $("tumbler-password").value = "";
      }
    };
  }
  const stopBtn = $("btn-tumbler-stop");
  if (stopBtn) {
    stopBtn.onclick = () => {
      tumblerStopConfirm = true;
      renderAutoMixRoot();
    };
  }
  const stopCancel = $("btn-tumbler-stop-cancel");
  if (stopCancel) {
    stopCancel.onclick = () => {
      tumblerStopConfirm = false;
      renderAutoMixRoot();
    };
  }
  const stopConfirm = $("btn-tumbler-stop-confirm");
  if (stopConfirm) {
    stopConfirm.onclick = async () => {
      if (tumblerActionInFlight) return;
      tumblerActionInFlight = true;
      setBtnLoading(stopConfirm, true, "Stopping Auto-Mix…");
      try {
        tumblerPlan = await call("tumbler_stop");
        tumblerStopConfirm = false;
        stopTumblerPoll();
        renderAutoMixRoot();
        try { await refreshCoins(); } catch (_) {}
        try { await renderActivityPlaces(); } catch (_) {}
      } catch (e) {
        tumblerStopConfirm = false;
        renderAutoMixRoot(errText(e));
      } finally {
        tumblerActionInFlight = false;
        setBtnLoading($("btn-tumbler-stop-confirm"), false);
      }
    };
  }
  const deleteBtn = $("btn-tumbler-delete");
  if (deleteBtn) {
    deleteBtn.onclick = async () => {
      try {
        await call("tumbler_delete_plan");
        tumblerPlan = null;
        tumblerWarnings = [];
        tumblerPlanStaleSettings = false;
        tumblerAcked = false;
        tumblerStopConfirm = false;
        stopTumblerPoll();
        renderAutoMixRoot();
      } catch (e) {
        renderAutoMixRoot(errText(e));
      }
    };
  }
}

function renderMixTab() {
  const single = $("btn-mix-single");
  const auto = $("btn-mix-auto");
  if (single) {
    single.classList.toggle("active", mixChoice === "single");
    single.setAttribute("aria-pressed", mixChoice === "single" ? "true" : "false");
  }
  if (auto) {
    auto.classList.toggle("active", mixChoice === "auto");
    auto.setAttribute("aria-pressed", mixChoice === "auto" ? "true" : "false");
  }
  const autoRoot = $("auto-mix-root");
  if (lastRenderedMixChoice && lastRenderedMixChoice !== mixChoice) {
    // Leaving Single Mix / Auto-Mix clears that panel's password. A
    // same-choice repaint (mode switch, re-open) preserves it instead.
    const leavingId = lastRenderedMixChoice === "auto"
      ? "tumbler-password" : "mix-password";
    if ($(leavingId)) $(leavingId).value = "";
  }
  lastRenderedMixChoice = mixChoice;
  if (mixChoice === "auto") {
    if ($("mix-panel-root")) $("mix-panel-root").classList.add("hidden");
    if (autoRoot) autoRoot.classList.remove("hidden");
    renderAutoMixRoot();
  } else {
    if (autoRoot) autoRoot.classList.add("hidden");
    renderMixPanelRoot();
  }
}

function openMixPanel(pocket) {
  if (pocket != null && Number.isFinite(Number(pocket))) {
    mixPocketOverride = Number(pocket);
    // Preselecting a pocket invalidates any preview for another pocket.
    if (lastMixSnapshot && lastMixSnapshot.mixdepth !== mixPocketOverride) {
      lastMixPreview = null;
      lastMixSnapshot = null;
    }
  }
  // A pocket-specific "Mix now" action opens a Single Mix for that pocket.
  // The general Mix action opens the recommended Auto-Mix tab.
  mixChoice = pocket != null && Number.isFinite(Number(pocket)) ? "single" : "auto";
  hideMakerPanel();
  invalidateSendPreview();
  lastSendPreview = null;
  sendSweep = false;
  if ($("send-panel-root")) {
    $("send-panel-root").classList.add("hidden");
    $("send-panel-root").innerHTML = "";
  }
  if ($("recv-quick")) $("recv-quick").classList.add("hidden");
  showWalletView("mix", mixChoice);
  if (mixPocketOverride != null && $("mix-mixdepth")) {
    $("mix-mixdepth").value = String(mixPocketOverride);
    if (mixSweep) renderMixPanelRoot();
  }
  setHeroActionHighlight("mix");
  refreshOrderbookMinimum().catch(() => {});
}

let setupActionInFlight = false;
const SETUP_ACTION_BUTTONS = ["btn-create", "btn-recover", "btn-unlock"];

/**
 * Show the Velum loading card on the setup screen while Create /
 * Recover / Unlock runs (Create waits for Tor, Neutrino, and the JoinMarket
 * session, which can take about a minute). Disables the setup buttons so a
 * second click cannot start a second run.
 */
function beginSetupAction(opts) {
  if (setupActionInFlight) return false;
  setupActionInFlight = true;
  SETUP_ACTION_BUTTONS.forEach((id) => {
    const b = $(id);
    if (b) {
      b.disabled = true;
      b.setAttribute("aria-busy", "true");
    }
  });
  startLoading(opts);
  // The setup pane scrolls when the form + progress card exceed the window
  // (short screens); bring the progress card into view so the wait is visible.
  const setupRoot = $("setup-loading-progress-root");
  if (setupRoot && !setupRoot.hidden && typeof setupRoot.scrollIntoView === "function") {
    try {
      setupRoot.scrollIntoView({ block: "nearest", behavior: "smooth" });
    } catch (_) {
      setupRoot.scrollIntoView(false);
    }
  }
  return true;
}

function endSetupAction(ok, title, detail, opts) {
  setupActionInFlight = false;
  SETUP_ACTION_BUTTONS.forEach((id) => {
    const b = $(id);
    if (b) {
      b.disabled = false;
      b.removeAttribute("aria-busy");
    }
  });
  if (!loadingState) return;
  if (ok) {
    if (opts && opts.keepOnSuccess) {
      // Hand the card over to the startup Sync that follows on the unlocked screen.
      updateLoading({ title: title, detail: detail });
    } else {
      finishLoading(true, title, detail);
    }
  } else {
    // The setup form shows the error text; drop the loading card right away.
    hideLoading();
  }
}

// Live Tor / Neutrino progress on the Create card while create_wallet runs.
// A brand-new install has no cached chain data, so the first start syncs
// headers and filters over Tor before the wallet is created.
function createProgressText(status, network) {
  if (!status || typeof status !== "object") return null;
  const net = network === "bitcoin" || network === "mainnet" ? "Bitcoin"
    : network === "testnet" ? "Testnet" : "Signet";
  const tor = status.tor || {};
  const torReady = tor.state === "running" || tor.state === "external";
  const pct = status.tor_bootstrap_percent;
  if (!torReady) {
    return typeof pct === "number"
      ? "Connecting to Tor (" + pct + "%)..."
      : "Connecting to Tor...";
  }
  const block = status.neutrino_block_height;
  const filter = status.neutrino_filter_height;
  const fmt = (n) => Number(n).toLocaleString("en-US");
  if (typeof block !== "number" || block === 0) {
    return "Tor connected. Starting the blockchain light client (Neutrino)...";
  }
  if (typeof filter !== "number" || filter + 2 < block || status.neutrino_synced === false) {
    const shown = typeof filter === "number" && filter > 0 ? filter : block;
    const what = typeof filter === "number" && filter > 0 && filter + 2 < block ? "filters" : "headers";
    return "Syncing " + net + " " + what + " (" + fmt(shown) + " / " + fmt(block)
      + ") - first run takes a while over Tor...";
  }
  return "Creating encrypted wallet...";
}

function startCreateProgressPolling(network) {
  let inFlight = false;
  const tick = async () => {
    if (inFlight || !loadingState || loadingState.kind !== "create") return;
    inFlight = true;
    try {
      const status = await call("backend_status");
      const text = createProgressText(status, network);
      if (text && loadingState && loadingState.kind === "create" && !loadingState.done) {
        updateLoading({ detail: text });
      }
    } catch (_) {
      // Progress is best-effort; the create call reports real errors.
    } finally {
      inFlight = false;
    }
  };
  const timer = setInterval(tick, 3000);
  setTimeout(tick, 800);
  return timer;
}

$("btn-create") && ($("btn-create").onclick = async () => {
  setSetupError("");
  const rawName = currentWalletNameInput("create");
  const nameProbe = SetupView.validateWalletName(rawName || "default");
  const check = SetupView.validateCreate({
    name: rawName || "default",
    network: $("network").value,
    password: $("password").value,
    words: Number($("words").value),
    mainnetConfirmed: $("mainnet-confirm") && $("mainnet-confirm").checked,
    walletExistsForName: nameProbe.ok && nameExistsOnDevice(nameProbe.name),
  });
  if (!check.ok) {
    setSetupError(check.errors[0]);
    return;
  }
  if (!beginSetupAction({
    kind: "create",
    title: "Creating your wallet",
    detail: "Starting Tor, Neutrino, and JoinMarket, then asking JoinMarket to create the wallet. The first chain scan can take several minutes - it is not stuck.",
  })) {
    return;
  }
  const progressTimer = startCreateProgressPolling(check.network);
  try {
    const password = $("password").value;
    if ($("password")) $("password").value = "";
    const res = await call("create_wallet", {
      password: password,
      words: Number($("words").value),
      network: check.network,
      name: check.name,
    });
    setupFormMode = null;
    endSetupAction(true, "Wallet created", "Starting wallet services...", { keepOnSuccess: true });
    const endReveal = await beginSecretReveal();
    try {
      showMnemonicOnce(res.mnemonic);
    } finally {
      endReveal();
    }
    await enterUnlocked(res, password);
  } catch (e) {
    if ($("password")) $("password").value = "";
    const msg = errText(e);
    endSetupAction(false);
    setSetupError(msg);
  } finally {
    clearInterval(progressTimer);
  }
});

$("btn-recover") && ($("btn-recover").onclick = async () => {
  setSetupError("");
  const rawName = currentWalletNameInput("recover");
  const nameProbe = SetupView.validateWalletName(rawName || "default");
  const exists = nameProbe.ok && nameExistsOnDevice(nameProbe.name);
  readBirthdayInputs("recover", recoverBirthdayState);
  const check = SetupView.validateRecover({
    name: rawName || "default",
    network: $("recover-network").value,
    password: $("recover-password").value,
    mnemonic: $("recover-phrase").value,
    mainnetConfirmed: $("recover-mainnet-confirm") && $("recover-mainnet-confirm").checked,
    walletExistsForName: exists,
    replaceConfirmed: $("replace-confirm") && $("replace-confirm").checked,
    birthday: {
      choice: recoverBirthdayState.choice,
      customDate: recoverBirthdayState.customDate,
      customHeight: recoverBirthdayState.customHeight,
    },
  });
  if (!check.ok) {
    if (check.birthday && check.birthday.errors && check.birthday.errors.length) {
      recoverBirthdayState.error = check.birthday.errors[0];
      paintRecoverBirthday();
    }
    setSetupError(check.errors[0]);
    return;
  }
  recoverBirthdayState.error = "";
  if (!beginSetupAction({
    kind: "recover",
    title: "Recovering your wallet",
    detail: "Restoring the wallet from your recovery phrase. Services start right after - this is not stuck.",
  })) {
    return;
  }
  try {
    const password = $("recover-password").value;
    const mnemonic = $("recover-phrase").value;
    // The phrase and password leave the DOM as soon as they are captured,
    // on success and on failure alike.
    if ($("recover-phrase")) {
      $("recover-phrase").value = "";
      $("recover-phrase").type = "password";
    }
    if ($("btn-recover-phrase-toggle")) {
      $("btn-recover-phrase-toggle").textContent = "Show";
      $("btn-recover-phrase-toggle").setAttribute("aria-pressed", "false");
    }
    if ($("recover-password")) $("recover-password").value = "";
    syncScreenCaptureProtection();
    const res = await call("recover_wallet", {
      password: password,
      mnemonic: mnemonic,
      network: check.network,
      overwrite: check.overwrite,
      name: check.name,
      birthday: birthdayPayload(recoverBirthdayState),
    });
    setupFormMode = null;
    endSetupAction(true, "Wallet recovered", "Starting wallet services...", { keepOnSuccess: true });
    await enterUnlocked(res, password);
  } catch (e) {
    if ($("recover-phrase")) {
      $("recover-phrase").value = "";
      $("recover-phrase").type = "password";
    }
    if ($("recover-password")) $("recover-password").value = "";
    const msg = errText(e);
    endSetupAction(false);
    setSetupError(msg);
  }
});

$("btn-recover-phrase-toggle") && ($("btn-recover-phrase-toggle").onclick = async () => {
  const inp = $("recover-phrase");
  const btn = $("btn-recover-phrase-toggle");
  if (!inp || !btn) return;
  const showing = inp.type === "text";
  const endReveal = showing ? null : await beginSecretReveal();
  try {
    // The recovery form may have been closed while protection was enabling.
    if (!showing && !secretElementShown(inp)) return;
    inp.type = showing ? "password" : "text";
    btn.textContent = showing ? "Show" : "Hide";
    btn.setAttribute("aria-pressed", showing ? "false" : "true");
    btn.setAttribute("aria-label", showing ? "Show recovery phrase" : "Hide recovery phrase");
  } finally {
    if (endReveal) endReveal();
    else syncScreenCaptureProtection();
  }
});

$("btn-unlock") && ($("btn-unlock").onclick = async () => {
  setSetupError("");
  if (!beginSetupAction({
    kind: "unlock",
    title: "Unlocking your wallet",
    detail: "Checking the password and opening the wallet. Services start right after - this is not stuck.",
  })) {
    return;
  }
  try {
    const password = $("unlock-password").value;
    if ($("unlock-password")) $("unlock-password").value = "";
    const selected =
      (lastSessionStatus && lastSessionStatus.selected_wallet) || undefined;
    const res = await call("unlock_wallet", {
      password: password,
      name: selected,
    });
    endSetupAction(true, "Wallet unlocked", "Starting wallet services...", { keepOnSuccess: true });
    await enterUnlocked(res, password);
  } catch (e) {
    if ($("unlock-password")) $("unlock-password").value = "";
    const msg = errText(e);
    endSetupAction(false);
    setSetupError(msg);
  }
});

/**
 * Lock the wallet (button and idle auto-lock share this). Seed phrases and
 * passwords leave the DOM first, so they are gone even if the backend lock
 * call fails; previews, acks and cached coin/balance views are dropped too.
 */
let lockWalletInFlight = false;

async function lockWalletFlow() {
  if (lockWalletInFlight) return;
  lockWalletInFlight = true;
  const lockBtn = document.getElementById("btn-lock");
  const prevLockHtml = lockBtn ? lockBtn.innerHTML : null;
  const prevLockTitle = lockBtn ? lockBtn.getAttribute("title") : null;
  const prevLockAria = lockBtn ? lockBtn.getAttribute("aria-label") : null;
  if (lockBtn) {
    lockBtn.disabled = true;
    lockBtn.classList.add("is-loading");
    lockBtn.setAttribute("aria-busy", "true");
    lockBtn.setAttribute("title", "Locking wallet…");
    lockBtn.setAttribute("aria-label", "Locking wallet…");
    lockBtn.innerHTML = '<span class="btn-spinner" aria-hidden="true"></span><span>Locking…</span>';
  }
  clearSecretDom();
  endSensitiveSession();
  const wasUnlocked = walletUnlockedUi;
  try {
    try {
      if (lastMakerStatus && (lastMakerStatus.offering || lastMakerStatus.phase === "offering" || lastMakerStatus.phase === "starting")) {
        await call("stop_maker");
      }
    } catch (_) { /* best-effort stop before lock */ }
    const st = await call("lock_wallet");
    // Only tear down polls/auto-lock/state after backend confirms.
    stopAutoLockWatch();
    resetWalletUiState();
    setupFormMode = null;
    applyScreen(st);
    clearSecretDom();
    clearSyncPasswordFields();
    if ($("panel-recover")) $("panel-recover").classList.add("hidden");
    if ($("panel-create")) $("panel-create").classList.remove("hidden");
    const createTab = $("tab-create");
    const recoverTab = $("tab-recover");
    if (createTab) { createTab.classList.add("active"); createTab.setAttribute("aria-selected", "true"); }
    if (recoverTab) { recoverTab.classList.remove("active"); recoverTab.setAttribute("aria-selected", "false"); }
  } catch (e) {
    // Failed lock: wallet is still unlocked. Restore auto-lock + polls
    // and show the error in the unlocked chrome, never the setup card.
    clearSecretDom();
    if (wasUnlocked || document.body.classList.contains("unlocked")) {
      walletUnlockedUi = true;
      scheduleAutoLock();
      if (servicesReady) startTipCatchupPoll();
      if (lastMixStatus && window.DashboardView &&
          DashboardView.isActiveMixPhase(lastMixStatus.phase) && !mixPollTimer) startMixStatusPoll();
      if (tumblerPlan && tumblerPlan.status === "running" && !tumblerPlan.stale) startTumblerPoll();
      showUnlockedError("Lock failed — the wallet is still unlocked. " + errText(e) +
        " Auto-lock is still on; try Lock again.");
    } else {
      setSetupError(errText(e));
    }
    throw e;
  } finally {
    lockWalletInFlight = false;
    if (lockBtn) {
      lockBtn.disabled = false;
      lockBtn.classList.remove("is-loading");
      lockBtn.removeAttribute("aria-busy");
      if (prevLockHtml != null) lockBtn.innerHTML = prevLockHtml;
      if (prevLockTitle != null) lockBtn.setAttribute("title", prevLockTitle);
      if (prevLockAria != null) lockBtn.setAttribute("aria-label", prevLockAria);
    }
  }
}

$("btn-lock") && ($("btn-lock").onclick = () => {
  lockWalletFlow().catch(() => {});
});

$("btn-sync") && ($("btn-sync").onclick = async () => {
  const syncBtn = $("btn-sync");
  const password = syncPasswordFromFields();
  if (!password) {
    if ($("backend-status")) {
      $("backend-status").classList.add("open");
      $("backend-status").classList.remove("collapsed");
      $("backend-status").textContent = "Enter the wallet password to start or repeat Sync.";
    }
    return;
  }
  try {
    if (syncBtn) syncBtn.disabled = true;
    const pre = $("backend-status");
    if (pre) {
      pre.classList.add("open");
      pre.classList.remove("collapsed");
      pre.textContent = "Syncing…";
    }
    await runStartupSync(password, { fromSettings: true });
  } catch (e) {
    if ($("backend-status")) {
      $("backend-status").classList.add("open");
      $("backend-status").classList.remove("collapsed");
      $("backend-status").textContent = errText(e);
    }
    showError("backend-banner", e);
  } finally {
    if (syncBtn) syncBtn.disabled = false;
  }
});

$("btn-startup-retry") && ($("btn-startup-retry").onclick = async () => {
  const password = $("startup-retry-password") && $("startup-retry-password").value;
  if (!password) {
    setStartupError("Enter the wallet password to finish starting services.");
    const form = $("startup-retry-form");
    if (form) form.classList.remove("hidden");
    return;
  }
  try {
    await runStartupSync(password);
  } catch (_) {
    /* error is already on the startup gate */
  }
});

$("btn-shutdown") && ($("btn-shutdown").onclick = async () => {
  try {
    await call("shutdown_backends");
    markWalletNotReady("", { showGate: false });
    if ($("backend-status")) {
      $("backend-status").classList.add("open");
      $("backend-status").textContent = "Tor / Neutrino / jmwalletd stopped. Sync again before Mix or sending.";
    }
    await refreshBackendBanner();
  } catch (e) {
    if ($("backend-status")) $("backend-status").textContent = errText(e);
  }
});

$("btn-backend-status") && ($("btn-backend-status").onclick = async () => {
  const pre = $("backend-status");
  if (pre) {
    pre.classList.add("open");
    pre.classList.remove("collapsed");
  }
  await refreshBackendBanner();
});
$("btn-refresh-coins") && ($("btn-refresh-coins").onclick = () => refreshCoins());
$("btn-hygiene") && ($("btn-hygiene").onclick = () => refreshHygiene());
$("btn-check-spend") && ($("btn-check-spend").onclick = () => runDrySpendCheck());
$("btn-clear-selection") && ($("btn-clear-selection").onclick = () => {
  cancelCoinsSendCheck();
  document.querySelectorAll(".coin-check").forEach((el) => { el.checked = false; });
  expertPrivacyAcked = false;
  pendingSendUtxoIds = null;
  invalidateSendPreview();
  if ($("spend-check-result")) $("spend-check-result").innerHTML = "";
  paintCombineBar();
});


// ----- Settings > Recovery phrase ------------------------------------------
// Hidden by default. Shown only after the backend checks the wallet password
// again for the unlocked wallet. The words live only in this list element and
// are removed on Hide, when leaving Settings, and when the wallet locks.
// Never logged, stored, or copied into reports.

function setRecoveryPhraseError(msg) {
  const el = $("recovery-phrase-error");
  if (!el) return;
  el.textContent = msg || "";
  el.classList.toggle("hidden", !msg);
}

function hideRecoveryPhrase() {
  if (recoveryHideTimer) {
    clearTimeout(recoveryHideTimer);
    recoveryHideTimer = null;
  }
  const words = $("recovery-phrase-words");
  if (words) {
    while (words.firstChild) words.removeChild(words.firstChild);
  }
  const reveal = $("recovery-phrase-reveal");
  if (reveal) reveal.classList.add("hidden");
  const pw = $("recovery-phrase-password");
  if (pw) pw.value = "";
  setRecoveryPhraseError("");
  syncScreenCaptureProtection();
}

function showRecoveryPhraseWords(phrase) {
  const words = $("recovery-phrase-words");
  const reveal = $("recovery-phrase-reveal");
  if (!words || !reveal) return;
  while (words.firstChild) words.removeChild(words.firstChild);
  String(phrase || "")
    .trim()
    .split(/\s+/)
    .filter(Boolean)
    .forEach((w) => {
      const li = document.createElement("li");
      li.textContent = w;
      words.appendChild(li);
    });
  reveal.classList.remove("hidden");
  syncScreenCaptureProtection();
  if (recoveryHideTimer) clearTimeout(recoveryHideTimer);
  recoveryHideTimer = setTimeout(hideRecoveryPhrase, RECOVERY_REVEAL_HIDE_MS);
}

function recoveryPhraseErrorText(err) {
  if (err && typeof err === "object") {
    if (err.code === "wrong_password") return "Wrong password. The recovery phrase stays hidden.";
    if (err.kind === "wallet_locked") return "Unlock the wallet first, then show the recovery phrase.";
  }
  return errText(err) || "Could not show the recovery phrase.";
}

async function revealRecoveryPhrase() {
  const pwEl = $("recovery-phrase-password");
  const password = pwEl ? pwEl.value : "";
  hideRecoveryPhrase();
  if (!password) {
    setRecoveryPhraseError("Enter the wallet password to show the recovery phrase.");
    return;
  }
  const btn = $("btn-recovery-show");
  if (btn) btn.disabled = true;
  const epoch = walletEpoch;
  let endReveal = null;
  try {
    endReveal = await beginSecretReveal();
    if (epochStale(epoch) || !walletUnlockedUi) { hideRecoveryPhrase(); return; }
    const res = await call("reveal_recovery_phrase", { password });
    if (pwEl) pwEl.value = "";
    if (epochStale(epoch) || !walletUnlockedUi) { hideRecoveryPhrase(); return; }
    if (res && typeof res.mnemonic === "string" && res.mnemonic.trim()) {
      showRecoveryPhraseWords(res.mnemonic);
    } else {
      setRecoveryPhraseError("Could not show the recovery phrase.");
    }
  } catch (err) {
    hideRecoveryPhrase();
    setRecoveryPhraseError(recoveryPhraseErrorText(err));
  } finally {
    if (endReveal) endReveal();
    if (btn) btn.disabled = false;
  }
}

function bindRecoveryPhraseControls() {
  const form = $("recovery-phrase-form");
  if (form) {
    form.onsubmit = (ev) => {
      ev.preventDefault();
      revealRecoveryPhrase();
    };
  }
  const hide = $("btn-recovery-hide");
  if (hide) hide.onclick = () => hideRecoveryPhrase();
}

function bindPrefsControls() {
  document.querySelectorAll("[data-theme-choice]").forEach((btn) => {
    btn.onclick = () => {
      if (window.UiPrefs) UiPrefs.setTheme(btn.getAttribute("data-theme-choice"));
      applyUiPrefs();
      // Re-render mode-sensitive panels if visible.
      if ($("view-orderbook") && !$("view-orderbook").classList.contains("hidden")) {
        refreshOrderbook().catch(() => {});
      }
      if ($("view-mixdepths") && !$("view-mixdepths").classList.contains("hidden")) {
        refreshCoins().catch(() => {});
      }
    };
  });
  document.querySelectorAll("[data-style-choice]").forEach((btn) => {
    btn.onclick = () => {
      if (window.UiPrefs) UiPrefs.setStyle(btn.getAttribute("data-style-choice"));
      applyUiPrefs();
    };
  });
  function setSettingsMakersError(msg) {
    const errEl = $("settings-makers-error");
    const inp = $("settings-makers-custom");
    if (errEl) {
      errEl.textContent = msg || "";
      errEl.classList.toggle("hidden", !msg);
    }
    if (inp) {
      if (msg) inp.setAttribute("aria-invalid", "true");
      else inp.removeAttribute("aria-invalid");
    }
  }
  function handleSettingsMakersCustom() {
    const inp = $("settings-makers-custom");
    if (!inp) return;
    const raw = String(inp.value == null ? "" : inp.value).trim();
    const n = /^\d+$/.test(raw) ? Number(raw) : NaN;
    if (!Number.isInteger(n) || n < 2 || n > 20) {
      setSettingsMakersError("Enter a number between 2 and 20.");
      return;
    }
    setSettingsMakersError("");
    if (window.UiPrefs) UiPrefs.setMakers(n);
  }
  document.querySelectorAll("[data-makers-choice]").forEach((btn) => {
    btn.onclick = () => {
      setSettingsMakersError("");
      if (window.UiPrefs) UiPrefs.setMakers(btn.getAttribute("data-makers-choice"));
    };
  });
  const makersCustom = $("settings-makers-custom");
  if (makersCustom) {
    makersCustom.oninput = handleSettingsMakersCustom;
    makersCustom.onchange = handleSettingsMakersCustom;
  }
  document.querySelectorAll("[data-mode-choice]").forEach((btn) => {
    btn.onclick = () => {
      if (window.UiPrefs) UiPrefs.setMode(btn.getAttribute("data-mode-choice"));
      cancelCoinsSendCheck();
      if ($("spend-check-result")) $("spend-check-result").innerHTML = "";
      expertPrivacyAcked = false;
      closeAllContextMenus();
      applyUiPrefs();
      paintHistory();
      if (lastCoinsView) paintCoinsList(lastCoinsView);
      if (lastActivityView) renderActivityPlaces().catch(() => {});
      // Pocket status wording is mode-specific; repaint from the last view.
      if (lastBalanceView) renderBalance(lastBalanceView);
      updatePrivacyStatusLine(lastCoinsView);
      if ($("view-orderbook") && !$("view-orderbook").classList.contains("hidden")) {
        refreshOrderbook().catch(() => {});
      }
      if ($("view-mixdepths") && !$("view-mixdepths").classList.contains("hidden")) {
        const title = $("shell-view-title");
        if (title) title.textContent = currentMode() === "easy" ? "Privacy pockets" : "Mixdepths";
        refreshCoins().catch(() => {});
      }
      if ($("view-mix") && !$("view-mix").classList.contains("hidden")) {
        renderMixTab();
      }
      if ($("view-history") && !$("view-history").classList.contains("hidden")) {
        paintHistory();
      }
      if ($("send-panel-root") && !$("send-panel-root").classList.contains("hidden")) {
        openSendPanel();
      }
      // Maker & Fidelity Bonds is hidden in Easy Mode: leave it for Wallet
      // Overview when switching Expert -> Easy. A running maker keeps running.
      if (currentMode() !== "expert" && currentWalletView === "maker") {
        showWalletView("dashboard");
      }
    };
  });
}

$("btn-chooser-create") && ($("btn-chooser-create").onclick = () => openSetupFormFromChooser("create"));
$("btn-chooser-import") && ($("btn-chooser-import").onclick = () => openSetupFormFromChooser("recover"));
$("btn-back-chooser") && ($("btn-back-chooser").onclick = () => backToChooser());
$("btn-setup-back-chooser") && ($("btn-setup-back-chooser").onclick = () => backToChooser());
$("btn-recover-back-chooser") && ($("btn-recover-back-chooser").onclick = () => backToChooser());

function refreshReplaceConfirmVisibility() {
  const wrap = $("replace-confirm-wrap");
  if (!wrap || !window.SetupView) return;
  const raw = currentWalletNameInput("recover");
  const probe = SetupView.validateWalletName(raw || "default");
  const exists = probe.ok && nameExistsOnDevice(probe.name);
  const fromLocked = document.body.classList.contains("locked");
  if (exists || fromLocked) wrap.classList.remove("hidden");
  else {
    wrap.classList.add("hidden");
    if ($("replace-confirm")) $("replace-confirm").checked = false;
  }
}

$("recover-wallet-name") && ($("recover-wallet-name").oninput = refreshReplaceConfirmVisibility);

$("tab-create") && ($("tab-create").onclick = () => {
  setSetupError("");
  showCreatePanel();
});
$("tab-recover") && ($("tab-recover").onclick = () => {
  setSetupError("");
  showRecoverPanel(false);
  refreshReplaceConfirmVisibility();
});
$("btn-show-recover-locked") && ($("btn-show-recover-locked").onclick = () => {
  setSetupError("");
  showRecoverPanel(true);
  if ($("recover-wallet-name") && lastSessionStatus && lastSessionStatus.selected_wallet) {
    $("recover-wallet-name").value = lastSessionStatus.selected_wallet;
  }
  refreshReplaceConfirmVisibility();
});
$("network") && ($("network").onchange = () => toggleMainnetConfirm("network", "mainnet-confirm-wrap"));
$("recover-network") && ($("recover-network").onchange = () =>
  toggleMainnetConfirm("recover-network", "recover-mainnet-confirm-wrap"));

document.querySelectorAll(".nav-item[data-nav]").forEach((btn) => {
  btn.onclick = () => showWalletView(btn.getAttribute("data-nav"));
});
$("btn-open-mixdepths") && ($("btn-open-mixdepths").onclick = () => showWalletView("mixdepths"));
$("btn-mix-single") && ($("btn-mix-single").onclick = () => { mixChoice = "single"; renderMixTab(); });
$("btn-mix-auto") && ($("btn-mix-auto").onclick = () => {
  mixChoice = "auto";
  renderMixTab();
  refreshTumblerStatus().catch(() => {});
});
$("btn-top-settings") && ($("btn-top-settings").onclick = () => showWalletView("settings"));
$("global-mix-status") && ($("global-mix-status").onclick = openActiveMixStatus);
$("btn-back-wallet") && ($("btn-back-wallet").onclick = () => showWalletView("dashboard"));
$("btn-mix") && ($("btn-mix").onclick = () => {
  if (!requireServicesReady()) return;
  openMixPanel();
});
$("btn-offer") && ($("btn-offer").onclick = () => {
  if (!requireServicesReady()) return;
  showWalletView("maker");
});
$("btn-receive") && ($("btn-receive").onclick = async () => {
  if (!requireServicesReady()) return;
  if ($("send-panel-root")) {
    $("send-panel-root").classList.add("hidden");
    $("send-panel-root").innerHTML = "";
  }
  if ($("mix-panel-root")) {
    $("mix-panel-root").classList.add("hidden");
    $("mix-panel-root").innerHTML = "";
  }
  hideMakerPanel();
  await showCurrentReceive(0);
});
$("btn-send") && ($("btn-send").onclick = () => {
  if (!requireServicesReady()) return;
  if ($("recv-quick")) {
    $("recv-quick").classList.add("hidden");
  }
  pendingSendUtxoIds = null;
  openSendPanel();
});

setupPasswordHints();

const VELUM_SITE_URL = "https://velumwallet.com";
const VELUM_VERIFY_URL = "https://velumwallet.com/verify";

async function openVelumWebsite(targetUrl) {
  // The shell capability is scoped to exactly these two project URLs;
  // the page can not open arbitrary URLs, paths, or protocol handlers.
  const url = targetUrl === VELUM_VERIFY_URL ? VELUM_VERIFY_URL : VELUM_SITE_URL;
  try {
    if (typeof invoke === "function") {
      await invoke("plugin:shell|open", { path: url });
      return;
    }
  } catch (_) {
    /* fall through to the browser-dev fallback below */
  }
  try {
    if (typeof window.open === "function") window.open(url, "_blank", "noopener,noreferrer");
  } catch (_) {}
}

$("btn-sidebar-brand") && ($("btn-sidebar-brand").onclick = () => {
  if (!confirmClearnet("Opening velumwallet.com")) return;
  openVelumWebsite(VELUM_SITE_URL);
});
$("btn-about-website") && ($("btn-about-website").onclick = () => {
  if (!confirmClearnet("Opening velumwallet.com")) return;
  openVelumWebsite(VELUM_SITE_URL);
});
$("btn-about-verify") && ($("btn-about-verify").onclick = () => {
  if (!confirmClearnet("Opening velumwallet.com/verify")) return;
  openVelumWebsite(VELUM_VERIFY_URL);
});

async function boot() {
  bindSecretProtection();
  applyUiPrefs();
  bindPrefsControls();
  bindRecoveryPhraseControls();
  attachAllContextMenus();
  bindHistoryControls();
  bindCoinsToolbar();
  bindOrderbookControls();
  paintRecoverBirthday();
  paintRescanBirthday();
  paintSettingsPrefsExtras();
  mirrorNotificationsEnabled();
  mirrorHideAmounts();
  const rescanBtn = $("btn-rescan-older");
  if (rescanBtn) rescanBtn.onclick = () => rescanOlderHistoryFlow().catch(() => {});
  document.addEventListener("click", (ev) => {
    const retry = ev.target && ev.target.closest
      ? ev.target.closest("[data-action='retry-activity'], [data-action='retry-coins']") : null;
    if (retry) {
      if (retry.getAttribute("data-action") === "retry-activity") renderActivityPlaces().catch(() => {});
      else refreshCoins().catch(() => {});
      return;
    }
    const el = ev.target && ev.target.closest
      ? ev.target.closest("[data-action='view-all-history']") : null;
    if (el) showWalletView("history");
  });
  document.addEventListener("keydown", (ev) => {
    if (ev.key === "Enter" && ev.target && ev.target.type === "password") {
      const map = { "unlock-password": "btn-unlock", "password": "btn-create",
        "recover-password": "btn-recover", "startup-retry-password": "btn-startup-retry",
        "sync-password": "btn-sync", "send-password": "btn-send-confirm",
        "mix-password": "btn-mix-start", "tumbler-password": "btn-tumbler-start",
        "maker-tab-password": "btn-maker-tab-start", "fb-create-password": "btn-fb-create-addr",
        "fb-fund-password": "btn-fb-fund", "fb-recover-password": "btn-fb-recover" };
      const btn = map[ev.target.id] && $(map[ev.target.id]);
      if (btn && !btn.disabled) { ev.preventDefault(); btn.click(); return; }
      if (ev.target.classList && ev.target.classList.contains("fb-sweep-pw")) {
        const row = ev.target.closest(".fb-sweep-box");
        const sweepBtn = row && row.querySelector(".btn-fb-sweep");
        if (sweepBtn && !sweepBtn.disabled) { ev.preventDefault(); sweepBtn.click(); return; }
      }
    }
    if (ev.key !== "Escape") return;
    if ($("send-broadcast-modal") && !broadcastModalDismissed) {
      dismissBroadcastModal();
    } else if ($("details-backdrop")) {
      closeDetailsDialog();
    }
  });
  setupPasswordHints();
  ["pointerdown", "keydown"].forEach((ev) => {
    document.addEventListener(ev, noteUserActivity, { passive: true });
  });
  document.addEventListener("visibilitychange", () => {
    if (document.hidden) {
      // Seed displays never survive the window being hidden.
      clearMnemonicOnce();
      hideRecoveryPhrase();
    }
    // returning to visibility does NOT reset the idle clock;
    // a long-hidden unlocked wallet must still auto-lock. Schedule a
    // check so an already-expired idle period locks promptly.
    if (!document.hidden && walletUnlockedUi) scheduleAutoLock();
  });
  renderActivityPlaces();
  try {
    const st = await call("session_status");
    applyScreen(st);
    // Never start backends before a wallet is unlocked: the network and
    // Neutrino auth come from that wallet, not from a pre-wallet default.
    if (st.unlocked) {
      warmupBackends();
      try {
        const bal = await call("current_balance");
        renderBalance(bal);
        await refreshCoins();
        try { await refreshTumblerStatus(); } catch (_) {}
      } catch (_) { /* still show unlocked chrome */ }
      markWalletNotReady("Enter your password to finish starting Tor, Neutrino, and JoinMarket.");
    }
  } catch (e) {
    // boot IPC failure is not first-run. Show a distinct error
    // with retry; never render the create screen on failure.
    document.body.classList.remove("first-run", "chooser", "locked", "unlocked", "setup-form");
    document.body.classList.add("boot-error");
    setSetupError("Could not check for existing wallets: " + errText(e) +
      " This does not mean no wallet exists. Restart Velum or try again.");
    let retry = $("btn-boot-retry");
    if (!retry) {
      retry = document.createElement("button");
      retry.type = "button"; retry.id = "btn-boot-retry"; retry.textContent = "Try again";
      retry.onclick = () => boot();
      const setup = $("setup");
      if (setup) setup.appendChild(retry);
    }
  }
  refreshBackendBanner().catch(() => {});
}

boot();

// Explicit quit. The window X button only minimizes (see on_window_event).
async function quitVelum(button) {
  const phaseOf = (st) => String((st && st.phase) || "").toLowerCase();
  let mixActive = false;
  let makerActive = false;
  try {
    const mix = await call("mix_status");
    mixActive = ["starting", "running", "stopping", "unknown"].includes(phaseOf(mix));
  } catch (_) {
    mixActive = ["starting", "running", "stopping", "unknown"].includes(phaseOf(lastMixStatus));
  }
  try {
    const maker = await call("maker_status");
    makerActive = !!(maker && maker.offering)
      || ["starting", "offering", "stopping", "unknown"].includes(phaseOf(maker));
  } catch (_) {
    makerActive = !!(lastMakerStatus && lastMakerStatus.offering)
      || ["starting", "offering", "stopping", "unknown"].includes(phaseOf(lastMakerStatus));
  }
  let tumblerActive = false;
  try {
    const plan = await call("tumbler_status");
    tumblerActive = !!(plan && plan.status === "running" && !plan.stale);
  } catch (_) {
    tumblerActive = !!(tumblerPlan && tumblerPlan.status === "running" && !tumblerPlan.stale);
  }
  if (mixActive || makerActive || tumblerActive) {
    const what = tumblerActive ? "Auto-Mix is"
      : mixActive && makerActive ? "A CoinJoin Mix and a Maker Offer are"
      : mixActive ? "A CoinJoin Mix is" : "A Maker Offer is";
    const ok = window.confirm(what + " currently active. Quit Velum and stop it?");
    if (!ok) return;
  }
  if (button) button.disabled = true;
  const statusEl = $("quit-status");
  if (statusEl) statusEl.textContent = "Stopping background services and quitting...";
  try {
    await call("quit_app");
  } catch (e) {
    if (button) button.disabled = false;
    if (statusEl) statusEl.textContent = errText(e);
  }
}

["btn-quit-settings", "btn-quit-chooser", "btn-quit-unlock"].forEach((id) => {
  const b = $(id);
  if (b) b.onclick = () => quitVelum(b);
});


// ---------------------------------------------------------------------------
// Dedicated Maker & Fidelity Bonds tab (Velum 0.5.1)
// ---------------------------------------------------------------------------
let makerTabMode = "bonded"; // "bonded" | "bondless"
let makerSelectedMonths = 3;
let makerHardlockConfirmed = false;
let makerCreatedBond = null;
let lastBondSummary = null;
let lastYieldgenReport = null;
let makerBondMessage = "";
let makerBondError = "";
let makerRecoverMessage = "";
let makerRecoverError = "";
let makerCalcInput = { bondBtc: "0.05", lockMonths: 3, liquidBtc: "0.10", feePct: "0.002", activity: "typical" };

function makerDisplayUnit() {
  // Honour the Send/Mix amount-unit choice (BTC default, sats toggle).
  return sendAmountUnit === "sats" || mixAmountUnit === "sats" ? "sats" : "btc";
}
let makerFundConfirm = null;
async function refreshMakerBalance() {
  const epoch = walletEpoch;
  try {
    const bal = await call("current_balance");
    if (!epochStale(epoch) && bal) renderBalance(bal);
  } catch (_) {}
  try { await refreshCoins(); } catch (_) {}
}
function makerEmptyWallet() {
  const pockets = pocketOptionsFromCoins(lastCoinsView);
  if (pockets.length) return pockets.every((x) => !(Number(x.sweepable_sats) > 0));
  return !lastBalanceView || !(Number(lastBalanceView.available_sats) > 0);
}
function validateBondAddressNetwork(addr) {
  const net = String((lastSessionStatus && lastSessionStatus.network) || "").toLowerCase();
  const a = String(addr || "").trim();
  if (!a) return "";
  if (net === "bitcoin" || net === "mainnet") {
    if (!/^(bc1|1|3)/.test(a)) return "That address is not a Bitcoin mainnet address. Check the network and try again.";
  } else if (net === "signet" || net === "testnet") {
    if (!/^(tb1|m|n|2)/.test(a)) return "That address is not a " + net + " address (expected tb1\u2026). Check the network and try again.";
  }
  if (a.length < 14 || a.length > 90 || /\s/.test(a)) return "That does not look like a valid Bitcoin address.";
  return "";
}

function syncSweepExternalState(root) {
  if (!root || !root.querySelectorAll) return;
  root.querySelectorAll("[data-sweep-external-for]").forEach((ext) => {
    const utxoId = ext.getAttribute("data-sweep-external-for") || "";
    const box = ext.closest ? ext.closest(".fb-sweep-box") : null;
    const scope = box || root;
    const destSel = scope.querySelector("[data-sweep-dest-for]");
    const btn = scope.querySelector("[data-sweep-bond-utxo]");
    const errEl = Array.from(root.querySelectorAll("[data-sweep-external-error-for]"))
      .find((el) => el.getAttribute("data-sweep-external-error-for") === utxoId) || null;
    const apply = () => {
      const typed = String(ext.value || "").trim();
      const addrErr = typed ? validateBondAddressNetwork(typed) : "";
      if (destSel) {
        destSel.disabled = !!typed;
        const label = destSel.closest ? destSel.closest("label") : null;
        if (label) {
          label.classList.toggle("is-disabled", !!typed);
          label.title = typed
            ? "Disabled: an external address is entered, so the pocket choice is not used."
            : "";
        }
      }
      if (btn) btn.textContent = typed ? "Sweep to External Address" : "Sweep to Spendable Pocket";
      ext.setAttribute("aria-invalid", addrErr ? "true" : "false");
      if (errEl) {
        errEl.textContent = addrErr;
        errEl.classList.toggle("hidden", !addrErr);
      }
    };
    ext.oninput = apply; // in place: focus and caret stay in the field
    apply();
  });
}

function renderMakerTab() {
  const root = $("maker-tab-root");
  if (!root || typeof MakerView === "undefined") return;
  // Preserve non-secret Expert / fund / sweep inputs across re-renders.
  // Typed passwords are never preserved: every render clears them.
  const preserved = {};
  root.querySelectorAll("input, select, textarea").forEach((el) => {
    if (el.type === "password") return;
    const key = el.id || (el.getAttribute("data-sweep-pw-for") ? "sweep-pw:" + el.getAttribute("data-sweep-pw-for")
      : el.getAttribute("data-sweep-external-for") ? "sweep-ext:" + el.getAttribute("data-sweep-external-for")
      : el.getAttribute("data-sweep-dest-for") ? "sweep-dest:" + el.getAttribute("data-sweep-dest-for") : "");
    if (key) preserved[key] = el.type === "checkbox" ? !!el.checked : el.value;
  });
  const activeId = document.activeElement && root.contains(document.activeElement)
    ? document.activeElement.id : "";
  const pockets = (lastBalanceView && Array.isArray(lastBalanceView.mixdepths))
    ? lastBalanceView.mixdepths
    : [];
  root.innerHTML = MakerView.renderMakerView({
    makerStatus: lastMakerStatus,
    mode: currentMode(),
    makerMode: makerTabMode,
    bondSummary: lastBondSummary,
    yieldgenReport: lastYieldgenReport,
    selectedMonths: makerSelectedMonths,
    hardlockConfirmed: makerHardlockConfirmed,
    createdBond: makerCreatedBond,
    pockets,
    unit: makerDisplayUnit(),
    bondMessage: makerBondMessage,
    bondError: makerBondError,
    recoverMessage: makerRecoverMessage,
    recoverError: makerRecoverError,
    calcInput: makerCalcInput,
    walletEmpty: makerEmptyWallet(),
    filteredAckRequired: makerFilteredAck.required,
    filteredAckChecked: makerFilteredAck.checked,
    filteredAckMessage: makerFilteredAck.message,
    makerPreviewMessage: makerFilteredAck.previewMessage,
  });
  if (makerStaleError) {
    root.insertAdjacentHTML("afterbegin",
      '<div class="gui-error" role="alert">Could not refresh Maker: ' + escHtml(makerStaleError) +
      ' <button type="button" class="secondary compact" id="btn-maker-retry">Retry</button>' +
      '<p class="hint">Showing last known Maker/bond state (stale).</p></div>');
    const retry = $("btn-maker-retry");
    if (retry) retry.onclick = () => refreshMakerTab().catch(() => {});
  }
  root.querySelectorAll("input, select, textarea").forEach((el) => {
    const key = el.id || (el.getAttribute("data-sweep-pw-for") ? "sweep-pw:" + el.getAttribute("data-sweep-pw-for")
      : el.getAttribute("data-sweep-external-for") ? "sweep-ext:" + el.getAttribute("data-sweep-external-for")
      : el.getAttribute("data-sweep-dest-for") ? "sweep-dest:" + el.getAttribute("data-sweep-dest-for") : "");
    if (el.type === "password") { el.value = ""; return; }
    if (key && Object.prototype.hasOwnProperty.call(preserved, key)) {
      if (el.type === "checkbox") el.checked = !!preserved[key];
      else if (preserved[key] !== "") el.value = preserved[key];
    }
  });
  if (activeId && $(activeId) && $(activeId).type !== "password") {
    try { $(activeId).focus(); } catch (_) {}
  }
  syncSweepExternalState(root);

  // Render QR code for newly generated bond address
  if (makerCreatedBond && makerCreatedBond.address && typeof VelumQr !== "undefined") {
    const qrBox = $("fb-qr-box");
    if (qrBox) {
      try {
        qrBox.innerHTML = VelumQr.toSvg("bitcoin:" + makerCreatedBond.address, { modulePx: 3, margin: 4, label: "Fidelity bond address QR code" });
      } catch {
        qrBox.innerHTML = "";
      }
    }
  }

  // Mode toggle buttons
  root.querySelectorAll("[data-maker-mode]").forEach((btn) => {
    btn.onclick = () => {
      makerTabMode = btn.getAttribute("data-maker-mode") === "bondless" ? "bondless" : "bonded";
      makerFilteredAck = { required: false, checked: false, message: "", previewMessage: "" };
      renderMakerTab();
    };
  });

  // Lock-period presets
  root.querySelectorAll("[data-fb-months]").forEach((btn) => {
    btn.onclick = () => {
      makerSelectedMonths = Number(btn.getAttribute("data-fb-months")) || 3;
      makerHardlockConfirmed = false;
      makerCreatedBond = null;
      makerBondError = "";
      makerBondMessage = "";
      renderMakerTab();
    };
  });

  // Hard-lock confirmation checkbox (toggle Generate Bond Address in place
  // so typed password in #fb-create-password is never wiped)
  const hlCheck = $("fb-hardlock-confirm");
  if (hlCheck) {
    hlCheck.onchange = () => {
      makerHardlockConfirmed = !!hlCheck.checked;
      const createBtn = $("btn-fb-create-addr");
      if (createBtn) {
        createBtn.disabled = !makerHardlockConfirmed || makerActionInFlight;
        if (makerHardlockConfirmed) createBtn.removeAttribute("title");
        else createBtn.setAttribute("title", "Tick the lock confirmation checkbox above first");
      }
    };
  }

  const filteredAckBox = $("maker-filtered-ack");
  if (filteredAckBox) {
    filteredAckBox.onchange = () => { makerFilteredAck.checked = !!filteredAckBox.checked; };
  }

  // Start Maker
  const btnStart = $("btn-maker-tab-start");
  if (btnStart) {
    btnStart.onclick = async () => {
      if (makerActionInFlight) return;
      const pw = ($("maker-tab-password") && $("maker-tab-password").value) || "";
      if (makerEmptyWallet()) {
        lastMakerStatus = { ...(lastMakerStatus || {}), error: "This wallet has no spendable coins yet. Receive bitcoin and wait for confirmations before starting Maker." };
        renderMakerTab(); return;
      }
      if (!pw) {
        lastMakerStatus = { ...(lastMakerStatus || {}), error: "Enter your wallet password to start Maker." };
        renderMakerTab(); return;
      }
      let overrides = null;
      if (makerTabMode === "bondless") overrides = { bondless_zero_fee: true };
      else if (currentMode() === "expert") {
        overrides = {
          ordertype: ($("maker-tab-ordertype") && $("maker-tab-ordertype").value) || "sw0reloffer",
          cjfee_r: ($("maker-tab-cjfee-r") && $("maker-tab-cjfee-r").value) || "0.00002",
          cjfee_a: ($("maker-tab-cjfee-a") && $("maker-tab-cjfee-a").value) || "500",
          minsize: ($("maker-tab-minsize") && $("maker-tab-minsize").value) || "100000",
          bondless_zero_fee: false,
        };
      }
      const ackChecked = !!makerFilteredAck.checked ||
        !!($("maker-filtered-ack") && $("maker-filtered-ack").checked);
      makerActionInFlight = true;
      let ackConfirmShown = false;
      const epoch = walletEpoch;
      lastMakerStatus = { ...(lastMakerStatus || {}), phase: "starting", offering: false, error: null, message: "Previewing the Maker offer…" };
      renderMakerTab();
      try {
        const preview = await call("preview_maker", { overrides });
        if (epochStale(epoch)) return;
        const previewMessage = preview && preview.message ? String(preview.message) : "";
        makerFilteredAck.previewMessage = previewMessage;
        const previewText = [previewMessage,
          preview && preview.filtered_offer_warning,
          preview && preview.warning].filter(Boolean).join(" ");
        const noAdvertisableBond = makerTabMode !== "bondless" &&
          !(lastBondSummary && Array.isArray(lastBondSummary.bonds) &&
            lastBondSummary.bonds.some((b) => b && b.is_advertisable));
        const ackRequired = !!preview && (
          preview.filtered_offer_ack_required === true ||
          preview.filtered_ack_required === true ||
          preview.ack_required === true ||
          /may be filtered|filtered offer|no advertisable/i.test(previewText) ||
          (noAdvertisableBond && /bond/i.test(previewText)));
        if (ackRequired && !ackChecked) {
          // Confirm step: show the preview + acknowledgement checkbox.
          // The password field was cleared by the render; re-enter it
          // after ticking the box, then press Start Maker anyway.
          makerFilteredAck.required = true;
          makerFilteredAck.checked = false;
          makerFilteredAck.message = (preview && preview.filtered_offer_warning) ||
            "No advertisable fidelity bond was found, so takers may filter out this paid offer.";
          lastMakerStatus = { ...(preview || {}), phase: "idle", offering: false, error: null,
            message: previewMessage || "Review the acknowledgement below before starting." };
          makerActionInFlight = false;
          ackConfirmShown = true;
          renderMakerTab();
          const box = $("maker-filtered-ack");
          if (box) box.focus();
          return;
        }
        const st = await call("start_maker", {
          password: pw, overrides, acknowledgeFilteredOffer: ackChecked,
        });
        if (epochStale(epoch)) return;
        if (!st || typeof st !== "object") throw new Error("Maker start returned no status. Check Maker status before retrying.");
        lastMakerStatus = st;
        makerFilteredAck = { required: false, checked: false, message: "", previewMessage: previewMessage };
      } catch (e) {
        if (epochStale(epoch)) return;
        const code = e && typeof e === "object" ? String(e.code || "") : "";
        if (code === "filtered_offer_ack_required" ||
            /filtered_offer_ack_required|may be filtered/i.test(errText(e))) {
          makerFilteredAck.required = true;
          makerFilteredAck.checked = false;
          makerFilteredAck.message = errText(e);
          lastMakerStatus = { phase: "idle", offering: false, error: null,
            message: makerFilteredAck.previewMessage || "Review the acknowledgement below before starting.",
            offer: (lastMakerStatus && lastMakerStatus.offer) || null };
        } else {
          lastMakerStatus = { phase: "failed", offering: false, error: errText(e),
            message: "Maker did not start.", offer: (lastMakerStatus && lastMakerStatus.offer) || null };
        }
      } finally {
        makerActionInFlight = false;
        if (!epochStale(epoch) && !ackConfirmShown) renderMakerTab();
      }
    };
  }

  // Stop Maker (error leaves a retryable state, never wedged "stopping")
  const btnStop = $("btn-maker-tab-stop");
  if (btnStop) {
    btnStop.onclick = async () => {
      if (makerActionInFlight) return;
      makerActionInFlight = true;
      const epoch = walletEpoch;
      const prev = lastMakerStatus;
      lastMakerStatus = { ...(lastMakerStatus || {}), phase: "stopping", message: "Stopping Maker…" };
      renderMakerTab();
      try {
        const st = await call("stop_maker");
        if (epochStale(epoch)) return;
        lastMakerStatus = st && typeof st === "object" ? st
          : { phase: "idle", offering: false, message: "Maker stopped." };
      } catch (e) {
        if (epochStale(epoch)) return;
        lastMakerStatus = { ...(prev || {}), phase: "offering", offering: true,
          error: "Stop failed — Maker may still be offering. Press Stop Maker to retry. " + errText(e) };
      } finally { makerActionInFlight = false; if (!epochStale(epoch)) renderMakerTab(); }
    };
  }

  // Generate Bond Address
  const btnCreateAddr = $("btn-fb-create-addr");
  if (btnCreateAddr) {
    btnCreateAddr.onclick = async () => {
      const hl = $("fb-hardlock-confirm");
      if (makerActionInFlight || !makerHardlockConfirmed || (hl && !hl.checked)) {
        btnCreateAddr.disabled = true;
        return;
      }
      const pw = ($("fb-create-password") && $("fb-create-password").value) || "";
      if (!pw) { makerBondError = "Enter your wallet password to generate a timelocked bond address."; renderMakerTab(); return; }
      const preset = MakerView.computeLockdatePreset(makerSelectedMonths);
      makerActionInFlight = true;
      const epoch = walletEpoch;
      makerBondError = ""; makerBondMessage = "Generating timelocked bond address for " + preset.lockdate + "…";
      renderMakerTab();
      try {
        const bond = await call("create_fidelity_bond_address", { password: pw, lockdate: preset.lockdate });
        if (epochStale(epoch)) return;
        if (!bond || !bond.address || !bond.lockdate) throw new Error("Bond address creation returned no address. Nothing was funded.");
        makerCreatedBond = bond;
        makerBondMessage = "Bond address ready for " + bond.lockdate + " (unlocks " + (bond.unlock_date_utc || "") + ").";
        makerActionInFlight = false;
        await refreshMakerTab();
      } catch (e) {
        if (epochStale(epoch)) return;
        makerBondError = errText(e); makerBondMessage = ""; renderMakerTab();
      } finally { makerActionInFlight = false; }
    };
  }

  // Copy bond address (auto-clear helper, failure surfaced)
  const btnCopyAddr = $("btn-fb-copy-addr");
  if (btnCopyAddr) {
    btnCopyAddr.onclick = async () => {
      const addr = btnCopyAddr.getAttribute("data-copy") || "";
      if (addr && await copyTextToClipboard(addr)) {
        btnCopyAddr.textContent = "Copied";
        setTimeout(() => { btnCopyAddr.textContent = "Copy address"; }, 1800);
      } else {
        btnCopyAddr.textContent = "Copy failed";
        makerBondError = "Copy failed — select the bond address and copy it manually.";
        setTimeout(() => { btnCopyAddr.textContent = "Copy address"; }, 1800);
      }
    };
  }

  // Fund Bond: review/confirm step first (amount/address/lockdate/fee)
  const btnFund = $("btn-fb-fund");
  if (btnFund && makerCreatedBond) {
    btnFund.onclick = async () => {
      if (makerActionInFlight) return;
      const sourceMixdepth = Number($("fb-fund-mixdepth") && $("fb-fund-mixdepth").value) || 0;
      const unit = makerDisplayUnit();
      const rawAmt = ($("fb-fund-amount") && $("fb-fund-amount").value) || "";
      const parsed = parseAmountInput(rawAmt, unit, {});
      const amountSats = parsed.ok ? parsed.sats : 0;
      const pw = ($("fb-fund-password") && $("fb-fund-password").value) || "";
      if (makerEmptyWallet()) { makerBondError = "This wallet has no spendable coins yet. Receive bitcoin into Pocket 0 and wait for confirmations before funding a bond."; renderMakerTab(); return; }
      if (!pw) { makerBondError = "Enter your wallet password to fund the fidelity bond."; renderMakerTab(); return; }
      if (!parsed.ok || amountSats < 10000) {
        makerBondError = parsed.ok ? "Enter at least 10,000 sats to fund a fidelity bond."
          : "Enter a valid bond amount in " + (unit === "sats" ? "sats" : "BTC") + " (at least 10,000 sats).";
        renderMakerTab(); return;
      }
      const bond = makerCreatedBond;
      if (!makerFundConfirm || makerFundConfirm.amountSats !== amountSats ||
          makerFundConfirm.sourceMixdepth !== sourceMixdepth ||
          makerFundConfirm.bondAddress !== bond.address) {
        makerFundConfirm = { amountSats, sourceMixdepth, bondAddress: bond.address, lockdate: bond.lockdate };
        const box = $("fb-fund-confirm");
        if (box) {
          box.classList.remove("hidden");
          box.innerHTML = "<p><strong>Confirm bond funding</strong></p><ul>" +
            "<li>Amount: <strong>" + escHtml(amountSats.toLocaleString("en-US")) + " sats</strong> from Pocket " + escHtml(sourceMixdepth) + "</li>" +
            "<li>Bond address: <code>" + escHtml(bond.address) + "</code></li>" +
            "<li>Locked until: <strong>" + escHtml(bond.unlock_date_utc || bond.lockdate) + "</strong> (" + escHtml(bond.lockdate) + ") — cannot be unlocked early</li>" +
            "<li>Network fee: paid from the source pocket at the current fee rate, on top of the bond amount. This wallet charges 0.</li></ul>" +
            '<p class="hint">Press “Lock &amp; Fund Bond” again to broadcast. Changing amount or pocket restarts this review.</p>';
        }
        btnFund.textContent = "Lock & Fund Bond";
        return;
      }
      makerActionInFlight = true;
      const epoch = walletEpoch;
      makerBondError = ""; makerBondMessage = "Broadcasting fidelity bond funding transaction…";
      renderMakerTab();
      try {
        const res = await call("fund_fidelity_bond", {
          password: pw, sourceMixdepth, amountSats,
          bondAddress: bond.address, lockdate: bond.lockdate, feeRateSatsPerVb: null,
        });
        if (epochStale(epoch)) return;
        if (!res || !res.txid) throw new Error("Bond funding returned no transaction id. Check Coins/History before funding again — do not fund twice.");
        makerCreatedBond = null; makerHardlockConfirmed = false; makerFundConfirm = null;
        makerBondMessage = "Fidelity bond funded (" + Number(res.amount_sats || amountSats).toLocaleString("en-US") +
          " sats). Txid: " + String(res.txid).slice(0, 16) + "… (1 confirmation required to advertise).";
        makerActionInFlight = false;
        await refreshMakerTab();
        await refreshMakerBalance();
      } catch (e) {
        if (epochStale(epoch)) return;
        makerBondError = errText(e); makerBondMessage = ""; makerFundConfirm = null; renderMakerTab();
      } finally { makerActionInFlight = false; }
    };
  }

  // Sweep Expired Bond (optional external address; blank = fresh wallet address)
  root.querySelectorAll("[data-sweep-bond-utxo]").forEach((btn) => {
    btn.onclick = async () => {
      if (makerActionInFlight) return;
      const utxoId = btn.getAttribute("data-sweep-bond-utxo") || "";
      const byAttr = (name) => Array.from(root.querySelectorAll("[" + name + "]"))
        .find((el) => el.getAttribute(name) === utxoId) || null;
      const destSel = byAttr("data-sweep-dest-for");
      const pwInp = byAttr("data-sweep-pw-for");
      const extInp = byAttr("data-sweep-external-for");
      const destinationMixdepth = destSel ? Number(destSel.value) : 1;
      const externalAddress = extInp ? String(extInp.value || "").trim() : "";
      const pw = (pwInp && pwInp.value) || "";
      const addrErr = validateBondAddressNetwork(externalAddress);
      if (addrErr) {
        syncSweepExternalState(root);
        if (extInp) extInp.focus();
        return;
      }
      if (!pw) { makerBondError = "Enter your wallet password to sweep the expired bond."; renderMakerTab(); return; }
      const destLabel = externalAddress
        ? "external address " + externalAddress
        : "a fresh, unused address in Pocket " + destinationMixdepth + " of this wallet";
      if (!window.confirm("Sweep this expired bond to " + destLabel + "? The network fee is deducted from the bond amount. This cannot be undone.")) return;
      makerActionInFlight = true;
      const epoch = walletEpoch;
      makerBondError = ""; makerBondMessage = "Sweeping expired fidelity bond to " + destLabel + "…";
      renderMakerTab();
      try {
        const payload = { password: pw, utxoId, destinationMixdepth, feeRateSatsPerVb: null };
        // Optional field only when typed (absent = fresh wallet receive
        // address in destinationMixdepth).
        if (externalAddress) payload.externalAddress = externalAddress;
        const res = await call("sweep_expired_fidelity_bond", payload);
        if (epochStale(epoch)) return;
        if (!res || !res.txid) throw new Error("Bond sweep returned no transaction id. Check Coins/History before sweeping again.");
        const actualDest = res.destination ? String(res.destination) : "";
        if (externalAddress && !actualDest) {
          makerBondMessage = "Expired bond sweep broadcast (txid " + String(res.txid).slice(0, 16) +
            "…), but the backend did not echo the destination, so Velum cannot confirm it went to the external address you entered (" +
            externalAddress + "). Verify the destination in History before relying on it.";
        } else if (externalAddress && actualDest !== externalAddress) {
          makerBondMessage = "Warning: expired bond sweep broadcast (txid " + String(res.txid).slice(0, 16) +
            "…), but the backend reported destination " + actualDest +
            ", which does not match the external address you entered (" + externalAddress +
            "). Verify in History immediately.";
        } else if (actualDest) {
          makerBondMessage = "Expired bond swept to " + actualDest + ". Txid: " + String(res.txid).slice(0, 16) + "…";
        } else {
          makerBondMessage = "Expired bond swept to " + destLabel + ". Txid: " + String(res.txid).slice(0, 16) + "…";
        }
        makerActionInFlight = false;
        await refreshMakerTab();
        await refreshMakerBalance();
      } catch (e) {
        if (epochStale(epoch)) return;
        makerBondError = errText(e); makerBondMessage = ""; renderMakerTab();
      } finally { makerActionInFlight = false; }
    };
  });

  // Find My Bonds recovery
  const btnRecover = $("btn-fb-recover");
  if (btnRecover) {
    btnRecover.onclick = async () => {
      if (makerActionInFlight) return;
      const lockdate = (($("fb-recover-lockdate") && $("fb-recover-lockdate").value) || "").trim();
      const pw = ($("fb-recover-password") && $("fb-recover-password").value) || "";
      if (!/^\d{4}-\d{2}$/.test(lockdate)) {
        makerRecoverError = "Enter the bond's lock month in YYYY-MM format (e.g. 2027-06).";
        renderMakerTab(); return;
      }
      if (!pw) { makerRecoverError = "Enter your wallet password to recover your bond."; renderMakerTab(); return; }
      makerActionInFlight = true;
      const epoch = walletEpoch;
      makerRecoverError = ""; makerRecoverMessage = "Checking JoinMarket for bond month " + lockdate + "…";
      renderMakerTab();
      try {
        const summary = await call("recover_fidelity_bond_month", { password: pw, lockdate });
        if (epochStale(epoch)) return;
        if (summary && typeof summary === "object") lastBondSummary = summary;
        const count = (lastBondSummary && lastBondSummary.bonds && lastBondSummary.bonds.length) || 0;
        makerRecoverMessage = count > 0
          ? "Registered " + lockdate + " — " + count + " bond(s) found."
          : "Registered " + lockdate + ". Press Sync in Settings if the wallet has not scanned that block range yet.";
      } catch (e) {
        if (epochStale(epoch)) return;
        makerRecoverError = errText(e); makerRecoverMessage = "";
      } finally { makerActionInFlight = false; if (!epochStale(epoch)) renderMakerTab(); }
    };
  }

  // Returns Calculator live updates (updates outputs in-place without losing input focus)
  function updateCalcOutputs() {
    const bondBtc = Number(($("calc-bond-btc") && $("calc-bond-btc").value) || 0);
    const lockMonths = Number(($("calc-lock-months") && $("calc-lock-months").value) || 3);
    const liquidBtc = Number(($("calc-liquid-btc") && $("calc-liquid-btc").value) || 0);
    const feePct = makerTabMode === "bondless" ? 0 : Number(($("calc-fee-pct") && $("calc-fee-pct").value) || 0);
    makerCalcInput = {
      ...makerCalcInput,
      bondBtc: ($("calc-bond-btc") && $("calc-bond-btc").value) || "0",
      lockMonths,
      liquidBtc: ($("calc-liquid-btc") && $("calc-liquid-btc").value) || "0",
      feePct: makerTabMode === "bondless" ? "0" : (($("calc-fee-pct") && $("calc-fee-pct").value) || "0"),
    };
    const est = MakerView.calculateMakerEstimate({
      bondSats: Math.round(bondBtc * 1e8),
      lockMonths,
      liquidSats: Math.round(liquidBtc * 1e8),
      feePct,
      activity: makerCalcInput.activity,
    });
    const setOut = (id, sats) => {
      const el = $(id);
      if (!el) return;
      el.textContent = sats.toLocaleString("en-US") + " sats";
      if (el.nextElementSibling) el.nextElementSibling.textContent = (sats / 1e8).toFixed(8) + " BTC";
    };
    const outBoost = $("calc-out-boost");
    if (outBoost) outBoost.textContent = est.bondSats > 0 ? est.durationMultiplier.toFixed(1) + "× vs 1-month lock" : "No bond (0×)";
    setOut("calc-out-per-cj", est.perCoinJoinSats);
    setOut("calc-out-monthly", est.monthlySats);
    setOut("calc-out-annual", est.annualSats);
    setOut("calc-out-lock-total", est.lockTotalSats);
    const warnBox = $("calc-warnings");
    if (warnBox) warnBox.innerHTML = est.warnings.map((w) =>
      '<p class="hint" role="status">' + escHtml(w) + "</p>").join("");
    if (est.feeClamped && $("calc-fee-pct")) $("calc-fee-pct").value = "1";
  }
  for (const id of ["calc-bond-btc", "calc-lock-months", "calc-liquid-btc", "calc-fee-pct"]) {
    const el = $(id);
    if (el) el.oninput = updateCalcOutputs;
    if (el) el.onchange = updateCalcOutputs;
  }
  root.querySelectorAll("[data-calc-activity]").forEach((btn) => {
    btn.onclick = () => {
      makerCalcInput.activity = btn.getAttribute("data-calc-activity") || "typical";
      root.querySelectorAll("[data-calc-activity]").forEach((b) => {
        const active = b.getAttribute("data-calc-activity") === makerCalcInput.activity;
        b.classList.toggle("active", active);
        b.setAttribute("aria-pressed", active ? "true" : "false");
      });
      updateCalcOutputs();
    };
  });

  // Refresh Earnings
  const btnRefreshEarn = $("btn-maker-refresh-earnings");
  if (btnRefreshEarn) {
    btnRefreshEarn.onclick = () => {
      refreshMakerTab().catch(() => {});
    };
  }
}

async function refreshMakerTab() {
  const epoch = walletEpoch; const seq = ++makerRefreshSeq;
  const results = await Promise.allSettled([
    call("maker_status"), call("fidelity_bond_summary"), call("yieldgen_report"),
  ]);
  if (epochStale(epoch) || seq !== makerRefreshSeq) return;
  const [st, bonds, yg] = results;
  if (st.status === "fulfilled" && st.value) lastMakerStatus = st.value;
  if (bonds.status === "fulfilled" && bonds.value) lastBondSummary = bonds.value;
  if (yg.status === "fulfilled" && yg.value) lastYieldgenReport = yg.value;
  const failed = results.find((r) => r.status === "rejected");
  makerStaleError = failed ? errText(failed.reason) : "";
  renderMakerTab();
}

// Security (N4): prevent WebView2 from navigating to dropped local files (velum-block-drag-nav).
if (typeof window !== "undefined" && window.addEventListener) {
  window.addEventListener("dragover", (ev) => { if (ev && ev.preventDefault) ev.preventDefault(); });
  window.addEventListener("drop", (ev) => { if (ev && ev.preventDefault) ev.preventDefault(); });
}


// --- v0.5.7: Refresh coins, Auto-Mix retry/resume, blocking-error fixes, Expert log export ---
let tumblerLastStepErrors = {};
let tumblerRefreshResume = null;
let tumblerRefreshResumeTimer = null;
let refreshCoinsState = { mixdepth: 0, fromAutoMix: false, preview: null };

function stopTumblerRefreshResume() {
  tumblerRefreshResume = null;
  if (tumblerRefreshResumeTimer) {
    clearInterval(tumblerRefreshResumeTimer);
    tumblerRefreshResumeTimer = null;
  }
  if (typeof renderAutoMixRoot === "function" && $("tumbler-root")) {
    renderAutoMixRoot("", { inPlace: true });
  }
}

async function pollTumblerRefreshResume() {
  if (!tumblerRefreshResume) return;
  const md = tumblerRefreshResume.mixdepth;
  try {
    if (typeof refreshCoins === "function") await refreshCoins().catch(() => {});
    const pre = await call("podle_preflight", { mixdepth: md, amount_sats: 0 });
    if (!tumblerRefreshResume) return;
    tumblerRefreshResume.confirmations = pre && pre.max_confirmations != null ? pre.max_confirmations : 0;
    tumblerRefreshResume.required = pre && pre.required_confirmations != null ? pre.required_confirmations : 5;
    if (pre && pre.eligible) {
      const targetMd = tumblerRefreshResume.targetMixdepth;
      const params = tumblerRefreshResume.parameters;
      stopTumblerRefreshResume();
      try {
        tumblerPlan = await call("tumbler_resume_after_refresh", {
          target_mixdepth: targetMd,
          parameters: params,
        });
        if (typeof renderAutoMixRoot === "function") renderAutoMixRoot("");
        if (typeof startTumblerPoll === "function") startTumblerPoll();
      } catch (resumeErr) {
        if (typeof renderAutoMixRoot === "function") renderAutoMixRoot(errText(resumeErr));
      }
      return;
    }
    if (typeof renderAutoMixRoot === "function" && $("tumbler-root")) {
      renderAutoMixRoot("", { inPlace: true });
    }
  } catch (_) {}
}

function startTumblerRefreshResume(mixdepth) {
  stopTumblerRefreshResume();
  const targetMd = typeof autoMixState !== "undefined" ? autoMixState.targetMixdepth : 4;
  const params = typeof currentTumblerParameters === "function" ? currentTumblerParameters() : null;
  tumblerRefreshResume = {
    mixdepth: Number(mixdepth) || 0,
    confirmations: 0,
    required: 5,
    targetMixdepth: targetMd,
    parameters: params,
  };
  if (typeof renderAutoMixRoot === "function" && $("tumbler-root")) {
    renderAutoMixRoot("", { inPlace: true });
  }
  tumblerRefreshResumeTimer = setInterval(() => {
    pollTumblerRefreshResume().catch(() => {});
  }, 15000);
}

function closeRefreshCoinsModal() {
  const modal = $("refresh-coins-modal");
  if (modal) modal.classList.add("hidden");
  if ($("refresh-coins-password")) $("refresh-coins-password").value = "";
  if ($("refresh-coins-error")) $("refresh-coins-error").textContent = "";
  refreshCoinsState.preview = null;
}

async function openRefreshCoinsModal(mixdepth, fromAutoMix) {
  const md = Number.isFinite(Number(mixdepth)) ? Number(mixdepth) : 0;
  refreshCoinsState = { mixdepth: md, fromAutoMix: !!fromAutoMix, preview: null };
  const modal = $("refresh-coins-modal");
  const summary = $("refresh-coins-summary");
  const errEl = $("refresh-coins-error");
  const confirmBtn = $("btn-refresh-coins-confirm");
  if (!modal || !summary) return;
  modal.classList.remove("hidden");
  summary.textContent = "Calculating network fee for Pocket " + md + "…";
  if (errEl) errEl.textContent = "";
  if (confirmBtn) confirmBtn.disabled = true;
  try {
    const preview = await call("preview_refresh_coins", { mixdepth: md, fee: null });
    refreshCoinsState.preview = preview;
    const feeSats = Number(preview.estimated_fee_sats || 0);
    const totalSats = Number(preview.selected_total_sats || 0);
    const receiveSats = Number(preview.estimated_recipient_sats || Math.max(0, totalSats - feeSats));
    summary.innerHTML =
      "<div><strong>Pocket:</strong> Pocket " + md + " (" + Number(preview.selected_utxo_count || 0) + " coin" + (Number(preview.selected_utxo_count || 0) === 1 ? "" : "s") + ")</div>" +
      "<div><strong>Amount refreshed:</strong> " + receiveSats.toLocaleString("en-US") + " sats</div>" +
      "<div><strong>Estimated network fee:</strong> " + feeSats.toLocaleString("en-US") + " sats</div>" +
      (fromAutoMix ? "<div class=\"hint\">After 5 confirmations, Auto-Mix will continue on its own.</div>" : "");
    if (!preview.check || !preview.check.allowed) {
      const blk = preview.check && preview.check.blocks && preview.check.blocks[0]
        ? preview.check.blocks[0].message
        : "No confirmed spendable coins available to refresh in this pocket.";
      if (errEl) errEl.textContent = blk;
      if (confirmBtn) confirmBtn.disabled = true;
    } else if (confirmBtn) {
      confirmBtn.disabled = false;
    }
  } catch (e) {
    summary.textContent = "";
    if (errEl) errEl.textContent = errText(e);
  }
}

async function confirmRefreshCoinsModal() {
  const pwEl = $("refresh-coins-password");
  const errEl = $("refresh-coins-error");
  const confirmBtn = $("btn-refresh-coins-confirm");
  const password = pwEl ? pwEl.value : "";
  if (!password) {
    if (errEl) errEl.textContent = "Enter your wallet password to confirm the refresh.";
    return;
  }
  if (confirmBtn) confirmBtn.disabled = true;
  if (errEl) errEl.textContent = "";
  try {
    await call("start_refresh_coins", {
      password,
      mixdepth: refreshCoinsState.mixdepth,
      fee: null,
    });
    const md = refreshCoinsState.mixdepth;
    const fromAutoMix = refreshCoinsState.fromAutoMix;
    closeRefreshCoinsModal();
    if (typeof refreshCoins === "function") await refreshCoins().catch(() => {});
    if (fromAutoMix) {
      startTumblerRefreshResume(md);
    } else if ($("mix-error")) {
      $("mix-error").innerHTML =
        '<div class="error-guide-card" role="status"><p class="error-guide-text"><strong>Coins refreshed:</strong> Waiting for confirmations (0 of 5) before mixing.</p></div>';
    }
  } catch (e) {
    if (errEl) errEl.textContent = errText(e);
    if (confirmBtn) confirmBtn.disabled = false;
  }
}

if ($("btn-refresh-coins-cancel")) {
  $("btn-refresh-coins-cancel").addEventListener("click", closeRefreshCoinsModal);
}
if ($("btn-refresh-coins-confirm")) {
  $("btn-refresh-coins-confirm").addEventListener("click", () => {
    confirmRefreshCoinsModal().catch(() => {});
  });
}

if ($("btn-open-log-folder")) {
  $("btn-open-log-folder").addEventListener("click", async () => {
    const status = $("diagnostics-status");
    try {
      const dir = await call("open_log_folder");
      if (status) status.textContent = "Opened log folder: " + dir;
    } catch (e) {
      if (status) status.textContent = errText(e);
    }
  });
}
if ($("btn-export-logs")) {
  $("btn-export-logs").addEventListener("click", async () => {
    const status = $("diagnostics-status");
    if (status) status.textContent = "Exporting redacted logs…";
    try {
      const res = await call("export_diagnostic_logs");
      const count = Array.isArray(res.files_included) ? res.files_included.length : 0;
      if (status) {
        status.textContent =
          "Saved " + count + " redacted log file" + (count === 1 ? "" : "s") +
          " (" + Number(res.redactions_applied || 0) + " sensitive items redacted) to: " + res.zip_path;
      }
    } catch (e) {
      if (status) status.textContent = errText(e);
    }
  });
}

document.addEventListener("click", async (ev) => {
  const target = ev.target && ev.target.closest
    ? ev.target.closest("[data-error-fix], [data-action='refresh-coins'], [data-tumbler-action]")
    : null;
  if (!target) return;

  const tumblerAct = target.getAttribute("data-tumbler-action");
  if (tumblerAct === "cancel-refresh-resume") {
    stopTumblerRefreshResume();
    return;
  }
  if (tumblerAct === "try-again") {
    try {
      await call("tumbler_delete_plan").catch(() => {});
      const params = typeof currentTumblerParameters === "function" ? currentTumblerParameters() : null;
      const targetMd = typeof autoMixState !== "undefined" ? autoMixState.targetMixdepth : 4;
      const created = await call("tumbler_create_plan_detailed", {
        parameters: params,
        force: true,
        target_mixdepth: targetMd,
      });
      tumblerPlan = created && created.plan ? created.plan : created;
      if (typeof renderAutoMixRoot === "function") renderAutoMixRoot("");
    } catch (e) {
      if (typeof renderAutoMixRoot === "function") renderAutoMixRoot(errText(e));
    }
    return;
  }

  if (target.getAttribute("data-action") === "refresh-coins") {
    const md = Number(target.getAttribute("data-mixdepth") || 0);
    openRefreshCoinsModal(md, false);
    return;
  }

  const fixKind = target.getAttribute("data-error-fix");
  if (!fixKind) return;
  const area = target.getAttribute("data-error-area") || "mix";
  const mdAttr = target.getAttribute("data-mixdepth");
  const md = mdAttr != null && mdAttr !== "" ? Number(mdAttr) : 0;

  if (fixKind === "refresh-coins") {
    openRefreshCoinsModal(md, area === "automix");
  } else if (fixKind === "wait-confirmations") {
    if (typeof refreshCoins === "function") await refreshCoins().catch(() => {});
  } else if (fixKind === "fewer-makers") {
    const mkInput = $("mix-counterparties") || $("settings-makers-custom");
    if (mkInput) {
      const cur = Number(mkInput.value) || 4;
      mkInput.value = String(Math.max(2, cur - 1));
      mkInput.dispatchEvent(new Event("change", { bubbles: true }));
    }
  } else if (fixKind === "reconnect") {
    if (typeof ensureBackendsRunning === "function") await ensureBackendsRunning().catch(() => {});
    else await call("backend_status").catch(() => {});
  } else if (fixKind === "try-again") {
    try {
      await call("tumbler_delete_plan").catch(() => {});
      const params = typeof currentTumblerParameters === "function" ? currentTumblerParameters() : null;
      const targetMd = typeof autoMixState !== "undefined" ? autoMixState.targetMixdepth : 4;
      const created = await call("tumbler_create_plan_detailed", {
        parameters: params,
        force: true,
        target_mixdepth: targetMd,
      });
      tumblerPlan = created && created.plan ? created.plan : created;
      if (typeof renderAutoMixRoot === "function") renderAutoMixRoot("");
    } catch (e) {
      if (typeof renderAutoMixRoot === "function") renderAutoMixRoot(errText(e));
    }
  }
});

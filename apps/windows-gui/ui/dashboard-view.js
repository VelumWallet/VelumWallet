/**
 * Unlocked dashboard helpers (balance card, mixdepth rows, activity).
 *
 * Pure functions — no DOM, no Tauri IPC. Loaded by app.js in the WebView
 * and by Node tests on Linux.
 *
 * Send can broadcast a direct payment after confirm. Mix (taker CoinJoin) remains the privacy-preserving spend path.
 * Offer liquidity (Maker) is a separate opt-in and never auto-starts.
 */
(function (root) {
  "use strict";

  function esc(s) {
    return String(s == null ? "" : s)
      .replace(/&/g, "&amp;")
      .replace(/</g, "&lt;")
      .replace(/>/g, "&gt;")
      .replace(/"/g, "&quot;")
      .replace(/'/g, "&#39;");
  }

  function isValidTxid(txid) {
    return /^[0-9a-fA-F]{64}$/.test(String(txid == null ? "" : txid));
  }

  var EXPLORER_PRIVACY_NOTE =
    "Opening an explorer reveals the transaction id to that website. Prefer doing so over Tor or a VPN.";

  /** Clickable txid (opens via the validated backend command) or plain text. */
  function txidHtml(txid, label) {
    var t = String(txid || "");
    var shown = label != null ? String(label) : t;
    if (!isValidTxid(t)) return '<code class="txid-plain">' + esc(shown) + "</code>";
    return (
      '<button type="button" class="linkish txid-link" data-open-txid="' + esc(t) +
      '" title="Open in block explorer. ' + esc(EXPLORER_PRIVACY_NOTE) +
      '" aria-label="Open transaction ' + esc(t) + ' in block explorer">' +
      esc(shown) + "</button>"
    );
  }

  function copyTxidHtml(txid) {
    var t = String(txid || "");
    if (!t) return "";
    return ' <button type="button" class="secondary compact btn-copy" data-copy="' +
      esc(t) + '" aria-label="Copy transaction id">Copy txid</button>';
  }

  function confirmationLabel(confirmations) {
    var n = Math.max(0, Math.floor(Number(confirmations) || 0));
    if (n === 0) return "0 confirmations \u00b7 waiting";
    if (n === 1) return "1 confirmation";
    return n.toLocaleString("en-US") + " confirmations";
  }

  function formatSats(n) {
    const v = Number(n) || 0;
    return v.toLocaleString("en-US") + " sats";
  }

  function formatBtc(n) {
    const v = Number(n) || 0;
    const btc = (v / 1e8).toFixed(8);
    return btc + " BTC";
  }

  /** "10,000,000 sats (0.10000000 BTC)" — grouped sats with the BTC equivalent. */
  function satsWithBtc(n) {
    return formatSats(n) + " (" + formatBtc(n) + ")";
  }

  /** Group bare numbers in backend disclosure text ("10000000 sats" -> "10,000,000 sats"). */
  function groupNumbersInText(text) {
    return String(text || "")
      .replace(/~\s*(\d{4,})\s*([\u2013-])\s*(\d{4,})/g, function (_m, a, dash, b) {
        return "~" + Number(a).toLocaleString("en-US") + dash + Number(b).toLocaleString("en-US");
      })
      .replace(/\b(\d{4,})\s*sats\b/g, function (_m, d) {
        return Number(d).toLocaleString("en-US") + " sats";
      })
      .replace(/\bblock (\d{4,})\b/gi, function (_m, d) {
        return "block " + Number(d).toLocaleString("en-US");
      });
  }

  function truncateAddress(addr) {
    const a = String(addr || "");
    if (a.length < 14) return a;
    return a.slice(0, 4) + "..." + a.slice(-6);
  }

  function formatElapsed(seconds) {
    const s = Math.max(0, Math.floor(Number(seconds) || 0));
    const h = Math.floor(s / 3600);
    const m = Math.floor((s % 3600) / 60);
    const r = s % 60;
    if (h > 0) return h + ":" + String(m).padStart(2, "0") + ":" + String(r).padStart(2, "0");
    return String(m).padStart(2, "0") + ":" + String(r).padStart(2, "0");
  }


  /** "About 6 minutes left" from an ETA in seconds; "" when unknown. */
  function formatEta(seconds) {
    const s = Number(seconds);
    if (!Number.isFinite(s) || s < 0) return "";
    if (s < 45) return "Less than a minute left";
    if (s < 3600) {
      const m = Math.max(1, Math.round(s / 60));
      return "About " + m + (m === 1 ? " minute" : " minutes") + " left";
    }
    const h = Math.round((s / 3600) * 10) / 10;
    return "About " + h + (h === 1 ? " hour" : " hours") + " left";
  }

  /**
   * Normalize a sync_progress payload into render-ready scan state.
   * Determinate only with a real percent or real start/current/target
   * heights — never a fake percentage. Phases: "headers"/"filters"
   * (downloading block filters), "scan"/"history" (history scan),
   * anything else falls back to the caller's title/detail.
   */
  function scanProgressState(progress) {
    if (!progress || typeof progress !== "object") return null;
    const phase = String(progress.phase || "").toLowerCase();
    const num = (v) => {
      const n = Number(v);
      return v != null && v !== "" && Number.isFinite(n) ? n : null;
    };
    const current = num(progress.current_height != null ? progress.current_height : progress.currentHeight);
    const start = num(progress.start_height != null ? progress.start_height : progress.startHeight);
    const target = num(progress.target_height != null ? progress.target_height : progress.targetHeight);
    let percent = num(progress.percent);
    if (percent == null && current != null && target != null && target > 0) {
      const base = start != null && start < target ? start : 0;
      if (current >= base) {
        percent = Math.max(0, Math.min(100, ((current - base) / (target - base)) * 100));
      }
    }
    if (percent != null) percent = Math.max(0, Math.min(100, Math.round(percent)));
    const eta = num(progress.eta_seconds != null ? progress.eta_seconds : progress.etaSeconds);
    const isScan = phase === "scan" || phase === "history" || phase === "rescan";
    const isFilters = phase === "headers" || phase === "filters" || phase === "filter" || phase === "header";
    const error = progress.error ? String(progress.error)
      : phase === "error" && progress.message ? String(progress.message) : "";
    let title = "";
    if (error) title = "Sync ran into a problem";
    else if (isFilters) title = "Downloading block filters…";
    else if (isScan) {
      title = percent != null
        ? "Scanning blockchain history… " + percent + "%"
        : "Scanning blockchain history…";
    }
    const bits = [];
    if (current != null && target != null) {
      bits.push("Block " + Math.floor(current).toLocaleString("en-US") +
        " of " + Math.floor(target).toLocaleString("en-US"));
    } else if (current != null) {
      bits.push("Block " + Math.floor(current).toLocaleString("en-US"));
    }
    const etaText = formatEta(eta);
    if (etaText) bits.push(etaText);
    if (error) bits.push(error);
    else if (progress.message && !isScan && !isFilters) bits.push(String(progress.message));
    return {
      phase: phase || "sync",
      percent: percent,
      determinate: percent != null,
      currentHeight: current,
      startHeight: start,
      targetHeight: target,
      etaSeconds: eta,
      etaText: etaText,
      inProgress: progress.in_progress !== false && !error,
      error: error,
      title: title,
      detail: bits.join(" · "),
    };
  }

  /** Compact scan label for the balance sync pill (Req 4.2.4). */
  function renderSyncPillProgress(progress) {
    const state = scanProgressState(progress);
    if (!state) return { html: "", label: "", percent: null, determinate: false };
    const label = state.error
      ? "Sync problem"
      : state.phase === "headers" || state.phase === "filters"
        ? "Downloading filters" + (state.percent != null ? " " + state.percent + "%" : "…")
        : state.percent != null
          ? "Scanning " + state.percent + "%"
          : "Scanning…";
    return {
      html: '<span class="sync-pill-progress' +
        (state.determinate ? " is-determinate" : " is-indeterminate") +
        '" data-scan-phase="' + esc(state.phase) + '">' + esc(label) + "</span>",
      label: label,
      percent: state.percent,
      determinate: state.determinate,
    };
  }

  function loadingKind(opts) {
    if (opts && opts.kind) return String(opts.kind).toLowerCase();
    const title = String((opts && opts.title) || "");
    if (/\bmix\b/i.test(title)) return "mix";
    if (/sync/i.test(title)) return "sync";
    return "work";
  }

  function loadingKicker(kind) {
    if (kind === "mix") return "Mix";
    if (kind === "sync") return "Sync";
    return "Working";
  }

  /**
   * Visible loading bar + animation so a long Sync or Mix wait looks busy, not stuck.
   * percent is 0–100 when known; omit or pass null for an indeterminate bar.
   */
  function renderLoadingBar(opts) {
    opts = opts || {};
    const scan = scanProgressState(opts.progress);
    const title = (scan && scan.title) || opts.title || "Loading";
    const detail =
      (scan && scan.detail) ||
      opts.detail ||
      "This can take a few minutes. The wallet is working, not stuck.";
    const elapsedSec = opts.elapsedSec;
    const done = !!opts.done;
    const error = !!opts.error || !!(scan && scan.error);
    const kind = loadingKind(opts);
    const rawPercent = opts.percent != null ? opts.percent : scan ? scan.percent : null;
    const hasPercent = rawPercent != null && rawPercent !== "" && !Number.isNaN(Number(rawPercent));
    const pct = hasPercent ? Math.max(0, Math.min(100, Math.round(Number(rawPercent)))) : null;
    let cls = "loading-bar-card loading-kind-" + kind;
    if (done) cls += " is-done";
    if (error) cls += " is-error";
    if (!done && !error && pct == null) cls += " is-indeterminate";
    const elapsed =
      elapsedSec == null || elapsedSec === ""
        ? ""
        : formatElapsed(elapsedSec);
    const litPips =
      done ? 5 : pct != null ? Math.max(1, Math.min(5, Math.ceil((pct / 100) * 5))) : 0;
    let html = '<div class="' + cls + '" id="loading-bar" role="status" aria-live="polite">';
    html += '<div class="loading-bar-head">';
    html += '<span class="loading-mark" aria-hidden="true">';
    html += '<span class="loading-mark-ring"></span>';
    html += '<span class="loading-mark-core"></span>';
    html += "</span>";
    html += '<div class="loading-bar-titles">';
    html += '<p class="loading-kicker">' + esc(loadingKicker(kind)) + "</p>";
    html += '<p class="loading-title">' + esc(title) + "</p>";
    html += "</div>";
    if (elapsed) {
      html +=
        '<span class="loading-elapsed"><span class="loading-elapsed-label">elapsed</span> ' +
        esc(elapsed) +
        "</span>";
    }
    html += "</div>";
    html +=
      '<div class="loading-track" role="progressbar" aria-valuemin="0" aria-valuemax="100"';
    if (pct != null) html += ' aria-valuenow="' + pct + '"';
    else html += ' aria-valuetext="' + esc(scan ? "Scanning" : "Loading") + '"';
    html += ">";
    html += '<span class="loading-track-grid" aria-hidden="true"></span>';
    html +=
      '<div class="loading-fill"' +
      (pct != null ? ' style="width: ' + pct + '%"' : "") +
      "></div>";
    html += "</div>";
    html += '<div class="loading-pips" aria-hidden="true">';
    for (let i = 0; i < 5; i++) {
      let pipCls = "loading-pip";
      if (litPips && i < litPips) pipCls += " is-lit";
      html += '<span class="' + pipCls + '"></span>';
    }
    html += "</div>";
    if (pct != null) {
      html += '<p class="hint loading-pct">' + pct + "%</p>";
    }
    html += '<p class="hint loading-detail">' + esc(detail) + "</p>";
    if (scan && !done && !error) {
      html += '<p class="hint loading-reassurance">This can take a while over Tor. ' +
        "The wallet is working, not stuck — you can leave it running.</p>";
    }
    html += "</div>";
    return {
      html: html, percent: pct, determinate: pct != null, title: title, kind: kind,
      scan: scan,
    };
  }

  function mixPhaseLabel(phase) {
    const p = String(phase || "idle").toLowerCase();
    if (p === "running" || p === "starting") return "Mixing";
    if (p === "complete") return "Complete";
    if (p === "failed") return "Failed";
    if (p === "cancelled") return "Cancelled";
    if (p === "stopping") return "Stopping";
    if (p === "unknown") return "Outcome unknown";
    return "Idle";
  }

  function clarifyMixFailure(message, error) {
    const raw = String(error || message || "");
    const low = raw.toLowerCase();
    if (low.includes("not enough makers") || low.includes("makers selected")) {
      return (
        "Not enough makers available on this network right now (the maker book on this network may be thin). " +
        "Wait and try again, or check the Orderbook in Expert mode. Details: " +
        raw
      );
    }
    if (
      (low.includes("podle") && low.includes("commitment")) ||
      low.includes("no fresh podle") ||
      low.includes("unable to select a podle")
    ) {
      return (
        "These coins have already used their privacy-proof retries in earlier Mix attempts. " +
        "No coins were sent. Try mixing from another pocket, or receive a fresh coin into this pocket."
      );
    }
    if (low.includes("authenticated makers remain") || low.includes("auth phase failed")) {
      return (
        "Mix could not get enough makers to accept this round. Some makers refused authentication, " +
        "and there were not enough others to replace them. No coins were sent. Try again when more makers are online."
      );
    }
    if (
      low.includes("below 5 confirmation") ||
      (low.includes("below") && low.includes("confirmation")) ||
      (low.includes("taker_utxo_age") && !low.includes("insufficient"))
    ) {
      return "These coins are confirmed, but Mix waits until a coin has 5 confirmations. Wait for more confirmations, then try again.";
    }
    if (low.includes("insufficient")) {
      return (
        "This pocket does not have enough eligible funds for that Mix amount and fees. " +
        "No coins were sent. Lower the amount or pick another pocket."
      );
    }
    if (low.includes("fee") && (low.includes("above") || low.includes("limit") || low.includes("max"))) {
      return (
        "A maker fee was above JoinMarket's allowed limit. Try again when other makers are online. Details: " +
        raw
      );
    }
    return raw || message || "Mix failed";
  }

  function isActiveMixPhase(phase) {
    const p = String(phase || "");
    return p === "starting" || p === "running" || p === "broadcasting";
  }

  /** True when Tor, Neutrino, and JoinMarket all reported ready after Sync. */
  function servicesAreReady(report) {
    return !!(report && report.tor_ready && report.neutrino_ready && report.jm_ready);
  }

  /**
   * Calm hygiene badge for dashboard mixdepth rows.
   * Maps real hygiene notes to Clean / Warning — keeps keep-separate rules in title.
   */
  function hygieneBadge(note, warnings) {
    const text = String(note || "Keep separate").trim();
    const warnList = Array.isArray(warnings) ? warnings : [];
    let tone = "clean";
    let label = "Clean";
    if (warnList.length || /reuse|warn|caution|check hygiene/i.test(text)) {
      tone = "warning";
      label = "Warning";
    }
    return {
      label: label,
      tone: tone,
      title: text || "Keep this mixdepth separate from others.",
    };
  }

  /**
   * Five mixdepth summary cards for the Home dashboard (Wasabi-inspired, richer).
   * Empty depths stay visible; never merges slots.
   * Easy: calm cards. Expert: denser sats/index meta (same safe data).
   */

  /**
   * Home pocket badge follows the coins actually in that pocket.
   * Empty pockets are Empty, leftovers are Needs care, and cleaner coins are Cleaner.
   * The keep-separate note is not a cleanliness signal.
   */
  function pocketCareBadge(md, coinsView, bal) {
    const note = String((md && md.hygiene_note) || "Keep this mixdepth separate from others.").trim();
    if (!bal) {
      return { label: "Empty", tone: "empty", title: "No coins in this pocket." };
    }
    const coinsApi = typeof globalThis !== "undefined" ? globalThis.CoinsView : null;
    if (!coinsView || !coinsApi || typeof coinsApi.classifyCoinCare !== "function") {
      return { label: "Checking", tone: "empty", title: note };
    }
    const groups = coinsView.mixdepths || [];
    const group = groups.find((g) => Number(g.mixdepth) === Number(md.mixdepth));
    const coins = (group && group.coins) || [];
    const warnings = (group && group.warnings) || (md && md.warnings);
    let needs = false;
    let caution = false;
    let confirming = false;
    let counted = 0;
    for (const c of coins) {
      if (!c || Number(c.value_sats) <= 0) continue;
      counted += 1;
      const care = coinsApi.classifyCoinCare(c, warnings);
      if (care && care.kind === "needs_care") needs = true;
      else if (care && care.kind === "caution") caution = true;
      else if (care && care.kind === "confirming") confirming = true;
    }
    if (needs) {
      return {
        label: "Needs care",
        tone: "caution",
        title: "This pocket has a leftover that needs care. Keep it separate from cleaner coins.",
      };
    }
    if (caution) {
      return {
        label: "Caution",
        tone: "caution",
        title: "Review the coins in this pocket before spending.",
      };
    }
    if (confirming) {
      return {
        label: "0/1 conf",
        tone: "confirming",
        title: "Fresh output waiting to confirm (0/1 conf).",
      };
    }
    if (!counted) {
      return { label: "Checking", tone: "empty", title: note };
    }
    return {
      label: "Cleaner",
      tone: "clean",
      title: "Coins in this pocket look cleaner. Keep this pocket separate from others.",
    };
  }

  /**
   * Pocket status from the coins actually in the pocket — never from
   * available < balance alone (a frozen coin is not "unconfirmed").
   * Returns { kind, easy, expert, title }.
   */
  function pocketStatus(md, coinsView, bal, avail) {
    const total = Number(bal) || 0;
    if (total === 0) {
      return { kind: "empty", easy: "Empty", expert: "Empty", title: "No coins in this pocket yet." };
    }
    const groups = (coinsView && coinsView.mixdepths) || null;
    const group = groups
      ? groups.find((g) => Number(g.mixdepth) === Number(md && md.mixdepth))
      : null;
    if (group && Array.isArray(group.coins) && group.coins.length) {
      let frozen = 0;
      let unconfirmed = 0;
      for (const c of group.coins) {
        if (!c || Number(c.value_sats) <= 0) continue;
        if (c.frozen) frozen += Number(c.value_sats);
        if (Number(c.confirmations) === 0) unconfirmed += Number(c.value_sats);
      }
      if (frozen > 0 && unconfirmed > 0) {
        return {
          kind: "frozen-unconfirmed",
          easy: "Part frozen · waiting to confirm",
          expert: "Frozen + unconfirmed",
          title: formatSats(frozen) + " frozen; " + formatSats(unconfirmed) + " waiting to confirm.",
        };
      }
      if (frozen > 0) {
        return {
          kind: "frozen",
          easy: "Part frozen",
          expert: "Frozen",
          title: formatSats(frozen) + " is frozen and cannot be spent until you unfreeze it in Coins.",
        };
      }
      if (unconfirmed > 0) {
        return {
          kind: "unconfirmed",
          easy: "Waiting to confirm",
          expert: "Unconfirmed",
          title: formatSats(unconfirmed) + " is waiting for its first confirmation.",
        };
      }
      return { kind: "confirmed", easy: "Confirmed", expert: "Confirmed", title: "All coins in this pocket are confirmed." };
    }
    if (Number(avail) < total) {
      // Coin detail has not loaded yet; do not guess a reason.
      return {
        kind: "unavailable",
        easy: "Part unavailable",
        expert: "Part unavailable",
        title: "Some of this pocket is not spendable right now. Open Coins for the reason.",
      };
    }
    return { kind: "confirmed", easy: "Confirmed", expert: "Confirmed", title: "All coins in this pocket are confirmed." };
  }

  function renderMixdepthSummaries(view, opts) {
    opts = opts || {};
    const mode = String(opts.mode || "easy").toLowerCase() === "expert" ? "expert" : "easy";
    const mixdepths = (view && view.mixdepths) || [];
    if (!mixdepths.length) {
      return {
        html: '<p class="hint">No mixdepths yet.</p>',
        mixdepthCount: 0,
        emptyCount: 0,
        mode: mode,
      };
    }
    let emptyCount = 0;
    let html =
      '<div class="md-summary-grid mode-' +
      mode +
      '" role="list" data-mode="' +
      mode +
      '">';
    for (const md of mixdepths) {
      const bal = Number(md.balance_sats != null ? md.balance_sats : md.total_sats) || 0;
      const avail =
        Number(md.available_sats != null ? md.available_sats : md.spendable_sats) || 0;
      if (bal === 0) emptyCount += 1;
      const badge = pocketCareBadge(md, opts.coinsView, bal);
      const pStatus = pocketStatus(md, opts.coinsView, bal, avail);
      const status = mode === "expert" ? pStatus.expert : pStatus.easy;
      const statusClass =
        pStatus.kind === "empty"
          ? "empty"
          : pStatus.kind === "confirmed"
            ? "confirmed"
            : "unconfirmed";
      const explainer =
        bal === 0
          ? "Receive here to start this pocket, then Mix."
          : badge.label === "Needs care"
            ? "Has a leftover — send it alone or Mix again."
            : badge.label === "Caution"
              ? "Check these coins before spending."
              : badge.label === "Cleaner"
                ? "Cleaner coins. Spend from this pocket alone."
                : "Keep this pocket separate from the others.";
      const toneClass =
        badge.tone === "warning" || badge.tone === "caution"
          ? " is-warning"
          : badge.tone === "empty"
            ? " is-empty-badge"
            : " is-clean";
      const emptyClass = bal === 0 ? " is-empty" : "";
      const amountsHidden = !!opts.amountsHidden;
      html +=
        '<article class="md-summary-card md-summary pocket-shade-' + (((Number(md.mixdepth) % 5) + 5) % 5) +
        toneClass +
        emptyClass +
        '" role="listitem" data-mixdepth="' +
        esc(md.mixdepth) +
        '">' +
        '<div class="md-card-top">' +
        '<span class="md-card-index" aria-hidden="true">' +
        esc(md.mixdepth) +
        "</span>" +
        '<span class="hygiene-badge hygiene-' +
        esc(badge.tone) +
        '" title="' +
        esc(badge.title) +
        '">' +
        esc(badge.label) +
        "</span>" +
        "</div>" +
        '<p class="md-card-label"><span class="easy-only">Pocket ' +
        esc(md.mixdepth) + (Number(md.mixdepth) === 0 ? " \u00b7 Deposit / Unmixed" : " \u00b7 Mixed") +
        '</span><span class="expert-only">' +
        esc(md.label || "Mixdepth " + md.mixdepth) + (Number(md.mixdepth) === 0 ? " \u00b7 Deposit / Unmixed" : " \u00b7 Mixed") +
        "</span></p>" +
        '<p class="md-card-btc">' +
        esc(amountsHidden ? "\u2022\u2022\u2022\u2022 BTC" : formatBtc(bal)) +
        "</p>" +
        '<p class="md-card-sats expert-only">' +
        esc(amountsHidden ? "\u2022\u2022\u2022\u2022 sats" : formatSats(bal)) +
        "</p>" +
        (avail !== bal && bal > 0
          ? '<p class="md-card-avail"><span class="easy-only">Available ' +
            esc(amountsHidden ? "\u2022\u2022\u2022\u2022" : formatBtc(avail)) +
            '</span><span class="expert-only">Available ' +
            esc(amountsHidden ? "\u2022\u2022\u2022\u2022" : formatSats(avail)) +
            "</span></p>"
          : "") +
        '<p class="md-card-note">' +
        esc(explainer) +
        "</p>" +
        '<div class="md-card-foot">' +
        '<span class="md-conf ' +
        statusClass +
        '" title="' +
        esc(pStatus.title) +
        '">' +
        esc(status) +
        "</span>" +
        "</div>" +
        "</article>";
    }
    html += "</div>";
    return {
      html: html,
      mixdepthCount: mixdepths.length,
      emptyCount: emptyCount,
      mode: mode,
    };
  }

  /** True only when the backend sync text positively reports a finished sync. */
  function syncStatusSaysSynced(sync) {
    const text = String(sync || "");
    if (!/\bsynced\b/i.test(text)) return false;
    if (/not synced|unsynced|press sync|syncing|starting|waiting|not yet/i.test(text)) return false;
    return true;
  }

  /**
   * One-line home hint from the full hygiene policy.
   * Keeps the network-aware bc1q / tb1q / bcrt1q wording; full text stays on Coins.
   */
  function homePolicyHint(policy) {
    const text = String(policy || "").trim();
    if (!text) return "";
    const m = text.match(/\b(bc1q|tb1q|bcrt1q)\b/i);
    const prefix = m ? m[1].toLowerCase() : "bc1q";
    return (
      "Keep pockets separate. Prefer a fresh " +
      prefix +
      " receive address every time."
    );
  }

  function renderBalanceCard(view, opts) {
    opts = opts || {};
    const hidden = !!opts.amountsHidden;
    if (!view) {
      return {
        html: '<div class="balance-card"><p class="hint">No wallet unlocked.</p></div>',
        totalSats: 0,
        availableSats: 0,
        synced: false,
      };
    }
    const total = Number(view.total_sats) || 0;
    const available = Number(view.available_sats) || 0;
    const sync = view.sync_status || "";
    const policy = view.hygiene_policy || "";
    // Never invent a USD rate. Only show a price line when a real rate exists.
    const usd =
      view.usd_value != null && view.usd_value !== ""
        ? String(view.usd_value)
        : view.fiat_display != null && view.fiat_display !== ""
          ? String(view.fiat_display)
          : "";
    const amountClass = hidden ? " amount-hidden" : "";
    const eyeLabel = hidden ? "Show balance" : "Hide balance";
    // Positive check: only a status that says "synced" (and does not also say
    // starting / syncing / waiting) counts. The old negative check treated
    // "local wallet unlocked — starting Tor, Neutrino, and JoinMarket" and
    // "Neutrino syncing…" as Synced.
    const statusSynced = syncStatusSaysSynced(sync);
    // While wallet services are still starting (starting card / startup gate),
    // the pill must not claim Synced even if the backend text says synced.
    const servicesStarting = opts.servicesReady === false || !!opts.startingCardUp;
    const synced = statusSynced && !servicesStarting;
    const syncTone = synced ? "ok" : "pending";
    const syncLabel = synced ? "Synced" : servicesStarting ? "Starting" : "Syncing";
    let html =
      '<div class="balance-card' +
      amountClass +
      '">' +
      '<div class="balance-glow" aria-hidden="true"></div>' +
      '<div class="balance-label-row">' +
      '<p class="balance-label">Total balance</p>' +
      '<div class="balance-label-actions">' +
      '<button type="button" class="balance-sync-pill sync-' +
      syncTone +
      '" id="btn-sync-pill" title="' +
      esc(sync || syncLabel) +
      ' — click to refresh from the chain" aria-label="Refresh wallet from chain">' +
      esc(syncLabel) +
      "</button>" +
      '<button type="button" class="icon-ghost btn-toggle-balance" id="btn-toggle-balance" title="' +
      esc(eyeLabel) +
      '" aria-label="' +
      esc(eyeLabel) +
      '">' +
      (hidden ? "◉" : "◎") +
      "</button>" +
      "</div>" +
      "</div>" +
      '<p class="balance-hero" id="balance-hero"' +
      (hidden ? "" : ' data-sats="' + esc(total) + '"') +
      ">" +
      (hidden ? "•••••••• BTC" : esc(formatBtc(total))) +
      "</p>" +
      (usd ? '<p class="balance-fiat">' + esc(usd) + "</p>" : "") +
      '<div class="balance-meta">' +
      '<p class="balance-available">Available <strong>' +
      (hidden ? "••••" : esc(formatBtc(available))) +
      "</strong>" +
      '<span class="hint"> · ' +
      (hidden ? "••••" : esc(formatSats(available))) +
      "</span></p>" +
      "</div>";
    // Sync detail (Neutrino height / filters / peers) lives on the pill
    // tooltip and in Settings — keep the home card compact for beginners.
    const homeHint = homePolicyHint(policy);
    if (total === 0 && !hidden) {
      html +=
        '<p class="policy policy-home balance-empty-hint">No bitcoin yet. Press <strong>Receive</strong> for a fresh address, then <strong>Mix</strong> after it arrives to improve privacy.</p>';
    } else if (homeHint) {
      html += '<p class="policy policy-home">' + esc(homeHint) + "</p>";
    }
    if (available < total && !hidden) {
      html +=
        '<p class="hint balance-unavailable-note">' +
        esc(formatSats(total - available)) +
        " is not spendable right now (frozen or waiting to confirm — see Coins).</p>";
    }
    html += "</div>";
    return {
      html: html,
      totalSats: total,
      availableSats: available,
      synced: synced,
    };
  }

  /**
   * Render real activity rows from local Neutrino history.
   * Never invents transactions; empty input yields the honest empty state.
   * @param {object} [view]
   * @param {Array} [view.items]
   * @param {string[]} [view.notes]
   */
  function activityMixdepthLabel(item) {
    const mds = item && Array.isArray(item.mixdepths) ? item.mixdepths : [];
    if (!mds.length) return "—";
    const expert = mds
      .map(function (md) {
        return "MD" + String(md);
      })
      .join(", ");
    const easy = mds
      .map(function (md) {
        return "Pocket " + String(md);
      })
      .join(", ");
    return (
      '<span class="easy-only">' +
      esc(easy) +
      '</span><span class="expert-only">' +
      esc(expert) +
      "</span>"
    );
  }

  /** Friendly activity title/sign from the raw direction code (Req 8:
   * colour is always paired with an icon glyph and a text label). */
  function activityKind(direction) {
    const d = String(direction || "").toLowerCase();
    if (d === "receive" || d === "received" || d === "incoming") {
      return { id: "incoming", label: "Incoming", title: "Received", sign: "+", tone: "in", icon: "↓" };
    }
    if (d === "send" || d === "sent" || d === "outgoing") {
      return { id: "outgoing", label: "Outgoing", title: "Sent", sign: "−", tone: "out", icon: "↑" };
    }
    if (d === "mix" || d === "coinjoin" || d === "mixed") {
      return { id: "mix", label: "Mix", title: "Mixed for privacy", sign: "", tone: "mix", icon: "◉" };
    }
    if (d === "self_transfer" || d === "transfer" || d === "internal") {
      return { id: "transfer", label: "Internal transfer", title: "Internal transfer", sign: "⇄", tone: "mix", icon: "⇄" };
    }
    if (d === "bond" || d === "fidelity_bond") {
      return { id: "outgoing", label: "Fidelity bond", title: "Fidelity bond funding", sign: "−", tone: "out", icon: "◆" };
    }
    return { id: "other", label: "Activity", title: "Activity", sign: "", tone: "other", icon: "•" };
  }

  function activityTypeBadge(direction) {
    const kind = activityKind(direction);
    return '<span class="tx-type-badge tx-type-' + esc(kind.id) + '">' +
      '<span class="tx-type-icon" aria-hidden="true">' + esc(kind.icon) + "</span> " +
      esc(kind.label) + "</span>";
  }

  function activityTimestamp(item) {
    if (!item) return null;
    const raw = item.timestamp != null ? item.timestamp
      : item.time != null ? item.time
      : item.block_time != null ? item.block_time
      : item.created_at != null ? item.created_at : null;
    if (raw == null || raw === "") return null;
    if (typeof raw === "number" || /^\d+$/.test(String(raw))) {
      const n = Number(raw);
      if (!(n > 0)) return null;
      return n > 1e12 ? n : n * 1000;
    }
    const t = Date.parse(String(raw));
    return Number.isFinite(t) ? t : null;
  }

  function activityDateGroup(ts, now) {
    if (ts == null) return "Earlier";
    const d = new Date(ts);
    const ref = new Date(now != null ? now : Date.now());
    const same = (a, b) => a.getFullYear() === b.getFullYear() &&
      a.getMonth() === b.getMonth() && a.getDate() === b.getDate();
    if (same(d, ref)) return "Today";
    const y = new Date(ref.getFullYear(), ref.getMonth(), ref.getDate() - 1);
    if (same(d, y)) return "Yesterday";
    return d.toLocaleDateString("en-GB", { day: "numeric", month: "long", year: "numeric" });
  }

  function activityWhenLabel(item, now) {
    const ts = activityTimestamp(item);
    if (ts != null) {
      const d = new Date(ts);
      const group = activityDateGroup(ts, now);
      const time = d.toLocaleTimeString("en-GB", { hour: "2-digit", minute: "2-digit" });
      return group === "Today" || group === "Yesterday"
        ? group + " · " + time
        : d.toLocaleDateString("en-GB", { day: "numeric", month: "short", year: "numeric" }) + " · " + time;
    }
    const height = Number(item && item.height) || 0;
    return height > 0 ? "Block " + height.toLocaleString("en-US") : "";
  }

  /** Newest first: unconfirmed, then latest time / highest block. */
  function sortActivityItems(items) {
    return (Array.isArray(items) ? items : []).slice().sort(function (a, b) {
      const ta = activityTimestamp(a), tb = activityTimestamp(b);
      if (ta != null && tb != null && ta !== tb) return tb - ta;
      const pa = a && a.confirmations != null ? Number(a.confirmations) === 0 : !(a && a.confirmed);
      const pb = b && b.confirmations != null ? Number(b.confirmations) === 0 : !(b && b.confirmed);
      if (pa !== pb) return pa ? -1 : 1;
      const ha = Number(a && a.height) || 0, hb = Number(b && b.height) || 0;
      if (ha !== hb) return hb - ha;
      return String((a && a.txid) || "").localeCompare(String((b && b.txid) || ""));
    });
  }

  /**
   * Recent activity (Wallet tab preview; full ledger is History).
   * opts: { mode, limit, now, showViewAll } — limit caps the preview
   * (Wallet uses 5–8) and adds a "View all in History" hook.
   */
  function renderActivityList(view, opts) {
    view = view || {};
    opts = opts || {};
    const mode = String(opts.mode || "easy").toLowerCase() === "expert" ? "expert" : "easy";
    const amountsHidden = !!opts.amountsHidden;
    const allItems = sortActivityItems(Array.isArray(view.items) ? view.items : []);
    const limit = opts.limit != null && Number(opts.limit) > 0 ? Math.floor(Number(opts.limit)) : null;
    const items = limit ? allItems.slice(0, limit) : allItems;
    const notes = Array.isArray(view.notes) ? view.notes : [];
    if (!allItems.length) {
      const empty = renderActivityEmpty();
      if (notes.length) {
        empty.html =
          '<div class="activity-notes hint">' +
          notes.map(function (n) { return esc(String(n)); }).join(" · ") +
          "</div>" +
          empty.html;
      }
      return empty;
    }
    let rows = "";
    let lastGroup = null;
    const groupByDate = items.some(function (i) { return activityTimestamp(i) != null; });
    for (let i = 0; i < items.length; i++) {
      const it = items[i] || {};
      const txid = String(it.txid || "");
      const shortTx = txid.length > 12 ? txid.slice(0, 8) + "…" + txid.slice(-4) : txid;
      const kind = activityKind(it.direction);
      const title = it.label != null && String(it.label).trim() !== ""
        ? String(it.label).trim() : kind.title;
      const amount = Math.abs(Number(it.amount_sats) || 0);
      const confirmed =
        it.confirmed != null
          ? !!it.confirmed
          : !/unconfirmed|waiting|pending/i.test(String(it.status || ""));
      const height = Number(it.height) || 0;
      const confCount = it.confirmations != null
        ? Math.max(0, Math.floor(Number(it.confirmations) || 0))
        : confirmed ? null : 0;
      const pending = confCount != null ? confCount === 0 : !confirmed;
      if (groupByDate) {
        const group = activityDateGroup(activityTimestamp(it), opts.now);
        if (group !== lastGroup) {
          lastGroup = group;
          rows += '<tr class="activity-date-group"><td colspan="4">' + esc(group) + "</td></tr>";
        }
      }
      const when = activityWhenLabel(it, opts.now);
      const address = Array.isArray(it.addresses) && it.addresses.length
        ? String(it.addresses[0]) : String(it.address || "");
      rows +=
        '<tr class="activity-row activity-' + kind.tone + '" tabindex="0"' +
        ' data-context-menu="activity" data-txid="' + esc(txid) + '"' +
        (amountsHidden ? "" : ' data-amount-sats="' + esc(amount) + '"') +
        (address ? ' data-address="' + esc(address) + '"' : "") +
        ' aria-label="' + esc(amountsHidden ? title : title + " " + formatBtc(amount)) + '">' +
        '<td class="activity-what">' + activityTypeBadge(it.direction) +
        ' <strong class="activity-title">' + esc(title) + "</strong>" +
        (when ? '<div class="hint activity-when">' + esc(when) + "</div>" : "") +
        (txid
          ? '<div class="hint mono activity-txid" title="' + esc(txid) + '">' +
            (mode === "expert"
              ? txidHtml(txid, txid)
              : txidHtml(txid, shortTx)) +
            copyTxidHtml(txid) + "</div>"
          : "") +
        "</td>" +
        '<td class="activity-amount tx-amount-' + esc(kind.id) + '"><strong>' +
        esc(amountsHidden ? "\u2022\u2022\u2022\u2022" : kind.sign + formatSats(amount)) +
        '</strong><div class="hint">' + esc(amountsHidden ? "\u2022\u2022\u2022\u2022 BTC" : kind.sign + formatBtc(amount)) + "</div>" +
        (kind.id === "mix" && it.fee_sats != null && !amountsHidden
          ? '<div class="hint">Mix cost ' + esc(formatSats(it.fee_sats)) + "</div>"
          : "") +
        "</td>" +
        "<td>" + activityMixdepthLabel(it) + "</td>" +
        '<td class="activity-status">' +
        '<span class="status-pill ' + (pending ? "status-pending" : "status-confirmed") + '">' +
        (confCount != null
          ? '<span class="activity-confirmations' + (confCount > 0 ? " activity-confirmed" : " activity-waiting") + '">' +
            esc(confirmationLabel(confCount)) + "</span>"
          : '<span class="activity-confirmed">Confirmed</span>') +
        "</span>" +
        (height > 0
          ? '<div class="hint expert-only">Block ' + esc(height.toLocaleString("en-US")) + "</div>"
          : "") +
        ' <button type="button" class="secondary compact row-menu-btn" data-action="open-context-menu" aria-label="Actions for this transaction" aria-haspopup="menu">…</button>' +
        "</td>" +
        "</tr>";
    }
    let noteHtml = "";
    if (notes.length) {
      noteHtml =
        '<p class="hint activity-notes">' +
        notes.map(function (n) { return esc(String(n)); }).join(" · ") +
        "</p>";
    }
    const truncated = limit != null && allItems.length > items.length;
    const viewAll = (opts.showViewAll || truncated)
      ? '<p class="activity-view-all"><button type="button" class="linkish" data-action="view-all-history">View all in History →</button></p>'
      : "";
    return {
      html:
        '<div class="activity-list activity-mode-' + esc(mode) + '">' +
        noteHtml +
        '<div class="table-scroll-wrap"><table class="activity-table" aria-label="Recent activity">' +
        "<thead><tr>" +
        '<th scope="col">What happened</th><th scope="col">Amount</th><th scope="col"><span class="easy-only">Pocket</span><span class="expert-only">Mixdepth</span></th><th scope="col">Status</th>' +
        "</tr></thead><tbody>" +
        rows +
        "</tbody></table></div>" +
        viewAll +
        '<p class="hint explorer-privacy-note">' + esc(EXPLORER_PRIVACY_NOTE) + "</p></div>",
      itemCount: allItems.length,
      shownCount: items.length,
      mode: mode,
    };
  }

  /** Honest empty activity — never invents transactions. */
  function renderActivityEmpty() {
    const art =
      root.BrandArt && typeof root.BrandArt.emptyActivity === "function"
        ? root.BrandArt.emptyActivity()
        : "";
    return {
      html:
        '<div class="activity-empty">' +
        art +
        '<div class="table-scroll-wrap"><table class="activity-table" aria-label="Recent activity">' +
        "<thead><tr>" +
        '<th scope="col">What happened</th><th scope="col">Amount</th><th scope="col"><span class="easy-only">Pocket</span><span class="expert-only">Mixdepth</span></th><th scope="col">Status</th>' +
        "</tr></thead>" +
        "<tbody>" +
        '<tr class="activity-empty-row"><td colspan="4">' +
        "<strong>No activity yet</strong>" +
        '<p class="hint">Receive your first bitcoin, then Mix it for privacy. After you sync, receive, or spend, recent wallet activity will show up here. Nothing is invented for this list.</p>' +
        "</td></tr>" +
        "</tbody></table></div>" +
        "</div>",
      itemCount: 0,
    };
  }

  /**
   * Send panel: destination + amount + confirm password; can broadcast.
   * Easy mode steers to one pocket and blocks unsafe merges.
   * Keep dry-run check on Coins; this panel is the real payment path.
   * @param {object} [opts]
   * @param {string} [opts.mode] "easy" | "expert"
   * @param {object} [opts.preview] SendPreview from preview_send
   * @param {object} [opts.result] SendBroadcastResult
   * @param {string} [opts.error]
   * @param {number} [opts.mixdepth]
   * @param {string[]} [opts.utxoIds]
   * @param {boolean} [opts.privacyAck]
   */
  function formatAmount(sats, unit) {
    const n = Math.trunc(Number(sats) || 0);
    if (unit !== "btc") return String(n);
    // Exact BigInt conversion; never floating point.
    let v = BigInt(n);
    const neg = v < 0n;
    if (neg) v = -v;
    const whole = v / 100000000n;
    const frac = String(v % 100000000n).padStart(8, "0").replace(/0+$/, "");
    return (neg ? "-" : "") + whole.toString() + (frac ? "." + frac : "");
  }

  function smallestMakerMinimum(offers) {
    let best = null;
    (Array.isArray(offers) ? offers : []).forEach(function (o) {
      const m = Number(o && o.minsize);
      if (Number.isFinite(m) && m > 0 && (best == null || m < best)) best = m;
    });
    return best;
  }

  function mixMinimumHint(amountSats, minSats, sweep) {
    if (minSats == null || !(Number(minSats) > 0)) {
      return "The minimum mixable amount depends on makers currently online; Preview fees checks it before you confirm.";
    }
    const min = Math.trunc(Number(minSats));
    const base = "makers on the order book currently accept from " +
      formatSats(min) + " (" + formatAmount(min, "btc") + " BTC).";
    if (!sweep && amountSats != null && Number(amountSats) > 0 && Number(amountSats) < min) {
      return "Too small: " + base;
    }
    return "Minimum mixable now: " + base;
  }

  /** Easy mode: shorten "txid:vout" to "abababab…ababab:0" so the id does not dominate the row. */
  function shortUtxo(utxo) {
    const s = String(utxo || "");
    const i = s.lastIndexOf(":");
    const txid = i > 0 ? s.slice(0, i) : s;
    const vout = i > 0 ? s.slice(i) : "";
    if (txid.length <= 18) return s;
    return txid.slice(0, 8) + "\u2026" + txid.slice(-6) + vout;
  }

  /** Network-aware destination placeholder (no practice-network default). */
  function destinationPlaceholder(network) {
    var n = String(network || "").toLowerCase();
    if (n === "bitcoin" || n === "mainnet") return "bc1…";
    if (n === "signet" || n === "testnet") return "tb1…";
    if (n === "regtest") return "bcrt1…";
    return "Destination address";
  }


  /**
   * Incoming / unconfirmed sats for one pocket option (Req 3). Accepts
   * an explicit incoming_sats (coordinator computes it from coins) or a
   * coins array; frozen coins are kept separate and never counted as
   * incoming. Returns { incomingSats, incomingCount, readySats }.
   */
  const MIX_MIN_CONFIRMATIONS = 5;

  function pocketIncoming(pocket) {
    pocket = pocket || {};
    let incoming = pocket.incoming_sats != null ? Number(pocket.incoming_sats) || 0 : null;
    let count = pocket.incoming_count != null ? Number(pocket.incoming_count) || 0 : null;
    let mixReady = pocket.mix_ready_sats != null ? Number(pocket.mix_ready_sats) || 0 : null;
    let maturing = pocket.maturing_sats != null ? Number(pocket.maturing_sats) || 0 : null;
    let maturingMaxConf = pocket.maturing_max_conf != null ? Number(pocket.maturing_max_conf) || 0 : null;
    if (Array.isArray(pocket.coins)) {
      let incSum = 0, incCnt = 0, mixSum = 0, matSum = 0, maxC = 0;
      for (const c of pocket.coins) {
        if (!c || c.frozen || c.is_fidelity_bond || c.fidelity_bond) continue;
        const val = Number(c.value_sats) || 0;
        if (val <= 0) continue;
        const conf = Number(c.confirmations) || 0;
        if (conf === 0) {
          incSum += val;
          incCnt += 1;
        } else if (conf < MIX_MIN_CONFIRMATIONS) {
          matSum += val;
          if (conf > maxC) maxC = conf;
        } else {
          mixSum += val;
        }
      }
      if (incoming == null) incoming = incSum;
      if (count == null) count = incCnt;
      if (mixReady == null) mixReady = mixSum;
      if (maturing == null) maturing = matSum;
      if (maturingMaxConf == null) maturingMaxConf = maxC;
    }
    const spendable = Number(pocket.spendable_sats != null ? pocket.spendable_sats : pocket.total_sats) || 0;
    const mixReadyVal = mixReady != null ? mixReady : spendable;
    return {
      incomingSats: incoming || 0,
      incomingCount: count || 0,
      maturingSats: maturing || 0,
      maturingMaxConf: maturingMaxConf || 0,
      readySats: spendable,
      mixReadySats: mixReadyVal,
    };
  }

  /** Pocket options enriched with incoming sums from a coins view. */
  function pocketsWithIncoming(pockets, coinsView) {
    const groups = (coinsView && coinsView.mixdepths) || [];
    return (Array.isArray(pockets) ? pockets : []).map(function (p) {
      const group = groups.find((g) => Number(g.mixdepth) === Number(p.mixdepth));
      const enriched = Object.assign({}, p);
      if (group && Array.isArray(group.coins)) enriched.coins = group.coins;
      const inc = pocketIncoming(enriched);
      enriched.incoming_sats = inc.incomingSats;
      enriched.incoming_count = inc.incomingCount;
      return enriched;
    });
  }

  function pocketAmountText(sats, unit) {
    return unit === "sats" ? formatSats(sats) : formatBtc(sats);
  }

  /**
   * Pocket summary cards for the Mix tab (Req 3): ready, incoming, or
   * empty per pocket, plus one calm banner when funds are on their way
   * but nothing is mixable yet. opts: { mode, unit }.
   */
  function renderPocketSummary(pockets, opts) {
    opts = opts || {};
    const mode = String(opts.mode || "easy").toLowerCase() === "expert" ? "expert" : "easy";
    const unit = opts.unit === "sats" ? "sats" : "btc";
    const list = Array.isArray(pockets) ? pockets : [];
    if (!list.length) return { html: "", anyIncoming: false, anyReady: false };
    let anyIncoming = false;
    let anyMaturing = false;
    let anyReady = false;
    let cards = "";
    for (const p of list) {
      const inc = pocketIncoming(p);
      const name = (mode === "expert" ? "Mixdepth " : "Pocket ") + String(p.mixdepth) + (Number(p.mixdepth) === 0 ? " \u00b7 Deposit / Unmixed" : " \u00b7 Mixed");
      const maturingLabel = inc.maturingMaxConf > 0
        ? "waiting for confirmations (" + inc.maturingMaxConf + "/" + MIX_MIN_CONFIRMATIONS + ")"
        : "waiting for confirmations (<" + MIX_MIN_CONFIRMATIONS + "/" + MIX_MIN_CONFIRMATIONS + ")";
      let state, text;
      const mixReady = inc.mixReadySats;
      const parts = [];
      if (mixReady > 0) parts.push(pocketAmountText(mixReady, unit) + " ready to mix");
      if (inc.maturingSats > 0) parts.push(pocketAmountText(inc.maturingSats, unit) + " " + maturingLabel);
      if (inc.incomingSats > 0) {
        parts.push(
          pocketAmountText(inc.incomingSats, unit) +
          (mixReady > 0 || inc.maturingSats > 0
            ? " incoming"
            : " incoming · waiting for " + MIX_MIN_CONFIRMATIONS + " confirmations before mixing")
        );
      }
      if (mixReady > 0 && (inc.maturingSats > 0 || inc.incomingSats > 0)) {
        state = "ready-incoming";
        text = parts.join(" · ");
      } else if (mixReady > 0) {
        state = "ready";
        text = parts[0];
      } else if (inc.maturingSats > 0 || inc.incomingSats > 0) {
        state = "incoming";
        text = parts.join(" · ");
      } else {
        state = "empty";
        text = "empty";
      }
      if (inc.incomingSats > 0) anyIncoming = true;
      if (inc.maturingSats > 0) anyMaturing = true;
      if (mixReady > 0) anyReady = true;
      cards += '<li class="pocket-summary-card pocket-state-' + esc(state) + '"' +
        ' data-mixdepth="' + esc(p.mixdepth) + '"' +
        ' data-ready-sats="' + esc(mixReady) + '"' +
        ' data-maturing-sats="' + esc(inc.maturingSats) + '"' +
        ' data-incoming-sats="' + esc(inc.incomingSats) + '">' +
        "<strong>" + esc(name) + "</strong> — " + esc(text) + "</li>";
    }
    let html = '<div class="pocket-summary" id="mix-pocket-summary">' +
      '<ul class="pocket-summary-list" aria-label="Pocket balances">' + cards + "</ul>";
    if ((anyIncoming || anyMaturing) && !anyReady) {
      html += '<p class="hint pocket-incoming-banner" id="mix-incoming-banner" role="status">' +
        (anyMaturing
          ? "Coins need " + MIX_MIN_CONFIRMATIONS + " confirmations before they can be mixed (they can already be sent after 1 confirmation)."
          : "Your bitcoin is on its way. Mixing becomes available after " + MIX_MIN_CONFIRMATIONS + " confirmations.") +
        "</p>";
    }
    html += "</div>";
    return { html: html, anyIncoming: anyIncoming, anyReady: anyReady };
  }

  /** Dropdown label: ready sats (existing format) plus incoming. */
  function pocketOptionLabel(pocket, mode, unit) {
    const inc = pocketIncoming(pocket);
    let label = (mode === "expert" ? "Mixdepth " : "Pocket ") +
      String(pocket.mixdepth) + (Number(pocket.mixdepth) === 0 ? " · Deposit / Unmixed" : " · Mixed") + " — " +
      (Number(inc.readySats) || 0).toLocaleString("en-US") + " sats";
    if (inc.incomingSats > 0) {
      label += " ready · " + pocketAmountText(inc.incomingSats, unit) + " incoming";
    }
    return label;
  }


  var FEE_PRESET_FALLBACK = {
    economy: { id: "economy", label: "Economy", hint: "Cheapest — can take longer to confirm", blockTarget: 12, expectedSatPerVb: 1 },
    normal: { id: "normal", label: "Normal", hint: "Recommended for most payments", blockTarget: 3, expectedSatPerVb: 2 },
    fast: { id: "fast", label: "Fast", hint: "Confirms sooner, costs more", blockTarget: 1, expectedSatPerVb: 5 },
    custom: { id: "custom", label: "Custom", hint: "Set your own rate in sat/vB", blockTarget: null, expectedSatPerVb: null },
  };

  function feeHelpers() {
    return root.FormHelpers && typeof root.FormHelpers.resolveFeeChoice === "function"
      ? root.FormHelpers : null;
  }

  /** Resolve a fee choice via FormHelpers when loaded (canonical rules). */
  function resolveSendFee(choice, customRaw) {
    const fh = feeHelpers();
    if (fh) return fh.resolveFeeChoice(choice, customRaw);
    const c = Object.prototype.hasOwnProperty.call(FEE_PRESET_FALLBACK, String(choice || "").toLowerCase())
      ? String(choice).toLowerCase() : "normal";
    if (c === "custom") {
      const rate = Number(customRaw);
      const ok = Number.isFinite(rate) && rate >= 1.001 && rate <= 200;
      return { ok: ok, choice: c, txfee: ok ? Math.max(1001, Math.round(rate * 1000)) : null,
        blockTarget: null, satPerVb: ok ? rate : null, expectedSatPerVb: ok ? rate : null,
        error: ok ? null : "Enter a custom fee between 1.001 and 200 sat/vB.", warning: null };
    }
    const preset = FEE_PRESET_FALLBACK[c];
    return { ok: true, choice: c, txfee: preset.blockTarget, blockTarget: preset.blockTarget,
      satPerVb: null, expectedSatPerVb: preset.expectedSatPerVb, error: null, warning: null };
  }

  /**
   * Network fee selector (Req 7), shown in Easy and Expert alike.
   * opts: { choice, customSatVb, estimatedVsize, mode }.
   * Coordinator wires change on [data-fee-choice] and input on
   * #send-fee-custom, binds the choice into the preview snapshot
   * (FormHelpers fee_choice), and passes txfee to preview/start.
   */
  function renderFeeSelector(opts) {
    opts = opts || {};
    const fh = feeHelpers();
    const presets = fh && fh.FEE_PRESETS ? fh.FEE_PRESETS : FEE_PRESET_FALLBACK;
    const resolved = resolveSendFee(opts.choice, opts.customSatVb);
    const choice = resolved.choice;
    let html = '<fieldset class="fee-selector" id="send-fee-selector">';
    html += "<legend>Network fee</legend>";
    html += '<div class="fee-choices" role="radiogroup" aria-label="Network fee">';
    ["economy", "normal", "fast", "custom"].forEach(function (id) {
      const preset = presets[id];
      const on = id === choice;
      html += '<label class="fee-choice fee-choice-' + esc(id) + (on ? " is-selected" : "") + '">' +
        '<input type="radio" name="send-fee" value="' + esc(id) + '"' +
        ' data-fee-choice="' + esc(id) + '"' + (on ? " checked" : "") + " /> " +
        "<span><strong>" + esc(preset.label) + "</strong>" +
        '<span class="hint fee-choice-hint">' + esc(preset.hint) + "</span></span></label>";
    });
    html += "</div>";
    const customHidden = choice !== "custom";
    html += '<div class="fee-custom' + (customHidden ? " hidden" : "") + '" id="send-fee-custom-wrap"' +
      (customHidden ? " hidden" : "") + ">" +
      '<label class="mix-field">Custom fee (sat/vB) ' +
      '<input type="text" inputmode="decimal" autocomplete="off" id="send-fee-custom" ' +
      'data-fee-custom value="' + esc(opts.customSatVb == null ? "" : opts.customSatVb) +
      '" placeholder="e.g. 2.5" /></label>' +
      '<p class="hint">Minimum 1.001 sat/vB, maximum 200 sat/vB. For the cheapest option, choose Economy.</p></div>';
    if (resolved.warning) {
      html += '<p class="privacy-warning fee-warning" id="send-fee-warning" role="status">' +
        esc(resolved.warning) + "</p>";
    }
    if (!resolved.ok && resolved.error) {
      html += '<p class="form-error fee-error" id="send-fee-error" role="alert">' +
        esc(resolved.error) + "</p>";
    }
    const vsize = Number(opts.estimatedVsize);
    if (resolved.ok && Number.isFinite(vsize) && vsize > 0 && resolved.expectedSatPerVb) {
      const estimate = Math.ceil(vsize * resolved.expectedSatPerVb);
      html += '<p class="hint fee-estimate" id="send-fee-estimate">Estimated network fee: <strong>' +
        esc(satsWithBtc(estimate)) + "</strong> at about " +
        esc(resolved.expectedSatPerVb) + " sat/vB" +
        (choice === "custom"
          ? " (your custom rate)."
          : " — estimated; the final fee is set when sending.") +
        "</p>";
    } else if (resolved.ok) {
      html += '<p class="hint fee-estimate" id="send-fee-estimate">' +
        (choice === "custom"
          ? "Custom rate " + esc(resolved.satPerVb) + " sat/vB. The exact fee is shown in the preview."
          : esc(presets[choice].label) + " targets confirmation in about " +
            esc(resolved.blockTarget) + (resolved.blockTarget === 1 ? " block" : " blocks") +
            ". The exact fee is shown in the preview; the final fee is set when sending.") +
        "</p>";
    }
    html += "</fieldset>";
    return { html: html, choice: choice, resolved: resolved };
  }

  /**
   * Transaction Broadcasted confirmation popup (Req 13). Coordinator
   * shows it on broadcast success, wires [data-action=
   * "dismiss-broadcast-modal"] plus Escape/backdrop, and clears the
   * form (password is already cleared) on dismiss.
   */
  function renderBroadcastModal(result, opts) {
    opts = opts || {};
    if (!result || !result.txid) return { html: "" };
    const amount = result.amount_sats != null ? Number(result.amount_sats)
      : opts.amountSats != null ? Number(opts.amountSats) : null;
    const destination = String(result.destination || opts.destination || "");
    const fee = result.fee_sats != null ? Number(result.fee_sats) : null;
    let html = '<div class="modal-backdrop" id="send-broadcast-backdrop" data-action="dismiss-broadcast-modal">' +
      '<div class="modal-card broadcast-modal" id="send-broadcast-modal" role="dialog" aria-modal="true" aria-labelledby="send-broadcast-title">' +
      '<p class="broadcast-badge" aria-hidden="true">✓</p>' +
      '<h2 id="send-broadcast-title">Transaction broadcasted</h2>' +
      '<p class="hint">Your payment is on its way to the Bitcoin network.</p>' +
      '<dl class="broadcast-receipt">';
    if (amount != null) {
      html += '<div class="broadcast-row"><dt>Sent</dt><dd><strong>' +
        esc(formatBtc(amount)) + "</strong> (" + esc(formatSats(amount)) + ")</dd></div>";
    }
    if (destination) {
      html += '<div class="broadcast-row"><dt>To</dt><dd><code title="' + esc(destination) + '">' +
        esc(truncateAddress(destination)) + '</code> ' +
        '<button type="button" class="secondary compact btn-copy" data-copy="' + esc(destination) +
        '" aria-label="Copy destination address">Copy</button></dd></div>';
    }
    if (fee != null) {
      html += '<div class="broadcast-row"><dt>Network fee</dt><dd>' +
        esc(satsWithBtc(fee)) + "</dd></div>";
    }
    html += '<div class="broadcast-row"><dt>Transaction ID</dt><dd><code class="broadcast-txid" title="' +
      esc(result.txid) + '">' + esc(truncateAddress(result.txid)) + "</code> " +
      '<button type="button" class="secondary compact btn-copy" data-copy="' + esc(result.txid) +
      '" aria-label="Copy transaction id">Copy txid</button></dd></div>';
    html += "</dl>";
    html += '<p class="hint explorer-privacy-note">' + esc(EXPLORER_PRIVACY_NOTE) + "</p>";
    html += '<div class="row compact-row broadcast-actions">' +
      '<button type="button" id="btn-send-broadcast-done" data-action="dismiss-broadcast-modal">Done</button></div>';
    html += "</div></div>";
    return { html: html, txid: String(result.txid) };
  }

  /** Local, advisory Send privacy analysis. Never changes the payment itself. */
  function analyzeSendPrivacy(opts) {
    opts = opts || {};
    var out = { suggestChangeless: false, mergeWarning: "", sweepTotalSats: 0, selected: false };
    var view = opts.coinsView;
    if (!view || !Array.isArray(view.mixdepths) || opts.result) return out;
    var md = Number(opts.mixdepth != null ? opts.mixdepth : 0);
    var all = [];
    var seen = new Set();
    view.mixdepths.forEach(function (g) {
      if (!g) return;
      (g.coins || []).forEach(function (c) {
        if (!c || c.utxo == null || seen.has(String(c.utxo))) return;
        seen.add(String(c.utxo));
        all.push({
          id: String(c.utxo),
          md: Number(g.mixdepth),
          value: Number(c.value_sats) || 0,
          address: c.address ? String(c.address) : "coin:" + String(c.utxo),
          change: String(c.chain || "").toLowerCase() === "change" || !!c.change || !!c.toxic_change,
          reused: !!c.address_reused,
          spendable: !c.frozen && !c.is_fidelity_bond && !c.fidelity_bond &&
            Number(c.confirmations) > 0 && Number(c.value_sats) > 0,
          explicitMixed: typeof c.mixed === "boolean" ? c.mixed : null
        });
      });
    });
    function sum(list) { return list.reduce(function (n, c) { return n + c.value; }, 0); }
    function byIds(ids) {
      var wanted = new Set(ids.map(String));
      return all.filter(function (c) { return wanted.has(c.id); });
    }
    var feeChoice = opts.feeChoice != null ? opts.feeChoice : (opts.fee_choice != null ? opts.fee_choice : "normal");
    var feeCustom = opts.feeCustomSatVb != null ? opts.feeCustomSatVb : opts.fee_custom_sat_vb;
    var fee = resolveSendFee(feeChoice, feeCustom);
    var rate = fee && fee.ok && Number(fee.expectedSatPerVb) > 0 ? Number(fee.expectedSatPerVb) : 1;
    function feeFor(n, change) {
      return Math.ceil((11 + 68 * Math.max(1, n) + 31 + (change ? 31 : 0)) * Math.max(1, rate));
    }
    function groups(list) {
      var m = new Map();
      list.forEach(function (c) {
        if (!m.has(c.address)) m.set(c.address, []);
        m.get(c.address).push(c);
      });
      return Array.from(m.values()).sort(function (a, b) { return sum(b) - sum(a); });
    }
    function fills(list, amount) {
      var picked = 0, total = 0;
      var gs = groups(list);
      for (var i = 0; i < gs.length; i++) {
        if (picked + gs[i].length > 500) continue;
        picked += gs[i].length;
        total += sum(gs[i]);
        if (total >= amount + feeFor(picked, true)) return true;
      }
      return false;
    }
    var pocket = all.filter(function (c) { return c.md === md && c.spendable; });
    var cleaner = pocket.filter(function (c) { return !c.change && !c.reused; });
    var care = pocket.filter(function (c) { return c.change || c.reused; });
    var ids = Array.isArray(opts.utxoIds) ? opts.utxoIds.filter(Boolean) : [];
    var explicit = ids.length > 0;
    out.selected = explicit;
    var amount = Number(opts.amount_sats) || 0;
    var sweep = opts.sweep === true;

    var sweepCoins;
    if (explicit) {
      sweepCoins = byIds(ids);
    } else {
      var cleanTotal = sum(cleaner);
      var group = (cleaner.length && cleanTotal > feeFor(Math.min(cleaner.length, 500), false) + 546) || !care.length
        ? cleaner : care;
      sweepCoins = [];
      groups(group).forEach(function (g) {
        if (sweepCoins.length + g.length <= 500) sweepCoins = sweepCoins.concat(g);
      });
    }
    var sweepTotal = sum(sweepCoins);
    out.sweepTotalSats = sweepTotal;

    var inputs = [];
    if (explicit) inputs = byIds(ids);
    else if (sweep) inputs = sweepCoins;
    else if (amount > 0) {
      var chosen = fills(cleaner, amount) ? cleaner
        : fills(care, amount) ? care
        : cleaner.concat(care);
      groups(chosen).some(function (g) {
        if (inputs.length && sum(inputs) >= amount + feeFor(inputs.length, true)) return true;
        if (inputs.length + g.length <= 500) inputs = inputs.concat(g);
        return false;
      });
    }
    var preview = opts.preview && opts.previewCurrent !== false ? opts.preview : null;
    if (preview) {
      var previewIds = Array.isArray(preview.selected_utxo_ids) && preview.selected_utxo_ids.length
        ? preview.selected_utxo_ids
        : Array.isArray(preview.selected_utxos)
          ? preview.selected_utxos.map(function (u) { return u.utxo; }) : [];
      if (previewIds.length) {
        var exact = byIds(previewIds);
        if (exact.length) inputs = exact;
      }
    }

    function mergeRisk(list) {
      if (!list || list.length < 2) return "";
      var mixed = list.filter(function (c) {
        return c.explicitMixed != null ? c.explicitMixed : (c.md > 0 && !c.change);
      });
      var unmixed = list.filter(function (c) { return mixed.indexOf(c) < 0; });
      var toxic = list.some(function (c) { return c.change; });
      if (mixed.length && toxic) {
        return "Merging mixed coins with leftover change or unmixed coins can link their history on-chain. Mix the leftover coins first, or send from one privacy group.";
      }
      if (mixed.length && unmixed.length) {
        return "Merging mixed and unmixed coins can link their history on-chain. Mix first, or send from one privacy group.";
      }
      var pockets = new Set(list.map(function (c) { return c.md; }));
      if (pockets.size > 1) {
        return "Merging coins from different privacy pockets can link their history on-chain. Send from one privacy group.";
      }
      return "";
    }
    out.mergeWarning = mergeRisk(inputs);

    if (!sweep && amount > 0 && sweepTotal > 546 && amount <= sweepTotal &&
        !opts.unknownOutcome && !opts.sending) {
      var remaining = sweepTotal - amount;
      var near = remaining <= 25000 || remaining <= sweepTotal * 0.05;
      var fixedLink = false;
      try {
        var dest = String(opts.destination || "");
        if (/^bitcoin:/i.test(dest) && dest.indexOf("?") >= 0) {
          fixedLink = dest.slice(dest.indexOf("?") + 1).split("#")[0].split("&").some(function (part) {
            return part.split("=")[0].toLowerCase() === "amount";
          });
        }
      } catch (_) { fixedLink = false; }
      var noChange = !!(preview && (preview.dust_change_folded_to_fee ||
        (preview.estimated_change_sats === 0)));
      var sweepRisk = mergeRisk(sweepCoins);
      var usable = sweepCoins.every(function (c) { return c.spendable; });
      if (near && !fixedLink && !noChange && usable && (!sweepRisk || out.mergeWarning)) {
        out.suggestChangeless = true;
      }
    }
    return out;
  }

  function renderSendPrivacyHints(opts) {
    var a = analyzeSendPrivacy(opts);
    var html = "";
    if (a.suggestChangeless) {
      html += '<div class="send-changeless-hint" id="send-changeless-hint">' +
        '<div class="send-changeless-copy"><strong>Optional privacy tip</strong>' +
        '<span class="hint">Avoiding change prevents a privacy-leaking leftover coin. ' +
        'Max sends ' + esc(satsWithBtc(a.sweepTotalSats)) +
        ' minus the network fee, so the recipient receives a different amount.</span></div>' +
        '<button type="button" id="btn-send-avoid-change" class="secondary compact">' +
        (a.selected ? "Use Max to avoid change" : "Avoid change (sweep pocket)") +
        "</button></div>";
    }
    if (a.mergeWarning) {
      html += '<div class="privacy-warning send-merge-warning" id="send-merge-warning" role="status">' +
        '<strong class="send-merge-warning-title">Privacy warning</strong>' +
        "<span>" + esc(a.mergeWarning) + "</span></div>";
    }
    return html;
  }

  function renderSendPanel(opts) {
    opts = opts || {};
    const mode = String(opts.mode || "easy").toLowerCase() === "expert" ? "expert" : "easy";
    const preview = opts.preview || null;
    const result = opts.result || null;
    const err = opts.error ? String(opts.error) : "";
    const unit = opts.amountUnit === "sats" ? "sats" : "btc";
    // Live form values win over the preview: repainting must never snap an
    // edited destination / amount / pocket back to the previewed payment
    // (that masked edits and let Confirm send something unpreviewed).
    const md =
      opts.mixdepth != null
        ? opts.mixdepth
        : preview && preview.mixdepth != null
          ? preview.mixdepth
          : 0;
    const amountSats =
      opts.amount_sats != null
        ? opts.amount_sats
        : preview && preview.amount_sats != null
          ? preview.amount_sats
          : 0;
    const dest =
      opts.destination != null
        ? String(opts.destination)
        : preview && preview.destination
          ? preview.destination
          : "";
    const sweep = opts.sweep === true;
    const blocked = preview && preview.check && preview.check.allowed === false;
    const needsAck = !!(preview && preview.requires_privacy_ack);
    const acked = !!opts.privacyAck;
    // opts.previewCurrent is false once any form field differs from the
    // preview snapshot; Confirm then stays disabled until re-preview.
    const previewCurrent = opts.previewCurrent !== false;
    const feeChoice = opts.feeChoice != null ? opts.feeChoice
      : opts.fee_choice != null ? opts.fee_choice : "normal";
    const feeCustom = opts.feeCustomSatVb != null ? opts.feeCustomSatVb
      : opts.fee_custom_sat_vb != null ? opts.fee_custom_sat_vb : "";
    const feeResolved = resolveSendFee(feeChoice, feeCustom);
    const canConfirm =
      !opts.unknownOutcome &&
      !!preview &&
      previewCurrent &&
      feeResolved.ok &&
      !blocked &&
      (!needsAck || acked) &&
      !result;
    const pockets = Array.isArray(opts.pockets) ? opts.pockets : [];
    const needsCare = Array.isArray(opts.needsCareCoins) ? opts.needsCareCoins : [];

    let html =
      '<div class="send-panel" id="send-panel" data-mode="' +
      esc(mode) +
      '" data-broadcasts="true">' +
      "<p><strong>Send</strong></p>";

    if (mode === "easy") {
      html +=
        '<ol class="send-steps" aria-label="Send steps"><li><strong>1</strong> Address</li><li><strong>2</strong> Amount</li><li><strong>3</strong> Review, then confirm</li></ol>';
      html +=
        '<p class="hint send-lead">Send from one privacy pocket. Prefer <strong>Mix</strong> first when you need privacy. A small network fee is added when you preview — this wallet charges 0. <button type="button" class="linkish" id="btn-send-learn-more" aria-expanded="false">Learn more</button></p>';
      html +=
        '<p class="hint send-learn-more hidden" id="send-learn-more-text">Each pocket stays separate so a Mix is not undone. Coins marked Needs care are leftovers — send them alone from the section below, or Mix again. The network fee pays miners to confirm the payment; it is shown in the preview before you confirm.</p>';
      if (opts.preferFocus && opts.preferFocus.reason) {
        html +=
          '<p class="hint prefer-send-focus">' +
          esc(String(opts.preferFocus.reason).replace(/Mixdepths/g, "Pockets").replace(/Mixdepth/g, "Pocket").replace(/mixdepths/g, "pockets").replace(/mixdepth/g, "pocket")) +
          "</p>";
      }
    } else {
      html +=
        '<p class="hint">Direct on-chain payment without CoinJoin. Change stays in the source mixdepth. Never merge coins from different mixdepths. Expert can select denser coin sets; privacy warnings must be acknowledged before Confirm Send.</p>';
    }

    html += '<section class="send-section send-section-recipient" aria-label="Recipient and amount">' +
      '<h3 class="send-section-title">Recipient &amp; amount</h3>';
    if (opts.utxoIds && opts.utxoIds.length) {
      html += '<p class="send-source-chip" id="send-source-chip">Sending from ' +
        esc(String(opts.utxoIds.length)) + " selected coin" +
        (opts.utxoIds.length === 1 ? "" : "s") + " in " +
        (mode === "expert" ? "Mixdepth " : "Pocket ") + esc(String(md)) +
        ' <button type="button" class="linkish" data-action="clear-send-selection">Clear selection</button></p>';
    }
    html += '<div class="mix-form send-form">';
    html +=
      '<label class="mix-field">Destination' +
      '<span class="field-with-action">' +
      '<input type="text" id="send-destination" autocomplete="off" spellcheck="false" autocapitalize="off" placeholder="' +
      esc(destinationPlaceholder(opts.network)) +
      '" value="' +
      esc(dest) +
      '" />' +
      '<button type="button" id="btn-send-paste" class="secondary compact">Paste</button>' +
      "</span></label>";

    // Pocket + amount share a two-column row when space allows.
    html += '<div class="mix-form-row">';
    if (pockets.length) {
      html +=
        '<label class="mix-field"><span class="easy-only">Privacy pocket</span><span class="expert-only">Mixdepth</span> ' +
        '<select id="send-mixdepth">';
      pockets.forEach(function (p) {
        const sel = Number(p.mixdepth) === Number(md) ? " selected" : "";
        html +=
          '<option value="' +
          esc(String(p.mixdepth)) +
          '"' +
          sel +
          ">" +
          esc(pocketOptionLabel(p, mode, unit)) +
          "</option>";
      });
      html += "</select></label>";
    } else {
      html +=
        '<label class="mix-field"><span class="easy-only">Privacy pocket</span><span class="expert-only">Mixdepth</span> <input type="number" id="send-mixdepth" min="0" max="4" value="' +
        esc(md) +
        '" /></label>';
    }

    // Keep exactly what the user typed (including an invalid amount) so a
    // repaint never silently rewrites it to 0 / sweep.
    const pocketForMax = pockets.find(function (p) { return Number(p.mixdepth) === Number(md); });
    const maxDisplaySats = opts.selectedTotalSats != null && Number(opts.selectedTotalSats) > 0
      ? Number(opts.selectedTotalSats)
      : opts.maxDisplaySats != null && Number(opts.maxDisplaySats) > 0
        ? Number(opts.maxDisplaySats)
        : pocketForMax
          ? Number(pocketForMax.sweepable_sats != null ? pocketForMax.sweepable_sats
            : pocketForMax.spendable_sats != null && Number(pocketForMax.spendable_sats) > 0 ? pocketForMax.spendable_sats
            : pocketForMax.total_sats) || 0
          : 0;
    const displaySats = sweep && maxDisplaySats > 0 ? maxDisplaySats : amountSats;
    const amountDisplay = sweep && maxDisplaySats > 0
      ? formatAmount(maxDisplaySats, unit)
      : opts.amountRaw != null && String(opts.amountRaw) !== ""
        ? String(opts.amountRaw)
        : displaySats
          ? formatAmount(displaySats, unit)
          : "";
    html +=
      '<label class="mix-field">Amount' +
      '<span class="amount-row">' +
      '<input type="text" inputmode="decimal" id="send-amount" value="' +
      esc(amountDisplay) +
      '" />' +
      '<span class="unit-toggle" role="group" aria-label="Amount unit">' +
      '<button type="button" id="btn-unit-btc" class="secondary compact' +
      (unit === "btc" ? " active" : "") +
      '" aria-pressed="' + (unit === "btc" ? "true" : "false") + '">BTC</button>' +
      '<button type="button" id="btn-unit-sats" class="secondary compact' +
      (unit === "sats" ? " active" : "") +
      '" aria-pressed="' + (unit === "sats" ? "true" : "false") + '">sats</button>' +
      "</span>" +
      '<button type="button" id="btn-send-max" class="secondary compact' +
      (sweep ? " active" : "") +
      '" aria-pressed="' +
      (sweep ? "true" : "false") +
      '">Max</button>' +
      "</span>" +
      '<span class="hint amount-equiv" id="send-amount-equiv">' +
      esc(displaySats ? "= " + satsWithBtc(displaySats) : "Type an amount to see it in sats and BTC.") +
      "</span>" +
      "</label>";
    html += "</div>"; // mix-form-row
    html +=
      '<p class="hint send-max-note">' +
      (sweep
        ? "<strong>Max selected:</strong> this sends the spendable coins this payment can use together, minus fees. Type an amount to send a fixed amount instead."
        : "Max sends the spendable coins this payment can use together, minus fees. Leftover change stays behind when this pocket also has cleaner coins.") +
      (opts.maxGroupLabel ? " " + esc(opts.maxGroupLabel) : "") +
      "</p>";
    if (opts.coinsView) {
      html += '<div id="send-privacy-hints" aria-live="polite">' +
        renderSendPrivacyHints(Object.assign({}, opts, { mixdepth: md, amount_sats: amountSats })) +
        "</div>";
    }
    html +=
      '<input type="hidden" id="send-amount-unit" value="' + esc(unit) + '" />';
    html += "</div>";
    html += renderFeeSelector({
      choice: feeChoice,
      customSatVb: feeCustom,
      estimatedVsize: preview && preview.estimated_vsize != null
        ? preview.estimated_vsize : opts.estimatedVsize,
      mode: mode,
    }).html;
    html += "</section>";

    if (opts.utxoIds && opts.utxoIds.length) {
      const selTotal = opts.selectedTotalSats != null ? Number(opts.selectedTotalSats) : null;
      html +=
        '<p class="hint selected-summary">Using <strong>' +
        esc(String(opts.utxoIds.length)) +
        " selected coin" + (opts.utxoIds.length === 1 ? "" : "s") +
        "</strong>" +
        (selTotal != null && selTotal > 0 ? " totalling <strong>" + esc(satsWithBtc(selTotal)) + "</strong>" : "") +
        ' from <span class="easy-only">pocket </span><span class="expert-only">Mixdepth </span>' +
        esc(String(md)) +
        " only — pockets stay isolated. Other coins in this pocket are not used. Whole-coin sends can avoid change.</p>";
      if (sweep) {
        html +=
          '<p class="hint">Max spends the selected coin(s) in full, minus the network fee.</p>';
      }
    } else {
      html +=
        '<p class="hint">No coins selected — the wallet chooses coins from this pocket. Open Coins to pick specific coins (including a whole-coin send).</p>';
    }

    html += '<section class="send-section send-section-review" aria-label="Review and confirm">' +
      '<h3 class="send-section-title">Review &amp; confirm</h3>';
    if (preview) {
      html += '<div class="send-preview" id="send-preview">';
      html +=
        '<p class="send-preview-title"><strong>Review this payment</strong></p>' +
        "<p>" +
        (preview.sweep
          ? "Send <strong>everything spendable</strong> from this selection (Max / sweep), minus the network fee"
          : "Send exactly <strong>" + esc(satsWithBtc(preview.amount_sats || 0)) + "</strong>") +
        ' from <span class="easy-only">pocket </span><span class="expert-only">Mixdepth </span>' +
        esc(String(preview.mixdepth)) +
        ' to <code class="send-preview-dest">' +
        esc(preview.destination || "") +
        '</code> <button type="button" class="secondary compact btn-copy" data-copy="' +
        esc(preview.destination || "") +
        '" aria-label="Copy destination address">Copy</button></p>';
      if (preview.selected_total_sats != null) {
        html +=
          '<p class="hint">Coins used: <strong>' +
          esc(satsWithBtc(preview.selected_total_sats)) +
          "</strong>" +
          (preview.selected_utxo_count
            ? " across " + esc(String(preview.selected_utxo_count)) + " coin" + (preview.selected_utxo_count === 1 ? "" : "s")
            : "") +
          ", all from this one " + (mode === "expert" ? "mixdepth" : "pocket") + ".</p>";
      }
      if (preview.fee_disclosure && preview.max_fee_sats == null && preview.fee_reserve_sats == null) {
        html +=
          '<p class="hint send-fee-disclosure" id="send-fee-disclosure">' +
          esc(groupNumbersInText(preview.fee_disclosure)) +
          "</p>";
      }
      {
        const feeLabel = feeResolved.choice === "custom"
          ? "Custom " + feeResolved.satPerVb + " sat/vB"
          : feeResolved.choice.charAt(0).toUpperCase() + feeResolved.choice.slice(1) +
            " (about " + feeResolved.blockTarget +
            (feeResolved.blockTarget === 1 ? " block" : " blocks") + ")";
        html += '<p class="hint send-fee-choice" id="send-fee-choice">Fee option: <strong>' +
          esc(feeLabel) + "</strong>" +
          (preview.estimated_vsize != null && feeResolved.expectedSatPerVb
            ? " · estimated fee <strong>" +
              esc(satsWithBtc(Math.ceil(Number(preview.estimated_vsize) * feeResolved.expectedSatPerVb))) +
              "</strong> (estimated; final fee is set when sending)"
            : "") +
          ' <span class="mix-fee-badge">0 wallet fee</span></p>';
      }
      if (preview.max_fee_sats != null || preview.fee_reserve_sats != null) {
        html +=
          '<p class="hint send-fee-breakdown">Network fee: ' +
          (preview.fee_reserve_sats != null
            ? "about <strong>" + esc(formatSats(preview.fee_reserve_sats)) + "</strong> reserved"
            : "set when the transaction is built") +
          (preview.max_fee_sats != null
            ? "; a fee above <strong>" + esc(formatSats(preview.max_fee_sats)) + "</strong> would be flagged for your review rather than paid silently"
            : "") +
          ". This wallet charges <strong>0</strong>.</p>";
      }
      if (preview.estimated_change_sats != null) {
        html +=
          '<p class="hint">Estimated change back to this pocket: <strong>' +
          esc(satsWithBtc(preview.estimated_change_sats)) +
          "</strong>. Change stays in the same pocket and will be marked Needs care.</p>";
      } else if (!preview.sweep && !preview.dust_change_folded_to_fee) {
        html +=
          '<p class="hint">No change expected — the selected coins cover the amount and fee.</p>';
      }
      if (preview.sweep && preview.estimated_recipient_sats != null) {
        html +=
          '<p class="hint">Estimated recipient amount: <strong>' +
          esc(satsWithBtc(preview.estimated_recipient_sats)) +
          "</strong> (before the exact network fee).</p>";
      }
      if (preview.dust_change_folded_to_fee) {
        html +=
          '<p class="hint send-dust-fold">Leftover change would be dust (too small to spend later), so it is folded into the network fee instead of creating a tiny coin.</p>';
      }
      if (preview.own_destination) {
        html +=
          '<p class="hint send-own-destination">This destination is your own wallet (pocket ' +
          esc(String(preview.own_destination.mixdepth)) +
          "); that address will be marked used after broadcast.</p>";
      }
      if (preview.check && preview.check.blocks && preview.check.blocks.length) {
        html += '<ul class="hygiene-blocks">';
        preview.check.blocks.forEach(function (b) {
          const blockText = b.message || b.code || "Blocked";
          html +=
            '<li><span class="easy-only">' +
            esc(String(blockText).replace(/Mixdepths/g, "Pockets").replace(/Mixdepth/g, "Pocket").replace(/mixdepths/g, "pockets").replace(/mixdepth/g, "pocket")) +
            '</span><span class="expert-only">' +
            esc(blockText) +
            "</span></li>";
        });
        html += "</ul>";
      }
      if (preview.check && preview.check.warnings && preview.check.warnings.length) {
        html += '<ul class="hygiene-warnings">';
        preview.check.warnings.forEach(function (w) {
          const warnText = w.message || w.code || "Warning";
          html +=
            '<li><span class="easy-only">' +
            esc(String(warnText).replace(/Mixdepths/g, "Pockets").replace(/Mixdepth/g, "Pocket").replace(/mixdepths/g, "pockets").replace(/mixdepth/g, "pocket")) +
            '</span><span class="expert-only">' +
            esc(warnText) +
            "</span></li>";
        });
        html += "</ul>";
      }
      if (!previewCurrent) {
        html +=
          '<p class="hint send-preview-stale" id="send-preview-stale" role="status">Send settings changed since this preview. Press <em>Preview send</em> again before you confirm.</p>';
      }
      if (needsAck) {
        html +=
          '<label class="confirm"><input type="checkbox" id="send-privacy-ack" ' +
          (acked ? "checked " : "") +
          '/> <span>I understand this can weaken privacy or safety.</span></label>';
      }
      html += "</div>";
    }

    if (result && result.txid) {
      html +=
        '<p class="ok" id="send-result">Broadcast OK — txid ' +
        txidHtml(result.txid) + copyTxidHtml(result.txid) + "</p>" +
        '<p class="hint explorer-privacy-note">' + esc(EXPLORER_PRIVACY_NOTE) + "</p>";
      if (result.fee_sats != null) {
        html +=
          '<p class="hint">Network fee: ' + esc(formatSats(result.fee_sats)) + "</p>";
      }
      if (result.verification_note) {
        html +=
          '<p class="hint" id="send-verification-note">' +
          esc(result.verification_note) +
          "</p>";
      }
      if (result.refresh_note) {
        html +=
          '<p class="hint" id="send-refresh-note">' + esc(result.refresh_note) + "</p>";
      }
    }
    if (result && result.txid && !opts.broadcastModalDismissed) {
      html += renderBroadcastModal(result, {
        amountSats: preview && preview.amount_sats != null ? preview.amount_sats : amountSats,
        destination: dest,
      }).html;
    }
    if (opts.unknownOutcome) {
      html += '<div class="privacy-warning send-unknown-outcome" role="alert" id="send-unknown-outcome"><p><strong>Outcome unknown \u2014 do not resend.</strong></p><p class="hint">The payment may already have been broadcast. Preview and Confirm stay blocked until the wallet reconciles it. Check History and Coins, then use the reconcile/refresh action; never send the same payment again meanwhile.</p><button type="button" class="secondary compact" id="btn-send-reconcile">Check again / reconcile</button></div>';
    }
    if (err) {
      html += '<p class="error" id="send-error">' + esc(err) + "</p>";
    }

    // Password sits with Review/Confirm, after the preview result.
    html +=
      '<label class="mix-field mix-field-password send-password-field">Wallet password (enter after Preview) <input type="password" id="send-password" autocomplete="off" spellcheck="false" /></label>';

    if (!canConfirm && !result) {
      const reason = !preview
        ? "Press Preview send first, then check the review before you confirm."
        : !previewCurrent
          ? "Settings changed — preview again before you confirm."
          : !feeResolved.ok
          ? "Fix the custom network fee above, then preview again."
          : blocked
            ? "This payment is blocked for privacy or safety — see the review above."
            : needsAck && !acked
              ? "Tick the confirmation box above, then enter your password."
              : "Enter your password to confirm.";
      html += '<p class="hint confirm-reason" id="send-confirm-reason" role="status">' + esc(reason) + "</p>";
    }
    html += '<div class="row compact-row send-actions">';
    html +=
      '<button type="button" id="btn-send-preview" class="secondary">Preview send</button>';
    html +=
      '<button type="button" id="btn-send-confirm" ' +
      (canConfirm ? "" : "disabled ") +
      ">Confirm Send</button>";
    html +=
      '<button type="button" id="btn-goto-mixdepths-send" class="secondary">Choose coins</button>';
    if (mode === "expert") {
      html +=
        '<button type="button" id="btn-send-dry-hint" class="secondary">Check coins without sending</button>';
    }
    html += "</div>";
    html += "</section>";
    // Technical details: collapsed in Easy, open and denser in Expert.
    {
      const techBits = [];
      if (opts.utxoIds && opts.utxoIds.length) {
        techBits.push("Selected coins: " + opts.utxoIds.map(String).join(", "));
      }
      techBits.push("Source " + (mode === "expert" ? "mixdepth" : "pocket") + ": " + String(md));
      techBits.push("Fee choice: " + feeResolved.choice +
        (feeResolved.txfee != null ? " (txfee " + feeResolved.txfee + ")" : ""));
      if (preview && preview.estimated_vsize != null) {
        techBits.push("Estimated size: " + preview.estimated_vsize + " vB");
      }
      const techInner = '<ul class="send-technical-list">' +
        techBits.map(function (b) { return "<li>" + esc(b) + "</li>"; }).join("") + "</ul>";
      html += mode === "expert"
        ? '<div class="technical-details technical-details-open send-technical" id="send-technical-details"><p><strong>Technical details</strong></p>' + techInner + "</div>"
        : '<details class="technical-details send-technical" id="send-technical-details"><summary>Technical details</summary>' + techInner + "</details>";
    }
    // Needs care / leftovers: collapsed so it never dominates the send form.
    // Only coins in other pockets are listed here when a pocket is chosen;
    // same-pocket leftovers stay reachable too, clearly labelled.
    if (needsCare.length) {
      html += '<details class="needs-care-panel" id="needs-care-panel">';
      html +=
        "<summary><strong>Needs care leftovers (" + esc(String(needsCare.length)) + ")</strong> — send alone or Mix again</summary>" +
        '<p class="hint">These leftover coins should be sent alone or mixed again. They are still yours — use Send here anytime.</p>';
      html += '<ul class="needs-care-list">';
      needsCare.forEach(function (c) {
        html +=
          '<li>' +
          txidHtml(String(c.utxo || "").split(":")[0], shortUtxo(c.utxo || "")) +
          ' <button type="button" class="secondary compact btn-copy" data-copy="' +
          esc(c.utxo || "") +
          '" aria-label="Copy coin outpoint">Copy</button> · ' +
          (mode === "expert" ? "MD" : "pocket ") +
          esc(String(c.mixdepth)) +
          " · " +
          esc(satsWithBtc(c.value_sats || 0)) +
          ' <button type="button" class="secondary compact btn-send-needs-care" data-utxo="' +
          esc(c.utxo || "") +
          '" data-mixdepth="' +
          esc(String(c.mixdepth)) +
          '" data-sats="' +
          esc(String(c.value_sats || 0)) +
          '">Send</button></li>';
      });
      html += "</ul></details>";
    }
    html += "</div>";
    return {
      html: html,
      broadcasts: true,
      mode: mode,
      canConfirm: canConfirm,
      blocked: !!blocked,
      needsAck: needsAck,
      amountUnit: unit,
      fee: feeResolved,
    };
  }

  /** @deprecated Use renderSendPanel — kept as alias for older tests. */
  function renderSendDryRunPanel(opts) {
    return renderSendPanel(opts);
  }

  function mixNumber(v, fallback) {
    if (v == null || v === "") return fallback;
    const n = Number(v);
    return Number.isFinite(n) ? n : fallback;
  }

  /**
   * Settings a Mix fee preview was computed for (source mixdepth, amount,
   * maker count). Default maker count stays 4.
   */
  function mixPreviewSettings(preview) {
    if (!preview) return null;
    return {
      mixdepth: mixNumber(preview.source_mixdepth, 0),
      amount_sats: mixNumber(preview.amount_sats, 0),
      counterparties: mixNumber(preview.counterparties, 4),
    };
  }

  /**
   * True when `current` (live Mix form values) matches the settings the
   * preview was computed for. A missing `current` means "form shows the
   * preview", so it matches.
   */
  /** True when a Max/sweep preview was fitted to a partial fixed amount. */
  function mixPreviewIsPartialSweep(preview) {
    if (!preview || !Array.isArray(preview.notes)) return false;
    return preview.notes.some(function (n) {
      return String(n).indexOf("Mixing the whole pocket cannot find enough makers") === 0 ||
        String(n).indexOf("Mixing ") === 0 && String(n).indexOf(" sats as previewed; the rest stays in this pocket.") > 0;
    });
  }

  function mixPreviewMatchesSettings(preview, current) {
    if (!preview) return false;
    if (!current) return true;
    if (current.amount_error) return false;
    const p = mixPreviewSettings(preview);
    // Max whose whole pocket could not find enough makers is previewed as a
    // partial fixed amount (sweep false) with the partial-fit note. The form
    // still shows the explicit Max choice, so that preview belongs to Max.
    const previewSweep = preview.sweep === true || (preview.fees && preview.fees.is_sweep === true) ||
      mixPreviewIsPartialSweep(preview);
    // A typed 0 is not a sweep: only the explicit Max choice (current.sweep)
    // may match a whole-pocket preview.
    if (previewSweep !== (current.sweep === true)) return false;
    return (
      mixNumber(current.mixdepth, 0) === p.mixdepth &&
      // Max/sweep on both sides matches regardless of the displayed
      // whole-pocket amount; a typed amount must match exactly.
      (previewSweep ? true : mixNumber(current.amount_sats, 0) === p.amount_sats) &&
      mixNumber(current.counterparties, 4) === p.counterparties
    );
  }

  /**
   * Beginner Mix (taker) panel: fee disclosure before confirm, simple result/error.
   * preview: MixPreview from preview_mix. status: MixStatusView | null.
   */
  /** Lowest maker count Mix may request. JoinMarket rejects 1 on every network. */
  function mixMinCounterparties(network) {
    var n = String(network || "").toLowerCase();
    return 2; // JoinMarket rejects 1 maker, including on Signet
  }


  var MIX_STAGES = [
    { id: "finding-makers", label: "Finding makers for your coins" },
    { id: "negotiating", label: "Meeting makers · combining" },
    { id: "signing", label: "CoinJoin transaction · signing" },
    { id: "broadcasting", label: "Broadcasting & confirming · finished coins in next pocket" },
  ];

  /**
   * Multi-stage Mix animation state from real daemon status only —
   * never a fake percentage. status.stage/step (when the backend
   * provides one) picks the active stage; otherwise starting = finding
   * makers and running = negotiating, the honest coarse mapping.
   */
  function mixStageState(status) {
    const phase = String((status && status.phase) || "idle").toLowerCase();
    let state = "idle";
    let active = -1;
    if (phase === "starting") { state = "starting"; active = 0; }
    else if (phase === "running" || phase === "broadcasting") {
      state = "running";
      active = phase === "broadcasting" ? 3 : 1;
      const stageText = String((status && (status.stage || status.step || status.message)) || "").toLowerCase();
      if (/sign/.test(stageText)) active = 2;
      else if (/broadcast|confirm/.test(stageText)) active = 3;
      else if (/finding|maker/.test(stageText) && phase !== "broadcasting") active = 0;
    }
    else if (phase === "complete" || phase === "completed") { state = "completed"; active = MIX_STAGES.length; }
    else if (phase === "failed") { state = "failed"; }
    else if (phase === "cancelled" || phase === "stopping" || phase === "stopped") { state = "stopped"; }
    else if (phase === "unknown") { state = "unknown"; }
    return { phase: phase, state: state, activeStage: active, stages: MIX_STAGES };
  }

  /**
   * Integrated live Mix stage card: a four-stop CoinJoin flow (your coins
   * -> meeting makers -> CoinJoin transaction -> finished coins in the
   * next pocket) drawn as pure SVG; all motion/state colour lives in CSS
   * keyed off data-mix-state, so in-place node reuse never restarts it.
   * States: idle, starting/running (active), completed, failed, stopped,
   * unknown. Fixed-height art area: no layout jump between states.
   */
  /** Source -> destination pocket for the live status card, when known. */
  /**
   * Why fewer makers are usable than the Order Book lists, in plain words.
   * Counts only; never suggests lowering the chosen maker count.
   */
  function mixMakerShortfallText(ob, requested) {
    if (!ob) return "";
    const listed = ob.maker_count != null ? Number(ob.maker_count) : null;
    const usable = ob.matching_maker_count != null ? Number(ob.matching_maker_count) : 0;
    const need = requested != null ? Number(requested) : Number(ob.requested_counterparties) || 0;
    let t = "Only " + usable + " maker" + (usable === 1 ? "" : "s") + " can take this Mix, but " + need +
      " were chosen" + (listed != null ? " (the Order Book lists " + listed + ")" : "") + ". ";
    t += "The Order Book lists every maker, while Mix only counts makers that accept this amount, " +
      "fit within the wallet's maker fee caps, work with the Neutrino light client, meet the fidelity-bond policy, " +
      "and have not refused earlier";
    if (ob.ignored_maker_count) t += " (" + ob.ignored_maker_count + " refused earlier)";
    t += ". Your maker count is never lowered automatically. ";
    t += "Try a different amount, wait for more makers, or choose fewer makers yourself in Settings.";
    return t;
  }

  function mixLiveRoute(preview, status, mode) {
    if (!preview || preview.source_mixdepth == null) return null;
    const word = mode === "expert" ? "Mixdepth " : "Pocket ";
    const src = Number(preview.source_mixdepth);
    const dst = preview.destination_mixdepth != null
      ? Number(preview.destination_mixdepth)
      : Math.min(4, src + 1);
    const amt = preview.amount_sats != null && Number(preview.amount_sats) > 0
      ? Number(preview.amount_sats).toLocaleString("en-US") + " sats"
      : "";
    const makers = preview.counterparties != null ? preview.counterparties + " makers" : "";
    return { from: word + src, to: word + dst, amount: amt, makers: makers };
  }

  /** A coin that travels along the flow while a Mix is active (CSS motion path). */
  function mixFlowTraveller(prefix) {
    return '<g class="' + prefix + '-traveller"><circle r="5.2" class="' + prefix +
      '-traveller-coin"/><circle r="2" class="' + prefix + '-traveller-core"/></g>';
  }

  function mixFormatElapsed(sec) {
    const n = Math.max(0, Math.floor(Number(sec) || 0));
    const m = Math.floor(n / 60);
    const r = n % 60;
    if (m >= 60) {
      const h = Math.floor(m / 60);
      return h + " h " + (m % 60) + " min";
    }
    return m + ":" + (r < 10 ? "0" : "") + r;
  }

  /**
   * Plain-language description of what a Single Mix is doing right now,
   * derived only from the daemon phase (never an invented percentage).
   */
  function mixLivePhase(status, activeStage) {
    const phase = String((status && status.phase) || "idle").toLowerCase();
    if (phase === "starting") {
      return { badge: "Starting", text: "Velum is unlocking JoinMarket and asking the makers to join your CoinJoin." };
    }
    if (phase === "running" || phase === "broadcasting") {
      if (activeStage === 0) return { badge: "Connecting to makers", text: "Velum is contacting makers from the order book over Tor." };
      if (activeStage === 2) return { badge: "Negotiating & signing CoinJoin", text: "The makers agreed. Everyone is signing the shared CoinJoin transaction." };
      if (activeStage === 3) return { badge: "Broadcasting & confirming", text: "The CoinJoin was broadcast. Waiting for the network to confirm it." };
      return { badge: "Negotiating with makers", text: "Makers are responding and Velum is putting the CoinJoin together. This usually takes a few minutes." };
    }
    if (phase === "stopping") return { badge: "Stopping", text: "Velum asked JoinMarket to stop this Mix and is waiting for confirmation." };
    if (phase === "complete" || phase === "completed") return { badge: "Complete", text: "Your mixed coins are in the next pocket." };
    if (phase === "failed") return { badge: "Failed", text: "This Mix did not finish. See the details below." };
    if (phase === "cancelled") return { badge: "Stopped", text: "This Mix was stopped." };
    if (phase === "unknown") return { badge: "Outcome unknown", text: "Velum could not confirm the result yet. Check Coins and History before retrying." };
    return { badge: "Idle", text: "No Mix is running." };
  }

  /** Shared compact pipeline for Single Mix and Auto-Mix. */
  function renderMixPipeline(prefix, activeStage, state, active, labels) {
    const steps = ["coins", "makers", "transaction", "pocket"];
    const stale = state === "interrupted";
    let out = '<div class="mix-pipeline" data-pipeline-state="' + esc(state) + '">';
    for (let i = 0; i < 4; i++) {
      const st = state === "completed" || (active && i < activeStage)
        ? "done"
        : active && !stale && i === activeStage ? "active" : "pending";
      // The incoming connector carries the signal into the active stage.
      // At the first stage, the signal starts on the first outgoing connector.
      const live = active && !stale &&
        (activeStage === 0 ? i === 0 : i === activeStage - 1);
      const trackDone = state === "completed" || (active && i < activeStage && !live);
      let icon;
      if (st === "done") {
        icon = '<path class="' + prefix + '-anim-check" d="M5.5 10.2 L8.5 13 L14.5 7" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/>';
      } else if (st === "active") {
        icon = '<circle class="mix-pipeline-core" cx="10" cy="10" r="3.2" fill="currentColor"/>';
      } else {
        icon = '<text x="10" y="13.3" text-anchor="middle" fill="currentColor" font-size="9" font-family="monospace">' + (i + 1) + '</text>';
      }
      out += '<div class="mix-pipeline-step" data-flow-step="' + steps[i] +
        '" data-flow-index="' + i + '" data-pipeline="' + st + '">' +
        '<span class="mix-pipeline-node">' +
        '<svg class="' + prefix + '-pipeline-svg' + (prefix === "mix" ? " mix-animation-svg-compact" : "") +
        '" viewBox="0 0 20 20" aria-hidden="true" focusable="false">' + icon + '</svg>' +
        (st === "active" ? '<span class="mix-pipeline-ring"></span>' : "") +
        '</span><span class="mix-pipeline-label">' + esc(labels[i]) + '</span>';
      if (i < 3) {
        out += '<span class="mix-pipeline-track ' + prefix + '-anim-track' +
          (live ? " is-live" : trackDone ? " is-done" : "") + '">' +
          (live || (i === 0 && !active)
            ? '<span class="mix-pipeline-packet ' + prefix + '-anim-flow ' + prefix + '-anim-traveller"></span>'
            : "") +
          '</span>';
      }
      out += '</div>';
    }
    return out + '</div>';
  }

  function renderMixStageAnimation(status, opts) {
    opts = opts || {};
    const info = mixStageState(status);
    const headline = {
      idle: "Ready when you are",
      starting: "Starting your Mix…",
      running: "Mixing now",
      completed: "Mix complete",
      failed: "Mix failed — no coins were sent unless a transaction was broadcast",
      stopped: "Mix stopped",
      unknown: "Mix outcome unknown — check Coins and History",
    }[info.state] || "Mix";
    const active = info.state === "starting" || info.state === "running";
    let steps = "";
    MIX_STAGES.forEach(function (stage, i) {
      const stageState = info.state === "completed" || i < info.activeStage
        ? "done"
        : i === info.activeStage && active
          ? "active"
          : "pending";
      steps += '<li class="mix-stage mix-stage-' + esc(stageState) + '"' +
        ' data-stage="' + esc(stage.id) + '" data-stage-state="' + esc(stageState) + '"' +
        (stageState === "active" ? ' aria-current="step"' : "") + ">" +
        '<span class="mix-stage-dot" aria-hidden="true"></span>' +
        '<span class="mix-stage-label">' + esc(stage.label) + "</span></li>";
    });
    const svg = renderMixPipeline("mix", info.activeStage, info.state, active,
      ["Connecting makers", "Negotiating", "Signing", "Broadcasting"]);
    const errorText = (info.state === "failed" || info.state === "unknown") && status
      ? String(status.error || status.message || "").trim() : "";
    const html =
      '<div class="mix-animation mix-telemetry mix-animation-' + esc(info.state) + '" id="mix-animation"' +
      ' data-mix-state="' + esc(info.state) + '" data-mix-phase="' + esc(info.phase) + '"' +
      ' data-mix-stage="' + esc(String(info.activeStage)) + '"' +
      ' data-mix-active="' + (active ? "true" : "false") + '">' +
      '<div class="mix-live-head">' +
      '<span class="mix-live-badge mix-live-badge-' + esc(info.state) + '">' +
      (active ? '<span class="mix-live-dot" aria-hidden="true"></span>' : "") +
      esc(mixLivePhase(status, info.activeStage).badge) + "</span>" +
      '<p class="mix-animation-headline"><strong>' + esc(headline) + "</strong></p>" +
      (active || info.state === "completed"
        ? '<span class="mix-live-step">' + (info.state === "completed" ? "4 / 4 DONE" :
          "STEP 0" + (info.activeStage + 1) + " / 04") + "</span>"
        : "") +
      ((active || info.state === "completed" || info.state === "failed" || info.state === "stopped")
        ? '<span class="mix-live-elapsed" data-elapsed-active="' + (active ? "true" : "false") + '" title="Time since this Mix started">' + (active ? "Elapsed " : "Took ") +
          esc(status && status.elapsed_sec != null ? mixFormatElapsed(status.elapsed_sec) : "—") + "</span>"
        : "") +
      "</div>" +
      '<div class="mix-animation-art" aria-hidden="true">' + svg + "</div>" +
      '<div class="mix-animation-body">' +
      (info.state !== "idle"
        ? '<p class="mix-live-explain" title="' + esc(mixLivePhase(status, info.activeStage).text) + '">' +
          esc(mixLivePhase(status, info.activeStage).text) + "</p>"
        : "") +
      (opts.route
        ? '<p class="mix-live-route"><span>' + esc(opts.route.from) + '</span><span class="mix-live-arrow" aria-hidden="true">→</span><span>' +
          esc(opts.route.to) + "</span>" +
          (opts.route.amount ? '<span class="mix-live-amount">' + esc(opts.route.amount) + "</span>" : "") +
          (opts.route.makers ? '<span class="mix-live-amount">' + esc(opts.route.makers) + "</span>" : "") +
          "</p>"
        : "") +
      '<ol class="mix-stages" aria-label="Mix stages">' + steps + "</ol>" +
      (errorText
        ? '<p class="mix-animation-error" role="alert">' + esc(errorText) + "</p>" : "") +
      "</div></div>";
    return { html: html, state: info.state, phase: info.phase, activeStage: info.activeStage };
  }

  /** Maker-count privacy warning, rendered beside the password (Req 9). */
  function renderMixMakerWarning(formMakers, mode, acked) {
    const makers = Number(formMakers);
    if (mode !== "expert" && makers === 4) return "";
    const hidden = mode === "expert" && makers === 4;
    const text = mode === "expert"
      ? "Changing maker count away from the default of 4 can weaken anonymity set size. The wallet never auto-reduces when the book is thin."
      : "This Mix asks for " + String(formMakers) +
        " makers instead of the default of 4. That can weaken privacy. The wallet never auto-reduces when the book is thin.";
    return '<div class="privacy-warning' + (mode === "expert" ? " expert-only" : "") +
      '" id="mix-maker-warning" role="status"' + (hidden ? " hidden" : "") + ">" +
      "<p><strong>Privacy warning</strong></p>" +
      '<p class="hint">' + esc(text) + "</p>" +
      '<label class="confirm"><input type="checkbox" id="mix-privacy-ack"' +
      (acked ? " checked" : "") +
      " /> I understand this can reduce privacy and still want to Confirm Mix with this maker count.</label>" +
      "</div>";
  }

  function renderMixPanel(preview, status, opts) {
    opts = opts || {};
    const open = !!opts.open;
    const mode = String(opts.mode || "easy").toLowerCase() === "expert" ? "expert" : "easy";
    let body = "";
    if (!open && !preview && !(status && status.phase && status.phase !== "idle")) {
      return {
        html: "",
        open: false,
        projectFeeSats: 0,
      };
    }
    const fees = (preview && preview.fees) || null;
    const projectFee = fees ? Number(fees.project_fee_sats) || 0 : 0;
    body += '<div class="mix-panel mix-panel-' + mode + '" id="mix-panel" data-mode="' + mode + '">';
    body += "<p><strong>Mix — CoinJoin as a taker</strong></p>";
    const headHtml = body; body = "";
    body +=
      '<p class="hint mix-explainer">Mix combines your coins with other people\'s in one CoinJoin to protect your financial privacy and improve Bitcoin fungibility. It pays JoinMarket makers a fee; this wallet charges <strong>0</strong>. Mixed coins land in the next <span class="easy-only">pocket</span><span class="expert-only">mixdepth</span> — that separation is what protects them, so keep pockets apart afterwards.</p>';

    const explainerHtml = body; body = "";
    {
      body +=
        '<ol class="mix-steps step-cards" aria-label="Mix steps">' +
        '<li class="step-card"><strong>1. Choose</strong><span>Single Mix now, or Auto-Mix above for repeated mixes.</span></li>' +
        '<li class="step-card"><strong>2. Pocket &amp; amount</strong><span>Pick a pocket and an amount in BTC, or press Max.</span></li>' +
        '<li class="step-card"><strong>3. Preview fees</strong><span>Check the maker and network fees.</span></li>' +
        '<li class="step-card"><strong>4. Confirm</strong><span>Enter your password and confirm.</span></li></ol>';
    }
    const stepsHtml = body; body = "";
    // Live form values win over the preview so a re-render (status poll, error)
    // never snaps the user's edited amount / mixdepth back to the preview.
    const form = opts.form || null;
    const formMixdepth =
      form && form.mixdepth != null
        ? form.mixdepth
        : preview && preview.source_mixdepth != null
          ? preview.source_mixdepth
          : opts && opts.preferredMixdepth != null
            ? opts.preferredMixdepth
            : 0;
    const formSweep = !!(form && form.sweep === true);
    const formAmount =
      form && form.amount_raw != null
        ? form.amount_raw
        : form && form.amount_sats != null
          ? form.amount_sats
          : preview && preview.amount_sats != null
            ? preview.amount_sats
            : "";
    const preferredMakers =
      opts && opts.preferredMakers != null ? Number(opts.preferredMakers) : 4;
    const formMakers =
      form && form.counterparties_raw != null && form.counterparties_raw !== ""
        ? form.counterparties_raw
        : form && form.counterparties != null
          ? form.counterparties
          : preferredMakers;
    const mixPockets = opts && Array.isArray(opts.pockets) ? opts.pockets : [];
    let leftoverHtml = "";
    const mixUnit = opts.amountUnit === "sats" || (form && form.amountUnit === "sats") ? "sats" : "btc";
    body += '<section class="mix-section mix-section-pockets" aria-label="Pocket and balance overview">' +
      '<h3 class="mix-section-title">Pocket &amp; balance</h3>' +
      renderPocketSummary(mixPockets, {
        mode: mode,
        unit: opts.amountUnit === "sats" || (form && form.amountUnit === "sats") ? "sats" : "btc",
      }).html +
      "</section>";
    const pocketsHtml = body; body = "";
    body += '<section class="mix-section mix-section-setup" aria-label="Mix setup">' +
      '<h3 class="mix-section-title">Mix setup</h3>';
    body += '<div class="mix-form">';
    body += '<div class="mix-form-row">';
    if (mixPockets.length) {
      body +=
        '<label class="mix-field"><span class="easy-only">Privacy pocket</span><span class="expert-only">Mixdepth</span> ' +
        '<select id="mix-mixdepth">';
      mixPockets.forEach(function (p) {
        const sel = Number(p.mixdepth) === Number(formMixdepth) ? " selected" : "";
        body +=
          '<option value="' +
          esc(String(p.mixdepth)) +
          '"' +
          sel +
          ">" +
          esc(pocketOptionLabel(p, mode, mixUnit)) +
          "</option>";
      });
      body += "</select></label>";
    } else {
      body +=
        '<label class="mix-field"><span class="easy-only">Privacy pocket</span><span class="expert-only">Mixdepth</span> <input type="number" id="mix-mixdepth" min="0" max="4" value="' +
        esc(formMixdepth) +
        '" /></label>';
    }
    const pocketForMax = mixPockets.find(function (p) { return Number(p.mixdepth) === Number(formMixdepth); });
    const maxDisplaySats = opts.maxDisplaySats != null
      ? Number(opts.maxDisplaySats)
      : pocketForMax
        ? Number(pocketForMax.spendable_sats != null ? pocketForMax.spendable_sats : pocketForMax.total_sats) || 0
        : 0;
    const formSats = form && form.amount_sats != null && Number(form.amount_sats) > 0
      ? Number(form.amount_sats)
      : preview && !formSweep && preview.amount_sats != null && !(form && form.amount_raw)
        ? Number(preview.amount_sats) || 0
        : 0;
    const displaySats = formSweep && maxDisplaySats > 0 ? maxDisplaySats : formSats;
    // Max/sweep: always show the selected pocket balance in the current
    // unit, never the previously typed amount left in the field.
    const amountDisplay = formSweep && maxDisplaySats > 0
      ? formatAmount(maxDisplaySats, mixUnit)
      : form && form.amount_raw != null && String(form.amount_raw) !== ""
      ? String(form.amount_raw)
      : displaySats > 0
        ? formatAmount(displaySats, mixUnit)
        : "";
    const minMixSats = opts.minMixSats != null
      ? opts.minMixSats
      : preview && preview.orderbook
        ? smallestMakerMinimum(preview.orderbook.offers)
        : null;
    body +=
      '<label class="mix-field">Amount <span class="amount-row"><input type="text" inputmode="decimal" autocomplete="off" spellcheck="false" id="mix-amount" value="' +
      esc(amountDisplay) +
      '" /><span class="unit-toggle" role="group" aria-label="Amount unit">' +
      '<button type="button" id="btn-mix-unit-btc" class="secondary compact' + (mixUnit === "btc" ? " active" : "") +
      '" aria-pressed="' + (mixUnit === "btc" ? "true" : "false") + '">BTC</button>' +
      '<button type="button" id="btn-mix-unit-sats" class="secondary compact' + (mixUnit === "sats" ? " active" : "") +
      '" aria-pressed="' + (mixUnit === "sats" ? "true" : "false") + '">sats</button></span>' +
      '<button type="button" id="btn-mix-max" class="secondary compact' +
      (formSweep ? " active" : "") +
      '" aria-pressed="' +
      (formSweep ? "true" : "false") +
      '">Max</button></span>' +
      '<span class="hint amount-equiv" id="mix-amount-equiv">' +
      esc(displaySats > 0 ? "= " + satsWithBtc(displaySats) : "Type an amount to see it in sats and BTC.") +
      '</span><span class="hint mix-minimum-hint" id="mix-minimum-hint">' +
      esc(mixMinimumHint(formSweep ? null : formSats || null, minMixSats, formSweep)) +
      "</span></label>" +
      '<input type="hidden" id="mix-amount-unit" value="' + esc(mixUnit) + '" />';
    body += "</div>";
    body +=
      '<p class="hint mix-amount-note" id="mix-amount-note">' +
      (formSweep
        ? "<strong>Max: mixes the whole pocket</strong> (amount shown is for display; the whole pocket is mixed). If it holds both cleaner coins and Needs care leftovers, only the cleaner coins are mixed, so the leftovers stay separate. Type an amount to mix a fixed amount instead."
        : "Enter an amount in BTC (or switch to sats), or press Max to mix the whole pocket. If it holds both cleaner coins and Needs care leftovers, only the cleaner coins are mixed, so the leftovers stay separate.") +
      "</p>";
    if (opts.groupNote) body += '<p class="hint mix-group-note" role="status">' + esc(opts.groupNote) + "</p>";
    const partialNote = preview && Array.isArray(preview.notes)
      ? preview.notes.find((n) => String(n).indexOf("Mixing the whole pocket cannot find enough makers") === 0)
      : null;
    if (partialNote) {
      body += '<p class="hint mix-partial-note" id="mix-partial-note">' + esc(partialNote) + "</p>";
    }
    const network =
      (opts && opts.network) ||
      (preview && preview.network) ||
      "";
    const minMakers = opts.minMakers != null ? Number(opts.minMakers) : mixMinCounterparties(network);
    const maxMakers = opts.maxMakers != null ? Number(opts.maxMakers) : 20;
    const maxPocket = mixPockets.length ? Math.max.apply(null, mixPockets.map(function (p) { return Number(p.mixdepth) || 0; })) : (opts.maxPocket != null ? Number(opts.maxPocket) : 4);
    if (mode === "expert") {
      body +=
        '<label class="mix-field expert-only">Makers (' + esc(minMakers) + '\u2013' + esc(maxMakers) + ', default 4) <input type="text" inputmode="numeric" autocomplete="off" id="mix-counterparties" data-min="' +
        esc(minMakers) +
        '" max="' + esc(maxMakers) + '" value="' +
        esc(formMakers) +
        '" /></label>';
      body +=
        '<p class="hint expert-only" id="mix-settings-maker-note">Starts from the Mix makers choice in Settings (default 4). More makers means a larger anonymity set but higher total fees and a slower fill; fewer is cheaper but weaker. You can change it here for this Mix.</p>';
    } else {
      body +=
        '<input type="hidden" id="mix-counterparties" value="' +
        esc(formMakers) +
        '" />';
      body +=
        '<p class="easy-rail-note">This Mix asks for <strong>' + esc(formMakers) + ' makers</strong> (Settings choice; default 4). More makers means stronger privacy but higher fees.</p>';
      if (opts.liveMakers != null && Number.isFinite(Number(opts.liveMakers)) &&
          Number(opts.liveMakers) > 0 && Number(opts.liveMakers) < Number(formMakers)) {
        body +=
          '<p class="privacy-warning mix-easy-makers-note" id="mix-easy-makers-note" role="status">' +
          "Only <strong>" + esc(opts.liveMakers) + "</strong> " +
          (Number(opts.liveMakers) === 1 ? "maker is" : "makers are") +
          " online right now, which is fewer than your chosen " + esc(formMakers) +
          " makers. You can wait for more makers, or lower the maker count in " +
          '<button type="button" id="btn-mix-open-settings-makers" class="linkish">Settings → Mix makers</button>' +
          " (or switch to Expert mode).</p>";
      }
      leftoverHtml =
        '<p class="hint leftover-mix-note">After Mix, leftover change stays in the source pocket and is marked <strong>Needs care</strong>. Prefer mixing those leftovers next (or spending them alone) — never combine them with cleaner coins in the next <span class="easy-only">pocket</span><span class="expert-only">mixdepth</span>.</p>';
    }
    body += "</div>";

    // 0.5.3: Up-front inline 5-confirmation notice for the selected source pocket.
    {
      const selPocket = mixPockets.find(function (p) {
        return Number(p && p.mixdepth) === Number(formMixdepth);
      });
      if (selPocket) {
        const selInc = pocketIncoming(selPocket);
        if (((selInc.incomingSats || 0) + (selInc.maturingSats || 0)) > 0 && !(selInc.mixReadySats > 0)) {
          const curConf = Math.max(0, Number(selInc.maturingMaxConf) || 0);
          body +=
            '<div class="privacy-warning mix-conf-notice" id="mix-conf-notice" role="status">' +
            "<strong>Coins in this pocket need " + MIX_MIN_CONFIRMATIONS +
            " confirmations before mixing</strong> (currently " +
            esc(String(curConf)) + "/" + MIX_MIN_CONFIRMATIONS +
            " confirmations). Wait for more blocks, then preview again." +
            "</div>";
        }
      }
    }
    const setupHtml = body; body = "";
    {
      const destMd = preview && preview.destination_mixdepth != null
        ? preview.destination_mixdepth
        : (Number(formMixdepth) >= maxPocket ? 0 : Number(formMixdepth) + 1);
      const obForSummary = (preview && preview.orderbook) || null;
      const makersAvail = obForSummary && obForSummary.available
        ? (obForSummary.matching_maker_count != null ? obForSummary.matching_maker_count : obForSummary.maker_count)
        : null;
      body += '<div class="mix-summary" id="mix-summary"><p><strong>' +
        (mode === "easy" ? "What will happen" : "Summary") + "</strong></p><ul>" +
        "<li>Mix <strong>" + esc(formSweep ? "the whole pocket" : displaySats > 0 ? satsWithBtc(displaySats) : "the amount you enter") +
        "</strong> from " + (mode === "expert" ? "Mixdepth " : "Pocket ") + esc(formMixdepth) + ".</li>" +
        "<li>Mixed coins land in " + (mode === "expert" ? "Mixdepth " : "Pocket ") + esc(destMd) +
        "; leftover change stays in the source " + (mode === "expert" ? "mixdepth" : "pocket") +
        " and is marked Needs care.</li>" +
        '<li>Asks for <strong id="mix-summary-makers">' + esc(formMakers) + " " + (Number(formMakers) === 1 ? "maker" : "makers") + "</strong>" +
        (makersAvail != null ? " — " + esc(makersAvail) + " usable makers available now" : "") + ".</li>" +
        "<li>" + (fees
          ? "Estimated maker fees are shown below, plus the Bitcoin network fee. This wallet charges 0."
          : "Press Preview fees to see estimated maker fees plus the network fee. This wallet charges 0.") +
        "</li></ul></div>";
    }
    if (Number(formMixdepth) >= maxPocket) {
      body += '<div class="privacy-warning mix-dest-warning" role="alert"><p><strong>Destination warning:</strong> mixing from the final pocket lands in Pocket 0, the unmixed deposit pocket, with unmixed/future-deposit coins.</p><label class="confirm"><input type="checkbox" id="mix-dest-ack"' + (opts.destAcked ? " checked" : "") + ' /> <span>I understand and want to Mix anyway.</span></label></div>';
    }
    const summaryHtml = body; body = "";
    let feeSummaryHtml = "";
    if (fees) {
      const feeAmount = Number(fees.amount_sats != null ? fees.amount_sats : preview.amount_sats) || 0;
      const effectiveAmount = feeAmount > 0 ? feeAmount : (displaySats > 0 ? displaySats : 0);
      const isSweepMix = !!(fees.is_sweep || preview.sweep || formSweep);
      const feeMakers = Number(fees.counterparties != null ? fees.counterparties : preview.counterparties) || Number(formMakers) || 4;
      const low = fees.illustrative_maker_fee_low_sats;
      const high = fees.illustrative_maker_fee_high_sats;
      const worstTotal = fees.worst_case_maker_fee_total_sats;
      const worstPerMaker = fees.worst_case_maker_fee_per_maker_sats;
      const destPocketNum = preview && preview.destination_mixdepth != null
        ? preview.destination_mixdepth
        : (Number(formMixdepth) >= maxPocket ? 0 : Number(formMixdepth) + 1);
      const destPocketLabel = (mode === "expert" ? "Mixdepth " : "Pocket ") + String(destPocketNum);

      {
        // One-line Easy fee summary from the same preview fields as the
        // receipt. The preview carries no network-fee sats figure (the
        // receipt says "paid separately"), so only quote one when a
        // future preview actually provides it — never invent a number.
        const netSats = fees.network_fee_sats != null ? fees.network_fee_sats
          : fees.miner_fee_sats != null ? fees.miner_fee_sats
          : fees.estimated_network_fee_sats != null ? fees.estimated_network_fee_sats : null;
        const makerText = low != null && high != null
          ? "~" + formatBtc(low) + "–" + formatBtc(high)
          : worstTotal != null ? "up to " + formatBtc(worstTotal) : "set by live offers";
        const receiveText = isSweepMix
          ? (effectiveAmount > 0 && worstTotal != null && effectiveAmount > Number(worstTotal)
              ? "~" + formatBtc(Math.max(0, effectiveAmount - Number(worstTotal))) +
                "–" + formatBtc(Math.max(0, effectiveAmount - (Number(low) || 0)))
              : "the whole pocket minus fees")
          : effectiveAmount > 0 ? formatBtc(effectiveAmount) : "the mix amount";
        feeSummaryHtml = '<p class="mix-fee-summary-line" role="status">Fees: maker ' +
          esc(makerText) + " + network " +
          (netSats != null ? "~" + esc(formatBtc(netSats)) : "fee paid separately") +
          " · you receive " + esc(receiveText) + " in " + esc(destPocketLabel) +
          ". This wallet charges 0.</p>";
      }
      body += '<div class="mix-fees mix-fee-card" id="mix-fee-preview" role="note">';
      body += '<div class="mix-fee-card-head">' +
        '<div><p class="mix-fee-card-title"><strong>Fee preview</strong></p>' +
        '<p class="mix-fee-card-sub">Review your estimated costs before confirming this Mix.</p></div>' +
        '<span class="mix-fee-badge">0 wallet fee</span>' +
        '</div>';

      body += '<dl class="mix-fee-receipt">';

      // Row 1: Amount to mix
      const amtPrimary = isSweepMix
        ? (effectiveAmount > 0 ? "Whole pocket (" + satsWithBtc(effectiveAmount) + ")" : "Whole pocket")
        : (effectiveAmount > 0 ? satsWithBtc(effectiveAmount) : "Entered amount");
      body += '<div class="mix-fee-row">' +
        '<dt><span class="mix-fee-label">Amount to mix</span>' +
        '<span class="mix-fee-note">From ' + esc((mode === "expert" ? "Mixdepth " : "Pocket ") + String(formMixdepth)) +
        ' into ' + esc(destPocketLabel) + '.</span></dt>' +
        '<dd class="mix-fee-val">' + esc(amtPrimary) + '</dd>' +
        '</div>';

      // Row 2: Maker fees (paid to mixing partners)
      let makerVal = "";
      let makerSub = "Paid to the " + String(feeMakers) + " JoinMarket mixing partners who mix with you — live offers set the exact fee.";
      if (effectiveAmount > 0 && low != null && high != null) {
        makerVal = "~" + (Number(low) || 0).toLocaleString("en-US") + "–" + formatSats(high);
      } else if (fees.summary) {
        makerVal = "Set by live offers";
        makerSub = groupNumbersInText(fees.summary);
      } else {
        makerVal = "Set by live offers";
      }
      body += '<div class="mix-fee-row">' +
        '<dt><span class="mix-fee-label">Maker fees (' + esc(String(feeMakers)) + ' mixing partners)</span>' +
        '<span class="mix-fee-note">' + esc(makerSub) + '</span></dt>' +
        '<dd class="mix-fee-val">' + esc(makerVal) + '</dd>' +
        '</div>';

      // Row 3: Hard worst-case maker fee cap (when known)
      if (worstTotal != null) {
        body += '<div class="mix-fee-row mix-worst-case-fee">' +
          '<dt><span class="mix-fee-label">Maximum maker fee cap</span>' +
          '<span class="mix-fee-note">Hard limit' +
          (worstPerMaker != null ? " (up to " + esc(formatSats(worstPerMaker)) + " per partner)" : "") +
          ' — the Mix will never pay more than this in maker fees.</span></dt>' +
          '<dd class="mix-fee-val"><strong>Up to ' + esc(satsWithBtc(worstTotal)) + '</strong></dd>' +
          '</div>';
      }

      // Row 4: Bitcoin network (miner) fee
      body += '<div class="mix-fee-row">' +
        '<dt><span class="mix-fee-label">Bitcoin network fee</span>' +
        '<span class="mix-fee-note">Standard miner fee for the CoinJoin transaction, set by current network rates.</span></dt>' +
        '<dd class="mix-fee-val mix-fee-val-muted">Paid separately</dd>' +
        '</div>';

      // Row 5: Project / operator fee
      body += '<div class="mix-fee-row">' +
        '<dt><span class="mix-fee-label">Project / operator fee</span>' +
        '<span class="mix-fee-note">Velum charges no fee for mixing.</span></dt>' +
        '<dd class="mix-fee-val">' + esc(formatSats(projectFee)) + '</dd>' +
        '</div>';

      // Row 6: Highlighted summary — what arrives in the next private pocket
      let arrivingVal = "";
      let arrivingNote = "";
      if (isSweepMix) {
        if (effectiveAmount > 0 && worstTotal != null && effectiveAmount > Number(worstTotal)) {
          const minAfterCap = Math.max(0, effectiveAmount - Number(worstTotal));
          const maxAfterLow = Math.max(minAfterCap, effectiveAmount - (Number(low) || 0));
          arrivingVal = "~" + satsWithBtc(minAfterCap) + (maxAfterLow > minAfterCap ? " – " + satsWithBtc(maxAfterLow) : "");
          arrivingNote = "Whole pocket minus maker and Bitcoin network fees (before miner fee).";
        } else {
          arrivingVal = "Whole pocket minus fees";
          arrivingNote = "Maker and Bitcoin network fees are deducted from the swept amount.";
        }
      } else if (effectiveAmount > 0) {
        arrivingVal = satsWithBtc(effectiveAmount);
        arrivingNote = "Full mix amount lands in " + destPocketLabel + "; fees come from your remaining change in " +
          (mode === "expert" ? "Mixdepth " : "Pocket ") + String(formMixdepth) + ".";
      } else {
        arrivingVal = "Exact mix amount";
        arrivingNote = "Fees are taken from your source " + (mode === "expert" ? "mixdepth" : "pocket") + " change.";
      }

      body += '<div class="mix-fee-row mix-fee-row-total">' +
        '<dt><span class="mix-fee-label">Estimated arriving in ' + esc(destPocketLabel) + '</span>' +
        '<span class="mix-fee-note">' + esc(arrivingNote) + '</span></dt>' +
        '<dd class="mix-fee-val mix-fee-val-accent">' + esc(arrivingVal) + '</dd>' +
        '</div>';

      body += '</dl>';

      if (fees.details && fees.details.length) {
        const extra = fees.details.filter(function (line) {
          return !/worst case/i.test(String(line)) &&
            !/charges 0|0 operator/i.test(String(line)) &&
            !/illustrative only/i.test(String(line)) &&
            !/miner fees are separate/i.test(String(line));
        });
        if (extra.length) {
          if (mode === "easy") {
            body += '<details class="mix-fee-extra"><summary>More fee notes</summary><ul class="mix-fee-details">';
            for (const line of extra) body += "<li>" + esc(groupNumbersInText(line)) + "</li>";
            body += "</ul></details>";
          } else {
            body += '<ul class="mix-fee-details">';
            for (const line of extra) body += "<li>" + esc(groupNumbersInText(line)) + "</li>";
            body += "</ul>";
          }
        }
      }
      body += "</div>";
    } else {
      body +=
        '<p class="hint">Press <em>Preview fees</em> to see a clear breakdown of maker fees, fee caps, and what arrives in your next private ' +
        (mode === "expert" ? "mixdepth" : "pocket") +
        ' before you confirm. Nothing is mixed until you confirm.</p>';
    }

    const feeHtml = body; body = "";
    const ob = (preview && preview.orderbook) || null;
    let techOpen = false;
    if (ob || preview) {
      body += mode === "easy"
        ? '<details class="technical-details" id="mix-technical-details"><summary>Technical details</summary>'
        : '<div class="technical-details technical-details-open" id="mix-technical-details"><p><strong>Technical details</strong></p>';
      techOpen = true;
    }
    if (ob) {
      body += '<div class="mix-orderbook" role="note">';
      body += "<p><strong>Live order book</strong></p>";
      body += '<p class="hint">' + esc(groupNumbersInText(ob.summary || "")) + "</p>";
      if (ob.details && ob.details.length) {
        const obExtra = ob.details.filter(function (line) {
          return !/project \/ operator fee/i.test(String(line));
        });
        if (obExtra.length) {
          body += '<ul class="mix-orderbook-details">';
          for (const line of obExtra) {
            body += "<li>" + esc(groupNumbersInText(line)) + "</li>";
          }
          body += "</ul>";
        }
      }
      if (
        ob.bonded_maker_count != null ||
        ob.bondless_maker_count != null ||
        ob.ignored_maker_count
      ) {
        body +=
          '<p class="hint mix-maker-composition">Usable makers: ' +
          esc(String(ob.bonded_maker_count || 0)) +
          " with fidelity bonds, " +
          esc(String(ob.bondless_maker_count || 0)) +
          " bondless" +
          (ob.ignored_maker_count
            ? "; " +
              esc(String(ob.ignored_maker_count)) +
              " ignored after rejecting authentication"
            : "") +
          ".</p>";
      }
      if (ob.offers && ob.offers.length) {
        body += '<details class="mix-orderbook-offers"><summary>Offer details (' +
          esc(String(ob.offers.length)) +
          " shown)</summary><ul>";
        for (const o of ob.offers) {
          const fee =
            o.estimated_fee_sats != null ? esc(formatSats(o.estimated_fee_sats)) + " est." : esc(o.cjfee_display || "");
          body +=
            "<li><code>" +
            esc(o.counterparty || "") +
            "</code> · " +
            esc(o.ordertype || "") +
            " · " +
            esc(formatSats(o.minsize)) +
            " – " +
            esc(formatSats(o.maxsize)) +
            " · " +
            fee +
            (o.has_bond ? " · bond" : "") +
            "</li>";
        }
        body += "</ul></details>";
      } else if (!ob.available) {
        body += '<p class="hint">No live offers to list (watcher unavailable or empty).</p>';
      }
      body +=
        '<p class="hint">Maker count is not auto-reduced when the book is thin.</p>';
      if (ob.available && ob.enough_makers === false) {
        body +=
          '<div class="privacy-warning mix-thin-book" role="alert" data-enough-makers="false">' +
          "<p><strong>Not enough usable makers</strong></p>" +
          '<p class="hint">' + esc(mixMakerShortfallText(ob, ob.requested_counterparties)) + "</p>" +
          "</div>";
      }
      body += "</div>";
    }

    if (preview) {
      body += '<div class="mix-preview-meta">';
      body +=
        '<p class="hint"><span class="easy-only">From pocket ' +
        esc(preview.source_mixdepth) +
        (preview.destination_mixdepth != null
          ? " → pocket " + esc(preview.destination_mixdepth)
          : "") +
        '</span><span class="expert-only">From Mixdepth ' +
        esc(preview.source_mixdepth) +
        (preview.destination_mixdepth != null
          ? " → Mixdepth " + esc(preview.destination_mixdepth)
          : "") +
        "</span></p>";
      body +=
        '<p class="hint"><span class="easy-only">' +
        esc(String(preview.destination_label || "").replace(/Mixdepths/g, "Pockets").replace(/Mixdepth/g, "Pocket").replace(/mixdepths/g, "pockets").replace(/mixdepth/g, "pocket")) +
        '</span><span class="expert-only">' +
        esc(preview.destination_label || "") +
        "</span></p>";
      if (preview.min_tries_remaining != null) {
        body +=
          '<p class="hint mix-podele-tries">Privacy-proof (PoDLE) tries remaining on the scarcest selected coin: <strong>' +
          esc(String(preview.min_tries_remaining)) +
          "</strong>.</p>";
      }
      if (preview.warnings && preview.warnings.length) {
        body += '<ul class="hygiene-warnings mix-preview-warnings">';
        preview.warnings.forEach(function (w) {
          body += "<li>" + esc(w) + "</li>";
        });
        body += "</ul>";
      }
      body += "</div>";
    }

    if (techOpen) body += mode === "easy" ? "</details>" : "</div>";
    const techHtml = body; body = "";
    // Status card: hidden while idle in Easy mode; shown while running or
    // just finished (until dismissed). Expert keeps the calm idle card.
    // While shown it stays one persistent node for in-place poll updates.
    const statusPhase = String((status && status.phase) || "idle").toLowerCase();
    const statusActive = isActiveMixPhase(statusPhase);
    const statusFinished = ["complete", "completed", "failed", "cancelled", "stopped", "unknown"]
      .indexOf(statusPhase) !== -1;
    const statusShown = mode === "expert" || statusActive ||
      (statusFinished && opts.statusDismissed !== true);
    body += '<section class="mix-section mix-section-status" aria-label="Mix status">' +
      '<h3 class="mix-section-title">Mix status</h3>' +
      renderMixStageAnimation(status, { mode: mode, route: mixLiveRoute(preview, status, mode) }).html;
    if (status && status.message) {
      const phase = status.phase || "idle";
      const cls =
        phase === "failed"
          ? "mix-status error"
          : phase === "complete"
            ? "mix-status ok"
            : "mix-status";
      body += '<div class="' + cls + '" id="mix-status-box">';
      const phaseLabel = mixPhaseLabel(phase);
      let statusText = phase === "failed" || phase === "Failed" ? clarifyMixFailure(status.message, status.error) : (status.message || "");
      const repeated = new RegExp("^" + phaseLabel.replace(/[.*+?^${}()|[\]\\]/g, "\\$&") + "\\s*[—–-]\\s*", "i");
      statusText = String(statusText).replace(repeated, "");
      body += "<p><strong>" + esc(phaseLabel) + "</strong> — " + esc(statusText) + "</p>";
      // Progress lives on the single global loading card. Repeating it here
      // showed "Mix is still working" twice while a Mix was running.
      if (status.run_id) body += '<p class="hint">run ' + esc(status.run_id) + "</p>";
      if (status.txid) {
        body +=
          '<p class="hint">txid ' + txidHtml(status.txid) + copyTxidHtml(status.txid) + "</p>" +
          '<p class="hint explorer-privacy-note">' + esc(EXPLORER_PRIVACY_NOTE) + "</p>";
      }
      if (
        status.error &&
        String(status.error).trim() &&
        String(status.error).trim() !== String(status.message || "").trim() &&
        String(statusText).trim() !== String(status.error).trim()
      ) {
        body += '<p class="hint">' + esc(status.error) + "</p>";
      }
      body += "</div>";
    }
    if (statusFinished && opts.statusDismissed !== true) {
      body += '<div class="row compact-row mix-status-dismiss-row">' +
        '<button type="button" class="secondary compact" data-action="mix-status-dismiss">Dismiss</button></div>';
    }
    body += "</section>"; // mix-section-status
    const statusHtml = statusShown ? body : ""; body = "";

    const thinBook =
      preview &&
      preview.orderbook &&
      preview.orderbook.available &&
      preview.orderbook.enough_makers === false;
    // Confirm Mix needs a successful fee preview for the settings currently in
    // the form. `opts.form` carries the live form values (after the user edits
    // amount / makers / mixdepth); when absent the form shows the preview.
    const previewShown = !!(preview && preview.fees);
    const previewCurrent =
      previewShown && mixPreviewMatchesSettings(preview, opts.form || null);
    // Disabled-reason gate. Preview/stale/thin-book/running keep their
    // established semantics; amount-below-minimum, maker-count ack,
    // empty password and in-flight join them when the caller actually
    // knows that state (opts.inFlight, opts.passwordPresent,
    // opts.privacyAck / form.privacyAck) so unknown state never
    // silently disables Confirm.
    const mixActive = statusActive;
    const ackKnown = opts.privacyAck != null || (form && form.privacyAck != null);
    const acked = !!(opts.privacyAck || (form && form.privacyAck));
    const passwordKnown = opts.passwordPresent != null ||
      (form && form.passwordPresent != null);
    const passwordPresent = !!(opts.passwordPresent || (form && form.passwordPresent));
    const typedSats = form && form.amount_sats != null ? Number(form.amount_sats) : 0;
    const belowMinimum = !formSweep && typedSats > 0 && minMixSats != null &&
      Number(minMixSats) > 0 && typedSats < Number(minMixSats);
    let confirmReason = "";
    if (opts.inFlight || opts.confirmInFlight) confirmReason = "in_flight";
    else if (mixActive) confirmReason = "mix_running";
    else if (belowMinimum) confirmReason = "amount_below_minimum";
    else if (!previewShown) confirmReason = "preview_required";
    else if (!previewCurrent) confirmReason = "preview_stale";
    else if (thinBook) confirmReason = "thin_orderbook";
    else if (Number(formMakers) !== 4 && ackKnown && !acked) confirmReason = "maker_ack_required";
    else if (passwordKnown && !passwordPresent) confirmReason = "password_required";
    const confirmEnabled = confirmReason === "";
    const obThin = preview && preview.orderbook;
    const makersFound = obThin && obThin.matching_maker_count != null
      ? obThin.matching_maker_count : obThin ? obThin.maker_count || 0 : 0;
    const confirmReasonText =
      confirmReason === "in_flight" ? "Starting your Mix…"
      : confirmReason === "mix_running" ? "A Mix is already running."
      : confirmReason === "amount_below_minimum"
        ? "Amount below minimum — makers currently accept from " +
          formatSats(minMixSats) + " (" + formatBtc(minMixSats) + ")."
      : confirmReason === "preview_required" ? "Press Preview fees first."
      : confirmReason === "preview_stale"
        ? "Settings changed since the preview — Confirm Mix will refresh the fee preview first, then ask you to confirm the updated fees."
      : confirmReason === "thin_orderbook"
        ? "Not enough makers right now (need " + String(formMakers) +
          ", found " + String(makersFound) + ")."
      : confirmReason === "maker_ack_required"
        ? "Tick the maker-count confirmation box above to confirm with " +
          String(formMakers) + " makers."
      : confirmReason === "password_required" ? "Enter your wallet password."
      : passwordKnown && passwordPresent ? "Ready to confirm."
      : Number(formMakers) !== 4 && !acked
        ? "Tick the confirmation box and enter your wallet password to confirm."
        : "Enter your wallet password to confirm.";
    const confirmTitle = confirmEnabled ? "" : confirmReasonText;
    let staleHtml = "";
    if (previewShown && !previewCurrent) {
      staleHtml =
        '<p class="hint mix-preview-stale" id="mix-preview-stale" role="status">Mix settings changed since the last fee preview. Confirm Mix will refresh the preview first — check the updated fees, then confirm again.</p>';
    }
    body += '<section class="mix-section mix-section-confirm" aria-label="Fee preview and confirmation">' +
      '<h3 class="mix-section-title">Confirm</h3>';
    // Req 9: warning + acknowledgement directly beside the password.
    body += renderMixMakerWarning(formMakers, mode, acked);
    body += staleHtml;
    // Password and Confirm side by side, reason directly under Confirm.
    body += '<div class="mix-confirm-row">' +
      '<label class="mix-field mix-field-password mix-password-field">Wallet password (for this Mix only — not stored) <input type="password" id="mix-password" autocomplete="off" /></label>' +
      '<div class="mix-confirm-action">' +
      '<button type="button" id="btn-mix-start"' +
      (confirmEnabled
        ? ""
        : ' disabled aria-disabled="true" title="' + esc(confirmTitle) + '"') +
      ' data-confirm-reason="' + esc(confirmReason) +
      '" aria-describedby="mix-confirm-reason">Confirm Mix</button>' +
      '<p class="hint confirm-reason" id="mix-confirm-reason" role="status">' +
      esc(confirmReasonText) + "</p>" +
      "</div></div>";
    body += '<div class="row compact-row mix-actions">';
    body += '<button type="button" id="btn-mix-preview" class="secondary">Preview fees</button>';
    // Stop / Check status: always in Expert; in Easy only while a Mix is
    // running or has just finished (same rule as the status card).
    if (mode === "expert" || statusShown) {
      body += '<button type="button" id="btn-mix-status" class="secondary">Check status</button>';
      body += '<button type="button" id="btn-mix-stop" class="secondary">Stop</button>';
    }
    body += '<button type="button" id="btn-mix-close" class="secondary">Close</button>';
    body += "</div>";
    body += '<div id="mix-error" role="alert"></div>';
    body += "</section>"; // mix-section-confirm
    const confirmHtml = body; body = "";

    if (mode === "expert") {
      // Full technical detail stays visible, in the established order.
      body = headHtml + explainerHtml + stepsHtml + pocketsHtml +
        setupHtml + summaryHtml + feeHtml + "</section>" +
        techHtml + statusHtml + confirmHtml;
    } else {
      // Lean Easy order: pocket + amount, one fee summary line after
      // preview, then password + Confirm. Explainers, steps, "What
      // will happen", every pocket and the fee receipt fold into one
      // compact disclosure; technical details keep their own.
      const learnMoreHtml =
        '<details class="mix-learn-more"><summary>How Mix works</summary>' +
        explainerHtml + stepsHtml + summaryHtml + leftoverHtml +
        pocketsHtml + feeHtml + "</details>";
      body = headHtml +
        '<p class="hint mix-explainer-short">Mix combines your coins with other people\'s in one CoinJoin to protect your financial privacy and improve Bitcoin fungibility. Mixed coins land in the next pocket — keep pockets apart afterwards.</p>' +
        statusHtml +
        setupHtml + (fees ? feeSummaryHtml : feeHtml) + "</section>" +
        confirmHtml + learnMoreHtml + techHtml;
    }
    body += "</div>";
    return {
      html: body,
      open: true,
      projectFeeSats: projectFee,
      mode: mode,
      confirmEnabled: confirmEnabled,
      confirmReason: confirmReason,
      confirmReasonText: confirmReasonText,
      statusShown: statusShown,
      statusPhase: statusPhase,
      previewCurrent: previewCurrent,
      thinBook: !!thinBook,
      amountUnit: mixUnit,
      minMixSats: minMixSats,
    };
  }

  /**
   * Opt-in Maker (Offer liquidity) panel — dark brown/copper, not a SaaS template.
   * Easy: Offer / Stop + plain status. Expert: denser fee fields with privacy ack when defaults change.
   * status: MakerStatusView | null. explainer: string.
   */
  /** Plain-English one-line summary of the current offer settings. */
  function makerSummary(cur, eligibleSats) {
    cur = cur || {};
    const minsize = Number(cur.minsize) || 0;
    const absFee = Number(cur.cjfee_a) || 0;
    const rel = Number(cur.cjfee_r) || 0;
    const upTo =
      eligibleSats != null && Number(eligibleSats) > 0
        ? "You offer up to <strong>" + esc(formatBtc(Number(eligibleSats))) + "</strong> (" +
          esc(formatSats(Number(eligibleSats))) + ") "
        : "You offer your coins ";
    let earn;
    if (String(cur.ordertype) === "absoffer") {
      earn = "and earn <strong>" + esc(formatSats(absFee)) + "</strong> per mix";
    } else {
      const pct = rel > 0 ? String(Math.round(rel * 100000) / 1000) : "0";
      earn =
        "and earn about <strong>" + esc(pct) + "%</strong> of each mix" +
        (absFee > 0 ? " (minimum fee " + esc(formatSats(absFee)) + ")" : "");
    }
    return (
      upTo + "for other people's mixes " + earn +
      ", for mixes of at least <strong>" + esc(satsWithBtc(minsize)) + "</strong>. " +
      "Coins stay under your control; stop anytime."
    );
  }

  function renderMakerPanel(status, opts) {
    opts = opts || {};
    const open = !!opts.open;
    const mode = String(opts.mode || "easy").toLowerCase() === "expert" ? "expert" : "easy";
    const explainer =
      opts.explainer ||
      "Offer liquidity (Maker) is optional. Earn maker fees while coins stay under your control. Never auto-starts on unlock.";
    if (!open && !(status && status.phase && status.phase !== "idle")) {
      return { html: "", open: false, mode: mode, offering: false };
    }
    const phase = status && status.phase ? String(status.phase) : "idle";
    const offering = !!(status && status.offering) || phase === "offering" || phase === "starting";
    const offer = (status && status.offer) || null;
    const defaults = {
      txfee: "0",
      cjfee_a: "500",
      cjfee_r: "0.00002",
      ordertype: "reloffer",
      minsize: "100000",
    };
    const cur = {
      txfee: offer && offer.txfee != null ? String(offer.txfee) : defaults.txfee,
      cjfee_a: offer && offer.cjfee_a != null ? String(offer.cjfee_a) : defaults.cjfee_a,
      cjfee_r: offer && offer.cjfee_r != null ? String(offer.cjfee_r) : defaults.cjfee_r,
      ordertype: offer && offer.ordertype != null ? String(offer.ordertype) : defaults.ordertype,
      minsize: offer && offer.minsize != null ? String(offer.minsize) : defaults.minsize,
    };

    const markArt =
      root.BrandArt && typeof root.BrandArt.makerMark === "function"
        ? root.BrandArt.makerMark(22)
        : '<svg class="maker-mark-svg" width="22" height="22" viewBox="0 0 32 32" fill="none" aria-hidden="true"><path d="M16 4.5 L26.5 16 L16 27.5 L5.5 16 Z" stroke="currentColor" stroke-width="1.55" fill="color-mix(in srgb, currentColor 12%, transparent)"/><circle cx="16" cy="16" r="2" fill="currentColor"/></svg>';
    const motifArt =
      root.BrandArt && typeof root.BrandArt.makerMotif === "function"
        ? root.BrandArt.makerMotif()
        : "";
    let body = "";
    body += '<div class="maker-panel" id="maker-panel" data-mode="' + esc(mode) + '">';
    body += '<div class="maker-panel-head">';
    body += '<span class="maker-mark" aria-hidden="true">' + markArt + "</span>";
    body += "<div>";
    body += '<p class="maker-title"><strong>Offer liquidity — Maker</strong></p>';
    body += '<p class="hint maker-kicker">Opt-in · same wallet · session only</p>';
    body += "</div>";
    if (motifArt) {
      body += '<div class="maker-motif-wrap" aria-hidden="true">' + motifArt + "</div>";
    }
    body += "</div>";
    const eligibleMatch = String((status && status.message) || "").match(/Eligible confirmed balance:\s*(\d+)\s*sats/i);
    const eligibleSats = eligibleMatch ? Number(eligibleMatch[1]) : null;
    body +=
      '<p class="maker-summary" id="maker-summary"' +
      (eligibleSats != null ? ' data-eligible-sats="' + esc(String(eligibleSats)) + '"' : "") +
      ">" + makerSummary(cur, eligibleSats) + "</p>";
    body +=
      '<p class="hint maker-never-auto">Mix stays the primary privacy action. Offering never starts when you unlock or launch — only when you press Offer.</p>';
    body +=
      '<details class="maker-explainer-details"><summary>How offering works and the trade-offs</summary>' +
      '<p class="hint maker-explainer">' + esc(explainer) + "</p></details>";

    if (mode === "easy") {
      body +=
        '<div class="maker-defaults-card" role="note">' +
        "<p><strong>Safe defaults</strong></p>" +
        '<p class="hint">Relative fee <code>0.00002</code> (0.002%) · minimum size <strong>100,000 sats</strong> (0.00100000 BTC) · txfee contribution <code>0</code>. Expert mode can adjust fee settings without weakening privacy defaults.</p>' +
        "</div>";
    } else {
      body += '<div class="maker-form expert-only"><div class="maker-fields">';
      body +=
        '<label class="mix-field">Order type <select id="maker-ordertype">' +
        '<option value="reloffer"' +
        (cur.ordertype === "reloffer" ? " selected" : "") +
        ">reloffer (relative)</option>" +
        '<option value="absoffer"' +
        (cur.ordertype === "absoffer" ? " selected" : "") +
        ">absoffer (absolute)</option>" +
        "</select></label>";
      body +=
        '<label class="mix-field">Relative fee (cjfee_r) <input type="text" inputmode="decimal" id="maker-cjfee-r" value="' +
        esc(cur.cjfee_r) +
        '" /></label>';
      body +=
        '<label class="mix-field">Absolute fee sats (cjfee_a) <input type="number" id="maker-cjfee-a" min="1" value="' +
        esc(cur.cjfee_a) +
        '" /></label>';
      body +=
        '<label class="mix-field">Minimum size (sats) <input type="number" id="maker-minsize" min="1" value="' +
        esc(cur.minsize) +
        '" /></label>';
      body += "</div>";
      body += '<input type="hidden" id="maker-txfee" value="0" />';
      body +=
        '<div class="privacy-warning" id="maker-fee-warning" role="status">' +
        "<p><strong>Privacy &amp; safety</strong></p>" +
        '<p class="hint">Changing fee or minsize away from JoinMarket defaults can make your offers stand out or get filtered. Zero-fee offers are refused. Txfee contribution stays 0.</p>' +
        '<label class="confirm"><input type="checkbox" id="maker-privacy-ack" /> I understand custom maker settings can weaken privacy or earnings and still want to Offer.</label>' +
        "</div>";
      body += "</div>";
    }

    body +=
      '<label class="mix-field mix-field-password maker-password-field">Wallet password (for this Offer only — not stored) <input type="password" id="maker-password" autocomplete="off" /></label>';

    if (status && status.message) {
      let cls = "maker-status";
      if (phase === "failed") cls += " error";
      else if (phase === "offering") cls += " ok";
      // The preview message repeats the full explainer and offer summary;
      // both are already shown above, so keep only the short status.
      let statusMsg = String(status.message);
      if (explainer && statusMsg.indexOf(explainer) !== -1) {
        statusMsg = statusMsg.replace(explainer, "").trim();
      }
      statusMsg = statusMsg.replace(/^Offer preview:\s*/i, "");
      if (offer && offer.summary && statusMsg.indexOf(offer.summary) !== -1) {
        statusMsg = statusMsg.replace(offer.summary + ".", "").replace(offer.summary, "").trim();
      }
      statusMsg = groupNumbersInText(statusMsg);
      const phaseLabel =
        phase === "idle" ? "Not offering" :
        phase === "offering" ? "Offering" :
        phase === "starting" ? "Starting" :
        phase === "stopping" ? "Stopping" :
        phase === "failed" ? "Failed" : phase;
      body += '<div class="' + cls + '" id="maker-status-box" role="status">';
      body += "<p><strong>" + esc(phaseLabel) + "</strong>" + (statusMsg ? " — " + esc(statusMsg) : "") + "</p>";
      if (status.error && String(status.error) !== String(status.message)) {
        body += '<p class="hint">' + esc(groupNumbersInText(status.error)) + "</p>";
      }
      body += "</div>";
    }

    body += '<div class="row compact-row maker-actions">';
    if (!offering || phase === "failed" || phase === "idle") {
      body += '<button type="button" id="btn-maker-start">Offer liquidity</button>';
    }
    body +=
      '<button type="button" id="btn-maker-status" class="secondary">Check status</button>';
    if (offering || phase === "offering" || phase === "starting" || phase === "stopping") {
      body += '<button type="button" id="btn-maker-stop" class="secondary">Stop offering</button>';
    }
    body += '<button type="button" id="btn-maker-close" class="secondary">Close</button>';
    body += "</div>";
    body += '<div id="maker-error"></div>';
    body += "</div>";
    return {
      html: body,
      open: true,
      mode: mode,
      offering: !!offering,
      phase: phase,
    };
  }

  function readMakerOverridesFromDom(root) {
    root = root || (typeof document !== "undefined" ? document : null);
    if (!root || !root.getElementById) {
      return { overrides: null, custom: false };
    }
    const ordertypeEl = root.getElementById("maker-ordertype");
    if (!ordertypeEl) {
      return { overrides: null, custom: false };
    }
    const overrides = {
      txfee: "0",
      cjfee_a: String((root.getElementById("maker-cjfee-a") || {}).value || "500"),
      cjfee_r: String((root.getElementById("maker-cjfee-r") || {}).value || "0.00002"),
      ordertype: String(ordertypeEl.value || "reloffer"),
      minsize: String((root.getElementById("maker-minsize") || {}).value || "100000"),
    };
    const custom =
      overrides.cjfee_a !== "500" ||
      overrides.cjfee_r !== "0.00002" ||
      overrides.ordertype !== "reloffer" ||
      overrides.minsize !== "100000";
    return { overrides: overrides, custom: custom };
  }

  function navItems() {
    return [
      { id: "dashboard", label: "Wallet" },
      { id: "mix", label: "Mix" },
      { id: "mixdepths", label: "Coins" },
      { id: "orderbook", label: "Orderbook" },
      { id: "maker", label: "Maker" },
      { id: "history", label: "History" },
      { id: "settings", label: "Settings" },
    ];
  }

  const DashboardView = {
    esc: esc,
    formatSats: formatSats,
    formatBtc: formatBtc,
    truncateAddress: truncateAddress,
    hygieneBadge: hygieneBadge,
    renderMixdepthSummaries: renderMixdepthSummaries,
    renderBalanceCard: renderBalanceCard,
    syncStatusSaysSynced: syncStatusSaysSynced,
    homePolicyHint: homePolicyHint,
    pocketStatus: pocketStatus,
    satsWithBtc: satsWithBtc,
    groupNumbersInText: groupNumbersInText,
    activityKind: activityKind,
    renderActivityEmpty: renderActivityEmpty,
    renderActivityList: renderActivityList,
    renderSendPanel: renderSendPanel,
    analyzeSendPrivacy: analyzeSendPrivacy,
    renderSendPrivacyHints: renderSendPrivacyHints,
    destinationPlaceholder: destinationPlaceholder,
    mixPhaseLabel: mixPhaseLabel,
    clarifyMixFailure: clarifyMixFailure,
    mixMakerShortfallText: mixMakerShortfallText,
    renderSendDryRunPanel: renderSendDryRunPanel,
    renderMixPanel: renderMixPanel,
    mixMinCounterparties: mixMinCounterparties,
    mixPreviewSettings: mixPreviewSettings,
    mixPreviewMatchesSettings: mixPreviewMatchesSettings,
    renderMakerPanel: renderMakerPanel,
    makerSummary: makerSummary,
    readMakerOverridesFromDom: readMakerOverridesFromDom,
    renderLoadingBar: renderLoadingBar,
    formatEta: formatEta,
    scanProgressState: scanProgressState,
    renderSyncPillProgress: renderSyncPillProgress,
    activityTypeBadge: activityTypeBadge,
    sortActivityItems: sortActivityItems,
    pocketIncoming: pocketIncoming,
    pocketsWithIncoming: pocketsWithIncoming,
    renderPocketSummary: renderPocketSummary,
    pocketOptionLabel: pocketOptionLabel,
    renderFeeSelector: renderFeeSelector,
    resolveSendFee: resolveSendFee,
    renderBroadcastModal: renderBroadcastModal,
    MIX_STAGES: MIX_STAGES,
    mixStageState: mixStageState,
    renderMixPipeline: renderMixPipeline,
    renderMixStageAnimation: renderMixStageAnimation,
    mixFormatElapsed: mixFormatElapsed,
    renderMixMakerWarning: renderMixMakerWarning,
    formatElapsed: formatElapsed,
    loadingKind: loadingKind,
    isActiveMixPhase: isActiveMixPhase,
    servicesAreReady: servicesAreReady,
    navItems: navItems,
    isValidTxid: isValidTxid,
    txidHtml: txidHtml,
    confirmationLabel: confirmationLabel,
    formatAmount: formatAmount,
    smallestMakerMinimum: smallestMakerMinimum,
    mixMinimumHint: mixMinimumHint,
  };

  if (typeof module !== "undefined" && module.exports) {
    module.exports = DashboardView;
  }
  root.DashboardView = DashboardView;
})(typeof globalThis !== "undefined" ? globalThis : this);

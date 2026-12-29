/**
 * Plain-language blocking error guide for Mix, Auto-Mix, and Send.
 *
 * Turns raw JoinMarket / wallet-core error strings into a calm, one-line
 * beginner explanation with a one-click fix button where possible, tucking
 * the raw error string under a collapsible "Technical details" disclosure.
 * Works identically in Easy and Expert Mode.
 */
(function (root, factory) {
  if (typeof module === "object" && module.exports) {
    module.exports = factory();
  } else {
    root.ErrorGuide = factory();
  }
})(typeof globalThis !== "undefined" ? globalThis : this, function () {
  "use strict";

  function esc(s) {
    return String(s == null ? "" : s)
      .replace(/&/g, "&amp;")
      .replace(/</g, "&lt;")
      .replace(/>/g, "&gt;")
      .replace(/"/g, "&quot;")
      .replace(/'/g, "&#39;");
  }

  /**
   * Classify a blocking error into calm plain language and an optional
   * one-click fix action.
   *
   * @param {string|object} err  Raw error string or GuiError object ({code, message})
   * @param {object} [ctx]       Optional context: { area: "mix"|"automix"|"send", mixdepth: number }
   */
  function explainBlockingError(err, ctx) {
    ctx = ctx || {};
    var code = "";
    var raw = "";
    if (err && typeof err === "object") {
      code = String(err.code || "").trim().toUpperCase();
      raw = String(err.message || err.error || "").trim();
    } else {
      raw = String(err || "").trim();
    }
    var lower = raw.toLowerCase();
    var md = ctx.mixdepth != null && isFinite(Number(ctx.mixdepth)) ? Number(ctx.mixdepth) : null;

    // 1. PoDLE commitments exhausted -> one-click Refresh coins
    if (
      code === "PODLE_EXHAUSTED" ||
      lower.indexOf("podle") !== -1 ||
      lower.indexOf("fresh podle commitment") !== -1 ||
      lower.indexOf("used all mix attempts") !== -1 ||
      lower.indexOf("need a quick refresh") !== -1
    ) {
      return {
        kind: "podle_exhausted",
        headline: "Coins need a quick refresh",
        explanation: "These coins have used up their mix attempts and need a quick refresh before they can mix again.",
        actionKind: "refresh-coins",
        actionLabel: "Refresh coins",
        mixdepth: md,
        rawError: raw,
      };
    }

    // 2. Waiting for confirmations (fewer than 5 confs)
    if (
      code === "PODLE_LOW_CONFIRMATIONS" ||
      lower.indexOf("confirmations") !== -1 ||
      lower.indexOf("utxo_age") !== -1 ||
      lower.indexOf("unconfirmed") !== -1 ||
      lower.indexOf("no confirmed spendable") !== -1
    ) {
      var confMatch = raw.match(/(\d+)\s*of\s*(\d+)/i);
      var confText = confMatch
        ? "Waiting for confirmations (" + confMatch[1] + " of " + confMatch[2] + ") before these coins can mix."
        : "Your coins need 5 confirmations before they can mix. Check back in a few minutes.";
      return {
        kind: "low_confirmations",
        headline: "Waiting for confirmations",
        explanation: confText,
        actionKind: "wait-confirmations",
        actionLabel: "Check confirmations",
        mixdepth: md,
        rawError: raw,
      };
    }

    // 3. Coin too small (< 20% of mix amount)
    if (
      code === "PODLE_TOO_SMALL" ||
      lower.indexOf("20% of the mix") !== -1 ||
      lower.indexOf("too small for this mix") !== -1
    ) {
      return {
        kind: "too_small",
        headline: "Coins are too small for this mix amount",
        explanation: "Each coin needs to be at least 20% of the mix amount. Try a smaller amount, or refresh coins to combine them.",
        actionKind: "refresh-coins",
        actionLabel: "Refresh coins",
        mixdepth: md,
        rawError: raw,
      };
    }

    // 4. Same-pocket Send blocked -> point user to Refresh coins
    if (
      code === "DESTINATION_NOT_SEPARATED" ||
      lower.indexOf("same privacy pocket") !== -1 ||
      lower.indexOf("sending back into the same pocket") !== -1
    ) {
      return {
        kind: "same_pocket_send",
        headline: "Normal sends stay separate from the same pocket",
        explanation: "Normal sends can't go back into the same pocket. If you're resetting coins so they can mix again, use Refresh coins instead.",
        actionKind: "refresh-coins",
        actionLabel: "Refresh coins",
        mixdepth: md,
        rawError: raw,
      };
    }

    // 5. Not enough makers / order book shortfall
    if (
      lower.indexOf("maker") !== -1 &&
      (lower.indexOf("not enough") !== -1 ||
        lower.indexOf("insufficient") !== -1 ||
        lower.indexOf("fewer than") !== -1 ||
        lower.indexOf("shortfall") !== -1 ||
        lower.indexOf("no eligible offers") !== -1 ||
        lower.indexOf("counterpart") !== -1)
    ) {
      return {
        kind: "few_makers",
        headline: "Not enough makers online right now",
        explanation: "Fewer makers are available for this amount right now. You can try fewer makers or a smaller amount.",
        actionKind: ctx.area === "automix" ? "try-again" : "fewer-makers",
        actionLabel: ctx.area === "automix" ? "Try again" : "Try fewer makers",
        mixdepth: md,
        rawError: raw,
      };
    }

    // 6. Background service / Tor / daemon offline
    if (
      lower.indexOf("not responding") !== -1 ||
      lower.indexOf("not running") !== -1 ||
      lower.indexOf("connection refused") !== -1 ||
      lower.indexOf("tor") !== -1 && (lower.indexOf("bootstrap") !== -1 || lower.indexOf("offline") !== -1 || lower.indexOf("down") !== -1) ||
      lower.indexOf("backend") !== -1 && lower.indexOf("unavailable") !== -1
    ) {
      return {
        kind: "service_offline",
        headline: "Background services are reconnecting",
        explanation: "Tor or the local wallet service isn't ready yet. Give it a moment or click Reconnect.",
        actionKind: "reconnect",
        actionLabel: "Reconnect",
        mixdepth: md,
        rawError: raw,
      };
    }

    // 7. Generic calm fallback
    return {
      kind: "generic",
      headline: ctx.area === "send" ? "This send couldn't go through yet"
        : ctx.area === "automix" ? "Auto-Mix paused on a problem"
        : "This mix couldn't start yet",
      explanation: "No funds were moved. Check the details below or try again in a moment.",
      actionKind: ctx.area === "automix" ? "try-again" : null,
      actionLabel: ctx.area === "automix" ? "Try again" : null,
      mixdepth: md,
      rawError: raw,
    };
  }

  /**
   * Render a calm, beginner-friendly blocking-error box with an optional
   * one-click fix button and a collapsed Technical details disclosure.
   */
  function renderBlockingErrorHtml(err, ctx) {
    var info = explainBlockingError(err, ctx);
    if (!info.rawError) return "";
    var area = (ctx && ctx.area) || "mix";
    var mdAttr = info.mixdepth != null ? ' data-mixdepth="' + esc(info.mixdepth) + '"' : "";
    var btnHtml = info.actionKind && info.actionLabel
      ? '<div class="error-guide-actions">' +
        '<button type="button" class="secondary compact btn-error-fix"' +
        ' data-error-fix="' + esc(info.actionKind) + '"' +
        ' data-error-area="' + esc(area) + '"' + mdAttr + ">" +
        esc(info.actionLabel) + "</button></div>"
      : "";
    return '<div class="error-guide-card" role="status" data-error-kind="' + esc(info.kind) + '">' +
      '<p class="error-guide-text"><strong>' + esc(info.headline) + ":</strong> " +
      esc(info.explanation) + "</p>" +
      btnHtml +
      '<details class="error-tech-details"><summary>Technical details</summary>' +
      '<p class="hint mono error-tech-raw"><code>' + esc(info.rawError) + "</code></p></details>" +
      "</div>";
  }

  return {
    explainBlockingError: explainBlockingError,
    renderBlockingErrorHtml: renderBlockingErrorHtml,
  };
});

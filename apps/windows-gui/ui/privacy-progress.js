/**
 * Privacy progress: an approximate, sats-weighted guide to how much of the
 * confirmed balance sits in mixed pockets versus unmixed or leftover coins.
 *
 * Pure functions over the coin-list payload — no DOM, no Tauri IPC, no
 * network. Loaded by app.js / coins-view.js in the WebView and by Node tests.
 *
 * Honesty rules:
 * - This is progress, not an anonymity measurement. An anonymity set depends
 *   on makers, amounts, timing, and the adversary; none of that is claimed.
 * - Coin rows carry no CoinJoin provenance, so pocket + chain is a proxy:
 *   external coins in Pockets 1-4 are treated as coins in mixed pockets.
 * - Only confirmed coins count. Unsynced / empty / unconfirmed-only wallets
 *   get no percentage at all rather than a fake 0%.
 */
(function (root) {
  "use strict";

  var WEIGHTS = { 0: 0, 1: 0.7, 2: 0.85, 3: 0.95, 4: 1.0 };
  var BUCKETS = [
    { key: "well", label: "Well-mixed", detail: "Pockets 2-4, external" },
    { key: "mixed", label: "Mixed once", detail: "Pocket 1, external" },
    { key: "leftover", label: "Leftover / needs care", detail: "Change chain, any pocket" },
    { key: "unmixed", label: "Unmixed", detail: "Pocket 0, external" },
  ];

  function esc(s) {
    return String(s == null ? "" : s)
      .replace(/&/g, "&amp;")
      .replace(/</g, "&lt;")
      .replace(/>/g, "&gt;")
      .replace(/"/g, "&quot;")
      .replace(/'/g, "&#39;");
  }

  function formatSats(n) {
    return (Number(n) || 0).toLocaleString("en-US") + " sats";
  }

  function bucketKey(mixdepth, coin) {
    if (String((coin && coin.chain) || "receive").toLowerCase() === "change") return "leftover";
    var md = Number(mixdepth) || 0;
    if (md >= 2) return "well";
    if (md === 1) return "mixed";
    return "unmixed";
  }

  function coinWeight(mixdepth, coin) {
    if (String((coin && coin.chain) || "receive").toLowerCase() === "change") return 0;
    var md = Math.min(4, Math.max(0, Number(mixdepth) || 0));
    var w = WEIGHTS[md];
    if (coin && coin.address_reused) w *= 0.5;
    return w;
  }

  function emptyBuckets() {
    return BUCKETS.map(function (b) {
      return { key: b.key, label: b.label, detail: b.detail, sats: 0, count: 0, weightedSats: 0, share: 0, effectiveWeight: 0 };
    });
  }

  function tally(mixdepths) {
    var buckets = emptyBuckets();
    var byKey = {};
    buckets.forEach(function (b) { byKey[b.key] = b; });
    var confirmed = 0, unconfirmed = 0, unconfirmedCount = 0, frozen = 0, coinCount = 0, weighted = 0;
    (mixdepths || []).forEach(function (md) {
      ((md && md.coins) || []).forEach(function (c) {
        var sats = Math.max(0, Number(c && c.value_sats) || 0);
        if (!sats) return;
        coinCount += 1;
        if (!(Number(c.confirmations) > 0)) {
          unconfirmed += sats;
          unconfirmedCount += 1;
          return;
        }
        confirmed += sats;
        if (c.frozen) frozen += sats;
        var w = coinWeight(md.mixdepth, c);
        var b = byKey[bucketKey(md.mixdepth, c)];
        b.sats += sats;
        b.count += 1;
        b.weightedSats += sats * w;
        weighted += sats * w;
      });
    });
    buckets.forEach(function (b) {
      b.share = confirmed > 0 ? (b.sats / confirmed) * 100 : 0;
      b.effectiveWeight = b.sats > 0 ? b.weightedSats / b.sats : 0;
    });
    return {
      buckets: buckets,
      confirmedSats: confirmed,
      unconfirmedSats: unconfirmed,
      unconfirmedCount: unconfirmedCount,
      frozenSats: frozen,
      coinCount: coinCount,
      weightedSats: weighted,
      exactPercent: confirmed > 0 ? (weighted / confirmed) * 100 : null,
    };
  }

  /** Score a whole coin-list view ({synced, mixdepths}). */
  function score(view) {
    var t = tally(view && view.mixdepths);
    var state;
    if (!view || view.synced === false) state = "unsynced";
    else if (t.coinCount === 0) state = "empty";
    else if (t.confirmedSats === 0) state = "waiting";
    else state = "ready";
    t.state = state;
    t.percent = state === "ready" ? Math.round(t.exactPercent) : null;
    return t;
  }

  /** Score one pocket ({mixdepth, coins}) for its mini-bar. */
  function scorePocket(md) {
    var t = tally(md ? [md] : []);
    t.state = t.confirmedSats > 0 ? "ready" : t.coinCount > 0 ? "waiting" : "empty";
    t.percent = t.state === "ready" ? Math.round(t.exactPercent) : null;
    return t;
  }

  function barHtml(t, mini) {
    var label;
    if (t.state === "ready") {
      label = "Privacy progress about " + t.percent + " percent. " +
        t.buckets.filter(function (b) { return b.sats > 0; })
          .map(function (b) { return b.label + " " + Math.round(b.share) + " percent"; })
          .join(", ") + ".";
    } else if (t.state === "waiting") label = "Privacy progress: waiting for coins to confirm.";
    else if (t.state === "unsynced") label = "Privacy progress: sync to see your progress.";
    else label = "Privacy progress: no coins yet.";
    var segs = "";
    var hasBar = t.state === "ready" || (!mini && t.state === "waiting" && t.unconfirmedSats > 0);
    if (t.state === "ready") {
      var totalBarSats = !mini && t.unconfirmedSats > 0
        ? (t.confirmedSats + t.unconfirmedSats)
        : t.confirmedSats;
      segs = t.buckets.filter(function (b) { return b.sats > 0; }).map(function (b) {
        var w = totalBarSats > 0 ? (b.sats / totalBarSats) * 100 : b.share;
        return '<span class="pp-seg pp-seg-' + b.key + '" style="width:' + w.toFixed(2) + '%"></span>';
      }).join("");
      if (!mini && t.unconfirmedSats > 0 && totalBarSats > 0) {
        var uw = (t.unconfirmedSats / totalBarSats) * 100;
        segs += '<span class="pp-seg pp-seg-confirming" style="width:' + uw.toFixed(2) + '%"></span>';
      }
    } else if (!mini && t.state === "waiting" && t.unconfirmedSats > 0) {
      segs = '<span class="pp-seg pp-seg-confirming" style="width:100%"></span>';
    }
    return '<div class="pp-bar' + (mini ? " pp-bar-mini" : "") + (hasBar ? "" : " pp-bar-empty") +
      '" role="img" aria-label="' + esc(label) + '">' + segs + "</div>";
  }

  function nextStep(t) {
    var byKey = {};
    t.buckets.forEach(function (b) { byKey[b.key] = b; });
    var lead;
    if (t.percent >= 90) lead = "Almost all of your confirmed bitcoin has been through multiple mixes.";
    else if (t.percent >= 50) lead = "Most of your confirmed bitcoin has been mixed.";
    else if (t.percent > 0) lead = "Some of your bitcoin has been mixed; the rest is still linkable.";
    else lead = "None of your confirmed bitcoin has been mixed yet.";
    var step;
    if (byKey.unmixed.sats >= byKey.leftover.sats && byKey.unmixed.sats > 0) {
      step = "Next step: Mix from Pocket 0 to move coins into a mixed pocket.";
    } else if (byKey.leftover.sats > 0) {
      step = "Next step: Mix a leftover again on its own, or spend it alone — never combine it with mixed coins.";
    } else if (byKey.mixed.sats > 0) {
      step = "Next step: Mix again to deepen privacy, and keep each pocket separate when you spend.";
    } else {
      step = "Keep each privacy pocket separate when you spend.";
    }
    return lead + " " + step;
  }

  var INFO_EASY =
    "Privacy progress is an approximate guide, not a guarantee. It estimates how much of " +
    "your confirmed bitcoin sits in mixed pockets versus unmixed or leftover coins. Real " +
    "privacy also depends on how you mix and spend — keep pockets separate and never " +
    "combine leftover coins with mixed ones.";
  var INFO_EXPERT =
    "Weights: Pocket 0 external 0, change chain (any pocket) 0, Pocket 1 external 0.70, " +
    "Pocket 2 0.85, Pocket 3 0.95, Pocket 4 1.00; address-reused coins count at half " +
    "weight. Sats-weighted over confirmed coins only; unconfirmed coins are excluded. " +
    "Coin rows carry no CoinJoin provenance, so pocket and chain are a proxy — read this " +
    "as coins in mixed pockets, not proven CoinJoin outputs.";

  /** Dashboard component replacing the old privacy status line. */
  function renderDashboard(view, mode) {
    var expert = mode === "expert";
    var t = score(view);
    var head = '<div class="pp-head"><span class="pp-label">Privacy progress</span>';
    if (t.state === "ready") head += '<span class="pp-percent">~' + t.percent + "%</span>";
    head += '<details class="pp-info"><summary aria-label="About privacy progress" title="About privacy progress">i</summary>' +
      '<div class="pp-info-panel"><p>' + esc(INFO_EASY) + "</p>" +
      (expert ? "<p>" + esc(INFO_EXPERT) + "</p>" : "") + "</div></details></div>";
    var body;
    if (t.state === "unsynced") {
      body = '<p class="pp-note">Sync your wallet to see your privacy progress. Unmixed coins stay more linkable.</p>';
    } else if (t.state === "empty") {
      body = '<p class="pp-note">No coins yet. Next step: Receive your first bitcoin into Pocket 0, then Mix it for privacy.</p>';
    } else if (t.state === "waiting") {
      body = '<p class="pp-note">Waiting to confirm — progress appears once your coins are confirmed.</p>';
    } else {
      body = '<p class="pp-note">' + esc(nextStep(t)) + "</p>";
      if (t.unconfirmedSats > 0) {
        body += '<p class="pp-note pp-waiting">' + esc(formatSats(t.unconfirmedSats)) +
          " waiting to confirm (not counted yet).</p>";
      }
      if (expert) {
        body += '<ul class="pp-legend">' + t.buckets.map(function (b) {
          return '<li><span class="pp-swatch pp-seg-' + b.key + '" aria-hidden="true"></span>' +
            esc(b.label) + " <strong>" + esc(formatSats(b.sats)) + "</strong> (" +
            Math.round(b.share) + "%)</li>";
        }).join("") +
        (t.unconfirmedSats > 0
          ? '<li><span class="pp-swatch pp-seg-confirming" aria-hidden="true"></span>Confirming <strong>' +
            esc(formatSats(t.unconfirmedSats)) + "</strong></li>"
          : "") +
        "</ul>";
        if (t.frozenSats > 0) {
          body += '<p class="pp-note pp-waiting">Includes ' + esc(formatSats(t.frozenSats)) +
            " frozen (counted by pocket; freezing does not change privacy).</p>";
        }
      } else {
        var privSats = 0, unmixSats = 0, leftSats = 0;
        t.buckets.forEach(function (b) {
          if (b.key === "well" || b.key === "mixed") privSats += b.sats;
          else if (b.key === "leftover") leftSats += b.sats;
          else unmixSats += b.sats;
        });
        var compactItems = [
          '<li><span class="pp-swatch pp-seg-well" aria-hidden="true"></span>Private <strong>' + esc(formatSats(privSats)) + "</strong></li>",
        ];
        if (t.unconfirmedSats > 0 || leftSats > 0) {
          compactItems.push(
            '<li><span class="pp-swatch pp-seg-confirming" aria-hidden="true"></span>' +
            (t.unconfirmedSats > 0 ? "Confirming" : "Leftover") + " <strong>" +
            esc(formatSats(t.unconfirmedSats > 0 ? t.unconfirmedSats : leftSats)) + "</strong></li>"
          );
        }
        compactItems.push(
          '<li><span class="pp-swatch pp-seg-unmixed" aria-hidden="true"></span>Unmixed <strong>' + esc(formatSats(unmixSats)) + "</strong></li>"
        );
        body += '<ul class="pp-legend pp-legend-compact">' + compactItems.join("") + "</ul>";
      }
    }
    return { html: '<div class="privacy-progress">' + head + barHtml(t, false) + body + "</div>", score: t };
  }

  /** 4px per-pocket mini-bar for the Coins column headers. */
  function renderMiniBar(md) {
    var t = scorePocket(md);
    return { html: barHtml(t, true), score: t };
  }

  /** Expert breakdown table: every input needed to recompute the headline. */
  function renderExpertBreakdown(view) {
    var t = score(view);
    if (t.state !== "ready") return { html: "", score: t };
    var rows = t.buckets.map(function (b) {
      return "<tr><td><span class=\"pp-swatch pp-seg-" + b.key + "\" aria-hidden=\"true\"></span>" +
        esc(b.label) + ' <span class="hint">(' + esc(b.detail) + ")</span></td><td>" +
        esc(formatSats(b.sats)) + "</td><td>" + Math.round(b.share) + "%</td><td>" + b.count +
        "</td><td>" + b.effectiveWeight.toFixed(2) + "</td></tr>";
    }).join("");
    var html = '<details class="pp-breakdown"><summary>Privacy progress breakdown (~' + t.percent +
      '% of ' + esc(formatSats(t.confirmedSats)) + ' confirmed)</summary>' +
      '<table class="pp-table"><thead><tr><th>Bucket</th><th>Sats</th><th>Share</th><th>Coins</th><th>Weight</th></tr></thead>' +
      "<tbody>" + rows + "</tbody></table>" +
      '<p class="hint">' + esc(INFO_EXPERT) +
      (t.unconfirmedSats > 0 ? " Excludes " + esc(formatSats(t.unconfirmedSats)) + " unconfirmed." : "") +
      (t.frozenSats > 0 ? " Includes " + esc(formatSats(t.frozenSats)) + " frozen, counted by pocket." : "") +
      "</p></details>";
    return { html: html, score: t };
  }

  var PrivacyProgress = {
    WEIGHTS: WEIGHTS,
    BUCKETS: BUCKETS,
    coinWeight: coinWeight,
    bucketKey: bucketKey,
    score: score,
    scorePocket: scorePocket,
    renderDashboard: renderDashboard,
    renderMiniBar: renderMiniBar,
    renderExpertBreakdown: renderExpertBreakdown,
  };

  if (typeof module !== "undefined" && module.exports) {
    module.exports = PrivacyProgress;
  }
  root.PrivacyProgress = PrivacyProgress;
})(typeof globalThis !== "undefined" ? globalThis : this);

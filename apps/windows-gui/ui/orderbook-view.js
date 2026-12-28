/**
 * Orderbook tab helpers — browse live JoinMarket maker offers.
 *
 * Pure functions over the browse_orderbook Tauri payload. No DOM, no IPC.
 * Same localhost book as Mix Preview; never invents offers.
 * Easy: summary cards + short guided list. Expert: denser full table.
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

  function formatSats(n) {
    const v = Number(n) || 0;
    return v.toLocaleString("en-US") + " sats";
  }

  function formatBtc(n) {
    const v = Number(n) || 0;
    return (v / 1e8).toFixed(8) + " BTC";
  }

  function shortMaker(id) {
    const a = String(id || "");
    if (a.length <= 14) return a;
    return a.slice(0, 6) + "…" + a.slice(-4);
  }

  function sourceLabel(source) {
    const s = String(source || "");
    if (s === "watcher") return "Local watcher";
    if (s === "jm_proxy") return "Local JoinMarket proxy";
    return "Unavailable";
  }

  function normalizeMode(mode) {
    const m = String(mode || "").toLowerCase();
    return m === "expert" ? "expert" : "easy";
  }

  function easyOfferLimit() {
    return 5;
  }

  function card(label, value, hint) {
    return (
      '<div class="orderbook-card">' +
      '<p class="ob-card-label">' +
      esc(label) +
      "</p>" +
      '<p class="ob-card-value">' +
      value +
      "</p>" +
      '<p class="ob-card-hint">' +
      esc(hint || "") +
      "</p>" +
      "</div>"
    );
  }


  /** "Updated 14:03:22" local time from a ms timestamp; "" when unknown. */
  function formatUpdatedTime(ts) {
    const n = Number(ts);
    if (!Number.isFinite(n) || n <= 0) return "";
    const d = new Date(n);
    const pad = (v) => String(v).padStart(2, "0");
    return "Updated " + pad(d.getHours()) + ":" + pad(d.getMinutes()) + ":" + pad(d.getSeconds());
  }

  /**
   * Refresh controls (Req 12): always rendered and wireable via
   * data-action="refresh-orderbook" (delegated) as well as the existing
   * #btn-refresh-orderbook id. opts: { refreshing, lastUpdatedAt,
   * refreshError }.
   */
  function renderRefreshControls(opts) {
    opts = opts || {};
    const refreshing = !!opts.refreshing;
    let body = '<div class="orderbook-head-actions">';
    body += '<button type="button" id="btn-refresh-orderbook" data-action="refresh-orderbook"' +
      (refreshing ? ' disabled aria-disabled="true" aria-busy="true"' : "") + ">" +
      (refreshing
        ? '<span class="refresh-spinner" aria-hidden="true"></span> Refreshing…'
        : "Refresh") +
      "</button>";
    const updated = formatUpdatedTime(opts.lastUpdatedAt);
    if (updated && !refreshing) {
      body += '<span class="hint orderbook-updated" id="orderbook-updated" role="status">' +
        esc(updated) + "</span>";
    }
    if (opts.refreshError) {
      body += '<span class="form-error orderbook-refresh-error" id="orderbook-refresh-error" role="alert">' +
        esc(opts.refreshError) + "</span>";
    }
    body += "</div>";
    return body;
  }

  function renderHead(view, opts) {
    let body = '<div class="orderbook-head">';
    body += "<div>";
    // Single heading line so "Live liquidity / Order book" does not wrap beside Refresh.
    const headline = view.headline || "Live liquidity order book";
    body += '<h2 class="section-title">' + esc(headline) + "</h2>";
    body += '<p class="hint">' + esc(view.detail || "") + "</p>";
    body += "</div>";
    body += renderRefreshControls(opts);
    body += "</div>";
    return body;
  }

  function renderSummaryCards(view, available) {
    let body = '<div class="orderbook-cards" role="group" aria-label="Order book summary">';
    body += card(
      "Makers",
      available ? String(view.maker_count || 0) : "—",
      available
        ? String(view.offer_count || 0) + " listed offers" +
          (view.bonded_offer_count ? " · " + view.bonded_offer_count + " bonded" : "")
        : "Online counterparties"
    );
    body += card(
      "Fee range",
      esc(view.fee_range_display || "—"),
      available ? "Maker fees from listed offers" : "When the book is ready"
    );
    const cap =
      available && view.listed_capacity_sats
        ? formatBtc(view.listed_capacity_sats)
        : "—";
    body += card(
      "Listed capacity",
      cap,
      available && view.listed_capacity_sats
        ? formatSats(view.listed_capacity_sats) + " · largest offer per maker, summed"
        : "Largest offer per maker, summed"
    );
    body += card(
      "Project fee",
      formatSats(view.project_fee_sats != null ? view.project_fee_sats : 0),
      "This wallet charges nothing on top of maker fees"
    );
    body += "</div>";
    return body;
  }

  function renderMeta(view) {
    // One source line only; bonded count and project fee live in the cards.
    const hint = String(view.updated_hint || "");
    const line = hint || sourceLabel(view.source) + " (loopback only)";
    return '<p class="hint orderbook-meta">' + esc(line) + "</p>";
  }

  function offerSizeRange(offers) {
    let min = null, max = null;
    (Array.isArray(offers) ? offers : []).forEach(function (o) {
      const lo = Number(o && o.minsize), hi = Number(o && o.maxsize);
      if (Number.isFinite(lo) && lo > 0 && (min == null || lo < min)) min = lo;
      if (Number.isFinite(hi) && hi > 0 && (max == null || hi > max)) max = hi;
    });
    return { min: min, max: max };
  }

  function renderEasySummary(view) {
    const range = offerSizeRange(view.offers);
    let body = '<div class="card quiet-card orderbook-easy-summary">';
    body += "<p><strong>What is the order book?</strong></p>";
    body += '<p class="hint">Makers publish offers here saying how much they will mix and what fee they charge. ' +
      "When you Mix, Velum picks makers from this list for you — you do not choose them yourself.</p>";
    body += '<ul class="ob-easy-facts">';
    body += "<li><strong>" + esc(String(view.maker_count || 0)) + " makers online</strong> (" +
      esc(String(view.offer_count || 0)) + " offers)</li>";
    body += "<li>Typical maker fees: <strong>" + esc(view.fee_range_display || "—") + "</strong></li>";
    if (range.min != null) {
      body += "<li>Smallest amount a maker accepts: <strong>" + esc(formatSats(range.min)) +
        "</strong> (" + esc(formatBtc(range.min)) + ")</li>";
    }
    if (range.max != null) {
      body += "<li>Largest amount a maker accepts: <strong>" + esc(formatSats(range.max)) +
        "</strong> (" + esc(formatBtc(range.max)) + ")</li>";
    }
    body += "<li>Last update: " + esc(view.updated_hint || sourceLabel(view.source)) + "</li>";
    body += "</ul></div>";
    return body;
  }

  function renderEasyOffers(offers, offerCount) {
    const limit = easyOfferLimit();
    const shown = offers.slice(0, limit);
    let body = '<div class="card quiet-card orderbook-easy-card">';
    body += '<div class="card-head"><h3 class="section-title">Top offers</h3>';
    body +=
      '<span class="hint">' +
      esc(String(shown.length)) +
      (offerCount > shown.length ? " of " + esc(String(offerCount)) : "") +
      " shown</span></div>";
    body += '<p class="easy-rail-note easy-only">Guided view — open Expert mode in Settings for the full fee and bond table.</p>';
    body += '<ul class="orderbook-easy-list" aria-label="Top maker offers">';
    for (const o of shown) {
      body += "<li>";
      body +=
        '<div><code class="ob-maker" title="' +
        esc(o.counterparty || "") +
        '">' +
        esc(shortMaker(o.counterparty)) +
        "</code>" +
        '<div class="hint">' +
        esc(o.offer_kind || o.ordertype || "Offer") +
        (o.has_bond ? " · bonded" : "") +
        "</div></div>";
      body +=
        '<div class="hint ob-size">' +
        esc(formatSats(o.minsize)) +
        " – " +
        esc(formatSats(o.maxsize)) +
        "</div>";
      body += '<div class="ob-easy-fee">' + esc(o.fee_display || "—") + "</div>";
      body += "</li>";
    }
    body += "</ul>";
    body +=
      '<p class="hint">View only — Confirm Mix on the Mix tab still chooses counterparties. Maker count is never auto-reduced from this list.</p>';
    body += "</div>";
    return body;
  }

  function renderExpertTable(offers, offerCount, sort) {
    let body = '<div class="card quiet-card orderbook-table-card orderbook-dense">';
    body += '<div class="card-head"><h3 class="section-title">All offers</h3>';
    body +=
      '<span class="hint">' +
      esc(String(offers.length)) +
      (offerCount > offers.length ? " of " + esc(String(offerCount)) : "") +
      " shown</span></div>";
    body += '<div class="orderbook-table-wrap">';
    body += '<table class="orderbook-table orderbook-table-expert" aria-label="Maker offers (Expert)">';
    const sortBtn = (key, label) => {
      const active = sort && sort.key === key;
      const dir = active && sort.dir === "desc" ? "desc" : "asc";
      return '<th scope="col" aria-sort="' +
        (active ? (dir === "asc" ? "ascending" : "descending") : "none") +
        '"><button type="button" class="linkish ob-sort' + (active ? " active" : "") +
        '" data-dir="' + dir + '" data-sort="' + key + '">' + label +
        (active ? ' <span aria-hidden="true">' + (dir === "asc" ? "↑" : "↓") + "</span>" : "") +
        "</button></th>";
    };
    body +=
      "<thead><tr>" +
      '<th scope="col">Maker</th>' +
      '<th scope="col">Kind</th>' +
      '<th scope="col">JM type</th>' +
      sortBtn("minsize", "Min") +
      sortBtn("maxsize", "Max") +
      '<th scope="col">Fee</th>' +
      sortBtn("bond", "Bond") +
      "</tr></thead><tbody>";
    for (const o of offers) {
      body += "<tr>";
      body +=
        '<td><code class="ob-maker" title="' +
        esc(o.counterparty || "") +
        '">' +
        esc(o.counterparty || "") +
        '</code> <button type="button" class="secondary compact btn-copy" data-copy="' +
        esc(o.counterparty || "") +
        '" aria-label="Copy maker id">Copy</button></td>';
      body += "<td>" + esc(o.offer_kind || "Offer") + "</td>";
      body += '<td><code class="ob-raw-type">' + esc(o.ordertype || "—") + "</code></td>";
      body += '<td class="ob-size" data-minsize="' + esc(String(Number(o.minsize) || 0)) + '">' + esc(formatSats(o.minsize)) + "</td>";
      body += '<td class="ob-size" data-maxsize="' + esc(String(Number(o.maxsize) || 0)) + '">' + esc(formatSats(o.maxsize)) + "</td>";
      body += '<td class="ob-fee">' + esc(o.fee_display || "") + "</td>";
      body +=
        "<td>" +
        (o.has_bond
          ? '<span class="hygiene-badge hygiene-good" data-bond="1" title="Fidelity bond present">Yes</span>'
          : '<span class="hint" data-bond="0">No</span>') +
        "</td>";
      body += "</tr>";
    }
    body += "</tbody></table></div>";
    body +=
      '<p class="hint">Expert table includes fee and bond columns. View only — Confirm Mix on the Mix tab still chooses counterparties. Maker count is never auto-reduced from this list.</p>';
    body += "</div>";
    return body;
  }

  /**
   * Summary cards + Easy list or Expert table (or calm empty / unavailable states).
   * @param {object|null} view OrderbookBrowseView from browse_orderbook
   * @param {object} [opts]
   * @param {string} [opts.mode] "easy" | "expert"
   */
  function renderOrderbook(view, opts) {
    opts = opts || {};
    const mode = normalizeMode(opts.mode);
    if (!view) {
      const emptyArt =
        root.BrandArt && typeof root.BrandArt.emptyOrderbook === "function"
          ? root.BrandArt.emptyOrderbook()
          : "";
      return {
        html:
          '<div class="orderbook-panel" id="orderbook-panel" data-mode="' +
          esc(mode) +
          '">' +
          renderHead({ headline: "Live liquidity order book", detail: "" }, opts) +
          '<div class="orderbook-empty card quiet-card">' +
          emptyArt +
          "<p><strong>Order book</strong></p>" +
          '<p class="hint">Press Refresh to load live maker offers from this device (localhost after Tor).</p>' +
          "</div></div>",
        available: false,
        mode: mode,
      };
    }

    const available = !!view.available;
    const sort = opts.sort && opts.sort.key
      ? { key: String(opts.sort.key), dir: opts.sort.dir === "desc" ? "desc" : "asc" }
      : null;
    let body =
      '<div class="orderbook-panel" id="orderbook-panel" data-mode="' + esc(mode) + '"' +
      (sort
        ? ' data-sort-key="' + esc(sort.key) + '" data-sort-dir="' + esc(sort.dir) + '"'
        : "") +
      ">";
    body += renderHead(view, opts);
    body += renderSummaryCards(view, available);
    body += renderMeta(view);
    if (mode === "easy" && (!available || !view.offers || !view.offers.length)) {
      body += '<div class="card quiet-card orderbook-easy-summary"><p><strong>What is the order book?</strong></p>' +
        '<p class="hint">Makers publish offers here saying how much they will mix and what fee they charge. ' +
        "When you Mix, Velum picks makers from this list for you.</p>" +
        '<p class="hint">Last update: ' + esc(view.updated_hint || sourceLabel(view.source)) + "</p></div>";
    }

    const emptyArt =
      root.BrandArt && typeof root.BrandArt.emptyOrderbook === "function"
        ? root.BrandArt.emptyOrderbook()
        : "";
    if (!available) {
      body +=
        '<div class="orderbook-empty card quiet-card" role="status">' +
        emptyArt +
        "<p><strong>Waiting for the local book</strong></p>" +
        '<p class="hint">Tor and the order-book watcher start automatically with the wallet. ' +
        "This screen stays empty until they are ready — nothing is invented here.</p>" +
        '<p class="hint">Mix still uses your chosen maker count (default 4) and does not auto-reduce when the book is thin.</p>' +
        "</div>";
    } else if (!view.offers || !view.offers.length) {
      body +=
        '<div class="orderbook-empty card quiet-card" role="status">' +
        emptyArt +
        "<p><strong>No offers to list</strong></p>" +
        '<p class="hint">The book responded but has no maker offers right now. Try Refresh in a bit, or open Mix when liquidity returns.</p>' +
        "</div>";
    } else if (mode === "expert") {
      body += renderExpertTable(view.offers, view.offer_count || view.offers.length, sort);
    } else {
      body += renderEasySummary(view);
      body += renderEasyOffers(view.offers, view.offer_count || view.offers.length);
    }

    body += "</div>";
    return {
      html: body, available: available, mode: mode,
      refreshing: !!opts.refreshing,
      lastUpdatedAt: opts.lastUpdatedAt || null,
      sort: sort,
    };
  }

  const OrderbookView = {
    esc: esc,
    formatSats: formatSats,
    formatBtc: formatBtc,
    shortMaker: shortMaker,
    sourceLabel: sourceLabel,
    normalizeMode: normalizeMode,
    easyOfferLimit: easyOfferLimit,
    renderOrderbook: renderOrderbook,
    renderRefreshControls: renderRefreshControls,
    formatUpdatedTime: formatUpdatedTime,
    offerSizeRange: offerSizeRange,
    renderEasySummary: renderEasySummary,
  };

  if (typeof module !== "undefined" && module.exports) {
    module.exports = OrderbookView;
  }
  root.OrderbookView = OrderbookView;
})(typeof globalThis !== "undefined" ? globalThis : this);

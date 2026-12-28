/**
 * Dedicated History tab (Req 14): full incoming / outgoing / Mix ledger.
 *
 * Pure render + filter/sort helpers over the recent_activity payload —
 * no DOM, no Tauri IPC. Rows carry data-context-menu="activity" and a
 * visible "..." button (data-action="open-context-menu") so the
 * coordinator can wire ContextMenu.attachContextMenus once. Filter
 * chips, search, and sort headers emit data-action hooks; the
 * coordinator owns state and re-renders.
 *
 * Activity items carry a timestamp from a local broadcast, the local
 * Neutrino block header, or the persisted time Velum first saw a live
 * transaction (timestamp / time / block_time, unix seconds or ISO).
 * Dates are never invented for historical transactions.
 * Otherwise the row shows its block height or waiting state, and the
 * default order is unconfirmed first, then newest block first.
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

  function formatSats(n) {
    return (Number(n) || 0).toLocaleString("en-US") + " sats";
  }

  function formatBtc(n) {
    return ((Number(n) || 0) / 1e8).toFixed(8) + " BTC";
  }

  function confirmationLabel(confirmations) {
    var n = Math.max(0, Math.floor(Number(confirmations) || 0));
    if (n === 0) return "0 confirmations · waiting";
    if (n === 1) return "1 confirmation";
    return n.toLocaleString("en-US") + " confirmations";
  }

  /**
   * Type classification shared with the Wallet activity list (Req 8):
   * colour is always paired with an icon glyph and a text label.
   */
  function historyType(direction) {
    var d = String(direction || "").toLowerCase();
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
      return { id: "transfer", label: "Internal transfer", title: "Internal transfer between pockets", sign: "⇄", tone: "mix", icon: "⇄" };
    }
    if (d === "bond" || d === "fidelity_bond") {
      return { id: "outgoing", label: "Fidelity bond", title: "Fidelity bond funding", sign: "−", tone: "out", icon: "◆" };
    }
    return { id: "other", label: "Activity", title: "Activity", sign: "", tone: "other", icon: "•" };
  }

  function itemTimestamp(item) {
    if (!item) return null;
    var raw = item.timestamp != null ? item.timestamp
      : item.time != null ? item.time
      : item.block_time != null ? item.block_time
      : item.created_at != null ? item.created_at : null;
    if (raw == null || raw === "") return null;
    if (typeof raw === "number" || /^\d+$/.test(String(raw))) {
      var n = Number(raw);
      if (!(n > 0)) return null;
      return n > 1e12 ? n : n * 1000;
    }
    var t = Date.parse(String(raw));
    return Number.isFinite(t) ? t : null;
  }

  function isPending(item) {
    if (!item) return false;
    if (item.confirmations != null) return Number(item.confirmations) === 0;
    if (item.confirmed != null) return !item.confirmed;
    return /unconfirmed|waiting|pending/i.test(String(item.status || ""));
  }

  var FILTERS = [
    { id: "all", label: "All" },
    { id: "incoming", label: "Incoming" },
    { id: "outgoing", label: "Outgoing" },
    { id: "mix", label: "Mix" },
    { id: "pending", label: "Pending" },
  ];

  function normalizeFilter(filter) {
    var f = String(filter || "all").toLowerCase();
    for (var i = 0; i < FILTERS.length; i++) {
      if (FILTERS[i].id === f) return f;
    }
    return "all";
  }

  function itemMatchesQuery(item, query) {
    var q = String(query || "").trim().toLowerCase();
    if (!q) return true;
    var hay = [
      item && item.txid,
      item && item.label,
      item && item.address,
      item && Array.isArray(item.addresses) ? item.addresses.join(" ") : "",
      item && item.amount_sats != null ? String(item.amount_sats) : "",
      item && item.amount_sats != null ? formatBtc(item.amount_sats) : "",
      historyType(item && item.direction).label,
    ].join(" ").toLowerCase();
    return hay.indexOf(q) !== -1;
  }

  function filterHistoryItems(items, opts) {
    opts = opts || {};
    var filter = normalizeFilter(opts.filter);
    return (Array.isArray(items) ? items : []).filter(function (item) {
      if (filter === "pending") {
        if (!isPending(item)) return false;
      } else if (filter !== "all") {
        var id = historyType(item && item.direction).id;
        // Internal transfers remain visible in the existing Outgoing filter,
        // as well as under All and Pending.
        if (id !== filter && !(filter === "outgoing" && id === "transfer")) return false;
      }
      return itemMatchesQuery(item, opts.query);
    });
  }

  var SORT_KEYS = ["date", "type", "amount", "status"];

  function normalizeSort(sort) {
    sort = sort || {};
    var key = SORT_KEYS.indexOf(String(sort.key || "date")) !== -1
      ? String(sort.key || "date") : "date";
    var dir = String(sort.dir || "desc").toLowerCase() === "asc" ? "asc" : "desc";
    return { key: key, dir: dir };
  }

  /** Newest first by default: pending, then highest block / latest time. */
  function sortHistoryItems(items, sort) {
    var s = normalizeSort(sort);
    var mul = s.dir === "asc" ? 1 : -1;
    return (Array.isArray(items) ? items : []).slice().sort(function (a, b) {
      var cmp = 0;
      if (s.key === "amount") {
        cmp = (Number(a.amount_sats) || 0) - (Number(b.amount_sats) || 0);
      } else if (s.key === "type") {
        cmp = historyType(a.direction).label.localeCompare(historyType(b.direction).label);
      } else if (s.key === "status") {
        cmp = (Number(a.confirmations) || 0) - (Number(b.confirmations) || 0);
      } else {
        var ta = itemTimestamp(a), tb = itemTimestamp(b);
        if (ta != null && tb != null) cmp = ta - tb;
        else if (ta != null) cmp = 1;
        else if (tb != null) cmp = -1;
        else {
          var pa = isPending(a) ? 1 : 0, pb = isPending(b) ? 1 : 0;
          cmp = pa !== pb ? pa - pb
            : (Number(a.height) || 0) - (Number(b.height) || 0);
        }
      }
      if (cmp === 0) {
        cmp = String(a.txid || "").localeCompare(String(b.txid || ""));
      }
      return cmp * mul;
    });
  }

  function dateLabel(ts, now) {
    if (ts == null) return "";
    var d = new Date(ts);
    var ref = new Date(now != null ? now : Date.now());
    var sameDay = d.getFullYear() === ref.getFullYear() &&
      d.getMonth() === ref.getMonth() && d.getDate() === ref.getDate();
    var yesterday = new Date(ref.getFullYear(), ref.getMonth(), ref.getDate() - 1);
    var isYesterday = d.getFullYear() === yesterday.getFullYear() &&
      d.getMonth() === yesterday.getMonth() && d.getDate() === yesterday.getDate();
    var time = d.toLocaleTimeString("en-GB", { hour: "2-digit", minute: "2-digit" });
    if (sameDay) return "Today · " + time;
    if (isYesterday) return "Yesterday · " + time;
    return d.toLocaleDateString("en-GB", { day: "numeric", month: "short", year: "numeric" }) +
      " · " + time;
  }

  function dateGroupLabel(ts, now) {
    if (ts == null) return "Earlier";
    var label = dateLabel(ts, now);
    if (label.indexOf("Today") === 0) return "Today";
    if (label.indexOf("Yesterday") === 0) return "Yesterday";
    return new Date(ts).toLocaleDateString("en-GB",
      { day: "numeric", month: "long", year: "numeric" });
  }

  function typeBadgeHtml(item) {
    var type = historyType(item && item.direction);
    return '<span class="tx-type-badge tx-type-' + esc(type.id) + '">' +
      '<span class="tx-type-icon" aria-hidden="true">' + esc(type.icon) + "</span> " +
      esc(type.label) + "</span>";
  }

  function statusPillHtml(item) {
    var pending = isPending(item);
    var conf = item && item.confirmations != null
      ? Math.max(0, Math.floor(Number(item.confirmations) || 0))
      : pending ? 0 : null;
    var label = conf != null ? confirmationLabel(conf)
      : pending ? "Waiting to confirm" : "Confirmed";
    return '<span class="status-pill ' +
      (pending ? "status-pending" : "status-confirmed") + '">' + esc(label) + "</span>";
  }

  function shortTxid(txid) {
    var t = String(txid || "");
    return t.length > 12 ? t.slice(0, 8) + "…" + t.slice(-4) : t;
  }

  function txidHtml(txid, label) {
    var t = String(txid || "");
    var shown = label != null ? String(label) : t;
    if (!isValidTxid(t)) return '<code class="txid-plain">' + esc(shown) + "</code>";
    return '<button type="button" class="linkish txid-link" data-open-txid="' + esc(t) +
      '" title="Open in block explorer. ' + esc(EXPLORER_PRIVACY_NOTE) +
      '" aria-label="Open transaction ' + esc(t) + ' in block explorer">' +
      esc(shown) + "</button>";
  }

  function pocketLabel(item, mode) {
    var mds = item && Array.isArray(item.mixdepths) ? item.mixdepths : [];
    if (!mds.length) return "—";
    return mds.map(function (md) {
      return (mode === "expert" ? "Mixdepth " : "Pocket ") + String(md);
    }).join(", ");
  }

  /**
   * Full History panel. opts: { items|view, mode, filter, query, sort,
   * now, unit }. Returns { html, itemCount, shownCount, filter, sort }.
   */
  function renderHistory(opts) {
    opts = opts || {};
    var view = opts.view || {};
    var items = Array.isArray(opts.items) ? opts.items
      : Array.isArray(view.items) ? view.items : [];
    var mode = String(opts.mode || "easy").toLowerCase() === "expert" ? "expert" : "easy";
    var filter = normalizeFilter(opts.filter);
    var query = String(opts.query || "");
    var sort = normalizeSort(opts.sort);
    var amountsHidden = !!opts.amountsHidden;
    var hasPending = items.some(isPending);
    var shown = sortHistoryItems(filterHistoryItems(items, { filter: filter, query: query }), sort);

    var html = '<div class="history-panel" id="history-panel" data-mode="' + esc(mode) + '">';
    html += '<div class="history-head"><h2 class="section-title">History</h2>' +
      '<p class="hint">Every incoming, outgoing, and Mix transfer in this wallet. ' +
      "Right-click a row (or use its … button) for actions.</p></div>";

    html += '<div class="history-toolbar">';
    html += '<div class="history-filters" role="group" aria-label="Filter history">';
    FILTERS.forEach(function (f) {
      if (f.id === "pending" && !hasPending && filter !== "pending") return;
      var on = f.id === filter;
      html += '<button type="button" class="history-filter-chip' + (on ? " active" : "") +
        '" data-action="history-filter" data-filter="' + esc(f.id) + '"' +
        ' aria-pressed="' + (on ? "true" : "false") + '">' + esc(f.label) + "</button>";
    });
    html += "</div>";
    html += '<label class="history-search"><span class="sr-only">Search history</span>' +
      '<input type="search" id="history-search" data-action="history-search" ' +
      'placeholder="Search txid, address, label, or amount" value="' + esc(query) +
      '" autocomplete="off" spellcheck="false" /></label>';
    html += "</div>";
    if (opts.staleError) html += '<div class="gui-error" role="alert">Could not refresh history: ' + esc(opts.staleError) + ' <button type="button" class="secondary compact" data-action="retry-activity">Retry</button>' + (items.length ? '<p class="hint">Showing last known history (stale).</p>' : "") + "</div>";

    if (!items.length) {
      var art = root.BrandArt && typeof root.BrandArt.emptyActivity === "function"
        ? root.BrandArt.emptyActivity() : "";
      html += '<div class="history-empty activity-empty">' + art +
        "<p><strong>No transactions yet</strong></p>" +
        '<p class="hint">Receive your first bitcoin, then Mix it for privacy. ' +
        "Your transfers will appear here after they are seen by the wallet.</p></div>";
      html += "</div>";
      return { html: html, itemCount: 0, shownCount: 0, filter: filter, sort: sort, mode: mode };
    }
    if (!shown.length) {
      html += '<div class="history-empty history-no-matches">' +
        "<p><strong>Nothing matches</strong></p>" +
        '<p class="hint">No transfers match this filter or search. Try All, or clear the search.</p>' +
        '<button type="button" class="secondary" data-action="history-clear-filters">Show everything</button></div>';
      html += "</div>";
      return { html: html, itemCount: items.length, shownCount: 0, filter: filter, sort: sort, mode: mode };
    }

    var cols = mode === "expert" ? 7 : 5;
    function sortHeader(key, label) {
      var active = sort.key === key;
      var ariaSort = active ? (sort.dir === "asc" ? "ascending" : "descending") : "none";
      return '<th scope="col" aria-sort="' + ariaSort + '">' +
        '<button type="button" class="linkish history-sort" data-action="history-sort" data-sort-key="' +
        esc(key) + '" aria-label="Sort by ' + esc(label) + '">' + esc(label) +
        (active ? ' <span aria-hidden="true">' + (sort.dir === "asc" ? "↑" : "↓") + "</span>" : "") +
        "</button></th>";
    }

    html += '<div class="table-scroll-wrap"><table class="history-table activity-table" aria-label="Transaction history"><thead><tr>' +
      sortHeader("date", "Date") +
      sortHeader("type", "Type") +
      sortHeader("amount", "Amount") +
      (mode === "expert" ? '<th scope="col">Pocket</th><th scope="col">Fee / TXID</th>' : "") +
      sortHeader("status", "Status") +
      '<th scope="col"><span class="sr-only">Actions</span></th>' +
      "</tr></thead><tbody>";

    var lastGroup = null;
    var groupByDate = sort.key === "date" && shown.some(function (i) {
      return itemTimestamp(i) != null;
    });
    shown.forEach(function (item, transactionIndex) {
      // Count transactions only: date headings and TXID continuation rows
      // must not interrupt the alternating pattern.
      var stripe = transactionIndex % 2 === 0 ? "history-stripe-odd" : "history-stripe-even";
      var type = historyType(item.direction);
      var amount = Math.abs(Number(item.amount_sats) || 0);
      var ts = itemTimestamp(item);
      var height = Number(item.height) || 0;
      if (groupByDate) {
        var group = dateGroupLabel(ts, opts.now);
        if (group !== lastGroup) {
          lastGroup = group;
          html += '<tr class="history-date-group"><td colspan="' + cols + '">' +
            esc(group) + "</td></tr>";
        }
      }
      var when = ts != null ? dateLabel(ts, opts.now)
        : isPending(item) ? "Waiting to confirm"
        : height > 0 ? "Block " + height.toLocaleString("en-US")
        : "Confirmed";
      var address = Array.isArray(item.addresses) && item.addresses.length
        ? String(item.addresses[0]) : String(item.address || "");
      html += '<tr class="history-row activity-row activity-' + esc(type.tone) + " " + stripe +
        '" tabindex="0" data-context-menu="activity" data-txid="' + esc(item.txid || "") +
        (amountsHidden ? "" : '" data-amount-sats="' + esc(amount) + '"') +
        (address ? ' data-address="' + esc(address) + '"' : "") +
        ' aria-label="' + esc((item.label ? String(item.label) : type.title) + (amountsHidden ? "" : " " + formatBtc(amount))) + '">';
      html += '<td class="history-when">' + esc(when) +
        (mode === "expert" && height > 0 && ts != null
          ? '<div class="hint">Block ' + esc(height.toLocaleString("en-US")) + "</div>" : "") +
        "</td>";
      html += '<td class="history-type">' + typeBadgeHtml(item) +
        '<div class="hint">' + esc(item.label ? item.label : type.title) + "</div></td>";
      html += '<td class="history-amount activity-amount tx-amount-' + esc(type.id) + '">' +
        "<strong>" + esc(amountsHidden ? "\u2022\u2022\u2022\u2022 BTC" : type.sign + formatBtc(amount)) + "</strong>" +
        '<div class="hint">' + esc(amountsHidden ? "\u2022\u2022\u2022\u2022 sats" : type.sign + formatSats(amount)) + "</div>" +
        (type.id === "mix" && item.fee_sats != null && !amountsHidden
          ? '<div class="hint">Mix cost ' + esc(formatSats(item.fee_sats)) + "</div>" : "") +
        "</td>";
      if (mode === "expert") {
        html += '<td class="history-pocket">' + esc(pocketLabel(item, mode)) + "</td>";
        html += '<td class="history-fee-txid">' +
          (item.fee_sats != null
            ? '<div>' + esc(formatSats(item.fee_sats)) + ' fee</div>' : "") +
          (item.txid
            ? '<div class="hint mono" title="' + esc(item.txid) + '">' +
              txidHtml(item.txid, shortTxid(item.txid)) + "</div>" : "") +
          "</td>";
      } else if (item.txid) {
        // Easy keeps the clickable short txid under the type, not a column.
      }
      html += '<td class="history-status">' + statusPillHtml(item) + "</td>";
      html += '<td class="history-actions">' +
        '<button type="button" class="secondary compact row-menu-btn" data-action="open-context-menu" ' +
        'aria-label="Actions for this transaction" aria-haspopup="menu">…</button></td>';
      html += "</tr>";
      if (mode === "easy" && item.txid) {
        html += '<tr class="history-txid-row ' + stripe + '"><td colspan="' + cols + '">' +
          '<span class="hint mono" title="' + esc(item.txid) + '">' +
          txidHtml(item.txid, shortTxid(item.txid)) + "</span> " +
          '<span class="hint">' + esc(pocketLabel(item, mode)) + "</span></td></tr>";
      }
    });
    html += "</tbody></table></div>";
    html += '<p class="hint history-count">Showing ' + esc(shown.length) + " of " +
      esc(items.length) + " transfers.</p>";
    html += '<p class="hint explorer-privacy-note">' + esc(EXPLORER_PRIVACY_NOTE) + "</p>";
    html += "</div>";
    return {
      html: html, itemCount: items.length, shownCount: shown.length,
      filter: filter, sort: sort, mode: mode,
    };
  }

  var HistoryView = {
    esc: esc,
    isValidTxid: isValidTxid,
    formatSats: formatSats,
    formatBtc: formatBtc,
    historyType: historyType,
    isPending: isPending,
    itemTimestamp: itemTimestamp,
    FILTERS: FILTERS,
    normalizeFilter: normalizeFilter,
    filterHistoryItems: filterHistoryItems,
    normalizeSort: normalizeSort,
    sortHistoryItems: sortHistoryItems,
    dateLabel: dateLabel,
    dateGroupLabel: dateGroupLabel,
    typeBadgeHtml: typeBadgeHtml,
    statusPillHtml: statusPillHtml,
    renderHistory: renderHistory,
  };

  if (typeof module !== "undefined" && module.exports) {
    module.exports = HistoryView;
  }
  root.HistoryView = HistoryView;
})(typeof globalThis !== "undefined" ? globalThis : this);

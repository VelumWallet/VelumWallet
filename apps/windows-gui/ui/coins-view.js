/**
 * Read-only Coins / Mixdepths view helpers.
 *
 * Pure functions over the Tauri command payloads — no DOM, no Tauri IPC.
 * Loaded by app.js in the WebView and by Node tests on Linux.
 *
 * Spend broadcast is absent here; Mix (taker) lives on the Wallet dashboard.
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
  function txidHtml(txid, label) {
    var t = String(txid || "");
    var shown = label != null ? String(label) : t;
    if (!isValidTxid(t)) return '<code class="txid-plain">' + esc(shown) + "</code>";
    return '<button type="button" class="linkish txid-link" data-open-txid="' + esc(t) +
      '" title="Open in block explorer. ' + esc(EXPLORER_PRIVACY_NOTE) +
      '" aria-label="Open transaction ' + esc(t) + ' in block explorer">' + esc(shown) + "</button>";
  }
  function confirmationLabel(confirmations) {
    var n = Math.max(0, Math.floor(Number(confirmations) || 0));
    if (n === 0) return "0 confirmations \u00b7 waiting";
    if (n === 1) return "1 confirmation";
    return n.toLocaleString("en-US") + " confirmations";
  }
  /** Plain-English pocket status for Easy cards. */
  function pocketStatusLabel(md, coins) {
    var list = Array.isArray(coins) ? coins : (md && md.coins) || [];
    if (!list.length) return "Empty — receive here to get started";
    var care = 0, cleaner = 0, waiting = 0;
    list.forEach(function (c) {
      var k = classifyCoinCare(c, md && md.warnings).kind;
      if (k === "needs_care") care += 1; else if (k === "cleaner") cleaner += 1;
      if (Number(c.confirmations) === 0) waiting += 1;
    });
    if (care && !cleaner) return "Needs care — leftover coins";
    if (care) return "Mixed coins plus Needs care leftovers — keep them separate";
    if (waiting && !cleaner) return "Waiting to confirm";
    return Number(md && md.mixdepth) > 0 ? "Mixed / private" : "Not mixed yet";
  }

  function formatSats(n) {
    const v = Number(n) || 0;
    return v.toLocaleString("en-US") + " sats";
  }

  function formatBtc(n) {
    const v = Number(n) || 0;
    return (v / 1e8).toFixed(8) + " BTC";
  }

  function truncateAddress(addr) {
    const a = String(addr || "");
    if (a.length < 14) return a;
    return a.slice(0, 4) + "..." + a.slice(-6);
  }

  /** Insert soft break opportunities so a long bech32 address does not orphan one character. */
  function softBreakAddress(addr) {
    const a = String(addr || "");
    if (a.length < 20) return a;
    const mid = Math.ceil(a.length / 2);
    return a.slice(0, mid) + "​" + a.slice(mid);
  }

  /**
   * Escaped address in two balanced halves. CSS keeps the halves inline, so the
   * address stays on one line whenever it fits; when it does not, the second
   * half wraps as a whole (never a one-character orphan). Copy reads the
   * button's data-address, so the full address is always copied.
   */
  function softBreakAddressHtml(addr) {
    const a = String(addr || "");
    if (a.length < 20) return esc(a);
    const mid = Math.ceil(a.length / 2);
    return (
      '<span class="recv-addr-line">' +
      esc(a.slice(0, mid)) +
      '</span><span class="recv-addr-line">' +
      esc(a.slice(mid)) +
      "</span>"
    );
  }

  function shortTxid(txid, head, tail) {
    const t = String(txid || "");
    if (head != null) {
      if (t.length <= head + tail + 1) return t;
      return t.slice(0, head) + "..." + t.slice(-tail);
    }
    if (t.length <= 18) return t;
    return t.slice(0, 8) + "..." + t.slice(-6);
  }

  function severityClass(sev) {
    return sev === "block" ? "sev-block" : "sev-warn";
  }

  function isChangeChain(coinOrChain) {
    if (typeof coinOrChain === "string") {
      return String(coinOrChain || "").toLowerCase() === "change";
    }
    return String((coinOrChain && coinOrChain.chain) || "").toLowerCase() === "change";
  }

  /**
   * Calm care labeling for leftover/change vs cleaner post-mix coins.
   * Easy copy uses "Needs care" — never "bad bank". Expert may show a technical note.
   */
  function classifyCoinCare(coin, mdWarnings) {
    const warns = Array.isArray(mdWarnings) ? mdWarnings : [];
    const chain = String((coin && coin.chain) || "receive").toLowerCase();
    const reused = !!(coin && coin.address_reused);
    const unconfirmed = !!(coin && Number(coin.confirmations) === 0);
    if (chain === "change") {
      return {
        kind: "needs_care",
        label: "Needs care",
        tone: "caution",
        title:
          "Leftover after a spend or Mix — more linkable to earlier history. Spend alone or Mix again; do not combine with cleaner coins.",
        expertNote:
          "Internal change chain (BIP-84 '/1/…'). Leftover in the source mixdepth after Mix — treat as linked until mixed again.",
        chain: "change",
        restrictedWithCleaner: true,
      };
    }
    if (reused || warns.length > 0) {
      return {
        kind: "caution",
        label: "Caution",
        tone: "caution",
        title: reused
          ? "Address reused — keep related coins together."
          : "Review hygiene before spending this coin.",
        expertNote: reused
          ? "address_reused on receive chain."
          : "Mixdepth hygiene warning present.",
        chain: "receive",
        restrictedWithCleaner: true,
      };
    }
    if (unconfirmed) {
      return {
        kind: "confirming",
        label: "Waiting to confirm",
        tone: "confirming",
        title: "Fresh output waiting for its first confirmation (0/1 conf).",
        expertNote: "Unconfirmed receive output (0/1 conf).",
        chain: "receive",
        restrictedWithCleaner: true,
      };
    }
    return {
      kind: "cleaner",
      label: "Cleaner",
      tone: "good",
      title: "Cleaner post-mix or receive coin — prefer this for Send in Easy mode.",
      expertNote: "External receive chain.",
      chain: "receive",
      restrictedWithCleaner: false,
    };
  }


  /**
   * Mix opens on a pocket that can actually mix. Prefer a pocket with at least
   * a typical maker minimum (100,000 sats) of confirmed cleaner coins: pocket 0
   * if it qualifies, otherwise the lowest later cleaner pocket. If none do,
   * fall back to spendable leftovers so those can still be mixed again.
   * The user can still change the pocket.
   */
  function preferMixPocket(view) {
    const minMix = 100000;
    const mixdepths = (view && view.mixdepths) || [];
    const confirmedSpendable = (coin) =>
      coin && !coin.frozen && Number(coin.confirmations) > 0 && Number(coin.value_sats) > 0;
    const cleanerSats = (md) => {
      const coins = (md && md.coins) || [];
      return coins.reduce((sum, coin) => {
        if (!confirmedSpendable(coin)) return sum;
        const care = classifyCoinCare(coin, md.warnings);
        return care.kind === "cleaner" ? sum + Number(coin.value_sats) : sum;
      }, 0);
    };
    const spendable = (md) => Number(md && md.spendable_sats) || 0;
    const lowestLater = (score) => {
      let best = null;
      for (const md of mixdepths) {
        const n = Number(md.mixdepth);
        if (!Number.isFinite(n) || n === 0) continue;
        if (score(md) < minMix) continue;
        if (best == null || n < best) best = n;
      }
      return best;
    };
    const zero = mixdepths.find((md) => Number(md.mixdepth) === 0);
    if (zero && cleanerSats(zero) >= minMix) return 0;
    const laterCleaner = lowestLater(cleanerSats);
    if (laterCleaner != null) return laterCleaner;
    // Pocket 0 small/unmixed must not strand a beginner when a later
    // pocket holds a larger eligible Needs-care group: choose the
    // largest eligible group (cleaner first, then needs-care) anywhere.
    let best = null;
    for (const md of mixdepths) {
      const eligible = Math.max(cleanerSats(md), spendable(md));
      if (eligible >= minMix && (!best || eligible > best.eligible)) {
        best = { mixdepth: Number(md.mixdepth), eligible };
      }
    }
    if (best) return best.mixdepth;
    if (!zero || spendable(zero) >= minMix) return 0;
    const laterAny = lowestLater(spendable);
    return laterAny == null ? 0 : laterAny;
  }

  /** Coin / mixdepth hygiene badge — derives tone from care classification. */
  function coinHygieneBadge(coin, mdWarnings) {
    const care = classifyCoinCare(coin, mdWarnings);
    return {
      label: care.label,
      tone: care.tone,
      title: care.title,
      kind: care.kind,
      expertNote: care.expertNote,
      chain: care.chain,
    };
  }

  /**
   * Easy Send steer: prefer the highest mixdepth that has cleaner (non-leftover) spendable coins.
   */
  function preferEasySendFocus(view) {
    const mixdepths = (view && view.mixdepths) || [];
    let best = null;
    for (const md of mixdepths) {
      const coins = md.coins || [];
      const cleaners = coins.filter((c) => {
        if (c.frozen) return false;
        const care = classifyCoinCare(c, md.warnings);
        return care.kind === "cleaner" && Number(c.value_sats) > 0;
      });
      if (cleaners.length) {
        const candidate = {
          mixdepth: md.mixdepth,
          label: md.label || "Mixdepth " + md.mixdepth,
          cleanerCount: cleaners.length,
          reason:
            "Prefer spending from Pocket " +
            md.mixdepth +
            " — cleaner coins after Mix. Leave Needs care leftovers separate.",
        };
        if (!best || Number(candidate.mixdepth) >= Number(best.mixdepth)) {
          best = candidate;
        }
      }
    }
    return best;
  }

  /** Calm Easy restriction copy keyed by guard/safety codes. */
  function easyRestrictionMessage(code) {
    const c = String(code || "");
    if (c === "cross_mixdepth" || c === "easy_cross_mixdepth") {
      return "Easy mode keeps each send inside one privacy pocket so separate pockets stay separate.";
    }
    if (
      c === "linked_with_clean" ||
      c === "leftover_with_clean" ||
      c === "easy_change_merge"
    ) {
      return "This coin Needs care (leftover after a Mix or spend). Easy mode keeps it separate from cleaner coins so your Mix stays effective.";
    }
    return "Selection blocked in Easy mode to protect privacy.";
  }

  /** Turn a structured GuiError (or plain string) into display text + flags. */
  function truncateErr(t) { var s = String(t == null ? "" : t).replace(/\s+/g, " ").trim(); return s.length > 240 ? s.slice(0, 239).trimEnd() + "\u2026" : s; }
  function humanErrorKind(kind) {
    const k = String(kind || "").trim().toLowerCase();
    const map = {
      invalid_input: "Check input",
      wallet_locked: "Wallet locked",
      backend_unavailable: "Service unavailable",
      tor_required: "Tor required",
      hygiene: "Privacy check",
      storage: "Storage error",
      internal: "Error",
    };
    if (map[k]) return map[k];
    if (!k) return "Error";
    return k.replace(/_/g, " ").replace(/^\w/, (c) => c.toUpperCase());
  }

  function renderGuiError(err) {
    if (err && typeof err === "object" && typeof err.message === "string") {
      const failClosed = !!err.fail_closed;
      const prefix = failClosed ? "[blocked: Tor required] " : "";
      const rawKind = String(err.kind || "internal");
      const rawCode = String(err.code || "");
      // Strip raw internal snake_case codes like invalid_input from user-facing output.
      const showCode = rawCode && rawCode !== "invalid_input" && rawCode !== rawKind;
      const kindLabel = humanErrorKind(rawKind);
      const hygiene = err.hygiene
        ? " — " + (err.hygiene.severity || "block") + ": " + err.hygiene.message
        : "";
      return {
        text: truncateErr(prefix + err.message),
        html:
          '<div class="gui-error ' +
          (failClosed ? "fail-closed" : severityClass((err.hygiene && err.hygiene.severity) || "block")) +
          '"><strong class="expert-only">' +
          esc(kindLabel) +
          ': </strong><strong class="easy-only">Something went wrong: </strong>' +
          esc(truncateErr(prefix + err.message)) +
          (showCode ? ' <code class="warn-code expert-only">' + esc(rawCode) + "</code>" : "") +
          (hygiene ? "<div class='hint'>" + esc(hygiene) + "</div>" : "") +
          "</div>",
        failClosed,
        kind: rawKind,
        code: rawCode,
      };
    }
    const text = truncateErr(err == null ? "unknown error" : err);
    return { text, html: '<div class="gui-error">' + esc(text) + "</div>", failClosed: false, kind: "string", code: "" };
  }

  /** Backend status banner for Tor / Neutrino / jmwalletd. */
  function renderBackendStatus(status) {
    if (!status || typeof status !== "object") {
      return {
        html: '<div class="backend-banner">Backend status unavailable.</div>',
        failClosed: false,
        summary: "",
        className: "backend-banner",
      };
    }
    const failClosed = !!status.fail_closed;
    const className = failClosed ? "backend-banner fail-closed" : "backend-banner";
    const row = (c) => {
      if (!c) return "";
      const fail = c.failure
        ? ' <span class="hint">(' + esc(c.failure.code) + ": " + esc(c.failure.message) + ")</span>"
        : "";
      return (
        "<li><strong>" +
        esc(c.name) +
        '</strong> · <span class="state state-' +
        esc(c.state) +
        '">' +
        esc(c.state) +
        "</span> — " +
        esc(c.detail) +
        fail +
        "</li>"
      );
    };
    const html =
      '<div class="' +
      className +
      '">' +
      "<p><strong>" +
      (failClosed ? "Network blocked for privacy" : "Connection") +
      ":</strong> " +
      esc(status.summary || "") +
      "</p>" +
      '<details class="status-details"' +
      (failClosed ? " open" : "") +
      ">" +
      "<summary>" +
      (failClosed ? "Show Tor / Neutrino details" : "Tor · Neutrino · JoinMarket · Order book") +
      "</summary>" +
      "<ul>" +
      row(status.tor) +
      row(status.neutrino) +
      row(status.jm) +
      row(status.orderbook) +
      "</ul></details></div>";
    return { html, failClosed, summary: status.summary || "", className };
  }


  /**
   * One hygiene/spend warning row. Easy shows only the plain sentence;
   * Expert keeps the machine code, formatted as a small tag.
   */
  function warningItemHtml(w, cls) {
    const msg = String((w && w.message) || "");
    const mds = w && Array.isArray(w.mixdepths_involved) ? w.mixdepths_involved : [];
    return (
      '<li class="' + (cls || severityClass(w && w.severity)) + '">' +
      '<span class="easy-only">' + esc(easyPocketText(msg)) + "</span>" +
      '<span class="expert-only">' +
      (w && w.code ? '<code class="warn-code">' + esc(w.code) + "</code> " : "") +
      esc(msg) +
      (mds.length ? ' <span class="hint">[MD ' + esc(mds.join(", ")) + "]</span>" : "") +
      "</span></li>"
    );
  }

  function easyPocketText(text) {
    return String(text || "")
      .replace(/Mixdepths/g, "Pockets")
      .replace(/Mixdepth/g, "Pocket")
      .replace(/mixdepths/g, "pockets")
      .replace(/mixdepth/g, "pocket");
  }

  /** Hygiene report panel (blocks + warnings). */
  function renderHygieneReport(report) {
    if (!report) {
      return { html: "", hasBlocks: false, hasWarnings: false, blockCount: 0, warnCount: 0 };
    }
    const blocks = report.blocks || [];
    const warnings = report.warnings || [];
    const item = (w) => warningItemHtml(w);
    const quiet =
      !!report.synced && !blocks.length && !warnings.length;
    let html =
      '<div class="hygiene-panel' +
      (quiet ? " hygiene-quiet" : "") +
      '">';
    if (!report.synced) {
      html += '<p class="hint">Hygiene report waits for a sync.</p>';
    }
    if (blocks.length) {
      html += "<h3>Blocked</h3><ul>" + blocks.map(item).join("") + "</ul>";
    }
    if (warnings.length) {
      html += "<h3>Warnings</h3><ul>" + warnings.map(item).join("") + "</ul>";
    }
    if (report.synced && !blocks.length && !warnings.length) {
      html += '<p class="hint">No hygiene findings.</p>';
    }
    if (report.policy) {
      const policy = String(report.policy);
      const easyPolicy = policy
        .replace(/Each mixdepth is a separate privacy boundary/gi, "Each privacy pocket is a separate boundary")
        .replace(/different mixdepths/gi, "different pockets")
        .replace(/mixdepths/gi, "pockets")
        .replace(/mixdepth/gi, "pocket");
      html +=
        '<p class="policy"><span class="easy-only">' +
        esc(easyPolicy) +
        '</span><span class="expert-only">' +
        esc(policy) +
        "</span></p>";
    }
    html += "</div>";
    return {
      html,
      hasBlocks: blocks.length > 0,
      hasWarnings: warnings.length > 0,
      blockCount: blocks.length,
      warnCount: warnings.length,
    };
  }

  /** Privacy-progress scorer, when loaded; mini-bars are decorative without it. */
  function privacyProgress() {
    if (root.PrivacyProgress) return root.PrivacyProgress;
    try {
      if (typeof require === "function") return require("./privacy-progress.js");
    } catch (e) { /* mini-bars are decorative without the scorer */ }
    return null;
  }


  /**
   * One status per coin. Frozen and incoming outrank care labels so the
   * reason a coin cannot move is never hidden; Needs care / Caution
   * follow; a cleaner confirmed coin is Mixed in pockets above 0 and
   * Unmixed in pocket 0 (Ready when the pocket is not supplied, for
   * callers that only have the coin). The id stays "ready" in all three
   * cases so filters keep working. Status is always a text label,
   * never colour alone.
   */
  function coinStatus(coin, mdWarnings, mixdepth) {
    coin = coin || {};
    const conf = Math.max(0, Math.floor(Number(coin.confirmations) || 0));
    if (coin.is_fidelity_bond) {
      const unlockStr = coin.locktime ? String(coin.locktime).slice(0, 10) : "";
      const lbl = coin.bond_expired
        ? "Expired Bond"
        : unlockStr
          ? "Locked Bond · " + unlockStr
          : "Locked Bond";
      return {
        id: "bond",
        label: lbl,
        tone: "frozen",
        title: coin.bond_expired
          ? "Expired fidelity bond — sweep it to a fresh spendable pocket from the Maker tab."
          : "Timelocked fidelity bond — cannot be spent in Send or Mix. Manage it in the Maker tab.",
      };
    }
    if (coin.frozen) {
      return { id: "frozen", label: "Frozen", tone: "frozen",
        title: "Frozen coins cannot be spent or mixed until you unfreeze them." };
    }
    if (conf === 0) {
      return { id: "incoming", label: "Incoming (0 confirmations)", tone: "incoming",
        title: "Waiting for its first confirmation before it can be mixed or sent." };
    }
    const care = classifyCoinCare(coin, mdWarnings);
    if (care.kind === "needs_care") {
      return { id: "needs-care", label: "Needs care", tone: "caution", title: care.title };
    }
    if (care.kind === "caution") {
      return { id: "caution", label: "Caution", tone: "caution", title: care.title };
    }
    if (conf > 0 && conf < 5) {
      return {
        id: "maturing",
        label: "Waiting for confirmations (" + conf + "/5)",
        tone: "incoming",
        title: "Confirmed (" + conf + "/5 confirmations). Ready to send; needs 5 confirmations before mixing.",
      };
    }
    if (mixdepth != null && Number.isFinite(Number(mixdepth))) {
      return Number(mixdepth) > 0
        ? { id: "ready", label: "Mixed", tone: "good",
            title: "Confirmed cleaner coin in a mixed pocket, ready to mix or send from this pocket." }
        : { id: "ready", label: "Unmixed", tone: "good",
            title: "Confirmed cleaner coin that has not been mixed yet, ready to mix or send from this pocket." };
    }
    return { id: "ready", label: "Ready · " + conf.toLocaleString("en-US") + " confirmations",
      tone: "good", title: "Confirmed and ready to mix or send from this pocket." };
  }

  function coinStatusPill(coin, mdWarnings, mixdepth) {
    const st = coinStatus(coin, mdWarnings, mixdepth);
    return '<span class="coin-status-pill coin-status-' + esc(st.id) + '" title="' +
      esc(st.title) + '">' + esc(st.label) + "</span>";
  }

  /**
   * Plain label for the Label column: the coin's own label when one is
   * present, otherwise a descriptor of where the coin came from. No
   * backend field is required; an absent label never blocks rendering.
   */
  function coinLabel(coin, mixdepth) {
    const own = String((coin && coin.label) || "").trim();
    if (own) return own;
    if (coin && coin.is_fidelity_bond) return "Fidelity bond";
    if (isChangeChain(coin)) return "Leftover";
    if (mixdepth != null && Number(mixdepth) > 0) return "Mixed coin";
    return "Received";
  }

  /**
   * Summary-strip totals. The buckets partition the balance so the
   * tiles add up to the total: frozen first, then incoming
   * (unconfirmed), then mixed = confirmed non-change coins in pockets
   * above 0, and unmixed = the confirmed rest (pocket 0 receive coins
   * plus change-chain leftovers in any pocket, which are not mixed
   * coins even when they sit in a higher pocket). This matches the
   * pocket-and-chain proxy used by the privacy-progress buckets, with
   * frozen and incoming split out instead of counted twice.
   */
  function coinsSummary(view) {
    const out = {
      totalSats: 0, mixedSats: 0, unmixedSats: 0,
      incomingSats: 0, incomingCount: 0, frozenSats: 0, frozenCount: 0,
      coinCount: 0,
    };
    for (const md of (view && view.mixdepths) || []) {
      for (const c of (md && md.coins) || []) {
        const v = Math.max(0, Number(c && c.value_sats) || 0);
        out.totalSats += v;
        out.coinCount += 1;
        if (c.frozen) { out.frozenSats += v; out.frozenCount += 1; }
        else if (Number(c.confirmations) === 0) { out.incomingSats += v; out.incomingCount += 1; }
        else if (!isChangeChain(c) && Number(md.mixdepth) > 0) out.mixedSats += v;
        else out.unmixedSats += v;
      }
    }
    // Prefer the wallet's own total when it is supplied and non-zero;
    // the buckets above still describe where those coins sit.
    const declared = Number(view && view.total_sats) || 0;
    if (declared > 0) out.totalSats = declared;
    return out;
  }

  var COIN_FILTERS = [
    { id: "all", label: "All" },
    { id: "ready", label: "Ready" },
    { id: "incoming", label: "Incoming" },
    { id: "frozen", label: "Frozen" },
    { id: "needs-care", label: "Needs care" },
  ];
  var COIN_SORTS = [
    { id: "recommended", label: "Recommended" },
    { id: "amount", label: "Amount" },
    { id: "confirmations", label: "Confirmations" },
    { id: "status", label: "Status" },
    { id: "label", label: "Label" },
  ];

  function normalizeCoinFilter(filter) {
    const f = String(filter || "all").toLowerCase();
    return COIN_FILTERS.some((x) => x.id === f) ? f : "all";
  }

  function normalizeCoinSort(sort) {
    const f = String(sort || "recommended").toLowerCase();
    return COIN_SORTS.some((x) => x.id === f) ? f : "recommended";
  }

  function filterCoins(coins, filter, mdWarnings) {
    const f = normalizeCoinFilter(filter);
    const list = Array.isArray(coins) ? coins : [];
    if (f === "all") return list.slice();
    return list.filter(function (c) {
      const st = coinStatus(c, mdWarnings).id;
      if (f === "needs-care") return st === "needs-care" || st === "caution";
      return st === f;
    });
  }

  /**
   * Stable coin order. Recommended (default, shown in the toolbar):
   * incoming first, then fewest confirmations, then largest amount.
   * The other keys have a natural direction (amount descending;
   * confirmations, status and label ascending); passing the opposite
   * direction reverses the comparison, which is what a second click on
   * a sortable table header asks for.
   */
  var SORT_DEFAULT_DIRECTION = {
    recommended: "asc", amount: "desc", confirmations: "asc",
    status: "asc", label: "asc",
  };
  function normalizeSortDirection(sort, direction) {
    const d = String(direction || "").toLowerCase();
    if (d === "asc" || d === "desc") return d;
    return SORT_DEFAULT_DIRECTION[normalizeCoinSort(sort)] || "asc";
  }
  function sortCoins(coins, sort, mdWarnings, direction, mixdepth) {
    const key = normalizeCoinSort(sort);
    const dir = normalizeSortDirection(key, direction);
    const flip = dir !== SORT_DEFAULT_DIRECTION[key] ? -1 : 1;
    const statusRank = { incoming: 0, "needs-care": 1, caution: 2, frozen: 3, ready: 4 };
    return (Array.isArray(coins) ? coins : []).slice().sort(function (a, b) {
      let cmp = 0;
      const confA = Number(a.confirmations) || 0, confB = Number(b.confirmations) || 0;
      const amtA = Number(a.value_sats) || 0, amtB = Number(b.value_sats) || 0;
      if (key === "amount") {
        cmp = amtB - amtA || confA - confB;
      } else if (key === "confirmations") {
        cmp = confA - confB || amtB - amtA;
      } else if (key === "status") {
        cmp = (statusRank[coinStatus(a, mdWarnings).id] - statusRank[coinStatus(b, mdWarnings).id]) ||
          confA - confB || amtB - amtA;
      } else if (key === "label") {
        cmp = coinLabel(a, mixdepth).localeCompare(coinLabel(b, mixdepth)) ||
          amtB - amtA;
      } else {
        const inA = confA === 0 && !a.frozen ? 0 : 1;
        const inB = confB === 0 && !b.frozen ? 0 : 1;
        cmp = inA - inB || confA - confB || amtB - amtA;
      }
      if (cmp === 0) cmp = String(a.utxo || "").localeCompare(String(b.utxo || ""));
      return cmp * flip;
    });
  }

  /** Sort + filter toolbar; coordinator owns state and re-renders. */
  function renderCoinsToolbar(opts) {
    opts = opts || {};
    const filter = normalizeCoinFilter(opts.filter);
    const sort = normalizeCoinSort(opts.sort);
    let html = '<div class="coins-toolbar" id="coins-toolbar">';
    html += '<div class="coins-filters" role="group" aria-label="Filter coins">';
    COIN_FILTERS.forEach(function (f) {
      const on = f.id === filter;
      html += '<button type="button" class="coins-filter-chip' + (on ? " active" : "") +
        '" data-action="coins-filter" data-filter="' + esc(f.id) + '"' +
        ' aria-pressed="' + (on ? "true" : "false") + '">' + esc(f.label) + "</button>";
    });
    html += "</div>";
    html += '<label class="coins-sort">Sort ' +
      '<select id="coins-sort" data-action="coins-sort" aria-label="Sort coins">';
    COIN_SORTS.forEach(function (o) {
      html += '<option value="' + esc(o.id) + '"' + (o.id === sort ? " selected" : "") +
        ">" + esc(o.label) + "</option>";
    });
    html += "</select></label>";
    html += '<label class="coins-hide-empty"><input type="checkbox" id="coins-hide-empty" ' +
      'data-action="coins-hide-empty"' + (opts.hideEmpty ? " checked" : "") +
      ' /> <span>Hide empty pockets</span></label>';
    html += '<p class="hint coins-sort-note">Recommended order: incoming first, then fewest confirmations, then largest amount. Pockets stay in order and are never merged.</p>';
    html += "</div>";
    return { html: html, filter: filter, sort: sort, hideEmpty: !!opts.hideEmpty };
  }

  /** Ready / incoming / count summary for one pocket header. */
  function pocketCoinSummary(md) {
    const coins = (md && md.coins) || [];
    let ready = 0, incoming = 0, incomingCount = 0, frozen = 0;
    for (const c of coins) {
      const v = Number(c.value_sats) || 0;
      if (c.frozen) { frozen += v; continue; }
      if (Number(c.confirmations) === 0) { incoming += v; incomingCount += 1; }
      else ready += v;
    }
    return {
      readySats: md && md.spendable_sats != null ? Number(md.spendable_sats) || 0 : ready,
      incomingSats: incoming,
      incomingCount: incomingCount,
      frozenSats: frozen,
      coinCount: coins.length,
    };
  }

  /**
   * Coins tab: summary strip, then full-width stacked pocket sections,
   * each holding one sortable table of its coins (Order Book density).
   * Pockets are never merged and empty pockets stay visible unless the
   * hide-empty toggle is on. One status pill per coin; every other
   * action lives in the row/pocket … menu (and right-click), with
   * technical detail behind a native Details disclosure per coin.
   */
  function renderCoinList(view, opts) {
    if (!view) {
      return {
        html: '<p class="hint">No coin data.</p>',
        mixdepthCount: 0,
        emptyCount: 0,
        coinCount: 0,
        synced: false,
        totalSats: 0,
      };
    }
    opts = opts || {};
    const mode = String(opts.mode || "easy").toLowerCase() === "expert" ? "expert" : "easy";
    const expert = mode === "expert";
    const coinFilter = normalizeCoinFilter(opts.filter);
    const coinSort = normalizeCoinSort(opts.sort);
    const sortDirection = normalizeSortDirection(coinSort, opts.sortDirection);
    const hideEmpty = !!opts.hideEmpty;
    const collapsed = opts.collapsed || {};
    const mixdepths = view.mixdepths || [];
    const summary = coinsSummary(view);
    let emptyCount = 0;
    let coinCount = 0;
    let hiddenEmptyCount = 0;
    for (const md of mixdepths) {
      const n = (md.coins || []).length;
      if (n === 0) emptyCount += 1;
      coinCount += n;
    }
    let html = "";
    if (!view.synced) {
      html += '<p class="hint warn-inline">Not synced yet — wait for startup to finish, then refresh coins if needed.</p>';
    }
    for (const n of view.notes || []) {
      html += '<p class="hint">' + esc(n) + "</p>";
    }

    // Summary strip: compact stat tiles that partition the balance.
    const tile = (key, label, sats, sub) =>
      '<div class="coins-summary-tile coins-summary-' + esc(key) + '" data-summary="' + esc(key) + '">' +
      '<span class="coins-summary-label">' + esc(label) + "</span>" +
      '<span class="coins-summary-value">' + esc(formatBtc(sats)) + "</span>" +
      '<span class="coins-summary-sub">' + esc(sub || formatSats(sats)) + "</span></div>";
    html += '<div class="coins-summary" role="group" aria-label="Wallet coin summary">';
    html += tile("total", "Total balance", summary.totalSats,
      formatSats(summary.totalSats) + (view.synced ? "" : " · unsynced"));
    html += tile("mixed", "Mixed", summary.mixedSats);
    html += tile("unmixed", "Unmixed", summary.unmixedSats);
    if (summary.incomingSats > 0) {
      html += tile("incoming", "Incoming", summary.incomingSats,
        formatSats(summary.incomingSats) + " · " + summary.incomingCount +
        (summary.incomingCount === 1 ? " coin" : " coins") + " waiting");
    }
    if (summary.frozenSats > 0) {
      html += tile("frozen", "Frozen", summary.frozenSats,
        formatSats(summary.frozenSats) + " · " + summary.frozenCount +
        (summary.frozenCount === 1 ? " coin" : " coins"));
    }
    html += "</div>";
    html += '<p class="hint coins-isolation-hint">Each pocket is a separate privacy boundary — ' +
      "coins from different pockets should not be combined in one spend. " +
      "Selecting coins keeps to one pocket.</p>";

    html += renderCoinsToolbar({
      filter: coinFilter, sort: coinSort, mode: mode, hideEmpty: hideEmpty,
    }).html;
    const pp = privacyProgress();
    if (pp && expert) {
      html += pp.renderExpertBreakdown(view).html;
    }
    if (coinCount === 0) {
      const art =
        root.BrandArt && typeof root.BrandArt.emptyCoins === "function"
          ? root.BrandArt.emptyCoins()
          : "";
      html += '<div class="coins-empty-wallet">' +
        (art ? '<div class="md-empty-icon" aria-hidden="true">' + art + "</div>" : "") +
        "<p><strong>No coins yet</strong></p>" +
        '<p class="hint">Receive into Pocket 0 to get started, then Mix to move coins into a mixed pocket.</p>' +
        "</div>";
    }

    const colCount = expert ? 9 : 6;
    const sortHeader = (key, label, cls) => {
      const active = coinSort === key;
      const next = active && sortDirection === "asc" ? "desc" : "asc";
      const arrow = active ? (sortDirection === "asc" ? " ↑" : " ↓") : "";
      return '<th scope="col" class="' + esc(cls || "") + '" aria-sort="' +
        (active ? (sortDirection === "asc" ? "ascending" : "descending") : "none") + '">' +
        '<button type="button" class="coins-sort-header' + (active ? " active" : "") +
        '" data-action="coins-sort-header" data-sort="' + esc(key) +
        '" data-sort-direction="' + esc(active ? sortDirection : SORT_DEFAULT_DIRECTION[key]) +
        '" data-next-direction="' + esc(next) +
        '" aria-label="Sort by ' + esc(label.toLowerCase()) + '">' +
        esc(label) + '<span class="coins-sort-arrow" aria-hidden="true">' + esc(arrow) +
        "</span></button></th>";
    };

    html += '<div class="coins-sections coins-mode-' + esc(mode) + '" data-mode="' + esc(mode) + '">';
    for (const md of mixdepths) {
      const coins = md.coins || [];
      if (hideEmpty && coins.length === 0) { hiddenEmptyCount += 1; continue; }
      const rawNote = String(md.hygiene_note || "").trim();
      // The isolation hint above already says to keep pockets separate,
      // so the generic per-pocket reminder is dropped; specific notes stay.
      const note =
        /^keep (this |the )?(mixdepth|pocket)( \d+)? separate\b/i.test(rawNote) &&
        !/warn/i.test(rawNote)
          ? ""
          : rawNote;
      const pocketSum = pocketCoinSummary(md);
      const isCollapsed = Array.isArray(collapsed)
        ? collapsed.map(String).indexOf(String(md.mixdepth)) !== -1
        : !!collapsed[md.mixdepth];
      const visibleCoins = sortCoins(
        filterCoins(coins, coinFilter, md.warnings), coinSort, md.warnings,
        sortDirection, md.mixdepth);
      html +=
        '<section class="mixdepth-coins coins-pocket pocket-shade-' + esc(((Number(md.mixdepth) % 5) + 5) % 5) + (isCollapsed ? " is-collapsed" : "") +
        (coins.length === 0 ? " is-empty" : "") +
        '" data-mixdepth="' + esc(md.mixdepth) + '" data-pocket="' + esc(md.mixdepth) +
        '" data-context-menu="pocket" data-spendable-sats="' + esc(pocketSum.readySats) +
        '" data-total-sats="' + esc(md.total_sats || 0) + '">' +
        '<header class="coins-pocket-head">' +
        '<span class="md-index" aria-hidden="true">' + esc(md.mixdepth) + "</span>" +
        '<span class="coins-pocket-title"><span class="easy-only">Pocket ' +
        esc(md.mixdepth) + (Number(md.mixdepth) === 0 ? " \u00b7 Deposit / Unmixed" : " \u00b7 Mixed") + '</span><span class="expert-only">Mixdepth ' +
        esc(md.mixdepth) + (Number(md.mixdepth) === 0 ? " \u00b7 Deposit / Unmixed" : " \u00b7 Mixed") + "</span></span>" +
        '<span class="coins-pocket-balance">' + esc(formatBtc(md.total_sats)) +
        ' <span class="coins-pocket-balance-sats">' + esc(formatSats(md.total_sats)) +
        " total</span></span>" +
        '<span class="coins-pocket-meta">' +
        '<span class="pocket-header-summary">' +
        esc(formatBtc(pocketSum.readySats)) + " ready" +
        (pocketSum.incomingSats > 0
          ? " · " + esc(formatBtc(pocketSum.incomingSats)) + " incoming"
          : "") +
        " · " + esc(pocketSum.coinCount) + (pocketSum.coinCount === 1 ? " coin" : " coins") +
        "</span>" +
        '<span class="pocket-status">' + esc(pocketStatusLabel(md, coins)) + "</span>" +
        "</span>" +
        '<span class="coins-pocket-actions">' +
        '<button type="button" class="secondary compact pocket-collapse-btn" data-action="toggle-pocket-collapse" data-mixdepth="' +
        esc(md.mixdepth) + '" aria-expanded="' + (isCollapsed ? "false" : "true") +
        '" title="' + (isCollapsed ? "Expand" : "Collapse") + ' pocket ' + esc(md.mixdepth) +
        '" aria-label="' + (isCollapsed ? "Expand" : "Collapse") + ' pocket ' + esc(md.mixdepth) + '">' +
        (isCollapsed ? "▸" : "▾") + "</button>" +
        '<button type="button" class="secondary compact row-menu-btn" data-action="open-context-menu" aria-label="Actions for this pocket" title="Actions for this pocket" aria-haspopup="menu">…</button>' +
        "</span></header>";
      if (pp) html += pp.renderMiniBar(md).html;
      if (note) {
        html += '<p class="hygiene-note" title="' + esc(note) + '">' + esc(note) + "</p>";
      }
      for (const w of md.warnings || []) {
        html +=
          '<div class="md-warn ' + severityClass(w.severity) +
          '"><span class="easy-only">' + esc(easyPocketText(w.message)) +
          '</span><span class="expert-only"><code class="warn-code">' +
          esc(w.code) + "</code> " + esc(w.message) + "</span></div>";
      }

      if (isCollapsed) {
        html += '<p class="hint md-collapsed-note">Pocket collapsed — ' +
          esc(coins.length) + (coins.length === 1 ? " coin" : " coins") + " hidden.</p>";
      } else if (coins.length === 0) {
        html +=
          '<div class="md-empty">' +
          "<p><strong>No coins yet</strong></p>" +
          '<p class="hint">Request a fresh address below to receive into this pocket, then Mix.</p>' +
          '<button type="button" class="secondary btn-new-recv" data-mixdepth="' +
          esc(md.mixdepth) + '">+ Request new address</button>' +
          "</div>";
      } else if (visibleCoins.length === 0) {
        html += '<div class="md-empty md-filtered-empty"><p><strong>No coins match this filter</strong></p>' +
          '<p class="hint">Try the All filter to see every coin in this pocket.</p></div>';
      } else {
        html += '<div class="coins-table-wrap"><table class="coins-table' +
          (expert ? " coins-table-expert" : "") + '">' +
          '<caption class="coins-table-caption"><span class="easy-only">Coins in Pocket ' +
          esc(md.mixdepth) + '</span><span class="expert-only">Coins in Mixdepth ' +
          esc(md.mixdepth) + "</span></caption><thead><tr>" +
          '<th scope="col" class="coins-col-select"><span class="sr-only">Select</span></th>' +
          sortHeader("amount", "Amount", "coins-col-amount") +
          sortHeader("label", "Label", "coins-col-label") +
          sortHeader("status", "Status", "coins-col-status") +
          sortHeader("confirmations", "Confirmations", "coins-col-conf") +
          (expert
            ? '<th scope="col" class="coins-col-address">Address</th>' +
              '<th scope="col" class="coins-col-outpoint">Outpoint</th>' +
              '<th scope="col" class="coins-col-md">Mixdepth</th>'
            : "") +
          '<th scope="col" class="coins-col-menu"><span class="sr-only">Actions</span></th>' +
          "</tr></thead><tbody>";
        for (const c of visibleCoins) {
          const badge = coinHygieneBadge(c, md.warnings);
          const care = classifyCoinCare(c, md.warnings);
          const conf = Math.max(0, Math.floor(Number(c.confirmations) || 0));
          const coinTxid = String(c.utxo || "").split(":")[0];
          const vout = String(c.utxo || "").includes(":")
            ? String(c.utxo).split(":").pop() : "";
          const label = coinLabel(c, md.mixdepth);
          html +=
            '<tr class="coin-row" tabindex="0" data-context-menu="coin" data-utxo="' +
            esc(c.utxo) + '" data-care="' + esc(care.kind) +
            '" data-mixdepth="' + esc(md.mixdepth) +
            '" data-address="' + esc(c.address || "") +
            '" data-confirmations="' + esc(conf) +
            '" data-frozen="' + (c.frozen ? "true" : "false") +
            '" data-fidelity-bond="' + (c.is_fidelity_bond ? "true" : "false") +
            '" aria-label="Coin ' + esc(formatBtc(c.value_sats)) + '">' +
            '<td class="coins-col-select">' +
            (c.is_fidelity_bond
              ? '<input type="checkbox" class="coin-check-bond" data-fidelity-bond="true" disabled title="Locked fidelity bond coins cannot be spent in Send or Mix" aria-label="Locked fidelity bond (non-selectable)" />'
              : '<input type="checkbox" class="coin-check" data-utxo="' +
                esc(c.utxo) + '" data-mixdepth="' + esc(md.mixdepth) +
                '" data-chain="' + esc(c.chain || "receive") +
                '" data-care="' + esc(care.kind) +
                '" data-value-sats="' + esc(String(Number(c.value_sats) || 0)) +
                '" data-hygiene-tone="' + esc(badge.tone) +
                '" aria-label="Select coin ' + esc(formatBtc(c.value_sats)) + '" />') +
            "</td>" +
            '<td class="coins-col-amount"><span class="coin-amt">' +
            esc(formatBtc(c.value_sats)) +
            '</span> <span class="coin-amt-sats">' + esc(formatSats(c.value_sats)) +
            "</span></td>" +
            '<td class="coins-col-label"><span class="coin-label">' + esc(label) +
            "</span></td>" +
            '<td class="coins-col-status">' +
            coinStatusPill(c, md.warnings, md.mixdepth) + "</td>" +
            '<td class="coins-col-conf"><span class="coin-conf">' +
            esc(confirmationLabel(conf)) + "</span></td>" +
            (expert
              ? '<td class="coins-col-address"><span class="addr coin-addr" title="' +
                esc(c.address || "") + '">' + esc(truncateAddress(c.address)) +
                "</span></td>" +
                '<td class="coins-col-outpoint"><span class="coin-outpoint mono">' +
                txidHtml(coinTxid, shortTxid(coinTxid, 6, 6) + (vout ? ":" + vout : "")) +
                "</span></td>" +
                '<td class="coins-col-md">' + esc(md.mixdepth) + "</td>"
              : "") +
            '<td class="coins-col-menu">' +
            '<button type="button" class="secondary compact row-menu-btn" data-action="open-context-menu" aria-label="Actions for this coin" title="Actions for this coin" aria-haspopup="menu">…</button>' +
            "</td></tr>";

          // Expandable detail: native disclosure, no wiring needed.
          const flags = [];
          if (c.is_fidelity_bond) flags.push(c.bond_expired ? "expired fidelity bond" : "locked fidelity bond" + (c.locktime ? " until " + String(c.locktime).slice(0, 10) : ""));
          if (c.frozen) flags.push("frozen");
          if (c.address_reused) flags.push("reused address");
          if (isChangeChain(c)) flags.push("leftover");
          if (conf === 0) flags.push("Unconfirmed");
          if (mode === "expert" && !c.is_fidelity_bond && c.podle_attempts_remaining != null) {
            const pMax = c.podle_attempts_max || 3;
            flags.push(
              c.podle_attempts_remaining === 0
                ? "0 of " + pMax + " mix attempts left (needs refresh)"
                : c.podle_attempts_remaining + " of " + pMax + " mix attempts left"
            );
          }
          let detail =
            '<tr class="coin-detail-row"><td colspan="' + esc(colCount) + '">' +
            '<details class="coin-details"><summary>Details</summary>' +
            '<div class="coin-detail-grid">' +
            '<div class="coin-detail-item"><span class="coin-detail-key">Address</span>' +
            '<span class="addr coin-detail-value" title="' + esc(c.address || "") + '">' +
            softBreakAddressHtml(c.address) + "</span>" +
            '<button type="button" class="secondary compact btn-copy btn-copy-addr" data-copy="' +
            esc(c.address || "") + '" aria-label="Copy coin address">Copy address</button></div>' +
            '<div class="coin-detail-item"><span class="coin-detail-key">Transaction</span>' +
            '<span class="coin-detail-value mono">' +
            txidHtml(coinTxid, shortTxid(coinTxid, 8, 6)) + "</span>" +
            '<button type="button" class="secondary compact btn-copy" data-copy="' +
            esc(coinTxid) + '" aria-label="Copy transaction id">Copy txid</button></div>' +
            '<div class="coin-detail-item"><span class="coin-detail-key">Outpoint</span>' +
            '<span class="coin-detail-value mono" title="' + esc(c.utxo) + '">outpoint ' +
            txidHtml(coinTxid, shortTxid(coinTxid, 6, 6) + (vout ? ":" + vout : "")) +
            "</span>" +
            '<button type="button" class="secondary compact btn-copy" data-copy="' +
            esc(c.utxo) + '" aria-label="Copy coin outpoint">Copy outpoint</button></div>' +
            '<div class="coin-detail-item"><span class="coin-detail-key">Label</span>' +
            '<span class="coin-detail-value">' + esc(label) + "</span></div>" +
            '<div class="coin-detail-item"><span class="coin-detail-key">Confirmations</span>' +
            '<span class="coin-detail-value">' + esc(confirmationLabel(conf)) + "</span></div>" +
            '<div class="coin-detail-item"><span class="coin-detail-key">Frozen</span>' +
            '<span class="coin-detail-value">' + (c.frozen ? "Yes — frozen" : "No") +
            "</span></div>" +
            '<div class="coin-detail-item"><span class="coin-detail-key">' +
            '<span class="easy-only">Pocket</span><span class="expert-only">Mixdepth</span></span>' +
            '<span class="coin-detail-value">' + esc(md.mixdepth) + "</span></div>" +
            '<div class="coin-detail-item"><span class="coin-detail-key">Care</span>' +
            '<span class="coin-detail-value">' + esc(care.label) +
            (flags.length ? " · " + esc(flags.join(", ")) : "") + "</span></div>";
          if (expert && c.derivation_path) {
            detail +=
              '<div class="coin-detail-item"><span class="coin-detail-key">Derivation path</span>' +
              '<span class="coin-detail-value mono">' + esc(c.derivation_path) +
              "</span></div>";
          }
          detail += "</div>";
          if (care.kind === "needs_care") {
            detail +=
              '<p class="hint care-easy-note easy-only">Needs care — leftover in this pocket. Spend alone or Mix again; Easy will not combine it with cleaner coins.</p>' +
              '<p class="hint care-expert-note expert-only">' + esc(care.expertNote) + "</p>";
          }
          for (const n of c.notes || []) {
            // Easy already explains a leftover with the Needs care note.
            const quietChange =
              care.kind === "needs_care" && /^Change output\b/i.test(String(n || ""));
            const noteText = String(n || "");
            const easyNote = noteText
              .replace(/mixdepths/gi, "pockets")
              .replace(/mixdepth/gi, "pocket");
            detail +=
              '<div class="hint coin-note' + (quietChange ? " expert-only" : "") + '">' +
              (quietChange
                ? esc(noteText)
                : '<span class="easy-only">' + esc(easyNote) +
                  '</span><span class="expert-only">' + esc(noteText) + "</span>") +
              "</div>";
          }
          detail += '<p class="hint">' + esc(EXPLORER_PRIVACY_NOTE) + "</p>";
          detail += "</details></td></tr>";
          html += detail;
        }
        html += "</tbody></table></div>";
      }
      html += "</section>";
    }
    html += "</div>";
    if (hideEmpty && hiddenEmptyCount > 0) {
      html += '<p class="hint coins-hidden-empty-note">' +
        (hiddenEmptyCount === mixdepths.length
          ? "All pockets are empty and hidden. Turn off “Hide empty pockets” to see them."
          : esc(hiddenEmptyCount) + (hiddenEmptyCount === 1 ? " empty pocket" : " empty pockets") +
            " hidden.") +
        "</p>";
    }

    return {
      html,
      mixdepthCount: mixdepths.length,
      emptyCount,
      coinCount,
      synced: !!view.synced,
      totalSats: Number(view.total_sats) || 0,
      mode: mode,
      filter: coinFilter,
      sort: coinSort,
      sortDirection: sortDirection,
      hideEmpty: hideEmpty,
      hiddenEmptyCount: hiddenEmptyCount,
      summary: summary,
    };
  }

  /**
   * Inspect selected coin checkboxes (DOM-like objects with dataset/getAttribute).
   * Easy hard-blocks cross-mixdepth and mixing change with receive coins.
   * Expert returns mandatory warnings for the same risks (never silent).
   */
  function evaluateSelectionSafety(selected, mode) {
    const items = Array.isArray(selected) ? selected : [];
    const m = String(mode || "easy").toLowerCase() === "expert" ? "expert" : "easy";
    const mixdepths = [];
    const chains = [];
    for (const el of items) {
      let md = null;
      let chain = "receive";
      if (el && typeof el.getAttribute === "function") {
        md = el.getAttribute("data-mixdepth");
        chain = el.getAttribute("data-chain") || "receive";
      } else if (el && el.dataset) {
        md = el.dataset.mixdepth;
        chain = el.dataset.chain || "receive";
      } else if (el && typeof el === "object") {
        md = el.mixdepth;
        chain = el.chain || "receive";
      }
      if (md != null && md !== "") mixdepths.push(String(md));
      chains.push(String(chain || "receive").toLowerCase());
    }
    const uniqueMd = Array.from(new Set(mixdepths));
    const hasChange = chains.some((c) => c === "change");
    const hasReceive = chains.some((c) => c !== "change");
    const hardBlocks = [];
    const warnings = [];

    if (uniqueMd.length > 1) {
      const msg =
        "Selected coins span mixdepths " +
        uniqueMd.join(", ") +
        ". Spending them together links those privacy pockets.";
      if (m === "easy") {
        hardBlocks.push({
          code: "easy_cross_mixdepth",
          message: msg + " Easy mode blocks this selection.",
          mixdepths_involved: uniqueMd.map(Number),
        });
      } else {
        warnings.push({
          code: "expert_cross_mixdepth_warn",
          message:
            msg +
            " Expert mode still allows the dry-run, but Confirm/Send would deanonymize across pockets.",
          mixdepths_involved: uniqueMd.map(Number),
        });
      }
    }

    if (hasChange && hasReceive && items.length > 1) {
      if (m === "easy") {
        hardBlocks.push({
          code: "easy_change_merge",
          message: easyRestrictionMessage("easy_change_merge"),
          mixdepths_involved: uniqueMd.map(Number),
        });
      } else {
        warnings.push({
          code: "expert_change_merge_warn",
          message:
            "This selection mixes leftover change-chain coins with other coins. That can link pre-mix history to cleaner funds. Proceed only if you accept the privacy trade-off.",
          mixdepths_involved: uniqueMd.map(Number),
        });
      }
    }

    return {
      mode: m,
      ok: hardBlocks.length === 0,
      hardBlocks: hardBlocks,
      warnings: warnings,
      mixdepths: uniqueMd,
      hasChange: hasChange,
      hasReceive: hasReceive,
    };
  }

  function renderSelectionSafety(result) {
    if (!result) return { html: "" };
    let html = "";
    if (result.hardBlocks && result.hardBlocks.length) {
      html += '<div class="selection-safety hard-block" role="alert">';
      html += "<p><strong>Blocked in Easy mode</strong></p>";
      html +=
        '<p class="hint">Why: leftovers marked Needs care stay separate from cleaner coins, and each send stays inside one privacy pocket.</p><ul>';
      for (const b of result.hardBlocks) {
        html += warningItemHtml(
          { code: b.code, message: b.message || easyRestrictionMessage(b.code), mixdepths_involved: b.mixdepths_involved },
          "sev-block"
        );
      }
      html += "</ul></div>";
    }
    if (result.warnings && result.warnings.length) {
      html += '<div class="selection-safety expert-warn" role="status">';
      html += "<p><strong>Privacy warning (Expert)</strong></p><ul>";
      for (const w of result.warnings) {
        html += warningItemHtml(w, "sev-warn");
      }
      html += "</ul></div>";
    }
    return { html: html, ok: !!result.ok };
  }

  /** Dry-run spend check result. Never implies a broadcast. */
  function renderSpendCheck(check) {
    if (!check) {
      return { html: "", allowed: false, className: "spend-check" };
    }
    const allowed = !!check.allowed;
    const className = allowed ? "spend-check ok" : "spend-check blocked";
    let html = '<div class="' + className + '">';
    html +=
      "<p><strong>" +
      (allowed ? "These coins can be spent together. Nothing was sent." : "These coins should not be spent together. Nothing was sent.") +
      "</strong></p>";
    html +=
      '<p class="hint">Total ' +
      esc(formatSats(check.total_sats)) +
      (check.mixdepth != null
        ? '<span class="easy-only"> · Pocket ' +
          esc(check.mixdepth) +
          '</span><span class="expert-only"> · Mixdepth ' +
          esc(check.mixdepth) +
          "</span>"
        : "") +
      "</p>";
    const list = (title, items, cls) => {
      if (!items || !items.length) return "";
      return (
        "<h4>" +
        title +
        "</h4><ul>" +
        items.map((w) => warningItemHtml(w, cls)).join("") +
        "</ul>"
      );
    };
    html += list("Blocks", check.blocks, "sev-block");
    html += list("Warnings", check.warnings, "sev-warn");
    html += "</div>";
    return {
      html,
      allowed,
      className,
      blockCodes: (check.blocks || []).map((b) => b.code),
      warnCodes: (check.warnings || []).map((w) => w.code),
    };
  }

  /** Fresh receive-address card (may include gap-limit warning). */
  function renderReceiveAddress(info, opts) {
    if (!info) return { html: "", hasGapWarning: false };
    opts = opts || {};
    const mode = String(opts.mode || "easy").toLowerCase() === "expert" ? "expert" : "easy";
    const warns = info.warnings || [];
    const hasGap = warns.some((w) => w.code === "gap_limit");
    const addr = info.address || "";
    let qrSvg = "";
    if (addr && typeof globalThis.VelumQr !== "undefined" && VelumQr.toSvg) {
      try {
        qrSvg = VelumQr.toSvg(addr, { modulePx: 3, margin: 4, label: "Receive address QR code" });
      } catch (e) {
        qrSvg = "";
      }
    }
    let html =
      '<div class="recv-card" data-mode="' +
      esc(mode) +
      '">' +
      '<p class="recv-title"><strong>Receive</strong></p>' +
      '<p class="hint recv-lead">Share this address to receive. Use a <strong>fresh address every time</strong> — after this one receives coins, the next unused address is shown automatically.</p>';
    if (qrSvg) {
      html += '<div class="recv-qr">' + qrSvg + "</div>";
    } else {
      html +=
        '<p class="hint recv-qr-missing">QR code unavailable in this view — copy the address below.</p>';
    }
    html += '<div class="recv-body">';
    html +=
      '<p class="addr recv-addr">' +
      softBreakAddressHtml(addr) +
      "</p>";
    const recvMd = info.mixdepth != null ? Number(info.mixdepth) : 0;
    const recvPocketRole = recvMd === 0 ? "Deposit / Unmixed" : "Mixed";
    html +=
      '<p class="hint easy-only"><strong>Privacy pocket ' +
      esc(String(recvMd)) +
      " · " +
      recvPocketRole +
      "</strong> — coins received here stay in this pocket until you Mix or send them.</p>";
    html +=
      '<p class="hint recv-conf-note">Incoming payments from outside appear once they get <strong>1 confirmation</strong> (~10 minutes on average, auto-synced every 90 seconds). Neutrino verifies blocks privately over Tor and never queries third-party mempool servers with your addresses.</p>';
    html +=
      '<p class="hint expert-only"><strong>' +
      esc(info.label || "Mixdepth " + info.mixdepth) +
      "</strong> · index " +
      esc(info.index) +
      "</p>";
    html +=
      '<p class="hint expert-only recv-derivation">' +
      esc(info.derivation_path || "") +
      "</p>";
    html += "</div>";
    html += '<div class="row compact-row recv-actions">';
    html +=
      '<button type="button" class="secondary btn-recv-copy" data-address="' +
      esc(addr) +
      '">Copy address</button>';
    html +=
      '<button type="button" class="btn-recv-new">New address</button>';
    html += "</div>";
    for (const w of warns) {
      html +=
        '<div class="recv-warn ' +
        severityClass(w.severity) +
        '"><span class="easy-only">' +
        esc(easyPocketText(w.message)) +
        '</span><span class="expert-only"><code class="warn-code">' +
        esc(w.code) +
        "</code> " +
        esc(w.message) +
        "</span></div>";
    }
    html += "</div>";
    return {
      html,
      hasGapWarning: hasGap,
      address: addr,
      mixdepth: info.mixdepth != null ? info.mixdepth : 0,
      mode: mode,
    };
  }

  /**
   * Invariant checks the UI relies on. Returns a list of problem strings
   * (empty = OK). Used by tests and optionally by a debug banner.
   */
  function validateCoinListInvariants(view) {
    const problems = [];
    if (!view || !Array.isArray(view.mixdepths)) {
      problems.push("missing mixdepths array");
      return problems;
    }
    const seen = new Set();
    for (let i = 0; i < view.mixdepths.length; i++) {
      const md = view.mixdepths[i];
      if (md.mixdepth !== i) {
        problems.push("mixdepth " + i + " slot holds MD" + md.mixdepth + " (gaps/merges forbidden)");
      }
      if (seen.has(md.mixdepth)) problems.push("duplicate mixdepth " + md.mixdepth);
      seen.add(md.mixdepth);
      for (const c of md.coins || []) {
        if (!c.utxo) problems.push("MD" + md.mixdepth + " has a coin without utxo id");
      }
    }
    return problems;
  }

  function assertSeparated(view, expectedCount) {
    const problems = validateCoinListInvariants(view);
    if (typeof expectedCount === "number" && view.mixdepths.length !== expectedCount) {
      problems.push(
        "expected " + expectedCount + " mixdepth slots, got " + view.mixdepths.length
      );
    }
    return problems;
  }


  /**
   * Coins tab lead copy — Easy vs Expert.
   */
  function renderCoinsLead(mode) {
    const m = String(mode || "easy").toLowerCase() === "expert" ? "expert" : "easy";
    if (m === "expert") {
      return {
        html:
          '<p class="hint coins-lead" data-mode="expert">Every coin shows its mixdepth, confirmations, chain, and care label. <strong>Cleaner</strong> = external receive coin; <strong>Caution</strong> = reused address, unconfirmed, or hygiene warning; <strong>Needs care</strong> = change-chain leftover. Select coins to see totals; combining across mixdepths links pockets and needs acknowledgment. Nothing is broadcast until you confirm in Send.</p>',
        mode: m,
      };
    }
    return {
      html:
        '<p class="hint coins-lead" data-mode="easy">Each section below is one privacy pocket. <strong>Cleaner</strong> coins are the safer ones to send after a Mix. <strong>Caution</strong> means check first (for example, an address was reused or a coin is still confirming). <strong>Needs care</strong> means a leftover — send it alone or Mix it again. Easy mode will not let you combine coins from different pockets.</p>',
      mode: m,
    };
  }

  /**
   * Selection / combine toolbar summary for the Coins manager.
   * @param {Array<{utxo:string,mixdepth:string|number,tone:string}>} selected
   * @param {string} mode
   */
  function renderCombineBar(selected, mode) {
    const m = String(mode || "easy").toLowerCase() === "expert" ? "expert" : "easy";
    const items = Array.isArray(selected) ? selected : [];
    let html =
      '<div class="combine-bar card quiet-card' +
      (items.length ? "" : " combine-bar-empty") +
      '" id="combine-bar" data-mode="' +
      esc(m) +
      '">';
    const selTotal = items.reduce((sum, i) => sum + (Number(i.value_sats) || 0), 0);
    html += '<div class="card-head"><h3 class="section-title">Selection</h3>';
    html +=
      '<span class="hint selection-total">' + esc(String(items.length)) + " coin" + (items.length === 1 ? "" : "s") +
      (selTotal > 0 ? " · <strong>" + esc(formatSats(selTotal)) + "</strong> (" + esc(formatBtc(selTotal)) + ")" : "") +
      "</span></div>";
    if (!items.length) {
      html += '<p class="hint">Select one coin to send, or several to combine (when allowed). Prefer <strong>Cleaner</strong> coins after a Mix; leave <strong>Needs care</strong> leftovers separate.</p>';
      html += "</div>";
      return { html: html, count: 0, canSendOne: false, canCombine: false, blockedReason: null };
    }
    const mds = Array.from(new Set(items.map((i) => String(i.mixdepth))));
    const tones = Array.from(new Set(items.map((i) => String(i.tone || "good"))));
    const chains = Array.from(
      new Set(items.map((i) => String(i.chain || "receive").toLowerCase()))
    );
    const cares = Array.from(new Set(items.map((i) => String(i.care || (String(i.tone || "good") === "good" ? "cleaner" : "needs_care")))));
    if (mds.length > 1) {
      html +=
        '<p class="easy-rail-note selection-isolation">These coins span ' + esc(String(mds.length)) +
        " pockets. Spending them together would link those pockets — pocket isolation would be lost.</p>";
    }
    html +=
      '<p class="hint"><span class="easy-only">Pocket' +
      (mds.length > 1 ? "s" : "") +
      ": <strong>" +
      esc(mds.join(", ")) +
      '</strong></span><span class="expert-only">Mixdepth' +
      (mds.length > 1 ? "s" : "") +
      ": <strong>" +
      esc(mds.map((x) => "MD" + x).join(", ")) +
      "</strong></span></p>";
    let blockedReason = null;
    let blockedCode = null;
    let canCombine = items.length >= 2;
    let canSendOne = items.length === 1;
    const hasChange = chains.includes("change");
    const hasReceive = chains.some((c) => c !== "change");
    const mixesCare =
      cares.includes("cleaner") &&
      cares.some((c) => c === "needs_care" || c === "caution");
    if (mds.length > 1) {
      canCombine = false;
      blockedCode = "cross_mixdepth";
      blockedReason =
        m === "easy"
          ? easyRestrictionMessage("cross_mixdepth")
          : "Combining across mixdepths is blocked — that would link separate privacy pockets.";
    } else if (m === "easy" && hasChange && hasReceive && items.length > 1) {
      canCombine = false;
      blockedCode = "leftover_with_clean";
      blockedReason = easyRestrictionMessage("leftover_with_clean");
    } else if (
      m === "easy" &&
      items.length > 1 &&
      ((tones.length > 1 && tones.includes("good") && tones.some((t) => t !== "good")) ||
        mixesCare)
    ) {
      canCombine = false;
      blockedCode = "linked_with_clean";
      blockedReason = easyRestrictionMessage("linked_with_clean");
    }
    if (blockedReason) {
      html +=
        '<p class="easy-rail-note" data-restriction-code="' +
        esc(blockedCode || "") +
        '">' +
        esc(blockedReason) +
        "</p>";
    } else if (items.length >= 2) {
      html +=
        '<p class="hint"><span class="easy-only">Combining ' +
        esc(String(items.length)) +
        " outputs in pocket " +
        esc(mds[0]) +
        '.</span><span class="expert-only">Combining ' +
        esc(String(items.length)) +
        " outputs in Mixdepth " +
        esc(mds[0]) +
        ".</span></p>";
    } else {
      const careHint =
        String(items[0].care || "") === "needs_care" || String(items[0].chain || "") === "change"
          ? " This coin Needs care — fine to send alone."
          : " Prefer Cleaner coins when you have a choice.";
      html +=
        '<p class="hint"><span class="easy-only">Single-coin send from pocket ' +
        esc(mds[0]) +
        "." +
        careHint +
        '</span><span class="expert-only">Single-coin send from Mixdepth ' +
        esc(mds[0]) +
        "." +
        careHint +
        "</span></p>";
    }
    html += '<div class="row compact-row">';
    html +=
      '<button type="button" id="btn-send-selected" ' +
      (canSendOne || (canCombine && items.length >= 1) ? "" : "disabled ") +
      ">" +
      (items.length === 1 ? "Check send from this coin" : "Check combined send") +
      "</button>";
    html += '<button type="button" id="btn-clear-selection-bar" class="secondary">Clear</button>';
    html += "</div></div>";
    return {
      html: html,
      count: items.length,
      canSendOne: canSendOne,
      canCombine: canCombine,
      blockedReason: blockedReason,
      blockedCode: blockedCode,
      mixdepths: mds,
      chains: chains,
    };
  }

  /**
   * Easy-mode hard rails for coin selection.
   * Prefer prevent over warn: one mixdepth only; do not mix caution/linked
   * leftovers with clean (good) coins in the same selection.
   *
   * @param {HTMLInputElement[]} checks currently checked coin checkboxes
   * @param {HTMLInputElement} changed the checkbox that just changed
   * @returns {{ allowed: boolean, reason: string|null, action: 'ok'|'uncheck'|'clear_others' }}
   */
  function easySelectionGuard(checks, changed) {
    const checked = (checks || []).filter((el) => el && el.checked);
    if (!changed || !changed.checked) {
      return { allowed: true, reason: null, action: "ok", code: null };
    }
    const md = String(changed.getAttribute("data-mixdepth") || "");
    const tone = String(changed.getAttribute("data-hygiene-tone") || "good");
    const chain = String(changed.getAttribute("data-chain") || "receive").toLowerCase();
    const care = String(
      changed.getAttribute("data-care") || (tone === "good" ? "cleaner" : "needs_care")
    );
    const others = checked.filter((el) => el !== changed);
    for (const el of others) {
      const otherMd = String(el.getAttribute("data-mixdepth") || "");
      if (otherMd !== md) {
        return {
          allowed: false,
          reason: easyRestrictionMessage("cross_mixdepth"),
          action: "uncheck",
          code: "cross_mixdepth",
        };
      }
      const otherChain = String(el.getAttribute("data-chain") || "receive").toLowerCase();
      const otherTone = String(el.getAttribute("data-hygiene-tone") || "good");
      const otherCare = String(
        el.getAttribute("data-care") || (otherTone === "good" ? "cleaner" : "needs_care")
      );
      const leftoverWithCleaner =
        (chain === "change" && otherChain !== "change") ||
        (chain !== "change" && otherChain === "change") ||
        (care === "needs_care" && otherCare === "cleaner") ||
        (care === "cleaner" && otherCare === "needs_care");
      if (leftoverWithCleaner) {
        return {
          allowed: false,
          reason: easyRestrictionMessage("leftover_with_clean"),
          action: "uncheck",
          code: "leftover_with_clean",
        };
      }
      const mixedCleanAndLinked =
        (tone === "good" && otherTone !== "good") ||
        (tone !== "good" && otherTone === "good");
      if (mixedCleanAndLinked) {
        return {
          allowed: false,
          reason: easyRestrictionMessage("linked_with_clean"),
          action: "uncheck",
          code: "linked_with_clean",
        };
      }
    }
    return { allowed: true, reason: null, action: "ok", code: null };
  }

  /**
   * Expert-mode mandatory warnings before a spend that weakens privacy/safety.
   * Blocks (cross-mixdepth, frozen) stay hard stops; warnings need acknowledgment.
   */
  function expertPrivacyWarnings(check) {
    const out = [];
    if (!check) return out;
    for (const b of check.blocks || []) {
      out.push({
        severity: "block",
        code: b.code || "block",
        message: b.message || "This selection is blocked.",
        requiresAck: false,
      });
    }
    for (const w of check.warnings || []) {
      const code = String(w.code || "");
      const deanonymizing =
        /address_reuse|reuse|unconfirmed|cross_mixdepth|merge|link/i.test(code) ||
        /link|reuse|unconfirmed|deanonym|weaken/i.test(String(w.message || ""));
      if (deanonymizing) {
        out.push({
          severity: "warn",
          code: code || "privacy_warning",
          message: w.message || "This may weaken privacy.",
          requiresAck: true,
        });
      }
    }
    return out;
  }

  function renderExpertPrivacyGate(warnings, acked) {
    const needs = (warnings || []).filter((w) => w.requiresAck);
    if (!needs.length) {
      return { html: "", needsAck: false, canProceed: true };
    }
    let html = '<div class="privacy-warning" id="expert-privacy-gate" role="alert">';
    html += "<p><strong>Privacy warning</strong></p>";
    html +=
      '<p class="hint">Expert mode lets you continue, but these issues can deanonymize or weaken safety:</p><ul>';
    for (const w of needs) {
      html +=
        '<li><code class="warn-code">' +
        esc(w.code) +
        "</code> " +
        esc(w.message) +
        "</li>";
    }
    html += "</ul>";
    html +=
      '<label class="confirm"><input type="checkbox" id="expert-privacy-ack" ' +
      (acked ? "checked " : "") +
      '/> <span>I understand this can weaken privacy or safety.</span></label>';
    html += "</div>";
    return { html: html, needsAck: true, canProceed: !!acked };
  }


  /**
   * Classify a coin for the redesigned Wasabi + Sparrow Coins tab.
   */
  function classifyCoinPrivacy(coin, mixdepth, mdWarnings) {
    coin = coin || {};
    const md = Number(mixdepth) || 0;
    const conf = Math.max(0, Math.floor(Number(coin.confirmations) || 0));
    const change = isChangeChain(coin);
    const care = classifyCoinCare(coin, mdWarnings);
    if (coin.is_fidelity_bond) {
      return {
        bucket: "bond",
        label: "Bond",
        dotClass: "coins-dot-frozen",
        statusLabel: coin.bond_expired ? "Expired bond" : "Locked bond",
        statusClass: "st-frozen",
        actionKind: "bond",
      };
    }
    if (coin.frozen) {
      return {
        bucket: "frozen",
        label: "Frozen",
        dotClass: "coins-dot-frozen",
        statusLabel: "Held back",
        statusClass: "st-frozen",
        actionKind: "unfreeze",
      };
    }
    if (conf === 0) {
      return {
        bucket: "confirming",
        label: "Confirming",
        dotClass: "coins-dot-confirm",
        statusLabel: "\u23F3 0/1 conf",
        statusClass: "st-wait",
        actionKind: "waiting",
      };
    }
    if (md > 0 && !change) {
      const hasWarn = care && care.kind === "caution";
      return {
        bucket: "private",
        label: "Private",
        dotClass: "coins-dot-private",
        statusLabel: hasWarn ? "Caution" : "\u2713 Confirmed",
        statusClass: hasWarn ? "st-wait" : "st-ok",
        actionKind: "send",
      };
    }
    return {
      bucket: "unmixed",
      label: change ? "Leftover" : "Unmixed",
      dotClass: "coins-dot-unmixed",
      statusLabel: change ? "Needs care" : "\u2713 Confirmed",
      statusClass: change ? "st-wait" : "st-ok",
      actionKind: "mix",
    };
  }

  /**
   * Redesigned Wasabi + Sparrow Coins tab renderer.
   * Preserves all real wallet data and actions in both Dark/Copper and Light/Copper.
   */
  function renderCoinsTab(view, opts) {
    opts = opts || {};
    const mode = String(opts.mode || "easy").toLowerCase() === "expert" ? "expert" : "easy";
    const filter = String(opts.filter || "all").toLowerCase();
    const search = String(opts.search || "").trim();
    const searchLower = search.toLowerCase();
    const expanded = opts.expanded && typeof opts.expanded === "object" ? opts.expanded : {};
    const editingLabel = opts.editingLabel ? String(opts.editingLabel) : "";
    const labelsMap = opts.labels && typeof opts.labels === "object" ? opts.labels : {};
    const selectedSet = new Set(Array.isArray(opts.selected) ? opts.selected.map(String) : []);
    const mixdepths = (view && Array.isArray(view.mixdepths)) ? view.mixdepths : [];

    // Flatten all coins with pocket context
    const allEntries = [];
    for (let i = 0; i < mixdepths.length; i++) {
      const g = mixdepths[i] || {};
      const md = g.mixdepth != null ? Number(g.mixdepth) : i;
      const warns = Array.isArray(g.warnings) ? g.warnings : [];
      const list = Array.isArray(g.coins) ? g.coins : [];
      for (let j = 0; j < list.length; j++) {
        const c = list[j];
        if (!c) continue;
        const utxo = String(c.utxo || "");
        const customLabel = labelsMap[utxo] != null ? String(labelsMap[utxo]).trim() : "";
        const ownLabel = customLabel || String(c.label || "").trim();
        const priv = classifyCoinPrivacy(c, md, warns);
        const care = classifyCoinCare(c, warns);
        const sats = Math.max(0, Number(c.value_sats) || 0);
        allEntries.push({
          coin: c,
          utxo: utxo,
          mixdepth: md,
          warnings: warns,
          sats: sats,
          ownLabel: ownLabel,
          displayLabel: ownLabel || coinLabel(c, md),
          priv: priv,
          care: care,
        });
      }
    }

    // Privacy summary totals (Wasabi-style: Private / Confirming / Unmixed)
    let totalSats = 0;
    let privateSats = 0, privateCount = 0;
    let confirmingSats = 0, confirmingCount = 0;
    let unmixedSats = 0, unmixedCount = 0;
    let frozenCount = 0;
    let firstUnmixedPocket = null;
    for (let i = 0; i < allEntries.length; i++) {
      const e = allEntries[i];
      totalSats += e.sats;
      if (e.priv.bucket === "frozen") {
        frozenCount += 1;
        // Count frozen coins in their underlying privacy bucket for the bar
        if (e.mixdepth > 0 && !isChangeChain(e.coin)) {
          privateSats += e.sats;
          privateCount += 1;
        } else {
          unmixedSats += e.sats;
          unmixedCount += 1;
        }
      } else if (e.priv.bucket === "private") {
        privateSats += e.sats;
        privateCount += 1;
      } else if (e.priv.bucket === "confirming") {
        confirmingSats += e.sats;
        confirmingCount += 1;
      } else {
        unmixedSats += e.sats;
        unmixedCount += 1;
        if (firstUnmixedPocket == null && !e.coin.is_fidelity_bond && Number(e.coin.confirmations) > 0) {
          firstUnmixedPocket = e.mixdepth;
        }
      }
    }

    const privacyPct = totalSats > 0 ? Math.round((privateSats / totalSats) * 100) : 0;
    const pctPrivate = totalSats > 0 ? (privateSats / totalSats) * 100 : 0;
    const pctConfirm = totalSats > 0 ? (confirmingSats / totalSats) * 100 : 0;
    const pctUnmixed = totalSats > 0 ? (unmixedSats / totalSats) * 100 : 0;

    // Filter pill counts
    const pillCounts = {
      all: allEntries.length,
      private: allEntries.filter(function (e) { return e.priv.bucket === "private"; }).length,
      unmixed: allEntries.filter(function (e) { return e.priv.bucket === "unmixed"; }).length,
      confirming: allEntries.filter(function (e) { return e.priv.bucket === "confirming"; }).length,
      frozen: frozenCount,
    };

    // Apply filter + search
    const visible = allEntries.filter(function (e) {
      if (filter === "private" && e.priv.bucket !== "private") return false;
      if (filter === "unmixed" && e.priv.bucket !== "unmixed") return false;
      if (filter === "confirming" && e.priv.bucket !== "confirming") return false;
      if (filter === "frozen" && e.priv.bucket !== "frozen") return false;
      if (searchLower) {
        const pocketTxt = ("pocket " + e.mixdepth + " md" + e.mixdepth + " mixdepth " + e.mixdepth).toLowerCase();
        const hay = (
          e.ownLabel + " " + e.displayLabel + " " + pocketTxt + " " +
          e.priv.label + " " + e.utxo + " " + String(e.coin.address || "")
        ).toLowerCase();
        if (!hay.includes(searchLower)) return false;
      }
      return true;
    });

    // Sort: Private first, Confirming, Unmixed, Frozen, Bond; within bucket by amount desc
    const bucketOrder = { private: 0, confirming: 1, unmixed: 2, frozen: 3, bond: 4 };
    visible.sort(function (a, b) {
      const bo = (bucketOrder[a.priv.bucket] ?? 9) - (bucketOrder[b.priv.bucket] ?? 9);
      if (bo !== 0) return bo;
      return b.sats - a.sats;
    });

    const pocketWord = mode === "expert" ? "MD " : "Pocket ";
    const mixTargetMd = firstUnmixedPocket != null ? firstUnmixedPocket : preferMixPocket(view);

    let html = '<div class="coins-v2" data-mode="' + esc(mode) + '">';

    // Header row
    html += '<div class="coins-v2-head">' +
      '<div>' +
      '<h2 class="coins-v2-title">Coins</h2>' +
      '<p class="coins-v2-subtitle">See which coins are private, freeze coins you want to hold, or spend specific coins.</p>' +
      '</div>' +
      '<div class="coins-v2-head-actions">' +
      '<button type="button" class="coins-head-btn" data-action="coins-refresh" title="Refresh the coin list" aria-label="Refresh the coin list">Refresh</button>' +
      (mode === "expert"
        ? '<button type="button" class="coins-head-btn" data-action="coins-hygiene" title="Check wallet privacy warnings" aria-label="Check wallet privacy warnings">Privacy check</button>'
        : "") +
      '<button type="button" class="coins-head-btn coins-head-btn-primary" data-action="mix-unmixed" data-mixdepth="' +
      esc(String(mixTargetMd)) + '" title="Open Mix for ' + esc(pocketWord + mixTargetMd) +
      '" aria-label="Mix unmixed coins from ' + esc(pocketWord + mixTargetMd) + '"' +
      (allEntries.length === 0 ? " disabled" : "") + '>Mix unmixed coins</button>' +
      '</div>' +
      '</div>';

    // Top Wasabi-style Wallet Privacy summary card
    html += '<section class="coins-privacy-card" aria-label="Wallet privacy summary">' +
      '<div class="coins-privacy-top">' +
      '<div class="coins-privacy-pct">Wallet privacy: <span class="coins-privacy-pct-val">' +
      (totalSats > 0 ? esc(String(privacyPct)) + "% private" : "No coins yet") +
      '</span></div>' +
      '<div class="coins-privacy-total">' + esc(formatBtc(totalSats)) + " across " +
      esc(String(allEntries.length)) + " coin" + (allEntries.length === 1 ? "" : "s") + "</div>" +
      '</div>' +
      '<div class="coins-bar-track" role="img" aria-label="Wallet privacy: ' + esc(String(privacyPct)) + '% private">' +
      (pctPrivate > 0 ? '<span class="coins-bar-seg coins-seg-private" style="width:' + pctPrivate.toFixed(2) + '%"></span>' : "") +
      (pctConfirm > 0 ? '<span class="coins-bar-seg coins-seg-confirm" style="width:' + pctConfirm.toFixed(2) + '%"></span>' : "") +
      (pctUnmixed > 0 ? '<span class="coins-bar-seg coins-seg-unmixed" style="width:' + pctUnmixed.toFixed(2) + '%"></span>' : "") +
      '</div>' +
      '<div class="coins-legend">' +
      '<span class="coins-legend-item"><span class="coins-swatch coins-seg-private" aria-hidden="true"></span>Private \u00B7 ' +
      esc(formatBtc(privateSats)) + " (" + esc(String(privateCount)) + " coin" + (privateCount === 1 ? "" : "s") + ")</span>" +
      '<span class="coins-legend-item"><span class="coins-swatch coins-seg-confirm" aria-hidden="true"></span>Confirming mix \u00B7 ' +
      esc(formatBtc(confirmingSats)) + " (" + esc(String(confirmingCount)) + " coin" + (confirmingCount === 1 ? "" : "s") + ")</span>" +
      '<span class="coins-legend-item"><span class="coins-swatch coins-seg-unmixed" aria-hidden="true"></span>Unmixed \u00B7 ' +
      esc(formatBtc(unmixedSats)) + " (" + esc(String(unmixedCount)) + " coin" + (unmixedCount === 1 ? "" : "s") + ")</span>" +
      '</div>' +
      '</section>';

    // Filter pills + search
    const pills = [
      { id: "all", label: "All coins", count: pillCounts.all },
      { id: "private", label: "Private", count: pillCounts.private },
      { id: "unmixed", label: mode === "expert" ? "Unmixed \u00B7 MD 0" : "Unmixed \u00B7 Pocket 0", count: pillCounts.unmixed },
      { id: "confirming", label: "Confirming", count: pillCounts.confirming },
      { id: "frozen", label: "Frozen", count: pillCounts.frozen },
    ];
    html += '<div class="coins-filters-row">' +
      '<div class="coins-pill-group" role="tablist" aria-label="Filter coins">';
    for (let i = 0; i < pills.length; i++) {
      const p = pills[i];
      const active = filter === p.id || (filter === "" && p.id === "all");
      html += '<button type="button" class="coins-pill' + (active ? " active" : "") +
        '" role="tab" aria-selected="' + (active ? "true" : "false") +
        '" data-action="coins-filter" data-filter="' + esc(p.id) +
        '" title="Show ' + esc(p.label) + '" aria-label="Show ' + esc(p.label) + ' (' + esc(String(p.count)) + ')">' +
        esc(p.label) + '<span class="coins-pill-cnt">' + esc(String(p.count)) + "</span></button>";
    }
    html += '</div>' +
      '<input type="search" id="coins-search" class="coins-search-input" placeholder="Filter by label or pocket\u2026" value="' +
      esc(search) + '" aria-label="Filter coins by label or pocket" />' +
      '</div>';

    // Sparrow-style 5-column coin table
    html += '<section class="coins-table-card">';
    if (allEntries.length === 0) {
      html += '<div class="coins-v2-empty">' +
        '<p><strong>No coins in this wallet yet.</strong></p>' +
        '<p class="hint">Receive bitcoin into Pocket 0, then Mix it to build private coins.</p>' +
        '</div>';
    } else if (visible.length === 0) {
      html += '<div class="coins-v2-empty">' +
        '<p><strong>No coins match this filter.</strong></p>' +
        '<p class="hint">Try switching back to All coins or clearing the search box.</p>' +
        '</div>';
    } else {
      html += '<div class="coins-table-head" role="row">' +
        '<span class="coins-col-check"></span>' +
        '<span>PRIVACY</span>' +
        '<span>AMOUNT</span>' +
        '<span>POCKET &amp; LABEL</span>' +
        '<span>STATUS</span>' +
        '<span class="coins-col-actions-h">ACTIONS</span>' +
        '</div>';

      for (let i = 0; i < visible.length; i++) {
        const e = visible[i];
        const c = e.coin;
        const isExp = !!expanded[e.utxo];
        const isSel = selectedSet.has(e.utxo);
        const isEditing = editingLabel === e.utxo;
        const conf = Math.max(0, Math.floor(Number(c.confirmations) || 0));
        const txid = String(c.txid || (e.utxo.includes(":") ? e.utxo.split(":")[0] : ""));
        const vout = e.utxo.includes(":") ? e.utxo.split(":")[1] : "";
        const shortOut = txid ? shortTxid(txid, 8, 4) + (vout !== "" ? ":" + vout : "") : e.utxo;
        const tone = e.care ? e.care.tone : "good";
        const careKind = e.care ? e.care.kind : "cleaner";
        const chain = String(c.chain || "receive").toLowerCase();
        const checkDisabled = !!c.is_fidelity_bond;

        let privacyDot = '<span class="coins-dot ' + esc(e.priv.dotClass) + '" aria-hidden="true"></span>';
        if (e.priv.bucket === "frozen") {
          privacyDot = '<span class="coins-dot-ico coins-dot-frozen-ico" aria-hidden="true">\u2744</span>';
        } else if (e.priv.bucket === "unmixed") {
          privacyDot = '<span class="coins-dot-ring" aria-hidden="true"></span>';
        }

        // Primary row action
        const coinDescription = esc(formatSats(e.sats) + " in " + pocketWord + e.mixdepth +
          (e.ownLabel ? " (" + e.ownLabel + ")" : ""));
        let primaryBtn = "";
        if (e.priv.actionKind === "send") {
          primaryBtn = '<button type="button" class="coins-act-btn btn-send-one" data-utxo="' +
            esc(e.utxo) + '" data-mixdepth="' + esc(String(e.mixdepth)) +
            '" title="Send this coin" aria-label="Send this coin: ' + coinDescription + '">Send</button>';
        } else if (e.priv.actionKind === "mix") {
          primaryBtn = '<button type="button" class="coins-act-btn copper btn-mix-pocket" data-mixdepth="' +
            esc(String(e.mixdepth)) + '" title="Mix coins from ' + esc(pocketWord + e.mixdepth) +
            '" aria-label="Mix coins from ' + esc(pocketWord + e.mixdepth) + '">Mix now</button>';
        } else if (e.priv.actionKind === "unfreeze") {
          primaryBtn = '<button type="button" class="coins-act-btn btn-unfreeze" data-utxo="' +
            esc(e.utxo) + '" title="Unfreeze this coin so it can be spent or mixed" aria-label="Unfreeze this coin: ' +
            coinDescription + '">Unfreeze</button>';
        } else if (e.priv.actionKind === "waiting") {
          primaryBtn = '<button type="button" class="coins-act-btn" disabled title="Waiting for 1 confirmation before this coin can be spent or mixed" aria-label="Waiting for 1 confirmation">Waiting\u2026</button>';
        } else if (mode === "expert") {
          // Bond coins link to the Maker tab, which is Expert-only.
          primaryBtn = '<button type="button" class="coins-act-btn" data-action="open-maker-tab" title="Manage this fidelity bond in Maker" aria-label="Manage this fidelity bond in Maker">Maker</button>';
        }

        const freezeBtn = c.is_fidelity_bond
          ? ""
          : '<button type="button" class="coins-icon-btn" data-action="' +
            (c.frozen ? "unfreeze-coin" : "freeze-coin") + '" data-utxo="' + esc(e.utxo) +
            '" title="' + (c.frozen ? "Unfreeze coin so it can be spent or mixed" : "Freeze coin to prevent spending or mixing") +
            '" aria-label="' + (c.frozen ? "Unfreeze coin" : "Freeze coin") + '">\u2744</button>';

        const chevronBtn = '<button type="button" class="coins-icon-btn coins-chevron-btn" data-action="toggle-coin-drawer" data-utxo="' +
          esc(e.utxo) + '" aria-expanded="' + (isExp ? "true" : "false") +
          '" title="' + (isExp ? "Hide coin details" : "Show coin details and more actions") +
          '" aria-label="' + (isExp ? "Hide coin details" : "Show coin details") + '">' +
          (isExp ? "\u25BE" : "\u25B8") + "</button>";

        html += '<div class="coins-row-wrap' + (isSel ? " is-selected" : "") + (isExp ? " is-expanded" : "") +
          '" data-utxo="' + esc(e.utxo) + '" data-context-menu="coin"' +
          ' data-address="' + esc(c.address || "") +
          '" data-mixdepth="' + esc(String(e.mixdepth)) +
          '" data-confirmations="' + esc(conf) +
          '" data-frozen="' + (c.frozen ? "true" : "false") +
          '" data-fidelity-bond="' + (c.is_fidelity_bond ? "true" : "false") + '">' +
          '<div class="coins-row">' +
          '<label class="coins-check-cell" title="' +
          (checkDisabled ? "Locked fidelity bond coins cannot be spent in Send or Mix" : "Select coin") + '">' +
          '<input type="checkbox" class="coin-check" data-utxo="' + esc(e.utxo) +
          '" data-mixdepth="' + esc(String(e.mixdepth)) +
          '" data-hygiene-tone="' + esc(tone) +
          '" data-chain="' + esc(chain) +
          '" data-care="' + esc(careKind) +
          '" data-value-sats="' + esc(String(e.sats)) +
          '" data-privacy-bucket="' + esc(e.priv.bucket) + '"' +
          ' aria-label="' + (checkDisabled ? "Locked fidelity bond (non-selectable)" : "Select coin: " + coinDescription) + '"' +
          (isSel ? " checked" : "") + (checkDisabled ? ' title="Locked fidelity bond coins cannot be spent in Send or Mix"' : ' title="Select coin"') + (checkDisabled ? " disabled" : "") + ' />' +
          '</label>' +
          '<div class="coins-privacy-cell coins-priv-' + esc(e.priv.bucket) + '" data-action="toggle-coin-drawer" data-utxo="' + esc(e.utxo) + '">' +
          privacyDot + '<span>' + esc(e.priv.label) + '</span></div>' +
          '<div class="coins-amount-cell" data-action="toggle-coin-drawer" data-utxo="' + esc(e.utxo) + '">' +
          '<strong class="coins-btc">' + esc(formatBtc(e.sats)) + '</strong>' +
          '<span class="coins-sats">' + esc(formatSats(e.sats)) + '</span>' +
          '</div>' +
          '<div class="coins-label-cell" data-action="toggle-coin-drawer" data-utxo="' + esc(e.utxo) + '">' +
          '<span class="coins-pocket-tag">' + esc(pocketWord + e.mixdepth) + '</span>' +
          (isEditing
            ? '<div class="coins-label-editor coins-label-editor-inline">' +
              '<input type="text" class="coins-label-input" id="coins-label-input" data-utxo="' + esc(e.utxo) +
              '" value="' + esc(e.ownLabel) + '" placeholder="e.g. Mixed with 4 makers" maxlength="80" aria-label="Coin label" />' +
              '<button type="button" class="coins-act-btn copper" data-action="save-coin-label" data-utxo="' + esc(e.utxo) + '" title="Save coin label" aria-label="Save coin label">Save</button>' +
              '<button type="button" class="coins-act-btn" data-action="cancel-coin-label" title="Cancel label editing" aria-label="Cancel label editing">Cancel</button>' +
              '</div>'
            : e.ownLabel
            ? '<button type="button" class="coins-label-text" data-action="edit-coin-label" data-utxo="' + esc(e.utxo) +
              '" title="Edit label" aria-label="' + esc("Edit label: " + e.ownLabel) + '">' + esc(e.ownLabel) + '</button>'
            : '<button type="button" class="coins-label-placeholder" data-action="edit-coin-label" data-utxo="' + esc(e.utxo) + '" title="Add a private label to this coin" aria-label="Add a label to this coin: ' + coinDescription + '">Add a label\u2026</button>') +
          '</div>' +
          '<div class="coins-status-cell" data-action="toggle-coin-drawer" data-utxo="' + esc(e.utxo) + '">' +
          '<span class="coins-status-pill ' + esc(e.priv.statusClass) + '">' + esc(e.priv.statusLabel) + '</span>' +
          (mode === "expert" && !c.is_fidelity_bond && c.podle_attempts_remaining != null
            ? '<span class="hint coins-podle-attempts">' + esc(c.podle_attempts_remaining) + " of " +
              esc(c.podle_attempts_max || 3) + " mix attempts left</span>"
            : "") +
          (!c.is_fidelity_bond && !c.frozen && conf >= 5 && c.podle_attempts_remaining === 0
            ? '<span class="coins-refresh-note hint">Needs a quick refresh before mixing <button type="button" class="coins-act-btn compact btn-refresh-coins" data-action="refresh-coins" data-mixdepth="' +
              esc(String(e.mixdepth)) + '">Refresh coins</button></span>'
            : "") +
          '</div>' +
          '<div class="coins-actions-cell">' + primaryBtn + freezeBtn + chevronBtn + '</div>' +
          '</div>';

        if (isExp) {
          html += '<div class="coins-drawer" data-drawer-utxo="' + esc(e.utxo) + '">' +
            '<div class="coins-drawer-grid">' +
            '<div class="coins-kv"><span>TRANSACTION</span><div class="coins-kv-val"><code>' + esc(shortOut) + '</code>' +
            (txid ? ' <button type="button" class="coins-copy-mini" data-copy="' + esc(txid) + '" title="Copy transaction ID" aria-label="Copy transaction ID">Copy</button>' : "") +
            '</div></div>' +
            '<div class="coins-kv"><span>CONFIRMATIONS</span><div class="coins-kv-val"><code>' +
            esc(conf.toLocaleString("en-US") + " confirmation" + (conf === 1 ? "" : "s")) + '</code></div></div>' +
            '<div class="coins-kv"><span>ADDRESS</span><div class="coins-kv-val"><code>' +
            esc(truncateAddress(c.address || "")) + '</code>' +
            (c.address ? ' <button type="button" class="coins-copy-mini" data-copy="' + esc(c.address) + '" title="Copy coin address" aria-label="Copy coin address">Copy</button>' : "") +
            '</div></div>' +
            (mode === "expert" && c.derivation_path
              ? '<div class="coins-kv"><span>DERIVATION</span><div class="coins-kv-val"><code>' + esc(c.derivation_path) + '</code></div></div>'
              : "") +
            '</div>' +
            '<div class="coins-drawer-actions">' +
            (e.priv.actionKind === "mix"
              ? '<button type="button" class="coins-act-btn btn-send-one" data-utxo="' + esc(e.utxo) +
                '" data-mixdepth="' + esc(String(e.mixdepth)) +
                '" title="Send this coin" aria-label="Send this coin: ' + coinDescription + '">Send this coin</button>'
              : "") +
            (e.priv.actionKind === "send"
              ? '<button type="button" class="coins-act-btn btn-mix-pocket" data-mixdepth="' + esc(String(e.mixdepth)) +
                '" title="Mix coins from ' + esc(pocketWord + e.mixdepth) +
                '" aria-label="Mix coins from ' + esc(pocketWord + e.mixdepth) + '">Mix this pocket</button>'
              : "") +
            (e.utxo
              ? '<button type="button" class="coins-copy-mini" data-copy="' + esc(e.utxo) +
                '" title="Copy coin outpoint (transaction ID and output number)" aria-label="Copy coin outpoint">Copy outpoint</button>'
              : "") +
            (isEditing
              ? ""
              : '<button type="button" class="coins-act-btn" data-action="edit-coin-label" data-utxo="' + esc(e.utxo) +
                '" title="Edit coin label" aria-label="Edit coin label">Edit label</button>') +
            '</div>' +
            '</div>';
        }
        html += '</div>';
      }
    }
    html += '</section></div>';

    return {
      html: html,
      totalSats: totalSats,
      privacyPct: privacyPct,
      counts: pillCounts,
      visibleCount: visible.length,
    };
  }

  /**
   * Bottom multi-select action bar for the redesigned Coins tab.
   * Appears when 1+ coins are checked; warns automatically if mixing Unmixed + Private coins.
   */
  function renderCoinsSelectionBar(selected, mode) {
    const items = Array.isArray(selected) ? selected : [];
    if (!items.length) {
      return { html: "", count: 0, mixedPrivacyWarning: false, totalSats: 0 };
    }
    const m = String(mode || "easy").toLowerCase() === "expert" ? "expert" : "easy";
    const totalSats = items.reduce(function (sum, i) { return sum + (Number(i.value_sats) || 0); }, 0);
    const mds = Array.from(new Set(items.map(function (i) { return String(i.mixdepth); })));
    const buckets = Array.from(new Set(items.map(function (i) {
      if (i.privacyBucket) return String(i.privacyBucket);
      const md = Number(i.mixdepth) || 0;
      const ch = String(i.chain || "receive").toLowerCase();
      return md > 0 && ch !== "change" ? "private" : "unmixed";
    })));
    const hasPrivate = buckets.includes("private");
    const hasUnmixed = buckets.includes("unmixed");
    const mixedPrivacyWarning = (hasPrivate && hasUnmixed) || mds.length > 1;

    const statusHtml = mixedPrivacyWarning
      ? '<div class="coins-sel-warning alert-banner alert-warn" role="alert">' +
        '<strong>Privacy warning:</strong> ' +
        (hasPrivate && hasUnmixed
          ? "Spending Unmixed and Private coins together links your mixed coins to your unmixed history."
          : "These coins come from " + esc(String(mds.length)) + " different pockets — spending them together links those pockets.") +
        '</div>'
      : '<span class="coins-sel-safe">Safe to spend together (same privacy level)</span>';

    const disableSend = m === "easy" && mixedPrivacyWarning;
    const html = '<div class="coins-bottom-bar" id="combine-bar" data-mode="' + esc(m) + '"' +
      (mixedPrivacyWarning ? ' data-mixed-privacy="true"' : "") + '>' +
      '<div class="coins-bottom-left">' +
      '<strong>' + esc(String(items.length)) + " coin" + (items.length === 1 ? "" : "s") +
      " selected \u00B7 " + esc(formatBtc(totalSats)) + '</strong>' +
      statusHtml +
      '</div>' +
      '<div class="coins-bottom-right">' +
      '<button type="button" class="coins-head-btn" id="btn-clear-selection-bar" title="Clear the coin selection" aria-label="Clear the coin selection">Clear</button>' +
      '<button type="button" class="coins-head-btn" id="btn-freeze-selected" title="Freeze selected coins to prevent spending or mixing" aria-label="Freeze selected coins">Freeze selected</button>' +
      '<button type="button" class="coins-head-btn coins-head-btn-primary" id="btn-send-selected" ' +
      (disableSend
        ? 'title="These coins cannot be sent together in Easy mode" '
        : 'title="Open Send with the selected coins" ') +
      'aria-label="Send selected coins" ' +
      (disableSend ? " disabled" : "") + '>Send selected</button>' +
      '</div>' +
      '</div>';

    return {
      html: html,
      count: items.length,
      totalSats: totalSats,
      mixedPrivacyWarning: mixedPrivacyWarning,
    };
  }

  const CoinsView = {
    esc,
    formatSats,
    formatBtc,
    truncateAddress,
    softBreakAddress,
    softBreakAddressHtml,
    isChangeChain,
    classifyCoinCare,
    coinHygieneBadge,
    preferEasySendFocus,
    preferMixPocket,
    easyRestrictionMessage,
    renderGuiError,
    renderBackendStatus,
    renderHygieneReport,
    renderCoinList,
    classifyCoinPrivacy,
    renderCoinsTab,
    renderCoinsSelectionBar,
    evaluateSelectionSafety,
    renderSelectionSafety,
    renderSpendCheck,
    renderReceiveAddress,
    validateCoinListInvariants,
    assertSeparated,
    easySelectionGuard,
    expertPrivacyWarnings,
    renderExpertPrivacyGate,
    renderCoinsLead,
    isValidTxid,
    txidHtml,
    confirmationLabel,
    pocketStatusLabel,
    renderCombineBar,
    warningItemHtml,
    coinStatus,
    coinStatusPill,
    COIN_FILTERS,
    COIN_SORTS,
    normalizeCoinFilter,
    normalizeCoinSort,
    filterCoins,
    sortCoins,
    renderCoinsToolbar,
    pocketCoinSummary,
    coinLabel,
    coinsSummary,
    normalizeSortDirection,
  };

  if (typeof module !== "undefined" && module.exports) {
    module.exports = CoinsView;
  }
  root.CoinsView = CoinsView;
})(typeof globalThis !== "undefined" ? globalThis : this);

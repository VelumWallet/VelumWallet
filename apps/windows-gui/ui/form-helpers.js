/**
 * Pure form-safety helpers for Send / Mix.
 *
 * No DOM writes except clearSeedFields (which takes a document-like object),
 * no Tauri IPC, no storage. Loaded by app.js in the WebView and by Node
 * tests on Linux.
 *
 * Amount rule (audit B2/E5/F1/F2): an amount is either a strict plain
 * decimal or an explicit Max/sweep choice made with the Max control.
 * Invalid, empty, comma-decimal, hex, exponent, signed, fractional-sat or
 * sub-satoshi input is an error — it never becomes amount 0, because the
 * backend reads 0 as "sweep the whole pocket".
 */
(function (root) {
  "use strict";

  var MAX_SATS = 21000000 * 100000000; // 21M BTC in sats

  function esc(s) {
    return String(s == null ? "" : s)
      .replace(/&/g, "&amp;")
      .replace(/</g, "&lt;")
      .replace(/>/g, "&gt;")
      .replace(/"/g, "&quot;")
      .replace(/'/g, "&#39;");
  }

  function amountError(unit) {
    return unit === "btc"
      ? "Enter a plain BTC amount like 0.001 (digits, one dot, at most 8 decimal places; use a dot, not a comma), or press Max to send the whole pocket."
      : "Enter a whole number of sats like 10000 (no commas or decimal point), or press Max to send the whole pocket.";
  }

  /**
   * Parse a typed amount.
   * opts.sweep === true is the ONLY way to get sats 0 (explicit Max).
   * Returns { ok, sats, sweep, error } — sats is null when ok is false.
   */
  function parseAmountToSats(raw, unit, opts) {
    var u = unit === "btc" ? "btc" : "sats";
    if (opts && opts.sweep === true) {
      return { ok: true, sats: 0, sweep: true, error: null };
    }
    var s = String(raw == null ? "" : raw).trim();
    if (!s) return { ok: false, sats: null, sweep: false, error: amountError(u) };
    var sats;
    if (u === "btc") {
      if (!/^(\d+(\.\d{0,8})?|\.\d{1,8})$/.test(s)) {
        return { ok: false, sats: null, sweep: false, error: amountError(u) };
      }
      var parts = s.split(".");
      var frac = (parts[1] || "").padEnd(8, "0");
      sats = BigInt(parts[0] || "0") * 100000000n + BigInt(frac || "0");
    } else {
      if (!/^\d+$/.test(s)) {
        return { ok: false, sats: null, sweep: false, error: amountError(u) };
      }
      sats = BigInt(s);
    }
    if (sats === 0n) {
      return {
        ok: false,
        sats: null,
        sweep: false,
        error:
          "Amount is zero. Enter an amount above zero, or press Max if you really want to send the whole pocket.",
      };
    }
    if (sats > BigInt(MAX_SATS)) {
      return {
        ok: false,
        sats: null,
        sweep: false,
        error: "Amount is larger than 21 million BTC. Check the amount and unit.",
      };
    }
    return { ok: true, sats: Number(sats), sweep: false, error: null };
  }

  /** BIP21: strip bitcoin: URI, return {address, amountSats, error}. Amount cross-checked by caller. */
  function parseBip21(raw) {
    var s = String(raw == null ? "" : raw).trim();
    if (!/^bitcoin:/i.test(s)) return { address: s, amountSats: null, error: null, isBip21: false };
    var rest = s.slice(8);
    var q = rest.indexOf("?");
    var address = q >= 0 ? rest.slice(0, q) : rest;
    var amountSats = null;
    if (q >= 0) {
      var params = new URLSearchParams(rest.slice(q + 1));
      var amt = params.get("amount");
      if (amt != null && amt !== "") {
        var parsed = parseAmountToSats(amt, "btc", {});
        if (!parsed.ok) return { address: address, amountSats: null, isBip21: true,
          error: "The bitcoin: link amount is not a valid BTC amount. Check it before sending." };
        amountSats = parsed.sats;
      }
      // BIP21: unknown required (req-) params must not be silently ignored.
      var bad = false;
      params.forEach(function (_v, k) { if (/^req-/i.test(k)) bad = true; });
      if (bad) return { address: address, amountSats: amountSats, isBip21: true,
        error: "This bitcoin: link requires a feature Velum does not support. Ask the recipient for a plain address." };
    }
    if (!address) return { address: "", amountSats: amountSats, isBip21: true,
      error: "That bitcoin: link has no address. Paste a plain address instead." };
    return { address: address, amountSats: amountSats, error: null, isBip21: true };
  }
  /** UI-side: cap displayed error text; never show long daemon dumps. */
  function truncateErrorText(text, max) {
    var s = String(text == null ? "" : text).replace(/\s+/g, " ").trim();
    var cap = Number(max) > 0 ? Number(max) : 240;
    return s.length > cap ? s.slice(0, cap - 1).trimEnd() + "\u2026" : s;
  }
  function isValidTxid(txid) {
    return /^[0-9a-fA-F]{64}$/.test(String(txid == null ? "" : txid));
  }

  function confirmationLabel(confirmations) {
    var n = Math.max(0, Math.floor(Number(confirmations) || 0));
    if (n === 0) return "0 confirmations \u00b7 waiting";
    if (n === 1) return "1 confirmation";
    return n.toLocaleString("en-US") + " confirmations";
  }

  /** Exact sats -> BTC decimal string via BigInt (never floating point). */
  function satsToBtcString(sats) {
    var v = BigInt(Math.trunc(Number(sats) || 0));
    var neg = v < 0n;
    if (neg) v = -v;
    var whole = v / 100000000n;
    var frac = String(v % 100000000n).padStart(8, "0").replace(/0+$/, "");
    return (neg ? "-" : "") + whole.toString() + (frac ? "." + frac : "");
  }

  function formatAmountForUnit(sats, unit) {
    return unit === "btc" ? satsToBtcString(sats) : String(Math.trunc(Number(sats) || 0));
  }

  /** Smallest positive maker minimum from order-book offers, or null. */
  function smallestMakerMinimum(offers) {
    var best = null;
    (Array.isArray(offers) ? offers : []).forEach(function (o) {
      var m = Number(o && o.minsize);
      if (Number.isFinite(m) && m > 0 && (best == null || m < best)) best = m;
    });
    return best;
  }

  function mixMinimumHint(amountSats, minSats, sweep) {
    if (minSats == null || !(Number(minSats) > 0)) {
      return "The minimum mixable amount depends on makers currently online; Preview fees checks it before you confirm.";
    }
    var min = Math.trunc(Number(minSats));
    var base = "Makers on the order book currently accept from " +
      min.toLocaleString("en-US") + " sats (" + satsToBtcString(min) + " BTC).";
    if (!sweep && amountSats != null && Number(amountSats) > 0 && Number(amountSats) < min) {
      return "Too small: " + base.charAt(0).toLowerCase() + base.slice(1);
    }
    return "Minimum mixable now: " + base.charAt(0).toLowerCase() + base.slice(1);
  }

  /** Strict integer in [min, max] from a typed field, or null. */
  function parseBoundedInt(raw, min, max) {
    var s = String(raw == null ? "" : raw).trim();
    if (!/^\d+$/.test(s)) return null;
    var n = Number(s);
    if (!Number.isSafeInteger(n) || n < min || n > max) return null;
    return n;
  }


  /**
   * Send network-fee choices (Req 7). The daemon `txfee` unit is NOT
   * sat/vB: 1..1000 is a confirmation target in blocks, anything above
   * 1000 is sat per kvB (sat/vB x 1000). Presets use block targets
   * (Economy 12, Normal 3, Fast 1); Custom converts an explicit rate.
   * Because a custom rate must land above 1000, the minimum custom rate
   * is 1.001 sat/vB; the maximum is the wallet cap of 200 sat/vB.
   */
  var FEE_PRESETS = {
    economy: { id: "economy", label: "Economy", hint: "Cheapest — can take longer to confirm", blockTarget: 12, expectedSatPerVb: 1 },
    normal: { id: "normal", label: "Normal", hint: "Recommended for most payments", blockTarget: 3, expectedSatPerVb: 2 },
    fast: { id: "fast", label: "Fast", hint: "Confirms sooner, costs more", blockTarget: 1, expectedSatPerVb: 5 },
    custom: { id: "custom", label: "Custom", hint: "Set your own rate in sat/vB", blockTarget: null, expectedSatPerVb: null },
  };
  var FEE_MIN_CUSTOM_SAT_VB = 1.001;
  var FEE_MAX_SAT_VB = 200;
  var FEE_LOW_WARN_SAT_VB = 1.5;
  var FEE_HIGH_WARN_SAT_VB = 50;

  function normalizeFeeChoice(choice) {
    var c = String(choice == null ? "" : choice).toLowerCase();
    return Object.prototype.hasOwnProperty.call(FEE_PRESETS, c) ? c : "normal";
  }

  /**
   * Parse a typed custom sat/vB rate. Decimals allowed ("1.5"); plain
   * decimal only — no exponent, sign, comma or hex. Returns
   * { ok, satPerVb, txfee, error, warning } where txfee is the daemon
   * unit (round(rate x 1000), always >= 1001 when ok).
   */
  function parseCustomFeeRate(raw) {
    var s = String(raw == null ? "" : raw).trim();
    if (!/^\d+(\.\d{1,3})?$/.test(s)) {
      return { ok: false, satPerVb: null, txfee: null, warning: null,
        error: "Enter a fee rate in sat/vB like 2 or 1.5." };
    }
    var rate = Number(s);
    if (!(rate > 0)) {
      return { ok: false, satPerVb: null, txfee: null, warning: null,
        error: "Fee rate must be above zero." };
    }
    if (rate < FEE_MIN_CUSTOM_SAT_VB) {
      return { ok: false, satPerVb: rate, txfee: null, warning: null,
        error: "Custom fee must be at least 1.001 sat/vB. For the cheapest option, choose Economy." };
    }
    if (rate > FEE_MAX_SAT_VB) {
      return { ok: false, satPerVb: rate, txfee: null, warning: null,
        error: "Custom fee is above the wallet maximum of 200 sat/vB." };
    }
    var txfee = Math.round(rate * 1000);
    if (txfee <= 1000) txfee = 1001;
    return { ok: true, satPerVb: rate, txfee: txfee, error: null,
      warning: feeRateWarning(rate) };
  }

  /** Calm warning for an unusually low/high explicit rate, else null. */
  function feeRateWarning(rate) {
    var r = Number(rate);
    if (!Number.isFinite(r) || r <= 0) return null;
    if (r <= FEE_LOW_WARN_SAT_VB) {
      return "Very low fee — the transaction may stay unconfirmed for a long time.";
    }
    if (r > FEE_HIGH_WARN_SAT_VB) {
      return "Very high fee — you may pay much more than needed.";
    }
    return null;
  }

  /**
   * Resolve a fee choice to the daemon txfee value plus the rate basis
   * used for the honest pre-confirm estimate. Preset expected rates are
   * the daemon's static fallbacks when no live estimate exists; the
   * final fee is set when sending. Returns { ok, choice, txfee,
   * blockTarget, satPerVb, expectedSatPerVb, error, warning }.
   */
  function resolveFeeChoice(choice, customRaw) {
    var c = normalizeFeeChoice(choice);
    if (c === "custom") {
      var parsed = parseCustomFeeRate(customRaw);
      return { ok: parsed.ok, choice: c, txfee: parsed.txfee,
        blockTarget: null, satPerVb: parsed.satPerVb,
        expectedSatPerVb: parsed.satPerVb,
        error: parsed.error, warning: parsed.warning };
    }
    var preset = FEE_PRESETS[c];
    return { ok: true, choice: c, txfee: preset.blockTarget,
      blockTarget: preset.blockTarget, satPerVb: null,
      expectedSatPerVb: preset.expectedSatPerVb, error: null, warning: null };
  }

  /** Estimated network fee in sats for a vsize at a sat/vB rate. */
  function estimateFeeSats(vsize, satPerVb) {
    var v = Number(vsize), r = Number(satPerVb);
    if (!Number.isFinite(v) || !Number.isFinite(r) || v <= 0 || r <= 0) return null;
    return Math.ceil(v * r);
  }

  /** Stable string key for a fee choice, for preview snapshot binding. */
  function feeChoiceKey(choice, customRaw) {
    var resolved = resolveFeeChoice(choice, customRaw);
    if (resolved.choice === "custom") {
      return resolved.ok ? "custom:" + resolved.txfee : "custom:invalid";
    }
    return resolved.choice;
  }

  function sortedIds(ids) {
    return (Array.isArray(ids) ? ids : [])
      .filter(Boolean)
      .map(String)
      .slice()
      .sort();
  }

  function idsEqual(a, b) {
    var x = sortedIds(a);
    var y = sortedIds(b);
    if (x.length !== y.length) return false;
    for (var i = 0; i < x.length; i++) if (x[i] !== y[i]) return false;
    return true;
  }

  /**
   * Snapshot of exactly what a Send preview was computed for. Confirm is
   * bound to this snapshot: any later edit makes it not match, and the
   * broadcast uses the snapshot values, never fresh form values.
   */
  function makeSendSnapshot(vals) {
    if (!vals || vals.amount_sats == null) return null;
    return {
      destination: String(vals.destination || "").trim(),
      amount_sats: Number(vals.amount_sats),
      sweep: vals.sweep === true,
      mixdepth: Number(vals.mixdepth) || 0,
      utxo_ids: sortedIds(vals.utxo_ids),
      mode: vals.mode === "expert" ? "expert" : "easy",
      fee_choice: feeChoiceKey(vals.fee_choice, vals.fee_custom_sat_vb),
    };
  }

  function sendSnapshotMatches(snapshot, vals) {
    if (!snapshot || !vals || vals.amount_sats == null) return false;
    var cur = makeSendSnapshot(vals);
    return (
      !!cur &&
      cur.destination === snapshot.destination &&
      // Both explicit Max/sweep: displayed amount is display-only.
      (cur.sweep && snapshot.sweep ? true : cur.amount_sats === snapshot.amount_sats) &&
      cur.sweep === snapshot.sweep &&
      cur.mixdepth === snapshot.mixdepth &&
      cur.mode === snapshot.mode &&
      // Changing the network fee after preview invalidates the preview,
      // exactly like changing the amount or destination. A snapshot made
      // before fee binding existed has no fee_choice and counts as the
      // default (Normal), which is what those previews used.
      cur.fee_choice === (snapshot.fee_choice || "normal") &&
      idsEqual(cur.utxo_ids, snapshot.utxo_ids)
    );
  }

  /** Snapshot of exactly what a Mix fee preview was computed for. */
  function makeMixSnapshot(vals) {
    if (!vals || vals.amount_sats == null || vals.counterparties == null) return null;
    return {
      mixdepth: Number(vals.mixdepth) || 0,
      amount_sats: Number(vals.amount_sats),
      sweep: vals.sweep === true,
      counterparties: Number(vals.counterparties),
      utxo_ids: sortedIds(vals.utxo_ids),
    };
  }

  function mixSnapshotMatches(snapshot, vals) {
    if (!snapshot || !vals) return false;
    var cur = makeMixSnapshot(vals);
    return (
      !!cur &&
      cur.mixdepth === snapshot.mixdepth &&
      // Both explicit Max/sweep: the amount field shows the pocket balance
      // for display only; the backend sweep amount is still 0. A typed 0
      // never sets sweep, so it can never match a sweep snapshot.
      (cur.sweep && snapshot.sweep ? true : cur.amount_sats === snapshot.amount_sats) &&
      cur.sweep === snapshot.sweep &&
      cur.counterparties === snapshot.counterparties &&
      idsEqual(cur.utxo_ids, snapshot.utxo_ids)
    );
  }

  var SEED_FIELD_IDS = ["recover-phrase"];
  var PASSWORD_FIELD_IDS = [
    "unlock-password",
    "password",
    "recover-password",
    "startup-retry-password",
    "sync-password",
    "recovery-phrase-password",
    "send-password",
    "mix-password",
    "maker-password",
    "tumbler-password",
  ];

  /**
   * Remove every seed-phrase and password value from the DOM: the recover
   * textarea, the shown-once mnemonic card, the Settings reveal list, and
   * all password inputs. Safe to call repeatedly and on a partial DOM.
   * Returns the ids that were present (for tests / diagnostics).
   */
  function clearSeedFields(doc) {
    var cleared = [];
    if (!doc || typeof doc.getElementById !== "function") return cleared;
    SEED_FIELD_IDS.concat(PASSWORD_FIELD_IDS).forEach(function (id) {
      var el = doc.getElementById(id);
      if (el) {
        el.value = "";
        cleared.push(id);
      }
    });
    if (typeof doc.querySelectorAll === "function") {
      try {
        doc.querySelectorAll('input[type="password"]').forEach(function (el) {
          el.value = "";
        });
      } catch (_) {}
    }
    var once = doc.getElementById("mnemonic-once");
    if (once) {
      once.innerHTML = "";
      if (once.classList) once.classList.add("hidden");
      if (once.dataset) delete once.dataset.keep;
      cleared.push("mnemonic-once");
    }
    var words = doc.getElementById("recovery-phrase-words");
    if (words) {
      while (words.firstChild) words.removeChild(words.firstChild);
      if (!words.firstChild) words.textContent = "";
      cleared.push("recovery-phrase-words");
    }
    var reveal = doc.getElementById("recovery-phrase-reveal");
    if (reveal && reveal.classList) reveal.classList.add("hidden");
    return cleared;
  }

  /**
   * Per-command IPC timeout (ms). Long backend operations get a generous
   * bound so a hung command surfaces an error instead of spinning forever;
   * a timeout does not cancel the backend operation.
   */
  var IPC_TIMEOUTS_MS = {
    sync_wallet: 95 * 60 * 1000,
    create_wallet: 95 * 60 * 1000,
    recover_wallet: 15 * 60 * 1000,
    unlock_wallet: 2 * 60 * 1000,
    start_backends: 15 * 60 * 1000,
    refresh_wallet_tip: 65 * 60 * 1000,
    start_send: 10 * 60 * 1000,
    start_mix: 10 * 60 * 1000,
    start_maker: 5 * 60 * 1000,
    stop_maker: 2 * 60 * 1000,
    stop_mix: 2 * 60 * 1000,
    lock_wallet: 2 * 60 * 1000,
    shutdown_backends: 60 * 1000,
    preview_send: 2 * 60 * 1000,
    preview_mix: 2 * 60 * 1000,
    browse_orderbook: 2 * 60 * 1000,
    recent_activity: 60 * 1000,
    reveal_recovery_phrase: 60 * 1000,
    open_tx_in_explorer: 30 * 1000,
    tumbler_create_plan: 2 * 60 * 1000,
    tumbler_create_plan_detailed: 2 * 60 * 1000,
    tumbler_start: 5 * 60 * 1000,
    tumbler_start_with_parameters: 5 * 60 * 1000,
    tumbler_invalidate_plan_binding: 30 * 1000,
    tumbler_status: 60 * 1000,
    tumbler_stop: 2 * 60 * 1000,
    tumbler_delete_plan: 60 * 1000,
    sync_progress: 30 * 1000,
    set_notifications_enabled: 30 * 1000,
    set_hide_amounts: 30 * 1000,
    preview_maker: 60 * 1000,
    maker_status: 60 * 1000,
    create_fidelity_bond_address: 2 * 60 * 1000,
    fund_fidelity_bond: 10 * 60 * 1000,
    sweep_expired_fidelity_bond: 10 * 60 * 1000,
    recover_fidelity_bond_month: 2 * 60 * 1000,
    fidelity_bond_summary: 60 * 1000,
    yieldgen_report: 60 * 1000,
    current_receive_address: 60 * 1000,
    new_receive_address: 60 * 1000,
    receive_address: 60 * 1000,
    current_balance: 60 * 1000,
    list_coins_by_mixdepth: 60 * 1000,
    hygiene_report: 60 * 1000,
  };
  var IPC_DEFAULT_TIMEOUT_MS = 30 * 1000;

  function ipcTimeoutMs(cmd) {
    return Object.prototype.hasOwnProperty.call(IPC_TIMEOUTS_MS, cmd)
      ? IPC_TIMEOUTS_MS[cmd]
      : IPC_DEFAULT_TIMEOUT_MS;
  }

  /** Idle auto-lock check (UI-side; the backend lock remains authoritative). */
  function isIdleExpired(lastActivityAt, now, idleMs) {
    if (!lastActivityAt || !now || !idleMs) return false;
    return now - lastActivityAt >= idleMs;
  }

  var FormHelpers = {
    MAX_SATS: MAX_SATS,
    esc: esc,
    parseAmountToSats: parseAmountToSats,
    parseBip21: parseBip21,
    truncateErrorText: truncateErrorText,
    isValidTxid: isValidTxid,
    confirmationLabel: confirmationLabel,
    satsToBtcString: satsToBtcString,
    formatAmountForUnit: formatAmountForUnit,
    smallestMakerMinimum: smallestMakerMinimum,
    mixMinimumHint: mixMinimumHint,
    parseBoundedInt: parseBoundedInt,
    FEE_PRESETS: FEE_PRESETS,
    FEE_MIN_CUSTOM_SAT_VB: FEE_MIN_CUSTOM_SAT_VB,
    FEE_MAX_SAT_VB: FEE_MAX_SAT_VB,
    normalizeFeeChoice: normalizeFeeChoice,
    parseCustomFeeRate: parseCustomFeeRate,
    feeRateWarning: feeRateWarning,
    resolveFeeChoice: resolveFeeChoice,
    estimateFeeSats: estimateFeeSats,
    feeChoiceKey: feeChoiceKey,
    makeSendSnapshot: makeSendSnapshot,
    sendSnapshotMatches: sendSnapshotMatches,
    makeMixSnapshot: makeMixSnapshot,
    mixSnapshotMatches: mixSnapshotMatches,
    clearSeedFields: clearSeedFields,
    SEED_FIELD_IDS: SEED_FIELD_IDS,
    PASSWORD_FIELD_IDS: PASSWORD_FIELD_IDS,
    ipcTimeoutMs: ipcTimeoutMs,
    IPC_DEFAULT_TIMEOUT_MS: IPC_DEFAULT_TIMEOUT_MS,
    isIdleExpired: isIdleExpired,
  };

  if (typeof module !== "undefined" && module.exports) {
    module.exports = FormHelpers;
  }
  root.FormHelpers = FormHelpers;
})(typeof globalThis !== "undefined" ? globalThis : this);

/**
 * Auto-Mix (tumbler) view helpers for the Mix tab.
 *
 * Pure functions over the tumbler plan payload — no DOM, no Tauri IPC.
 * Plan shape: { plan_id, status, destinations, current_phase, total_phases,
 * estimated_duration_seconds, destination_mixdepth, phases[], created_at,
 * updated_at, error, stale }. Phase shape: { kind, index, status,
 * wait_seconds, started_at, finished_at, error, attempt_count, mixdepth,
 * amount, counterparty_count, destination, txid, duration_seconds,
 * target_cj_count, cj_served }.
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
    return (
      '<button type="button" class="linkish txid-link" data-open-txid="' + esc(t) +
      '" title="Open in block explorer. ' + esc(EXPLORER_PRIVACY_NOTE) +
      '" aria-label="Open transaction ' + esc(t) + ' in block explorer">' +
      esc(shown) + "</button>" +
      ' <button type="button" class="secondary compact btn-copy" data-copy="' + esc(t) +
      '" aria-label="Copy transaction id">Copy txid</button>'
    );
  }

  function formatSats(n) {
    return (Number(n) || 0).toLocaleString("en-US") + " sats";
  }

  function formatBtc(n) {
    return ((Number(n) || 0) / 1e8).toFixed(8) + " BTC";
  }

  function formatDuration(seconds) {
    var s = Math.max(0, Math.round(Number(seconds) || 0));
    if (s < 60) return s + (s === 1 ? " second" : " seconds");
    if (s < 3600) {
      var m = Math.round(s / 60);
      return m + (m === 1 ? " minute" : " minutes");
    }
    if (s < 86400) {
      var h = Math.round((s / 3600) * 10) / 10;
      return h + (h === 1 ? " hour" : " hours");
    }
    var d = Math.round((s / 86400) * 10) / 10;
    return d + (d === 1 ? " day" : " days");
  }

  /**
   * Human-readable hint next to the Expert "Mean wait (seconds)" field.
   * Display only: the time_lambda_seconds value sent to the backend is
   * never changed by this preview. An empty field shows the selected
   * pace preset's mean wait; invalid text shows nothing.
   */
  function meanWaitPreview(raw, pace) {
    var text = raw == null ? "" : String(raw).trim();
    var seconds;
    var suffix = "";
    if (text === "") {
      seconds = Number(PACE_PRESETS[normalizePace(pace)].parameters.time_lambda_seconds);
      suffix = " (pace default)";
    } else {
      if (!/^\d+(\.\d+)?$/.test(text)) return "";
      seconds = Number(text);
    }
    if (!isFinite(seconds) || seconds <= 0) return "";
    return "≈ " + formatDuration(seconds) + suffix;
  }

  function isTerminal(plan) {
    var st = String((plan && plan.status) || "").toLowerCase();
    return st === "completed" || st === "failed" || st === "cancelled";
  }

  function planSummary(plan) {
    var phases = plan && Array.isArray(plan.phases) ? plan.phases : [];
    var taker = phases.filter(function (p) { return p && p.kind === "taker_coinjoin"; }).length;
    var maker = phases.filter(function (p) { return p && p.kind === "maker_session"; }).length;
    var total = plan && plan.total_phases != null ? Number(plan.total_phases) : phases.length;
    var est = plan && plan.estimated_duration_seconds != null
      ? Number(plan.estimated_duration_seconds)
      : phases.reduce(function (sum, p) {
          return sum + (Number(p && p.wait_seconds) || 0) + (Number(p && p.duration_seconds) || 0);
        }, 0);
    var done = phases.filter(function (p) {
      return p && (p.status === "completed" || p.status === "skipped");
    }).length;
    return {
      totalPhases: total,
      takerRounds: taker,
      makerSessions: maker,
      estimatedDurationSeconds: est || null,
      completedPhases: done,
      currentPhase: plan && plan.current_phase != null ? Number(plan.current_phase) : done,
    };
  }

  function phaseLabel(phase) {
    if (!phase) return "Step";
    if (phase.kind === "maker_session") return "Maker session (0-fee offer)";
    if (phase.kind === "taker_coinjoin") return "Mix round";
    return String(phase.kind || "Step").replace(/_/g, " ");
  }

  function phaseStatusLabel(status) {
    var s = String(status || "pending").toLowerCase();
    if (s === "awaiting_confirmation") return "Waiting for confirmations";
    if (s === "running") return "Running";
    if (s === "completed") return "Done";
    if (s === "skipped") return "Skipped";
    if (s === "failed") return "Failed";
    if (s === "cancelled") return "Cancelled";
    return "Waiting to start";
  }

  /** Why Auto-Mix cannot be created/started right now, or "" when it can. */
  function blockedReason(opts) {
    opts = opts || {};
    if (opts.mixRunning) return "A Single Mix is running. Auto-Mix cannot run at the same time — wait for it to finish or stop it first.";
    if (opts.makerRunning) return "A Maker Offer is running. Auto-Mix cannot run at the same time — stop the Offer first.";
    var plan = opts.plan;
    if (plan && String(plan.status).toLowerCase() === "running" && !plan.stale) {
      return "Auto-Mix is already running.";
    }
    return "";
  }

  function pocketOverview(pockets, mode) {
    var list = Array.isArray(pockets) ? pockets : [];
    if (!list.length) return "";
    var html = '<ul class="tumbler-pockets" aria-label="Pocket overview">';
    list.forEach(function (p) {
      var bal = p.spendable_sats != null ? p.spendable_sats : p.total_sats || 0;
      var incoming = Number(p.incoming_sats) || 0;
      html += "<li>" + (mode === "expert" ? "Mixdepth " : "Pocket ") + esc(p.mixdepth) +
        ": <strong>" + esc(formatBtc(bal)) + "</strong> (" + esc(formatSats(bal)) + ")" +
        (incoming > 0
          ? ' <span class="pocket-incoming">+ ' + esc(formatBtc(incoming)) +
            " incoming, waiting to confirm</span>"
          : "") +
        "</li>";
    });
    return html + "</ul>";
  }

  function feeText(plan) {
    var est = plan && (plan.fee_estimate_sats != null ? plan.fee_estimate_sats
      : plan.estimated_maker_fee_sats != null ? plan.estimated_maker_fee_sats
      : plan.maker_fee_estimate_sats);
    var cap = plan && (plan.fee_cap_sats != null ? plan.fee_cap_sats : plan.maker_fee_cap_sats);
    if (plan && est != null && isFinite(Number(est))) {
      return "Estimated maker fees for the whole plan: about " + formatSats(est) +
        (cap != null ? ", capped at " + formatSats(cap) : "") +
        ", plus Bitcoin network fees each round. This wallet charges 0.";
    }
    if (plan && cap != null && isFinite(Number(cap))) {
      return "Maker fees are capped at " + formatSats(cap) +
        " for this plan, plus Bitcoin network fees each round. This wallet charges 0.";
    }
    if (plan && plan.fee_estimate_sats != null) {
      return "Estimated maker fees: about " + formatSats(plan.fee_estimate_sats) +
        (plan.fee_cap_sats != null ? ", capped at " + formatSats(plan.fee_cap_sats) : "") +
        ", plus Bitcoin network fees. This wallet charges 0.";
    }
    if (plan && plan.fee_cap_sats != null) {
      return "Maker fees are capped at " + formatSats(plan.fee_cap_sats) +
        " for this plan, plus Bitcoin network fees. This wallet charges 0.";
    }
    return "No exact fee estimate is available for this plan yet: each mix round pays JoinMarket maker fees within the wallet's fee caps, plus the Bitcoin " +
      "network fee. Maker sessions inside the plan run as 0-fee offers. This wallet charges 0.";
  }

  function maxAttemptsForPlan(plan) {
    var retries = plan && plan.parameters && plan.parameters.max_phase_retries != null
      ? Number(plan.parameters.max_phase_retries)
      : 3;
    if (!isFinite(retries) || retries < 1) retries = 3;
    return retries + 1;
  }

  /** Short status badge for the schedule table (pending variants map to Waiting or Retrying). */
  function phaseBadge(status, phase, planRunning, maxAttempts) {
    var st = String(status || "pending").toLowerCase();
    if (st === "running") return { key: "running", label: "Running" };
    if (st === "completed") return { key: "done", label: "Done" };
    if (st === "failed") return { key: "failed", label: "Failed" };
    if (st === "skipped") return { key: "skipped", label: "Skipped" };
    if (st === "cancelled") return { key: "cancelled", label: "Cancelled" };
    if (st === "awaiting_confirmation") return { key: "waiting", label: "Waiting for confirmations" };
    var attempts = phase && Number(phase.attempt_count) > 0 ? Number(phase.attempt_count) : 0;
    if (planRunning && attempts > 0) {
      var cap = maxAttempts && maxAttempts > 0 ? maxAttempts : 4;
      return { key: "retrying", label: "Retrying (attempt " + attempts + " of " + cap + ")" };
    }
    return { key: "waiting", label: "Waiting" };
  }

  function truncateMiddle(text, head, tail) {
    var t = String(text || "");
    if (t.length <= head + tail + 1) return t;
    return t.slice(0, head) + "…" + t.slice(t.length - tail);
  }

  /**
   * Destination mixdepth for a taker round, derived honestly: an explicit
   * phase field wins, then the next taker round's source, then the plan
   * destination for the final round, then the JoinMarket next-mixdepth
   * step (capped at 4). Returns null when nothing is derivable.
   */
  function phaseDestinationMixdepth(plan, phases, i) {
    var p = phases[i];
    if (!p || p.kind === "maker_session") return null;
    if (p.destination_mixdepth != null) return Number(p.destination_mixdepth);
    if (p.target_mixdepth != null) return Number(p.target_mixdepth);
    for (var j = i + 1; j < phases.length; j++) {
      if (phases[j] && phases[j].kind === "taker_coinjoin" && phases[j].mixdepth != null) {
        var nextMd = Number(phases[j].mixdepth);
        if (p.mixdepth == null || nextMd !== Number(p.mixdepth)) {
          return nextMd;
        }
      }
    }
    if (plan && plan.destination_mixdepth != null) return Number(plan.destination_mixdepth);
    if (p.mixdepth != null) { var cap = plan && plan.max_mixdepth != null ? Number(plan.max_mixdepth) : 4; return Math.min(cap, Number(p.mixdepth) + 1); }
    return null;
  }

  /** Separate callout for a failed step; long paths get a small mono line. */
  function stepErrorCallout(stepNo, error) {
    var raw = String(error || "").trim();
    if (!raw) return "";
    var pathMatch = raw.match(/\S*[\\/]\S*/);
    var main = raw;
    var pathLine = "";
    if (pathMatch && pathMatch[0].length > 24) {
      pathLine = pathMatch[0].replace(/[.,;:]+$/, "");
      main = raw.replace(pathMatch[0], "").replace(/\s{2,}/g, " ").trim();
      if (!main) main = "The step failed. Details:";
    }
    return '<div class="tumbler-step-error" role="alert" data-step="' + esc(stepNo) + '">' +
      "<p><strong>Step " + esc(stepNo) + " failed</strong></p>" +
      '<p class="tumbler-step-error-text">' + esc(main) + "</p>" +
      (pathLine ? '<p class="tumbler-step-error-path"><code>' + esc(pathLine) + "</code></p>" : "") +
      "</div>";
  }

  /**
   * Aligned schedule table for Technical & schedule details: Step #,
   * mixdepth source -> destination, makers, destination, planned wait,
   * status badge. Failed steps get a separated error callout below the
   * table instead of dense inline text under the row.
   */
  function getErrorGuide() {
    if (root && root.ErrorGuide) return root.ErrorGuide;
    if (typeof require === "function" && typeof module !== "undefined") {
      try { return require("./error-guide.js"); } catch (_) {}
    }
    return null;
  }

  function renderPhases(plan, mode, opts) {
    opts = opts || {};
    var phases = Array.isArray(plan.phases) ? plan.phases : [];
    if (!phases.length) return "";
    var pocketWord = mode === "expert" ? "Mixdepth" : "Pocket";
    var routeWord = mode === "expert" ? "mixdepth" : "Pocket";
    var rows = "";
    var callouts = "";
    var planRunning = String(plan.status || "").toLowerCase() === "running" && !plan.stale;
    var maxAttempts = maxAttemptsForPlan(plan);
    var lastErrors = opts.lastStepErrors || {};
    var guide = getErrorGuide();
    phases.forEach(function (p, i) {
      var stepNo = (p.index != null ? Number(p.index) : i) + 1;
      var badge = phaseBadge(p.status, p, planRunning, maxAttempts);
      var isMaker = p.kind === "maker_session";
      var route;
      if (isMaker) {
        route = "Maker session" + (p.mixdepth != null
          ? " · " + routeWord + " " + esc(p.mixdepth) : "");
      } else if (p.mixdepth != null) {
        var destMd = phaseDestinationMixdepth(plan, phases, i);
        route = routeWord + " " + esc(p.mixdepth) +
          (destMd != null ? " → " + esc(destMd) : " → next pocket");
      } else {
        route = "—";
      }
      var makers = isMaker
        ? "0-fee offer"
        : p.counterparty_count ? esc(p.counterparty_count) : "—";
      var dest = String(p.destination || "");
      var destHtml;
      if (!dest || dest.toUpperCase() === "INTERNAL") {
        destHtml = '<span class="tumbler-dest-internal">INTERNAL</span>';
      } else {
        destHtml = '<span class="tumbler-dest-external" title="' + esc(dest) + '">' +
          esc(truncateMiddle(dest, 10, 6)) + "</span> " +
          '<button type="button" class="secondary compact btn-copy" data-copy="' +
          esc(dest) + '" aria-label="Copy destination address for step ' + esc(stepNo) +
          '">Copy</button>';
      }
      var wait = Number(p.wait_seconds) > 0
        ? (p.status === "running"
            ? "waiting about " + esc(formatDuration(p.wait_seconds))
            : "about " + esc(formatDuration(p.wait_seconds)))
        : "—";
      var extras = [];
      if (p.amount) extras.push(mode === "expert" ? formatSats(p.amount) : formatBtc(p.amount));
      if (p.target_cj_count != null) extras.push("target " + p.target_cj_count + " CoinJoins");
      if (p.cj_served != null) extras.push(p.cj_served + " served");
      if (Number(p.attempt_count) > 0) extras.push("attempt " + p.attempt_count + " of " + maxAttempts);
      rows += '<tr class="tumbler-phase" data-phase-status="' + esc(p.status || "pending") +
        '" data-step="' + esc(stepNo) + '">' +
        '<th scope="row" class="tumbler-col-step">' + esc(stepNo) +
        '<span class="tumbler-step-kind">' + esc(phaseLabel(p)) + "</span>" +
        (extras.length ? '<span class="tumbler-step-extra hint">' + esc(extras.join(" · ")) + "</span>" : "") +
        "</th>" +
        '<td class="tumbler-col-route">' + route + "</td>" +
        '<td class="tumbler-col-makers">' + makers + "</td>" +
        '<td class="tumbler-col-destination">' + destHtml + "</td>" +
        '<td class="tumbler-col-wait">' + wait + "</td>" +
        '<td class="tumbler-col-status"><span class="tumbler-status-badge tumbler-status-' +
        esc(badge.key) + '">' + esc(badge.label) + "</span></td></tr>";
      if (p.txid) {
        rows += '<tr class="tumbler-phase-txid"><td colspan="6"><span class="hint mono">Step ' +
          esc(stepNo) + " txid " + txidHtml(p.txid) + "</span></td></tr>";
      }
      var stepErr = p.error || lastErrors[stepNo] || lastErrors[String(stepNo)] || "";
      if (stepErr) {
        if (guide && typeof guide.renderBlockingErrorHtml === "function") {
          var pm = String(stepErr).match(/\S*[\\/]\S*/);
          var pathHtml = pm && pm[0].length > 24
            ? '<p class="tumbler-step-error-path"><code>' + esc(pm[0].replace(/[.,;:]+$/, "")) + "</code></p>"
            : "";
          callouts += '<div class="tumbler-step-error" role="alert" data-step="' + esc(stepNo) + '">' +
            '<p class="hint"><strong>Step ' + esc(stepNo) +
            (p.error ? " failed" : " previous attempt") + "</strong></p>" +
            guide.renderBlockingErrorHtml(stepErr, { area: "automix", mixdepth: p.mixdepth }) +
            pathHtml +
            "</div>";
        } else {
          callouts += stepErrorCallout(stepNo, stepErr);
        }
      }
    });
    return '<div class="tumbler-schedule-wrap"><table class="tumbler-schedule">' +
      "<caption>Auto-Mix schedule</caption><thead><tr>" +
      '<th scope="col">Step #</th><th scope="col">' + pocketWord + "</th>" +
      '<th scope="col">Makers</th><th scope="col">Destination</th>' +
      '<th scope="col" title="Pause after this step finishes before the next step starts">Wait after this step</th><th scope="col">Status</th>' +
      "</tr></thead><tbody>" + rows + "</tbody></table></div>" + callouts;
  }

  /**
   * Auto-Mix panel. opts: { mode, plan, pockets, mixRunning, makerRunning,
   * error, stopConfirm, acked }
   */

  /**
   * Schedule pace presets (Req 11), mapped to real TumblerParameters.
   * Standard keeps daemon defaults (null = leave unset); Faster shortens
   * the mean wait; Maximum Privacy lengthens waits and adds maker
   * sessions. The coordinator passes the chosen preset's parameters to
   * tumbler_create_plan (Expert advanced fields override them).
   */
  var PACE_PRESETS = {
    standard: {
      id: "standard", label: "Standard / Recommended",
      hint: "Recommended: balanced rounds, about 6 hours mean wait between hops, maker sessions included. The plan preview shows the exact rounds before you start.",
      parameters: { time_lambda_seconds: 21600, mintxcount: null, include_maker_sessions: true },
    },
    faster: {
      id: "faster", label: "Faster",
      hint: "About 45 minutes mean wait, no maker sessions. Faster schedules trade some timing privacy for speed.",
      parameters: { time_lambda_seconds: 2700, mintxcount: null, include_maker_sessions: false },
    },
    "maximum-privacy": {
      id: "maximum-privacy", label: "Maximum Privacy",
      hint: "Slowest and most private: about 12 hours mean wait, 8\u201312 makers per round, at least 3 transactions per round (mintxcount 3), plus maker sessions. Expect days and higher fees.",
      parameters: { time_lambda_seconds: 43200, mintxcount: 3, maker_count_min: 8, maker_count_max: 12, include_maker_sessions: true },
    },
  };

  function normalizePace(pace) {
    var p = String(pace || "standard").toLowerCase();
    return Object.prototype.hasOwnProperty.call(PACE_PRESETS, p) ? p : "standard";
  }

  function paceParameters(pace, advanced) {
    var preset = PACE_PRESETS[normalizePace(pace)];
    var params = Object.assign({}, preset.parameters);
    if (advanced && typeof advanced === "object") {
      ["maker_count_min", "maker_count_max", "time_lambda_seconds",
       "mintxcount", "include_maker_sessions"].forEach(function (k) {
        if (advanced[k] != null && advanced[k] !== "") params[k] = advanced[k];
      });
    }
    // Drop nulls: unset means the daemon default applies.
    Object.keys(params).forEach(function (k) {
      if (params[k] == null) delete params[k];
    });
    return params;
  }

  /** Validate Expert advanced schedule fields; returns { ok, errors, values }. */
  function validateAdvancedSchedule(input) {
    input = input || {};
    var errors = [];
    var values = {};
    function intField(key, label, min, max) {
      var raw = input[key];
      if (raw == null || String(raw).trim() === "") return;
      if (!/^\d+$/.test(String(raw).trim())) {
        errors.push(label + " must be a whole number.");
        return;
      }
      var n = Number(raw);
      if (n < min || n > max) {
        errors.push(label + " must be between " + min + " and " + max + ".");
        return;
      }
      values[key] = n;
    }
    intField("maker_count_min", "Minimum makers", 2, 20);
    intField("maker_count_max", "Maximum makers", 1, 20);
    intField("mintxcount", "Minimum transactions per round", 1, 100);
    if (values.maker_count_min != null && values.maker_count_max != null &&
        values.maker_count_min > values.maker_count_max) {
      errors.push("Minimum makers cannot be above maximum makers.");
    }
    if (input.time_lambda_seconds != null && String(input.time_lambda_seconds).trim() !== "") {
      var lambda = Number(input.time_lambda_seconds);
      if (!Number.isFinite(lambda) || lambda < 60 || lambda > 30 * 24 * 3600) {
        errors.push("Mean wait must be between 60 seconds and 30 days.");
      } else {
        values.time_lambda_seconds = lambda;
      }
    }
    if (input.include_maker_sessions != null) {
      values.include_maker_sessions = !!input.include_maker_sessions;
    }
    return { ok: errors.length === 0, errors: errors, values: values };
  }

  /**
   * Auto-Mix hero state from real plan status: idle / running /
   * waiting (between rounds) / completed / stopped / failed, with the
   * active round N of total taker rounds. No fake percentages.
   */
  function autoMixStageState(plan, opts) {
    opts = opts || {};
    if (!plan) return { state: "idle", round: 0, totalRounds: 0, waitSeconds: null };
    var status = String(plan.status || "pending").toLowerCase();
    var phases = Array.isArray(plan.phases) ? plan.phases : [];
    var taker = phases.filter(function (p) { return p && p.kind === "taker_coinjoin"; });
    var doneRounds = taker.filter(function (p) {
      return p.status === "completed" || p.status === "skipped";
    }).length;
    var current = phases[Number(plan.current_phase) || 0] || null;
    var wait = opts.waitSeconds != null ? Number(opts.waitSeconds)
      : current && Number(current.wait_seconds) > 0 ? Number(current.wait_seconds) : null;
    var state = "idle";
    if (status === "completed") state = "completed";
    else if (status === "failed") state = "failed";
    else if (status === "cancelled") state = "stopped";
    else if (status === "running") {
      var waiting = current && current.status === "awaiting_confirmation";
      state = waiting || opts.waiting ? "waiting" : "running";
    } else if (status === "pending") state = "idle";
    return {
      state: state,
      status: status,
      round: Math.min(doneRounds + (state === "running" || state === "waiting" ? 1 : 0),
        Math.max(taker.length, doneRounds)),
      totalRounds: taker.length,
      waitSeconds: wait,
      stale: !!plan.stale,
    };
  }

  /** Live phase badge, explanation, route and progress for the Auto-Mix hero. */
  function autoMixLiveDetail(plan, info, opts) {
    opts = opts || {};
    var mode = String(opts.mode || "easy").toLowerCase() === "expert" ? "expert" : "easy";
    var word = mode === "expert" ? "Mixdepth " : "Pocket ";
    var phases = plan && Array.isArray(plan.phases) ? plan.phases : [];
    var taker = phases.filter(function (p) { return p && p.kind === "taker_coinjoin"; });
    var doneRounds = taker.filter(function (p) { return p.status === "completed" || p.status === "skipped"; }).length;
    var idx = plan ? Number(plan.current_phase) || 0 : 0;
    var current = phases[idx] || null;
    var out = { badge: "Ready", text: "", route: "", stage: 0, doneRounds: doneRounds, stepsText: "" };
    if (phases.length) {
      var doneSteps = phases.filter(function (p) { return p && (p.status === "completed" || p.status === "skipped"); }).length;
      out.stepsText = "step " + Math.min(idx + 1, phases.length) + " of " + phases.length + " in the schedule";
      if (info.state === "completed") out.stepsText = doneSteps + " of " + phases.length + " steps finished";
    }
    if (!plan || info.state === "idle") return out;
    var route = "";
    if (current && current.kind === "taker_coinjoin" && current.mixdepth != null) {
      var dest = phaseDestinationMixdepth(plan, phases, idx);
      route = "<span>" + esc(word + current.mixdepth) + '</span><span class="mix-live-arrow" aria-hidden="true">&#8594;</span><span>' +
        esc(dest != null ? word + dest : "next pocket") + "</span>" +
        (current.counterparty_count ? '<span class="mix-live-amount">' + esc(current.counterparty_count) + " makers</span>" : "") +
        (current.amount ? '<span class="mix-live-amount">' + esc(Number(current.amount).toLocaleString("en-US")) + " sats</span>" : "");
    } else if (current && current.kind === "maker_session") {
      route = "<span>Maker session" + (current.mixdepth != null ? " \u00b7 " + esc(word + current.mixdepth) : "") + "</span>";
    }
    var cs = current ? String(current.status || "").toLowerCase() : "";
    if (info.stale) {
      out.badge = "Interrupted";
      out.text = "This plan says it was running, but no Auto-Mix is running now. Check Coins to see where your coins are.";
    } else if (info.state === "running") {
      out.route = route;
      if (current && current.kind === "maker_session") {
        out.badge = "Maker session";
        out.stage = 1;
        out.text = "Velum is offering coins to other people's CoinJoins for a while, which increases the anonymity set of your own CoinJoins.";
      } else if (cs === "awaiting_confirmation" || cs === "confirming") {
        out.badge = "Waiting for confirmation";
        out.stage = 3;
        out.text = "This round's CoinJoin was broadcast. Auto-Mix waits for confirmations before the next round.";
      } else if (cs === "pending" || cs === "waiting" || cs === "scheduled") {
        var curAttempts = current && Number(current.attempt_count) > 0 ? Number(current.attempt_count) : 0;
        var maxAtt = maxAttemptsForPlan(plan);
        if (curAttempts > 0) {
          var retryDelaySec = (Number(plan && plan.retry_delay_seconds) || 1800) * curAttempts;
          var stepNoNow = current && current.index != null ? Number(current.index) + 1 : idx + 1;
          var lastStepErr = (opts && opts.lastStepErrors && (opts.lastStepErrors[stepNoNow] || opts.lastStepErrors[String(stepNoNow)])) || "";
          out.badge = "Retrying (attempt " + curAttempts + " of " + maxAtt + ")";
          out.stage = 0;
          out.text = "Attempt " + curAttempts + " of " + maxAtt + " didn't complete — retrying in about " +
            formatDuration(retryDelaySec) + ". No funds moved.";
          if (lastStepErr) {
            var eg = getErrorGuide();
            var explained = eg ? eg.explainBlockingError(lastStepErr, { area: "automix", mixdepth: current.mixdepth }) : null;
            out.text += " Last note: " + (explained ? explained.explanation : lastStepErr);
          }
        } else {
          out.badge = "Waiting for next scheduled round";
          out.stage = 0;
          out.text = "The next round starts after its scheduled wait" +
            (info.waitSeconds ? " (wait after this step: about " + formatDuration(info.waitSeconds) + ")" : "") +
            ". Randomized waits make the schedule look less regular.";
        }
      } else {
        out.badge = "CoinJoin round in progress";
        out.stage = 1;
        out.text = "Velum is running this round's CoinJoin with makers from the order book over Tor. A round usually takes a few minutes.";
      }
    } else if (info.state === "waiting") {
      out.route = route;
      out.badge = cs === "awaiting_confirmation" ? "Waiting for confirmation" : "Waiting for next scheduled round";
      out.stage = cs === "awaiting_confirmation" ? 3 : 0;
      out.text = cs === "awaiting_confirmation"
        ? "This round's CoinJoin was broadcast. Auto-Mix waits for confirmations before the next round."
        : "Auto-Mix is pausing between rounds on purpose.";
      if (info.waitSeconds) out.text += " Next round in about " + formatDuration(info.waitSeconds) + ".";
    } else if (info.state === "completed") {
      out.badge = "Finished";
      out.stage = 4;
      out.text = "All rounds finished. Your mixed coins are at a fresh address in " +
        (plan.destination_mixdepth != null ? word + plan.destination_mixdepth : "your destination pocket") + ".";
    } else if (info.state === "failed") {
      out.badge = "Failed";
      out.text = "Auto-Mix stopped because a step failed. Your coins stay in your wallet pockets.";
    } else if (info.state === "stopped") {
      out.badge = "Stopped";
      out.text = "Auto-Mix was stopped. Your coins stay in your wallet pockets.";
    }
    return out;
  }

  function currentAutoMixIsMaker(plan) {
    var phases = plan && Array.isArray(plan.phases) ? plan.phases : [];
    var current = phases[Number(plan && plan.current_phase) || 0];
    return !!(current && current.kind === "maker_session");
  }

  /** Status & progress hero card (top of Auto-Mix, Req 11). */
  function renderAutoMixHero(plan, opts) {
    opts = opts || {};
    var info = autoMixStageState(plan, opts);
    var headline = {
      idle: plan ? "Plan ready — review, then start" : "Keep mixing automatically",
      running: "Auto-Mix is running",
      waiting: "Waiting between rounds",
      completed: "Auto-Mix finished",
      stopped: "Auto-Mix stopped",
      failed: "Auto-Mix failed",
    }[info.state] || "Auto-Mix";
    var sub = "Coins step across your privacy pockets over several CoinJoin rounds " +
      "with randomized delays, reducing the linkability of transactions as they go.";
    if (info.totalRounds > 0 && info.state !== "idle") {
      sub = "Round " + Math.max(info.round, info.state === "completed" ? info.totalRounds : 1) +
        " of " + info.totalRounds + ". " + sub;
    }
    if (info.state === "waiting" && info.waitSeconds) {
      sub += " Next round in about " + formatDuration(info.waitSeconds) + ".";
    }
    // Same four-stop CoinJoin flow as Single Mix, stretched across the
    // rounds: coins -> makers -> CoinJoin -> finished pocket. Motion and
    // state colour are pure CSS keyed off data-automix-state.
    var liveDetail = autoMixLiveDetail(plan, info, opts);
    var pipelineState = info.stale && (info.state === "running" || info.state === "waiting")
      ? "interrupted" : info.state;
    var pipelineActive = pipelineState === "running" || pipelineState === "waiting";
    var pipelineLabels = currentAutoMixIsMaker(plan)
      ? ["Your coins", "Maker session", "CoinJoin", "Next pocket"]
      : ["Your coins", "Makers", "CoinJoin", "Next pocket"];
    var shared = root.DashboardView;
    if ((!shared || typeof shared.renderMixPipeline !== "function") &&
        typeof require === "function" && typeof module !== "undefined") {
      shared = require("./dashboard-view.js");
    }
    var svg = shared && typeof shared.renderMixPipeline === "function"
      ? shared.renderMixPipeline("automix", liveDetail.stage, pipelineState, pipelineActive, pipelineLabels)
      : "";
    var live = liveDetail;
    var total = info.totalRounds;
    var doneRounds = live.doneRounds;
    var pct = total > 0 ? Math.round((doneRounds / total) * 100) : 0;
    var liveActive = info.state === "running" || info.state === "waiting";
    var html = '<div class="automix-hero mix-telemetry automix-hero-' + esc(info.state) + '" id="tumbler-hero"' +
      ' data-automix-state="' + esc(info.state) + '" data-automix-stage="' + esc(String(live.stage)) + '">' +
      '<div class="mix-live-head automix-live-head">' +
      '<span class="mix-live-badge mix-live-badge-' + esc(info.state === "waiting" ? "running" : info.state) + '">' +
      (liveActive ? '<span class="mix-live-dot" aria-hidden="true"></span>' : "") +
      esc(live.badge) + "</span>" +
      '<p class="automix-hero-headline"><strong>' + esc(headline) + "</strong></p>" +
      (total > 0 && info.state !== "idle"
        ? '<p class="hint automix-progress-label">' + esc(doneRounds) + " of " + esc(total) +
          " mix rounds finished" + (live.stepsText ? " · " + esc(live.stepsText) : "") + "</p>"
        : "") +
      (total > 0 && info.state !== "idle"
        ? '<span class="mix-live-elapsed">Round ' + esc(Math.max(info.round, info.state === "completed" ? total : 1)) +
          " of " + esc(total) + "</span>"
        : "") +
      "</div>" +
      '<div class="automix-animation" aria-hidden="true">' + svg + "</div>" +
      '<div class="automix-hero-body">' +
      (info.state !== "idle" ? '<p class="mix-live-explain" title="' + esc(live.text) + '">' + esc(live.text) + "</p>"
        : '<p class="hint automix-hero-sub">' + esc(sub) + "</p>") +
      (live.route ? '<p class="mix-live-route">' + live.route + "</p>" : "") +
      (total > 0 && info.state !== "idle"
        ? '<div class="automix-progress" role="progressbar" aria-valuemin="0" aria-valuemax="' + esc(total) +
          '" aria-valuenow="' + esc(doneRounds) + '" aria-label="Auto-Mix rounds completed">' +
          '<span class="automix-progress-fill" style="width:' + pct + '%"></span></div>'
        : "") +
      (opts.refreshResume
        ? '<div class="automix-refresh-resume" id="tumbler-refresh-resume" role="status">' +
          "<p><strong>Waiting for confirmations (" + esc(opts.refreshResume.confirmations || 0) +
          " of " + esc(opts.refreshResume.required || 5) + "), Auto-Mix will continue.</strong></p>" +
          '<button type="button" class="secondary compact" id="btn-tumbler-cancel-resume" data-tumbler-action="cancel-refresh-resume">Cancel</button>' +
          "</div>"
        : "") +
      (info.state === "failed" && plan && plan.error
        ? (function () {
            var eg2 = getErrorGuide();
            var hPhases = plan && Array.isArray(plan.phases) ? plan.phases : [];
            var hIdx = Number(plan && plan.current_phase) || 0;
            var failedPhase = hPhases[hIdx] || hPhases.find(function (ph) { return ph && ph.status === "failed"; }) || null;
            var failMd = failedPhase && failedPhase.mixdepth != null ? failedPhase.mixdepth : 0;
            return eg2 && eg2.renderBlockingErrorHtml
              ? eg2.renderBlockingErrorHtml(plan.error, { area: "automix", mixdepth: failMd })
              : '<p class="automix-hero-error" role="alert">' + esc(plan.error) + "</p>";
          })()
        : "") +
      "</div></div>";
    return { html: html, state: info.state, round: info.round, totalRounds: info.totalRounds };
  }

  /** Numbered setup card 1: pace, target pocket, eligible sources, advanced. */
  function renderScheduleCard(opts) {
    opts = opts || {};
    var mode = String(opts.mode || "easy").toLowerCase() === "expert" ? "expert" : "easy";
    var pace = normalizePace(opts.pace);
    var pockets = Array.isArray(opts.pockets) ? opts.pockets : [];
    var pocketIds = pockets.map(function (p) { return Number(p.mixdepth); }).filter(isFinite);
    var maxPocket = pocketIds.length ? Math.max.apply(null, pocketIds) : 4;
    var target = opts.targetMixdepth != null ? Number(opts.targetMixdepth) : Math.min(4, maxPocket);
    if (!isFinite(target)) target = Math.min(4, maxPocket);
    target = Math.max(0, Math.min(maxPocket, Math.trunc(target)));
    var eligible = pockets.filter(function (p) {
      return Number(p.spendable_sats != null ? p.spendable_sats : p.total_sats) > 0;
    });
    var html = '<section class="automix-card automix-card-schedule" aria-label="Schedule and destination pocket">' +
      '<h3 class="automix-card-title"><span class="automix-step-num" aria-hidden="true">1</span> Schedule &amp; destination</h3>';
    html += '<fieldset class="pace-selector" id="tumbler-pace-selector"><legend>Schedule pace</legend>' +
      '<div class="pace-choices" role="radiogroup" aria-label="Schedule pace">';
    Object.keys(PACE_PRESETS).forEach(function (id) {
      var preset = PACE_PRESETS[id];
      var on = id === pace;
      html += '<label class="pace-choice' + (on ? " is-selected" : "") + '">' +
        '<input type="radio" name="tumbler-pace" value="' + esc(id) + '"' +
        ' data-pace-preset="' + esc(id) + '"' + (on ? " checked" : "") + " /> " +
        "<span><strong>" + esc(preset.label) + "</strong>" +
        '<span class="hint pace-hint">' + esc(preset.hint) + "</span></span></label>";
    });
    html += "</div></fieldset>";
    html += '<label class="mix-field">' +
      (mode === "expert" ? "Target mixdepth" : "Destination pocket") +
      ' <select id="tumbler-target-mixdepth" data-action="tumbler-target-mixdepth">';
    for (var md = 0; md <= maxPocket; md++) {
      html += '<option value="' + md + '"' + (md === target ? " selected" : "") + ">" +
        (mode === "expert" ? "Mixdepth " : "Pocket ") + md +
        (md === 0 ? " (unmixed deposit pocket)" : md === maxPocket ? " (final pocket)" : "") + "</option>";
    }
    html += "</select></label>";
    html += '<p class="hint">Finished coins land at a fresh, unused address in that ' +
      (mode === "expert" ? "mixdepth" : "pocket") +
      " of this wallet — never the address currently shown on Receive.</p>";
    var lowestEligible = eligible.length ? Math.min.apply(null, eligible.map(function (p) { return Number(p.mixdepth); })) : null;
    if (target === 0 || (lowestEligible != null && target <= lowestEligible)) {
      html += '<div class="privacy-warning automix-dest-warning" role="alert"><p><strong>Destination warning:</strong> ' +
        (target === 0
          ? "Pocket 0 is the unmixed deposit pocket. Finished coins would sit with unmixed and future-deposit coins, undoing separation."
          : "The destination is not beyond your funded pocket(s), so finished coins may sit with less-mixed coins.") +
        '</p><label class="confirm"><input type="checkbox" id="tumbler-dest-ack"' +
        (opts.destAcked ? " checked" : "") +
        ' /> <span>I understand and want this destination anyway.</span></label></div>';
    }
    if (eligible.length) {
      var lowest = Math.min.apply(null, eligible.map(function (p) { return Number(p.mixdepth); }));
      html += '<p class="hint automix-eligible">Eligible confirmed funds in ' +
        eligible.map(function (p) {
          return (mode === "expert" ? "Mixdepth " : "Pocket ") + String(p.mixdepth);
        }).join(", ") + ". Coins traverse about " +
        esc(Math.max(1, target - lowest)) + " hop" + (target - lowest === 1 ? "" : "s") +
        " to reach the destination.</p>";
    } else if (pockets.length) {
      html += '<div class="alert-banner alert-warn automix-eligible automix-eligible-none" role="alert"><span class="alert-ico" aria-hidden="true">!</span><div><strong>No eligible coins yet:</strong> Auto-Mix needs confirmed, unfrozen, non-bond coins (5+ confirmations and at least the maker minimum size). Incoming or very young coins must confirm first.</div></div>';
    }
    html += pocketOverview(pockets, mode);
    if (mode === "expert") {
      var adv = opts.advanced || {};
      // Expert Mode shows the advanced schedule expanded unless the user
      // explicitly collapsed it (advancedOpen === false).
      var advancedOpen = opts.advancedOpen !== false;
      html += '<details class="automix-advanced" id="tumbler-advanced"' +
        (advancedOpen ? " open" : "") + ">" +
        '<summary><span class="automix-advanced-title">Advanced schedule</span> ' +
        '<span class="automix-expert-badge">EXPERT</span></summary>' +
        '<p class="hint automix-advanced-hint">Customize makers per round and mean wait between hops, then click Create plan preview.</p>' +
        '<div class="automix-advanced-fields">' +
        '<label class="mix-field">Minimum makers <input type="text" inputmode="numeric" id="tumbler-adv-maker-min" data-advanced="maker_count_min" value="' +
        esc(adv.maker_count_min == null ? "" : adv.maker_count_min) + '" placeholder="daemon default" /></label>' +
        '<label class="mix-field">Maximum makers <input type="text" inputmode="numeric" id="tumbler-adv-maker-max" data-advanced="maker_count_max" value="' +
        esc(adv.maker_count_max == null ? "" : adv.maker_count_max) + '" placeholder="daemon default" /></label>' +
        '<label class="mix-field">Mean wait (seconds) <input type="text" inputmode="numeric" id="tumbler-adv-time-lambda" data-advanced="time_lambda_seconds" value="' +
        esc(adv.time_lambda_seconds == null ? "" : adv.time_lambda_seconds) + '" placeholder="21600" />' +
        ' <output class="automix-wait-preview" id="tumbler-adv-time-lambda-preview" for="tumbler-adv-time-lambda" aria-live="polite">' +
        esc(meanWaitPreview(adv.time_lambda_seconds, pace)) + "</output></label>" +
        '<label class="mix-field">Minimum transactions per round <input type="text" inputmode="numeric" id="tumbler-adv-mintxcount" data-advanced="mintxcount" value="' +
        esc(adv.mintxcount == null ? "" : adv.mintxcount) + '" placeholder="daemon default" /></label>' +
        '<label class="confirm"><input type="checkbox" id="tumbler-adv-maker-sessions" data-advanced="include_maker_sessions"' +
        (adv.include_maker_sessions != null ? ' data-advanced-touched="1"' : "") +
        (adv.include_maker_sessions ? " checked" : "") +
        " /> <span>Include maker sessions (0-fee offers between rounds)</span></label>" +
        "</div></details>";
    }
    html += "</section>";
    return { html: html, pace: pace, targetMixdepth: target };
  }

  function renderAutoMix(opts) {
    opts = opts || {};
    var mode = String(opts.mode || "easy").toLowerCase() === "expert" ? "expert" : "easy";
    var plan = opts.plan || null;
    var blocked = blockedReason(opts);
    var html = '<div class="tumbler-panel automix-panel" id="tumbler-panel" data-mode="' + esc(mode) + '">';
    html += renderAutoMixHero(plan, opts).html;
    html += "<p><strong>Auto-Mix</strong></p>";
    html += '<p class="automix-recommendation" id="automix-recommendation"><strong>Auto-Mix is the recommended hands-free choice for most beginners.</strong> ' +
      "It automatically mixes your coins across pockets over time. Use <strong>Single Mix</strong> " +
      "when you want a quick one-round mix.</p>";
    html += '<p class="hint">Auto-Mix mixes your coins again and again on a schedule, moving them ' +
      "through your pockets and finally to a fresh address in your own wallet. It can take many " +
      "hours or days: between rounds it waits for 6 confirmations, plus planned waiting time so " +
      "the mixes do not stand out.</p>";
    html += '<p class="hint">You can close Velum to the tray while Auto-Mix runs, but keep the PC ' +
      "on and awake — Velum asks Windows not to sleep while mixing, and closing Velum completely " +
      "(Quit) stops Auto-Mix. Your password is used once to start and is not kept.</p>";
    html += renderScheduleCard({
      mode: mode,
      pace: opts.pace,
      targetMixdepth: opts.targetMixdepth != null ? opts.targetMixdepth
        : plan && plan.destination_mixdepth != null ? plan.destination_mixdepth : 4,
      pockets: opts.pockets,
      advanced: opts.advanced,
      advancedOpen: opts.advancedOpen,
      destAcked: opts.destAcked,
    }).html;
    html += '<section class="automix-card automix-card-fees" aria-label="Fee and time expectations">' +
      '<h3 class="automix-card-title"><span class="automix-step-num" aria-hidden="true">2</span> Fee &amp; time expectations</h3>';

    if (opts.error) html += '<div class="error alert-banner alert-error" id="tumbler-error" role="alert"><span class="alert-ico" aria-hidden="true">!</span><div>' + esc(opts.error) + "</div></div>";
    (Array.isArray(opts.warnings) ? opts.warnings : []).forEach(function (w) {
      if (w) html += '<p class="privacy-warning tumbler-warning" role="alert">' + esc(w) + "</p>";
    });
    if (opts.planStaleSettings) {
      html += '<p class="privacy-warning tumbler-stale-settings" role="alert"><strong>Settings changed since this plan was created.</strong> Create the plan preview again with the new settings before starting — Start will refuse the old plan.</p>';
    }
    if (blocked && !(plan && String(plan.status).toLowerCase() === "running")) {
      html += '<div class="alert-banner alert-warn tumbler-blocked" role="alert"><span class="alert-ico" aria-hidden="true">!</span><div>' + esc(blocked) + "</div></div>";
    }

    if (!plan) {
      html += '<p class="hint">Press <em>Create plan preview</em> to see the rounds, estimated ' +
        "duration, and fees before anything starts. Nothing moves until you confirm with your password.</p>";
      html += '<p class="hint">' + esc(feeText(null)) + "</p>";
      html += '<p class="hint"><span class="mix-fee-badge">0 wallet fee</span></p>';
      html += "</section>";
      html += '<section class="automix-card automix-card-confirm" aria-label="Confirm and start">' +
        '<h3 class="automix-card-title"><span class="automix-step-num" aria-hidden="true">3</span> Confirm &amp; start</h3>';
      html += '<div class="row compact-row"><button type="button" id="btn-tumbler-create"' +
        (blocked ? ' disabled aria-disabled="true" title="' + esc(blocked) + '"' : "") +
        ">Create plan preview</button></div>";
      if (blocked) {
        html += '<div class="alert-banner alert-warn confirm-reason" id="tumbler-confirm-reason" role="alert"><span class="alert-ico" aria-hidden="true">!</span><div>' + esc(blocked) + "</div></div>";
      }
      return { html: html + "</section></div>", status: "none", canCreate: !blocked };
    }

    var sum = planSummary(plan);
    var status = String(plan.status || "pending").toLowerCase();
    html += '<div class="tumbler-summary" id="tumbler-summary">';
    if (plan.stale) {
      html += '<p class="privacy-warning" role="alert"><strong>This plan was interrupted.</strong> ' +
        "It says it was running, but no Auto-Mix is running now (for example the app or computer " +
        "restarted). Your coins stay in your wallet pockets — check Coins to see where they are. " +
        "Clear this plan to start a new one.</p>";
    }
    html += "<p>Status: <strong>" + esc(status) + "</strong> · Step " +
      esc(Math.min(sum.currentPhase + (status === "running" ? 1 : 0), Math.max(sum.totalPhases, 1))) +
      " of " + esc(sum.totalPhases) + "</p>";
    html += "<p>About <strong>" + esc(sum.takerRounds) + " mix round" +
      (sum.takerRounds === 1 ? "" : "s") + "</strong>" +
      (sum.makerSessions ? " and " + esc(sum.makerSessions) + " maker session" +
        (sum.makerSessions === 1 ? "" : "s") + " (0-fee offers)" : "") +
      (sum.estimatedDurationSeconds
        ? " over roughly <strong>" + esc(formatDuration(sum.estimatedDurationSeconds)) + "</strong>"
        : "") + ". Waits include 6 confirmations between rounds, so expect hours to days, not minutes.</p>";
    html += '<p class="hint">' + esc(feeText(plan)) + "</p>";
    if (plan.destination_mixdepth != null) {
      html += '<p class="hint">Finished coins land in ' +
        (mode === "expert" ? "Mixdepth " : "Pocket ") + esc(plan.destination_mixdepth) +
        " at a fresh address of this wallet.</p>";
    }
    if (plan.error) html += '<p class="error">' + esc(plan.error) + "</p>";
    html += '<p class="hint"><span class="mix-fee-badge">0 wallet fee</span></p>';
    html += "</div>";
    html += "</section>"; // automix-card-fees

    // Technical & schedule details: collapsed in Easy, organised in Expert.
    if (mode === "expert") {
      html += '<div class="technical-details technical-details-open tumbler-technical" id="tumbler-technical-details">' +
        "<p><strong>Technical &amp; schedule details</strong></p>" +
        renderPhases(plan, mode, opts) + "</div>";
    } else {
      html += '<details class="technical-details tumbler-technical tumbler-phase-details" id="tumbler-technical-details">' +
        "<summary>Technical &amp; schedule details</summary>" +
        renderPhases(plan, mode, opts) + "</details>";
    }
    html += '<p class="hint explorer-privacy-note">' + esc(EXPLORER_PRIVACY_NOTE) + "</p>";
    html += '<section class="automix-card automix-card-confirm" aria-label="Confirm and start">' +
      '<h3 class="automix-card-title"><span class="automix-step-num" aria-hidden="true">3</span> Confirm &amp; start</h3>';

    if (opts.error) {
      var egErr = getErrorGuide();
      var startMd = plan && Array.isArray(plan.phases) && plan.phases[0] && plan.phases[0].mixdepth != null ? plan.phases[0].mixdepth : 0;
      html += egErr && egErr.renderBlockingErrorHtml
        ? '<div id="tumbler-start-error">' + egErr.renderBlockingErrorHtml(opts.error, { area: "automix", mixdepth: startMd }) + "</div>"
        : '<p class="error" id="tumbler-start-error" role="alert">' + esc(opts.error) + "</p>";
    }
    if (status === "pending") {
      html += '<label class="confirm"><input type="checkbox" id="tumbler-ack"' +
        (opts.acked ? " checked" : "") +
        " /> <span>I understand Auto-Mix runs for hours or days, pays maker and network fees, " +
        "and needs this PC on and Velum running (tray is fine).</span></label>";
      html += '<label class="mix-field mix-field-password">Wallet password (used once to start — not stored) ' +
        '<input type="password" id="tumbler-password" autocomplete="off" spellcheck="false" /></label>';
      var startBlocked = blocked || !opts.acked;
      html += '<div class="row compact-row">' +
        '<button type="button" id="btn-tumbler-start"' +
        (startBlocked ? ' disabled aria-disabled="true"' : "") + ">Start Auto-Mix</button>" +
        '<button type="button" id="btn-tumbler-delete" class="secondary">Discard plan</button></div>';
      html += '<p class="hint confirm-reason" id="tumbler-confirm-reason" role="status">' +
        esc(blocked || (!opts.acked
          ? "Tick the confirmation box and enter your password to start."
          : "Enter your password to start.")) + "</p>";
    } else if (status === "running" && !plan.stale) {
      if (opts.stopConfirm) {
        html += '<div class="privacy-warning" id="tumbler-stop-confirm" role="alert">' +
          "<p><strong>Stop Auto-Mix?</strong></p>" +
          '<p class="hint">Coins already mixed stay where they are, in your wallet pockets. ' +
          "A round already broadcast will still confirm. Nothing is sent anywhere else.</p>" +
          '<div class="row compact-row"><button type="button" id="btn-tumbler-stop-confirm">Yes, stop Auto-Mix</button>' +
          '<button type="button" id="btn-tumbler-stop-cancel" class="secondary">Keep running</button></div></div>';
      } else {
        html += '<div class="row compact-row"><button type="button" id="btn-tumbler-stop" class="secondary">Stop Auto-Mix</button></div>';
      }
    } else if (isTerminal(plan) || plan.stale) {
      var where = status === "completed"
        ? "Finished coins are in " + (mode === "expert" ? "Mixdepth " : "Pocket ") +
          (plan.destination_mixdepth != null ? plan.destination_mixdepth : "your wallet") + "."
        : "Your coins remain in your wallet pockets — open Coins to see exactly where each coin is.";
      html += '<p class="hint tumbler-coin-location">' + esc(where) + "</p>";
      html += '<div class="row compact-row">' +
        (status === "failed"
          ? '<button type="button" id="btn-tumbler-try-again" data-tumbler-action="try-again"' +
            (blocked ? ' disabled aria-disabled="true"' : "") +
            ">Try again</button>"
          : "") +
        '<button type="button" id="btn-tumbler-delete" class="secondary">Clear finished plan</button>' +
        '<button type="button" id="btn-tumbler-create" class="secondary"' +
        (blocked ? ' disabled aria-disabled="true" title="' + esc(blocked) + '"' : "") +
        ">Create a new plan</button></div>";
      if (blocked) {
        html += '<p class="hint confirm-reason" id="tumbler-confirm-reason" role="status">' + esc(blocked) + "</p>";
      }
    }
    html += "</section>"; // automix-card-confirm
    return {
      html: html + "</div>",
      status: status,
      stale: !!plan.stale,
      summary: sum,
      canCreate: !blocked,
    };
  }

  /**
   * In-memory mock of the tumbler + explorer bridge for tests and QA.
   * Mirrors the command contract; never retains the password.
   */
  function createMockBridge(initialPlan) {
    var plan = initialPlan || null;
    var calls = [];
    function samplePlan() {
      return {
        plan_id: "mock-plan",
        status: "pending",
        destinations: ["mock-destination"],
        current_phase: 0,
        total_phases: 2,
        estimated_duration_seconds: 43200,
        destination_mixdepth: 4,
        phases: [
          { kind: "taker_coinjoin", index: 0, status: "pending", wait_seconds: 3600,
            started_at: null, finished_at: null, error: null, attempt_count: 0,
            mixdepth: 0, amount: 500000, counterparty_count: 5, destination: "INTERNAL",
            txid: null, duration_seconds: null, target_cj_count: null, cj_served: null },
          { kind: "maker_session", index: 1, status: "pending", wait_seconds: 0,
            started_at: null, finished_at: null, error: null, attempt_count: 0,
            mixdepth: 1, amount: 0, counterparty_count: 0, destination: "INTERNAL",
            txid: null, duration_seconds: 43200, target_cj_count: 2, cj_served: 0 },
        ],
        created_at: "2026-01-01T00:00:00Z",
        updated_at: "2026-01-01T00:00:00Z",
        error: null,
        stale: false,
      };
    }
    return {
      calls: calls,
      tumbler_create_plan: async function (parameters, force) {
        calls.push(["tumbler_create_plan", parameters || null, !!force]);
        if (plan && plan.status === "running") throw new Error("A tumbler is already running; stop it first.");
        if (plan && plan.status === "pending" && !force) throw new Error("A plan already exists; force to replace it.");
        plan = samplePlan();
        return plan;
      },
      tumbler_start: async function (password) {
        calls.push(["tumbler_start", password ? "[given]" : "[empty]"]);
        if (!password) throw new Error("Enter your wallet password to start Auto-Mix.");
        if (!plan) throw new Error("No tumbler plan exists for this wallet.");
        if (isTerminal(plan)) throw new Error("Create a new plan first.");
        plan = Object.assign({}, plan, { status: "running" });
        return plan;
      },
      tumbler_status: async function () {
        calls.push(["tumbler_status"]);
        return plan;
      },
      tumbler_stop: async function () {
        calls.push(["tumbler_stop"]);
        if (!plan || plan.status !== "running") throw new Error("No tumbler is running for this wallet.");
        plan = Object.assign({}, plan, { status: "cancelled" });
        return plan;
      },
      tumbler_delete_plan: async function () {
        calls.push(["tumbler_delete_plan"]);
        if (!plan) throw new Error("No tumbler plan exists for this wallet.");
        if (plan.status === "running" && !plan.stale) throw new Error("Stop Auto-Mix before clearing the plan.");
        plan = null;
        return null;
      },
      open_tx_in_explorer: async function (txid) {
        calls.push(["open_tx_in_explorer", txid]);
        if (!isValidTxid(txid)) throw new Error("Invalid transaction id.");
        return true;
      },
    };
  }

  var TumblerView = {
    esc: esc,
    isValidTxid: isValidTxid,
    txidHtml: txidHtml,
    formatDuration: formatDuration,
    meanWaitPreview: meanWaitPreview,
    isTerminal: isTerminal,
    planSummary: planSummary,
    phaseLabel: phaseLabel,
    phaseStatusLabel: phaseStatusLabel,
    blockedReason: blockedReason,
    PACE_PRESETS: PACE_PRESETS,
    normalizePace: normalizePace,
    paceParameters: paceParameters,
    validateAdvancedSchedule: validateAdvancedSchedule,
    autoMixStageState: autoMixStageState,
    renderAutoMixHero: renderAutoMixHero,
    renderScheduleCard: renderScheduleCard,
    pocketOverview: pocketOverview,
    feeText: feeText,
    renderPhases: renderPhases,
    phaseBadge: phaseBadge,
    renderAutoMix: renderAutoMix,
    createMockBridge: createMockBridge,
  };

  if (typeof module !== "undefined" && module.exports) {
    module.exports = TumblerView;
  }
  root.TumblerView = TumblerView;
})(typeof globalThis !== "undefined" ? globalThis : this);

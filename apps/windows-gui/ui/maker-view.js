/**
 * Dedicated Maker & Fidelity Bonds tab renderer.
 *
 * Pure functions over Tauri command payloads — no DOM, no Tauri IPC.
 * Loaded by app.js in the WebView and by Node tests on Linux.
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
    const v = Math.round(Number(n) || 0);
    return v.toLocaleString("en-US") + " sats";
  }

  function formatBtc(n) {
    const v = Number(n) || 0;
    return (v / 1e8).toFixed(8) + " BTC";
  }

  function formatAmount(sats, unit) {
    return String(unit || "btc").toLowerCase() === "sats"
      ? formatSats(sats)
      : formatBtc(sats);
  }

  function truncateAddress(addr) {
    const a = String(addr || "");
    if (a.length < 18) return a;
    return a.slice(0, 10) + "…" + a.slice(-8);
  }

  /**
   * Compute a future JoinMarket lockdate ("YYYY-MM") pinned to the 1st of the
   * month at 00:00:00 UTC by adding `months` (1, 3, 6, 12) to `nowDate`.
   */
  function computeLockdatePreset(months, nowDate) {
    const mAdd = Math.max(1, Math.floor(Number(months) || 1));
    const d = nowDate instanceof Date ? nowDate : new Date(nowDate || Date.now());
    const baseYear = d.getUTCFullYear();
    const baseMonthZero = d.getUTCMonth(); // 0..11
    const totalMonths = baseYear * 12 + baseMonthZero + mAdd;
    const year = Math.floor(totalMonths / 12);
    const month = (totalMonths % 12) + 1;
    const mm = String(month).padStart(2, "0");
    const lockdate = year + "-" + mm;
    const unlockDateUtc = lockdate + "-01 00:00 UTC";
    const label = mAdd === 1 ? "1 month" : mAdd + " months";
    return {
      months: mAdd,
      lockdate: lockdate,
      unlockDateUtc: unlockDateUtc,
      label: label,
    };
  }

  function lockdatePresets(nowDate) {
    return [1, 3, 6, 12].map(function (m) {
      return computeLockdatePreset(m, nowDate);
    });
  }

  function formatCountdown(secondsRemaining) {
    const sec = Math.max(0, Math.floor(Number(secondsRemaining) || 0));
    if (sec === 0) return "Unlocked — ready to sweep";
    const days = Math.floor(sec / 86400);
    const hours = Math.floor((sec % 86400) / 3600);
    const mins = Math.floor((sec % 3600) / 60);
    if (days >= 1) {
      return days + (days === 1 ? " day" : " days") + ", " + hours + (hours === 1 ? " hour" : " hours") + " left";
    }
    if (hours >= 1) {
      return hours + (hours === 1 ? " hour" : " hours") + ", " + mins + " min left";
    }
    return Math.max(1, mins) + " min left";
  }

  function renderMakerStatusCard(opts) {
    const status = opts.makerStatus || { phase: "idle", offering: false, message: "Not offering." };
    const phase = String(status.phase || "idle").toLowerCase();
    const offering = !!status.offering || phase === "offering";
    const busy = phase === "starting" || phase === "stopping";
    const mode = String(opts.mode || "easy").toLowerCase() === "expert" ? "expert" : "easy";
    const makerMode = opts.makerMode === "bondless" ? "bondless" : "bonded";
    const bondSummary = opts.bondSummary || { bonds: [], has_active_bond: false };
    const hasAdvertisableBond = Array.isArray(bondSummary.bonds) && bondSummary.bonds.some(function (b) {
      return b && b.is_advertisable;
    });
    const offer = (status && status.offer) || opts.draftOffer || {
      ordertype: "sw0reloffer",
      cjfee_r: "0.00002",
      cjfee_a: "500",
      minsize: "100000",
    };

    const pillCls = offering
      ? "maker-pill pill-ok"
      : phase === "failed"
        ? "maker-pill pill-err"
        : busy
          ? "maker-pill pill-warn"
          : "maker-pill pill-idle";
    const pillText = offering
      ? "Offering"
      : phase === "starting"
        ? "Starting…"
        : phase === "stopping"
          ? "Stopping…"
          : phase === "failed"
            ? "Stopped (Error)"
            : "Stopped";

    let html = '<section class="card quiet-card maker-card" id="maker-status-card">';
    html += '<div class="card-head maker-card-head">';
    html += '<div><h2 class="section-title">Provide Liquidity (Maker)</h2>';
    html += '<p class="section-subhint">Earn CoinJoin fees while your coins stay on this device. Offering never starts automatically.</p></div>';
    html += '<span class="' + pillCls + '" id="maker-tab-status-pill">' + esc(pillText) + "</span>";
    html += "</div>";

    if (status.error) {
      html += '<p class="form-error maker-tab-error" role="alert">' + esc(status.error) + "</p>";
    }
    if (status.message) {
      html += '<p class="hint maker-tab-message">' + esc(status.message) + "</p>";
    }

    // Mode selector: Bonded vs 0% Bondless
    html += '<div class="maker-mode-grid" role="group" aria-label="Maker offer mode">';
    html +=
      '<button type="button" class="maker-mode-choice' + (makerMode === "bonded" ? " active" : "") +
      '" data-maker-mode="bonded" aria-pressed="' + (makerMode === "bonded" ? "true" : "false") + '"' +
      (offering || busy ? " disabled" : "") + ">" +
      '<strong>Bonded Maker <span class="maker-rec-tag">Recommended for Mainnet</span></strong>' +
      "<span>Earns fees (default 0.002% relative) backed by your timelocked Fidelity Bond.</span>" +
      "</button>";
    html +=
      '<button type="button" class="maker-mode-choice' + (makerMode === "bondless" ? " active" : "") +
      '" data-maker-mode="bondless" aria-pressed="' + (makerMode === "bondless" ? "true" : "false") + '"' +
      (offering || busy ? " disabled" : "") + ">" +
      "<strong>0% Fee Bondless Maker</strong>" +
      "<span>No coins locked. Posts a 0-sat offer (<code>sw0absoffer</code>) — Mainnet takers accept bondless offers only at 0% fee.</span>" +
      "</button>";
    html += "</div>";

    if (opts.walletEmpty) {
      html += '<div class="maker-inline-note" role="note">This wallet has no spendable coins yet. Receive bitcoin into Pocket 0 and wait for confirmations before funding a bond or starting Maker \u2014 there is nothing to offer or lock yet.</div>';
    }
    if (makerMode === "bonded" && !hasAdvertisableBond && !offering) {
      html +=
        '<div class="maker-inline-note" role="note">' +
        "No confirmed active Fidelity Bond detected yet. Create and confirm a bond below before starting a paid Mainnet offer, or switch to <strong>0% Fee Bondless Maker</strong>." +
        "</div>";
    }

    if (mode === "expert" && makerMode === "bonded" && !offering) {
      html += '<details class="maker-expert-fields">';
      html += "<summary>Custom offer parameters (Expert)</summary>";
      html += '<div class="maker-fields-grid">';
      html +=
        '<label class="mix-field">Order type <select id="maker-tab-ordertype">' +
        '<option value="sw0reloffer"' + (offer.ordertype !== "sw0absoffer" ? " selected" : "") + ">sw0reloffer (relative)</option>" +
        '<option value="sw0absoffer"' + (offer.ordertype === "sw0absoffer" ? " selected" : "") + ">sw0absoffer (absolute)</option>" +
        "</select></label>";
      html +=
        '<label class="mix-field">Relative fee (cjfee_r) <input type="text" id="maker-tab-cjfee-r" value="' +
        esc(offer.cjfee_r || "0.00002") + '" /></label>';
      html +=
        '<label class="mix-field">Absolute fee sats (cjfee_a) <input type="number" min="0" max="100000" id="maker-tab-cjfee-a" value="' +
        esc(offer.cjfee_a || "500") + '" /></label>';
      html +=
        '<label class="mix-field">Minimum CoinJoin size (sats) <input type="number" min="10000" id="maker-tab-minsize" value="' +
        esc(offer.minsize || "100000") + '" /></label>';
      html += "</div></details>";
    }

    if (opts.makerPreviewMessage) {
      html += '<p class="hint maker-preview-message" id="maker-preview-message" role="status">' +
        esc(opts.makerPreviewMessage) + "</p>";
    }
    if (opts.filteredAckRequired && !offering) {
      html += '<div class="privacy-warning maker-filtered-ack-box" id="maker-filtered-ack-box" role="alert">' +
        "<p><strong>This paid offer may be filtered.</strong></p>" +
        '<p class="hint">' + esc(opts.filteredAckMessage ||
          "No advertisable fidelity bond was found, so takers may filter out this paid offer and you may earn nothing. Create and confirm a bond first, switch to the 0% bondless offer, or acknowledge below to start anyway.") + "</p>" +
        '<label class="confirm"><input type="checkbox" id="maker-filtered-ack"' +
        (opts.filteredAckChecked ? " checked" : "") +
        ' /> <span>I understand this paid offer may be filtered because no advertisable fidelity bond exists, and I want to start Maker anyway.</span></label></div>';
    }

    html += '<div class="maker-actions-bar">';
    if (!offering) {
      html +=
        '<label class="maker-pw-field">Wallet password ' +
        '<input type="password" id="maker-tab-password" autocomplete="off" placeholder="Required to start Maker" />' +
        "</label>";
      html +=
        '<button type="button" id="btn-maker-tab-start"' + (phase === "starting" ? ' class="is-loading"' : "") + (busy ? " disabled" : "") + ">" +
        (phase === "starting" ? '<span class="btn-spinner" aria-hidden="true"></span>Starting Maker…' : opts.filteredAckRequired ? "Start Maker anyway" : makerMode === "bondless" ? "Start 0% Bondless Maker" : "Start Bonded Maker") +
        "</button>";
    } else {
      html +=
        '<button type="button" id="btn-maker-tab-stop" class="secondary"' + (busy ? " disabled" : "") + ">" +
        (phase === "stopping" ? '<span class="btn-spinner" aria-hidden="true"></span>Stopping Maker…' : "Stop Maker") +
        "</button>";
    }
    html += "</div>";
    html += "</section>";
    return html;
  }

  function renderFidelityBondCard(opts) {
    const unit = opts.unit || "btc";
    const summary = opts.bondSummary || { bonds: [], registered_records: [], total_locked_sats: 0, has_active_bond: false, has_expired_bond: false };
    const bonds = Array.isArray(summary.bonds) ? summary.bonds : [];
    const presets = lockdatePresets(opts.nowDate);
    const selectedMonths = Number(opts.selectedMonths) || 3;
    const selectedPreset = presets.find(function (p) { return p.months === selectedMonths; }) || presets[1];
    const hardlockChecked = !!opts.hardlockConfirmed;
    const createdBond = opts.createdBond || null;
    const pockets = Array.isArray(opts.pockets) ? opts.pockets : [];
    const bondMsg = opts.bondMessage || "";
    const bondErr = opts.bondError || "";

    let html = '<section class="card quiet-card maker-card" id="fidelity-bond-card">';
    html += '<div class="card-head maker-card-head">';
    html += '<div><h2 class="section-title">Fidelity Bond</h2>';
    html += '<p class="section-subhint">Time-lock Bitcoin on-chain to prove commitment and earn priority in the JoinMarket order book.</p></div>';
    if (bonds.length > 0) {
      html += '<span class="maker-pill pill-ok">' + esc(formatAmount(summary.total_locked_sats, unit)) + " locked</span>";
    }
    html += "</div>";

    if (bondErr) {
      html += '<p class="form-error" id="fb-error" role="alert">' + esc(bondErr) + "</p>";
    }
    if (bondMsg) {
      html += '<p class="hint fb-status-msg" id="fb-status" role="status">' + esc(bondMsg) + "</p>";
    }

    // Active / Expired Bond list
    if (bonds.length > 0) {
      html += '<div class="fb-bond-list">';
      for (const b of bonds) {
        const statusBadge = b.is_expired
          ? '<span class="maker-pill pill-warn">Expired — Ready to Sweep</span>'
          : b.is_advertisable
            ? '<span class="maker-pill pill-ok">Active &amp; Advertised</span>'
            : Number(b.confirmations) === 0
              ? '<span class="maker-pill pill-warn">Waiting for 1 confirmation</span>'
              : '<span class="maker-pill pill-idle">Locked</span>';

        html += '<div class="fb-bond-item" data-bond-utxo="' + esc(b.utxo) + '">';
        html += '<div class="fb-bond-top">';
        html += '<div><strong class="fb-bond-amt">' + esc(formatAmount(b.value_sats, unit)) + "</strong>";
        html += '<span class="fb-bond-conf"> · ' + esc(String(b.confirmations || 0)) + (Number(b.confirmations) === 1 ? " confirmation" : " confirmations") + "</span></div>";
        html += statusBadge;
        html += "</div>";

        html += '<div class="fb-bond-meta">';
        html += '<span><strong>Unlocks:</strong> ' + esc(b.unlock_date_utc) + "</span>";
        html += '<span><strong>Status:</strong> ' + esc(formatCountdown(b.seconds_remaining)) + "</span>";
        html += '<span><strong>Address:</strong> <code title="' + esc(b.address) + '">' + esc(truncateAddress(b.address)) + "</code></span>";
        html += "</div>";

        if (b.multi_utxo_warning) {
          html +=
            '<p class="fb-warning-banner" role="alert">' +
            "Multiple deposits detected on this bond address. Only the largest UTXO counts toward your bond proof; extra deposits stay locked until " +
            esc(b.unlock_date_utc) + ".</p>";
        }

        if (b.is_expired) {
          html += '<div class="fb-sweep-box">';
          html += '<p class="hint">This bond has passed its locktime (including Bitcoin&#39;s 2-hour median-time safety margin). Sweep it to a fresh spendable pocket:</p>';
          html += '<div class="fb-sweep-row">';
          const sweepKey = String(b.utxo || "").replace(/[^A-Za-z0-9_-]/g, "-");
          html += '<label class="mix-field fb-sweep-dest-label">Destination pocket <select class="fb-sweep-dest" data-sweep-dest-for="' + esc(b.utxo) + '">';
          // Internal sweeps must land in Pocket 1 or higher (Pocket 0 is
          // the unmixed deposit pocket and the backend refuses it).
          let sweepPocketIds = pockets.length ? pockets.map(function (p) { return Number(p.mixdepth); }).filter(function (md) { return isFinite(md) && md >= 1; }) : [1,2,3,4];
          if (!sweepPocketIds.length) sweepPocketIds = [1,2,3,4];
          for (const md of sweepPocketIds) {
            html += '<option value="' + md + '"' + (md === 1 ? " selected" : "") + ">Pocket " + md + "</option>";
          }
          html += "</select></label>";
          html += '<label class="mix-field">Or sweep to an external address (optional) <input type="text" class="fb-sweep-external" data-sweep-external-for="' + esc(b.utxo) + '" autocomplete="off" spellcheck="false" aria-invalid="false" aria-describedby="fb-sweep-ext-note-' + esc(sweepKey) + " fb-sweep-ext-error-" + esc(sweepKey) + '" placeholder="Leave blank for a fresh address in the pocket above" /></label>';
          html += '<p class="hint fb-sweep-external-note" id="fb-sweep-ext-note-' + esc(sweepKey) + '">Blank is safest: coins go to a fresh, unused address in your own wallet. Typing an external address disables the destination pocket above. An external address must be on this wallet\u2019s network; double-check it \u2014 a sweep cannot be undone.</p>';
          html += '<p class="form-error fb-sweep-external-error hidden" id="fb-sweep-ext-error-' + esc(sweepKey) + '" data-sweep-external-error-for="' + esc(b.utxo) + '" role="alert"></p>';
          html += '<label class="mix-field">Wallet password <input type="password" class="fb-sweep-pw" data-sweep-pw-for="' + esc(b.utxo) + '" autocomplete="off" /></label>';
          html += '<button type="button" class="btn-fb-sweep" data-sweep-bond-utxo="' + esc(b.utxo) + '">Sweep to Spendable Pocket</button>';
          html += "</div></div>";
        }
        html += "</div>";
      }
      html += "</div>";
    }

    // Create Fidelity Bond flow
    const wrapCreate = bonds.some(function (b) { return !b.is_expired; });
    if (wrapCreate) {
      html += '<details class="fb-create-details"><summary>Create another Fidelity Bond</summary>';
    }
    html += '<div class="fb-create-flow" id="fb-create-flow">';
    html += '<h3 class="fb-subhead">Create Fidelity Bond</h3>';
    html += '<p class="hint">Choose how long to lock your bond. JoinMarket locks always unlock on the <strong>1st of the month at 00:00 UTC</strong>.</p>';

    html += '<div class="fb-preset-row" role="group" aria-label="Lock period presets">';
    for (const p of presets) {
      const active = p.months === selectedPreset.months;
      html +=
        '<button type="button" class="fb-preset-btn' + (active ? " active" : "") +
        '" data-fb-months="' + esc(p.months) + '" data-fb-lockdate="' + esc(p.lockdate) +
        '" aria-pressed="' + (active ? "true" : "false") + '">' +
        "<strong>" + esc(p.label) + "</strong>" +
        "<span>" + esc(p.lockdate) + "</span>" +
        "</button>";
    }
    html += "</div>";

    html +=
      '<div class="fb-lock-summary" id="fb-lock-summary">' +
      "Selected unlock time: <strong>" + esc(selectedPreset.unlockDateUtc) + "</strong>" +
      "</div>";

    html +=
      '<label class="confirm fb-hardlock-check">' +
      '<input type="checkbox" id="fb-hardlock-confirm"' + (hardlockChecked ? " checked" : "") + " />" +
      "<span>These coins will be locked on Bitcoin until <strong>" + esc(selectedPreset.unlockDateUtc) +
      "</strong> and <strong>cannot be unlocked early</strong> — even with your 12-word recovery phrase.</span>" +
      "</label>";

    html += '<div class="fb-create-actions">';
    html +=
      '<label class="maker-pw-field">Wallet password ' +
      '<input type="password" id="fb-create-password" autocomplete="off" placeholder="Required to derive bond address" />' +
      "</label>";
    html +=
      '<button type="button" id="btn-fb-create-addr"' +
      (hardlockChecked ? "" : ' disabled title="Tick the lock confirmation checkbox above first"') +
      ">Generate Bond Address</button>";
    html += "</div>";

    // Generated bond address + funding options
    if (createdBond && createdBond.address) {
      html += '<div class="fb-created-panel" id="fb-created-panel">';
      html +=
        '<div class="fb-warning-banner" role="alert">' +
        "<strong>Fund once only:</strong> Send one single payment to this bond address. Extra deposits stay locked until " +
        esc(createdBond.unlock_date_utc) + " without increasing your bond value." +
        "</div>";

      if (createdBond.already_funded) {
        html +=
          '<p class="form-error" role="alert">' +
          "This bond address already has a deposit. Do not send a second payment here — choose a different lock month instead." +
          "</p>";
      }

      html += '<div class="fb-addr-box">';
      html += '<div class="fb-addr-copy-col">';
      html += '<span class="fb-addr-label">Timelocked bond address (' + esc(createdBond.lockdate) + ")</span>";
      html += '<code class="fb-addr-code" id="fb-created-address">' + esc(createdBond.address) + "</code>";
      html += '<div class="row"><button type="button" id="btn-fb-copy-addr" class="secondary compact" data-copy="' + esc(createdBond.address) + '">Copy address</button></div>';
      html += "</div>";
      html += '<div class="fb-qr-box" id="fb-qr-box"></div>';
      html += "</div>";

      if (!createdBond.already_funded) {
        html += '<div class="fb-fund-wallet-box">';
        html += "<h4>Or fund directly from a wallet pocket</h4>";
        html += '<div class="fb-fund-grid">';
        html += '<label class="mix-field">Source pocket <select id="fb-fund-mixdepth">';
        const fundPocketIds = pockets.length ? pockets.map(function (p) { return Number(p.mixdepth); }).filter(isFinite) : [0,1,2,3,4];
        for (const i of fundPocketIds) {
          const pk = pockets.find(function (p) { return Number(p.mixdepth) === i; });
          const avail = pk ? Number(pk.spendable_sats || pk.available_sats || 0) : 0;
          html += '<option value="' + i + '">Pocket ' + i + " (" + esc(formatAmount(avail, unit)) + " spendable)</option>";
        }
        html += "</select></label>";
        html += '<label class="mix-field">Amount (' + (unit === "sats" ? "sats" : "BTC") + ') <input type="text" inputmode="decimal" id="fb-fund-amount" data-unit="' + esc(unit) + '" placeholder="' + (unit === "sats" ? "e.g. 500000" : "e.g. 0.005") + '" /></label>';
        html += '<label class="mix-field">Wallet password <input type="password" id="fb-fund-password" autocomplete="off" /></label>';
        html += '<button type="button" id="btn-fb-fund">Review bond funding</button>';
        html += '<div class="fb-fund-confirm hidden" id="fb-fund-confirm" role="alert"></div>';
        html += "</div></div>";
      }
      html += "</div>";
    }

    html += "</div>";
    if (wrapCreate) {
      html += "</details>";
    }
    html += "</section>";
    return html;
  }

  function renderRecoveryCard(opts) {
    const recMsg = opts.recoverMessage || "";
    const recErr = opts.recoverError || "";
    let html = '<section class="card quiet-card maker-card" id="fb-recovery-card">';
    html += '<details class="fb-recovery-details" id="fb-recovery-details">';
    html += "<summary><strong>Find My Bonds</strong> — Recover a bond after restoring from your 12-word seed</summary>";
    html += '<p class="hint">If you restored this wallet on a new computer, enter your bond&#39;s lock month (<code>YYYY-MM</code>) to rediscover it immediately without a slow full scan.</p>';
    if (recErr) html += '<p class="form-error" role="alert">' + esc(recErr) + "</p>";
    if (recMsg) html += '<p class="hint" role="status">' + esc(recMsg) + "</p>";
    html += '<div class="fb-recover-row">';
    html += '<label class="mix-field">Bond lock month (YYYY-MM) <input type="text" id="fb-recover-lockdate" placeholder="2027-06" maxlength="7" /></label>';
    html += '<label class="mix-field">Wallet password <input type="password" id="fb-recover-password" autocomplete="off" /></label>';
    html += '<button type="button" id="btn-fb-recover" class="secondary">Find bond</button>';
    html += "</div></details></section>";
    return html;
  }

  function renderEarningsCard(opts) {
    const unit = opts.unit || "btc";
    const report = opts.yieldgenReport || { total_coinjoins: 0, total_cjfee_sats: 0, total_earned_sats: 0, entries: [] };
    const entries = Array.isArray(report.entries) ? report.entries : [];

    let html = '<section class="card quiet-card maker-card" id="maker-earnings-card">';
    html += '<div class="card-head maker-card-head">';
    html += '<div><h2 class="section-title">Earnings History</h2>';
    html += '<p class="section-subhint">Completed maker CoinJoins recorded by JoinMarket.</p></div>';
    html += '<button type="button" id="btn-maker-refresh-earnings" class="secondary compact">Refresh</button>';
    html += "</div>";

    html += '<div class="maker-stats-row">';
    html += '<div class="maker-stat"><span class="maker-stat-k">CoinJoins</span><strong class="maker-stat-v">' + esc(String(report.total_coinjoins || 0)) + "</strong></div>";
    html += '<div class="maker-stat"><span class="maker-stat-k">Total fees earned</span><strong class="maker-stat-v">' + esc(formatAmount(report.total_earned_sats || 0, unit)) + "</strong></div>";
    html += "</div>";

    if (entries.length === 0) {
      html += '<p class="hint">No maker CoinJoins recorded yet. Start Maker above to provide liquidity.</p>';
    } else {
      html += '<div class="table-scroll-wrap"><table class="maker-earnings-table"><thead><tr><th>Time</th><th>Mix Size</th><th>Fee Earned</th></tr></thead><tbody>';
      for (const e of entries.slice(0, 10)) {
        html +=
          "<tr><td>" + esc(e.timestamp) + "</td><td>" +
          esc(formatAmount(e.cj_amount_sats, unit)) + "</td><td>" +
          esc(formatAmount(e.earned_sats, unit)) + "</td></tr>";
      }
      html += "</tbody></table></div>";
    }
    html += "</section>";
    return html;
  }


  const ACTIVITY_PRESETS = {
    low: { id: "low", label: "Low", mixesPerMonth: 2 },
    typical: { id: "typical", label: "Typical", mixesPerMonth: 6 },
    high: { id: "high", label: "High", mixesPerMonth: 15 },
  };

  /**
   * Transparent JoinMarket Maker Returns & Fidelity Bond Weight Estimator.
   *
   * Uses JoinMarket's real time-preference bond value curve:
   *   raw_weight = bond_sats * ((e^(0.015 * years) - 1) ^ 1.3)
   * and compares lock duration against a 1-month baseline so users see how
   * lock length boosts selection weight without inventing fake probabilities.
   */
  function calculateMakerEstimate(params) {
    params = params || {};
    var finite = function (v) { var n = Number(v); return Number.isFinite(n) ? n : 0; };
    var clampSats = function (v) { return Math.max(0, Math.min(21000000 * 1e8, Math.round(finite(v)))); };
    const bondSats = clampSats(params.bondSats);
    const lockMonths = Math.max(1, Math.min(120, Math.floor(finite(params.lockMonths) || 3)));
    const liquidSats = clampSats(params.liquidSats);
    const rawFeePct = finite(params.feePct);
    const feePct = Math.max(0, Math.min(1, rawFeePct)); // backend cap 1%
    const feeClamped = rawFeePct > 1;
    const minsizeSats = params.minsizeSats != null ? clampSats(params.minsizeSats) : 100000;
    const actKey = String(params.activity || "typical").toLowerCase();
    const act = ACTIVITY_PRESETS[actKey] || ACTIVITY_PRESETS.typical;
    const mixesPerMonth = params.mixesPerMonth != null && Number.isFinite(Number(params.mixesPerMonth))
      ? Math.max(0, Math.min(1000, Number(params.mixesPerMonth))) : act.mixesPerMonth;
    const years = lockMonths / 12;
    const timeFactor = Math.pow(Math.max(0, Math.exp(0.015 * years) - 1), 1.3);
    const baseline1m = Math.pow(Math.max(0, Math.exp(0.015 * (1 / 12)) - 1), 1.3);
    const bondWeight = bondSats > 0 ? bondSats * timeFactor : 0;
    const durationMultiplier = bondSats > 0 && baseline1m > 0 ? timeFactor / baseline1m : 0;
    const warnings = [];
    if (feeClamped) warnings.push("Fee clamped to the 1% maximum.");
    if (bondSats <= 0) warnings.push("No bond: a paid bonded offer earns nothing here. Add a bond or use the 0% bondless offer.");
    if (liquidSats < minsizeSats) warnings.push("Liquid balance is below the minimum CoinJoin size, so no earnings are estimated.");
    if (feePct > 0.05) warnings.push("Economics warning: a fee above about 0.05% per CoinJoin causes most takers to skip your offer, so the activity assumed here is unlikely at that fee.");
    // Assumption disclosed in UI: average CoinJoin uses 50% of liquid balance.
    const avgMixSats = liquidSats > 0 ? Math.round(liquidSats * 0.5) : 0;
    const eligible = bondSats > 0 && liquidSats >= minsizeSats && feePct > 0 && mixesPerMonth > 0;
    // feePct is percent PER CoinJoin (0.002 means 0.002% of the CoinJoin), not per year.
    const perCoinJoinSats = eligible ? Math.round(avgMixSats * (feePct / 100)) : 0;
    const monthlySats = eligible ? Math.round(perCoinJoinSats * mixesPerMonth) : 0;
    const annualSats = monthlySats * 12;
    const lockTotalSats = monthlySats * lockMonths;
    const committedSats = bondSats + liquidSats;
    const annualReturnPctOfCommitted = committedSats > 0 ? (annualSats / committedSats) * 100 : 0;
    if (eligible && committedSats > 0 && annualReturnPctOfCommitted < 0.1) {
      warnings.push("Economics warning: at these assumptions the estimated annual earnings are only about " +
        annualReturnPctOfCommitted.toFixed(3) + "% of the bond plus liquid coins committed, and the bond stays locked and illiquid for the whole lock period.");
    }
    if (bondSats > 0 && liquidSats > 0 && bondSats > liquidSats * 4) {
      warnings.push("Economics warning: the bond is much larger than the liquid offering balance. A bigger bond can improve selection priority, but it does not raise the fee paid per CoinJoin in this model.");
    }
    return {
      bondSats, lockMonths, liquidSats, feePct, rawFeePct, feeClamped,
      minsizeSats, activity: act.id, mixesPerMonth, bondWeight,
      durationMultiplier, avgMixSats, perCoinJoinSats, monthlySats,
      annualSats, lockTotalSats, warnings, annualReturnPctOfCommitted,
      monthlyBtc: monthlySats / 1e8, annualBtc: annualSats / 1e8,
      perCoinJoinBtc: perCoinJoinSats / 1e8, lockTotalBtc: lockTotalSats / 1e8,
    };
  }

  function renderBondExplainerCard() {
    let html = '<section class="card quiet-card maker-card" id="fb-explainer-card">';
    html += '<div class="card-head maker-card-head">';
    html += '<div><h2 class="section-title">How Fidelity Bonds Work</h2>';
    html += '<p class="section-subhint">Plain-language guide before you lock any Bitcoin.</p></div>';
    html += "</div>";

    html += '<ul class="fb-explainer-list">';
    html +=
      "<li><strong>Why timelocked bonds exist:</strong> Locking coins on Bitcoin (<code>OP_CLTV</code>) proves real commitment, prevents Sybil attacks, and boosts how often takers pick your offers.</li>";
    html +=
      "<li><strong>Your keys, always:</strong> Locked BTC stays under your own wallet keys on Bitcoin — it is never sent to any third party or custodian.</li>";
    html +=
      "<li><strong>How earnings actually work:</strong> The bond itself does <em>not</em> pay interest. It boosts your selection priority so takers pick your <strong>liquid spendable coins</strong> in CoinJoins, and you earn the Maker fee on each CoinJoin while Velum stays online.</li>";
    html += "</ul>";

    html += '<div class="fb-warning-banner" role="note">';
    html += "<strong>Important rules to know:</strong> ";
    html += "Locked coins <strong>cannot be unlocked early — even with your 12-word recovery phrase</strong>. ";
    html += "Fund each bond address <strong>once only</strong> (extra deposits stay locked without increasing your bond value), and expect Bitcoin&#39;s ~1–2 hour BIP113 median-time buffer after the 1st-of-month 00:00 UTC unlock time before sweeping.";
    html += "</div>";
    html += "</section>";
    return html;
  }

  function renderReturnsCalculatorCard(opts) {
    const unit = opts.unit || "btc";
    const makerMode = opts.makerMode === "bondless" ? "bondless" : "bonded";
    const calcInput = Object.assign(
      {
        bondBtc: "0.05",
        lockMonths: Number(opts.selectedMonths) || 3,
        liquidBtc: "0.10",
        feePct: makerMode === "bondless" ? "0" : "0.002",
        activity: "typical",
      },
      opts.calcInput || {}
    );
    const bondSats = Math.max(0, Math.round((Number(calcInput.bondBtc) || 0) * 1e8));
    const liquidSats = Math.max(0, Math.round((Number(calcInput.liquidBtc) || 0) * 1e8));
    const effectiveFeePct = makerMode === "bondless" ? 0 : Math.max(0, Number(calcInput.feePct) || 0);
    const est = calculateMakerEstimate({
      bondSats: bondSats,
      lockMonths: calcInput.lockMonths,
      liquidSats: liquidSats,
      feePct: effectiveFeePct,
      activity: calcInput.activity,
    });

    const multLabel = est.bondSats > 0
      ? est.durationMultiplier.toFixed(1) + "× vs 1-month lock"
      : "No bond (0×)";

    let html = '<section class="card quiet-card maker-card" id="maker-calculator-card">';
    html += '<div class="card-head maker-card-head">';
    html += '<div><h2 class="section-title">Estimated Maker Returns &amp; Fee Guide</h2>';
    html += '<p class="section-subhint">Rough estimator for planning — see realistic market expectations alongside.</p></div>';
    html += "</div>";

    html += '<div class="maker-calc-split">';

    // Left: Calculator
    html += '<div class="maker-calc-col">';
    html += '<div class="maker-calc-grid">';
    html += '<label class="mix-field">Bond amount (BTC) <input type="number" id="calc-bond-btc" min="0" step="0.01" value="' + esc(calcInput.bondBtc) + '" /></label>';
    html += '<label class="mix-field">Lock period <select id="calc-lock-months">';
    for (const m of [1, 3, 6, 12]) {
      html += '<option value="' + m + '"' + (Number(calcInput.lockMonths) === m ? " selected" : "") + ">" + (m === 1 ? "1 month" : m + " months") + "</option>";
    }
    html += "</select></label>";
    html += '<label class="mix-field">Liquid offering balance (BTC) <input type="number" id="calc-liquid-btc" min="0" step="0.01" value="' + esc(calcInput.liquidBtc) + '" /></label>';
    html += '<label class="mix-field">Maker fee (%) <input type="number" id="calc-fee-pct" min="0" max="1" step="0.001" value="' + esc(makerMode === "bondless" ? "0" : calcInput.feePct) + '"' + (makerMode === "bondless" ? " disabled" : "") + " /></label>";
    html += "</div>";

    html += '<div class="maker-calc-activity" role="group" aria-label="Estimated monthly activity">';
    html += '<span class="maker-calc-act-label">Activity level:</span>';
    for (const key of ["low", "typical", "high"]) {
      const p = ACTIVITY_PRESETS[key];
      const active = est.activity === key;
      html += '<button type="button" class="secondary compact calc-act-btn' + (active ? " active" : "") + '" data-calc-activity="' + key + '" aria-pressed="' + (active ? "true" : "false") + '">' + esc(p.label) + " (" + p.mixesPerMonth + "/mo)</button>";
    }
    html += "</div>";

    html += '<p class="hint maker-calc-assumptions">Assumptions: the fee % is charged <strong>per CoinJoin</strong> (default 0.002% per CoinJoin, not per year); an average CoinJoin uses 50% of your liquid balance; activity is the mixes/month chosen above; you stay online. <strong>The earnings figures do not scale with bond size or lock length</strong> — this model assumes the chosen activity is already achieved. Bond size and lock length change the selection boost shown (how often takers may pick you), not the fee per CoinJoin, and no selection probability is invented here.</p>';
    html += '<p class="fb-warning-banner maker-calc-economics" role="note"><strong>Economics warning:</strong> Maker earnings are typically modest and never guaranteed, while bond coins stay locked and illiquid until unlock. Compare the estimated annual earnings amount below with the total coins you would commit (bond + liquid) before locking anything.</p>';
    html += '<div class="maker-calc-warnings" id="calc-warnings">' + est.warnings.map(function (w) { return '<p class="hint" role="status">' + esc(w) + "</p>"; }).join("") + "</div>";
    html += '<div class="maker-stats-row maker-calc-results" id="maker-calc-results">';
    html += '<div class="maker-stat"><span class="maker-stat-k">Bond Selection Boost</span><strong class="maker-stat-v" id="calc-out-boost">' + esc(multLabel) + "</strong></div>";
    html += '<div class="maker-stat"><span class="maker-stat-k">Per CoinJoin</span><strong class="maker-stat-v" id="calc-out-per-cj">' + esc(formatSats(est.perCoinJoinSats)) + '</strong><span class="maker-stat-sub">' + esc(formatBtc(est.perCoinJoinSats)) + "</span></div>";
    html += '<div class="maker-stat"><span class="maker-stat-k">Est. Monthly Earnings</span><strong class="maker-stat-v" id="calc-out-monthly">' + esc(formatSats(est.monthlySats)) + '</strong><span class="maker-stat-sub">' + esc(formatBtc(est.monthlySats)) + "</span></div>";
    html += '<div class="maker-stat"><span class="maker-stat-k">Est. Annual Earnings</span><strong class="maker-stat-v" id="calc-out-annual">' + esc(formatSats(est.annualSats)) + '</strong><span class="maker-stat-sub">' + esc(formatBtc(est.annualSats)) + "</span></div>";
    html += '<div class="maker-stat"><span class="maker-stat-k">Total over ' + esc(est.lockMonths) + '-month lock</span><strong class="maker-stat-v" id="calc-out-lock-total">' + esc(formatSats(est.lockTotalSats)) + '</strong><span class="maker-stat-sub">' + esc(formatBtc(est.lockTotalSats)) + "</span></div>";
    html += "</div>";

    html += '<p class="hint maker-calc-disclaimer"><strong>Rough estimate only:</strong> Actual JoinMarket earnings are typically modest, vary with Mainnet taker demand, competing makers, and how long Velum stays online, and are never guaranteed.</p>';
    html += "</div>";

    // Right: Recommended Fees & Realistic Market Expectations
    html += '<div class="maker-guide-col" id="maker-fee-guide">';
    html += '<h3 class="fb-subhead">Recommended Fees &amp; Realistic Market Expectations</h3>';
    html += '<ul class="fb-explainer-list">';
    html += "<li><strong>Typical Mainnet fees:</strong> Most active makers charge roughly <code>0.001%</code> to <code>0.01%</code> relative fee (or a small flat fee of a few hundred sats).</li>";
    html += "<li><strong>With a Fidelity Bond:</strong> Start with Velum&#39;s default <strong><code>0.002%</code></strong> relative fee (<code>0.00002</code>, on JoinMarket&#39;s standard quantized fee grid) and <code>100,000 sats</code> minimum mix size. Fees much higher (above <code>0.05%–0.1%</code>) cause most takers to skip your offer.</li>";
    html += "<li><strong>Without a Fidelity Bond:</strong> Use <strong><code>0%</code> fee</strong> (<code>sw0absoffer</code>, <code>0 sats</code>), because Mainnet takers filter out bondless offers that charge a fee.</li>";
    html += "<li><strong>Realistic expectations:</strong> JoinMarket is a competitive privacy market, not a high-yield savings product — typical annual returns are modest (often a fraction of a percent per year on liquid BTC), mainly helping offset your own mixing fees while improving Bitcoin privacy for everyone.</li>";
    html += "</ul>";
    html += "</div>";

    html += "</div>";
    html += "</section>";
    return html;
  }

  function renderMakerView(opts) {
    opts = opts || {};
    return (
      '<div class="maker-tab-layout">' +
      renderMakerStatusCard(opts) +
      renderBondExplainerCard() +
      renderFidelityBondCard(opts) +
      renderReturnsCalculatorCard(opts) +
      renderRecoveryCard(opts) +
      renderEarningsCard(opts) +
      "</div>"
    );
  }

  const api = {
    computeLockdatePreset: computeLockdatePreset,
    lockdatePresets: lockdatePresets,
    formatCountdown: formatCountdown,
    formatAmount: formatAmount,
    ACTIVITY_PRESETS: ACTIVITY_PRESETS,
    calculateMakerEstimate: calculateMakerEstimate,
    renderMakerView: renderMakerView,
  };

  if (typeof module !== "undefined" && module.exports) {
    module.exports = api;
  }
  if (root) {
    root.MakerView = api;
  }
})(typeof window !== "undefined" ? window : globalThis);

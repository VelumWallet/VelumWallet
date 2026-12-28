/**
 * First-run / chooser / locked / unlocked setup helpers.
 *
 * Pure functions — no DOM, no Tauri IPC. Loaded by app.js in the WebView
 * and by Node tests on Linux.
 */
(function (root) {
  "use strict";

  var PASSWORD_MIN_LEN = 12;
  var PASSWORD_RULE =
    "At least 12 characters — a short phrase you can remember works well. This password encrypts the wallet on this device; anyone with the wallet file can try to guess it offline, so do not reuse a common password.";
  var COMMON_PASSWORDS = [
    "password", "password1", "password123", "123456", "12345678", "123456789",
    "1234567890", "123456789012", "qwerty", "qwerty123", "qwertyuiop",
    "letmein", "welcome", "admin", "iloveyou", "monkey", "dragon",
    "football", "baseball", "sunshine", "princess", "bitcoin", "bitcoin123",
    "satoshi", "velumwallet", "privacywallet", "joinmarket", "changeme",
    "secret", "supersecret", "correcthorsebatterystaple",
  ];
  var WALLET_NAME_RULE =
    "1–32 characters. Letters, numbers, hyphen, and underscore. Must start with a letter or number.";

  var NETWORKS = {
    signet: {
      id: "signet",
      label: "Signet",
      shortLabel: "Signet",
      description: "Practice network",
      kind: "practice",
    },
    testnet: {
      id: "testnet",
      label: "Testnet",
      shortLabel: "Testnet",
      description: "Practice network",
      kind: "practice",
    },
    regtest: {
      id: "regtest",
      label: "Regtest",
      shortLabel: "Regtest",
      description: "Local testing",
      kind: "practice",
    },
    bitcoin: {
      id: "bitcoin",
      label: "Bitcoin mainnet",
      shortLabel: "Mainnet",
      description: "Real funds",
      kind: "mainnet",
    },
    mainnet: {
      id: "bitcoin",
      label: "Bitcoin mainnet",
      shortLabel: "Mainnet",
      description: "Real funds",
      kind: "mainnet",
    },
  };

  function esc(s) {
    return String(s == null ? "" : s)
      .replace(/&/g, "&amp;")
      .replace(/</g, "&lt;")
      .replace(/>/g, "&gt;")
      .replace(/"/g, "&quot;")
      .replace(/'/g, "&#39;");
  }

  function normalizeNetwork(code) {
    if (code == null) return "";
    var s = String(code).trim().toLowerCase();
    if (s === "mainnet") return "bitcoin";
    return s;
  }

  function networkInfo(code) {
    var id = normalizeNetwork(code);
    return NETWORKS[id] || null;
  }

  function networkDisplayName(code) {
    var info = networkInfo(code);
    return info ? info.label : "";
  }

  function networkBadgeClass(code) {
    var info = networkInfo(code);
    if (!info) return "network-badge hidden";
    return info.kind === "mainnet" ? "network-badge mainnet" : "network-badge practice";
  }

  function isMainnet(code) {
    var info = networkInfo(code);
    return !!(info && info.kind === "mainnet");
  }

  function requiresMainnetConfirmation(code) {
    return isMainnet(code);
  }

  function passwordRuleText() {
    return PASSWORD_RULE;
  }

  /** New-wallet password rule (create / recover). Unlocking an existing
   * wallet is not gated here, so older wallets keep working. Counts
   * characters, not bytes, and refuses common / trivial passwords. */
  function passwordProblem(password) {
    if (typeof password !== "string" || Array.from(password).length < PASSWORD_MIN_LEN) {
      return "Password must be at least 12 characters.";
    }
    var lower = password.toLowerCase();
    var base = lower.replace(/\d+$/, "");
    if (COMMON_PASSWORDS.indexOf(lower) !== -1 || COMMON_PASSWORDS.indexOf(base) !== -1) {
      return "That password is too common. Choose a longer phrase that is not a well-known password.";
    }
    if (new Set(Array.from(password)).size === 1) {
      return "That password is too simple. Choose a longer phrase with varied characters.";
    }
    return null;
  }

  function passwordMeetsRule(password) {
    return passwordProblem(password) === null;
  }

  function walletNameRuleText() {
    return WALLET_NAME_RULE;
  }

  /**
   * Validate a wallet name for local files. Matches wallet-core rules.
   */
  function validateWalletName(raw) {
    var name = String(raw == null ? "" : raw).trim();
    if (!name || name.length > 32) {
      return {
        ok: false,
        name: null,
        error: "Wallet name must be 1–32 characters (letters, numbers, hyphen, underscore).",
      };
    }
    if (!/^[A-Za-z0-9][A-Za-z0-9_-]*$/.test(name)) {
      return {
        ok: false,
        name: null,
        error: "Wallet name may only use letters, numbers, hyphen, and underscore, and must start with a letter or number.",
      };
    }
    if (name.indexOf("..") !== -1 || name.indexOf("/") !== -1 || name.indexOf("\\") !== -1) {
      return { ok: false, name: null, error: "Wallet name is not allowed." };
    }
    var lower = name.toLowerCase();
    if (lower === "con" || lower === "prn" || lower === "aux" || lower === "nul" || lower === "com1" || lower === "lpt1") {
      return { ok: false, name: null, error: "Wallet name is not allowed." };
    }
    return { ok: true, name: name, error: null };
  }

  function walletExistsInList(wallets, name) {
    if (!wallets || !name) return false;
    for (var i = 0; i < wallets.length; i++) {
      if (wallets[i] && wallets[i].name === name) return true;
    }
    return false;
  }

  /**
   * Which shell to show: "first-run" | "chooser" | "locked" | "unlocked".
   *
   * Chooser when wallets exist and none is selected yet. Selecting one moves
   * to locked. Zero wallets stays first-run.
   */
  function screenFor(status) {
    if (status && status.unlocked) return "unlocked";
    var wallets = (status && status.wallets) || [];
    var selected = status && status.selected_wallet;
    if (selected) return "locked";
    if (wallets.length > 0 || (status && status.wallet_exists)) return "chooser";
    return "first-run";
  }


  /**
   * Wallet birthday / scan window for Recover (Req 1). The choice is
   * converted to a scan start height before recovery runs; the helpers
   * here are pure so the conversion is testable without a live tip.
   * Presets estimate from the tip at ~144 blocks/day; a custom date
   * subtracts a one-day safety margin so early coins are never skipped.
   */
  var BLOCKS_PER_DAY = 144;
  var BIRTHDAY_CHOICES = [
    { id: "7d", label: "Last 7 days", days: 7 },
    { id: "30d", label: "Last 30 days", days: 30 },
    { id: "6m", label: "Last 6 months", days: 182.5 },
    { id: "custom", label: "Custom date or block height", days: null },
    { id: "full", label: "Full history (slowest)", days: null },
  ];
  var BIRTHDAY_DEFAULT = "6m";
  var BIRTHDAY_HELPER =
    "Pick a time before you first received bitcoin in this wallet. If unsure, choose an earlier time — choosing too late can hide older coins. You can rescan further back later.";

  /** Network scan floor: Mainnet SegWit activation, Signet/Testnet 1. */
  function scanFloorForNetwork(code) {
    var n = normalizeNetwork(code);
    if (n === "bitcoin") return 481824;
    if (n === "signet" || n === "testnet" || n === "regtest") return 1;
    return 1;
  }

  function normalizeBirthdayChoice(choice) {
    var c = String(choice == null ? "" : choice).toLowerCase();
    for (var i = 0; i < BIRTHDAY_CHOICES.length; i++) {
      if (BIRTHDAY_CHOICES[i].id === c) return c;
    }
    return BIRTHDAY_DEFAULT;
  }

  function clampScanHeight(height, network, tipHeight) {
    var floor = scanFloorForNetwork(network);
    var h = Math.floor(Number(height));
    if (!Number.isFinite(h)) return floor;
    if (h < floor) h = floor;
    var tip = Math.floor(Number(tipHeight));
    if (Number.isFinite(tip) && tip >= floor && h > tip) h = tip;
    return h;
  }

  /**
   * Validate a birthday selection. input: { choice, customDate
   * ("YYYY-MM-DD"), customHeight, mode, network, tipHeight, now }.
   * Returns { ok, choice, errors, warning } — height resolution is
   * separate because the tip may not be known yet at form time.
   */
  function validateBirthday(input) {
    input = input || {};
    var choice = normalizeBirthdayChoice(input.choice);
    var errors = [];
    var warning = null;
    if (choice === "full") {
      warning =
        "Full history scans everything back to the start of this network. Over Tor this can take many hours on Signet, or days on Mainnet.";
    }
    if (choice === "custom") {
      var hasDate = input.customDate != null && String(input.customDate).trim() !== "";
      var hasHeight = input.customHeight != null && String(input.customHeight).trim() !== "";
      if (!hasDate && !hasHeight) {
        errors.push("Pick a custom date, or enter a block height.");
      }
      if (hasDate) {
        var t = Date.parse(String(input.customDate).trim() + "T00:00:00Z");
        if (!Number.isFinite(t)) {
          errors.push("Enter a valid date.");
        } else {
          var now = input.now != null ? Number(input.now) : Date.now();
          if (t > now) errors.push("That date is in the future. Pick a date before you first used this wallet.");
        }
      }
      if (hasHeight) {
        var raw = String(input.customHeight).trim();
        if (!/^\d+$/.test(raw)) {
          errors.push("Block height must be a whole number.");
        } else {
          var h = Number(raw);
          var floor = scanFloorForNetwork(input.network);
          if (h < floor) {
            errors.push("Block height is below the start of this network (" + floor.toLocaleString("en-US") + ").");
          }
          var tip = Math.floor(Number(input.tipHeight));
          if (Number.isFinite(tip) && tip > 0 && h > tip) {
            errors.push("Block height is above the current chain tip (" + tip.toLocaleString("en-US") + ").");
          }
        }
      }
    }
    return { ok: errors.length === 0, choice: choice, errors: errors, warning: warning };
  }

  /**
   * Resolve a birthday selection to a scan start height once the tip is
   * known. Returns null when the tip is not known yet (the caller stores
   * the choice and resolves later, before recovery starts) or when the
   * selection is invalid. Result is clamped to [network floor, tip] and
   * is never 0 on Mainnet.
   */
  function birthdayStartHeight(input) {
    input = input || {};
    var check = validateBirthday(input);
    if (!check.ok) return null;
    var network = input.network;
    var floor = scanFloorForNetwork(network);
    if (check.choice === "full") return floor;
    if (check.choice === "custom" &&
        input.customHeight != null && String(input.customHeight).trim() !== "") {
      return clampScanHeight(Number(String(input.customHeight).trim()), network, input.tipHeight);
    }
    var tip = Math.floor(Number(input.tipHeight));
    if (!Number.isFinite(tip) || tip <= 0) return null;
    var days;
    if (check.choice === "custom") {
      var t = Date.parse(String(input.customDate).trim() + "T00:00:00Z");
      var now = input.now != null ? Number(input.now) : Date.now();
      days = Math.max(0, (now - t) / 86400000);
      // Safety margin: one extra day (plus the existing 6-block margin)
      // so clock/date imprecision never skips the earliest coins.
      return clampScanHeight(tip - Math.ceil(days * BLOCKS_PER_DAY) - BLOCKS_PER_DAY - 6, network, tip);
    }
    for (var i = 0; i < BIRTHDAY_CHOICES.length; i++) {
      if (BIRTHDAY_CHOICES[i].id === check.choice) days = BIRTHDAY_CHOICES[i].days;
    }
    return clampScanHeight(tip - Math.round(days * BLOCKS_PER_DAY), network, tip);
  }

  /**
   * Recover-screen birthday picker markup. Coordinator inserts this
   * after the network choice and before the password in #panel-recover,
   * and wires change events on [data-birthday-choice] plus the custom
   * date/height inputs. Easy defaults to the date field; Expert also
   * shows the block-height field directly.
   * opts: { choice, customDate, customHeight, mode, network, error }
   */
  function renderBirthdayPicker(opts) {
    opts = opts || {};
    var choice = normalizeBirthdayChoice(opts.choice);
    var mode = String(opts.mode || "easy").toLowerCase() === "expert" ? "expert" : "easy";
    var html = '<fieldset class="birthday-picker" id="recover-birthday">';
    html += '<legend>When did you first use this wallet?</legend>';
    html += '<p class="hint birthday-helper">' + esc(BIRTHDAY_HELPER) + "</p>";
    html += '<div class="birthday-choices" role="radiogroup" aria-label="When did you first use this wallet?">';
    BIRTHDAY_CHOICES.forEach(function (c) {
      var on = c.id === choice;
      html += '<label class="birthday-choice' + (on ? " is-selected" : "") + '">' +
        '<input type="radio" name="recover-birthday" value="' + esc(c.id) + '"' +
        ' data-birthday-choice="' + esc(c.id) + '"' + (on ? " checked" : "") + " /> " +
        "<span>" + esc(c.label) + "</span></label>";
    });
    html += "</div>";
    var customHidden = choice !== "custom";
    html += '<div class="birthday-custom' + (customHidden ? " hidden" : "") + '" id="recover-birthday-custom"' +
      (customHidden ? " hidden" : "") + ">";
    html += '<label class="birthday-field">First used on (date) ' +
      '<input type="date" id="recover-birthday-date" data-birthday-date value="' +
      esc(opts.customDate || "") + '" /></label>';
    html += '<label class="birthday-field' + (mode === "expert" ? "" : " expert-only") + '">Or block height ' +
      '<input type="text" inputmode="numeric" autocomplete="off" id="recover-birthday-height" data-birthday-height value="' +
      esc(opts.customHeight || "") + '" placeholder="e.g. 800000" /></label>';
    html += '<p class="hint">A date is enough for most people. Velum starts scanning a little before it, so early coins are not missed.</p>';
    html += "</div>";
    if (choice === "full") {
      html += '<p class="privacy-warning birthday-full-warning" id="recover-birthday-full-warning" role="alert">' +
        "<strong>Full history is the slowest choice.</strong> It scans everything back to the start of this network — over Tor that can take many hours on Signet, or days on Mainnet. Pick it only if this wallet was first used long ago.</p>";
    }
    if (opts.error) {
      html += '<p class="form-error birthday-error" id="recover-birthday-error" role="alert">' + esc(opts.error) + "</p>";
    }
    html += "</fieldset>";
    return { html: html, choice: choice, mode: mode };
  }

  /** Settings "Rescan older history" choices — same picker, wider only. */
  function renderRescanPicker(opts) {
    opts = opts || {};
    var rendered = renderBirthdayPicker(opts);
    var html = rendered.html
      .split("recover-birthday").join("rescan-birthday")
      .replace("<legend>When did you first use this wallet?</legend>",
        "<legend>Rescan older history from</legend>");
    return { html: html, choice: rendered.choice, mode: rendered.mode };
  }

  function validateCreate(input) {
    var errors = [];
    var network = normalizeNetwork(input && input.network);
    var password = (input && input.password) || "";
    var words = Number(input && input.words);
    var nameCheck = validateWalletName(
      input && input.name != null && String(input.name).trim() !== ""
        ? input.name
        : "default"
    );
    if (!nameCheck.ok) {
      errors.push(nameCheck.error);
    } else if (input && input.walletExistsForName) {
      errors.push("A wallet with that name already exists. Choose another name.");
    }
    if (!network || !NETWORKS[network]) {
      errors.push("Choose a network before creating a wallet.");
    }
    var pwProblem = passwordProblem(password);
    if (pwProblem) {
      errors.push(pwProblem);
    }
    if (words !== 12 && words !== 24) {
      errors.push("Choose a 12- or 24-word recovery phrase.");
    }
    if (isMainnet(network) && !(input && input.mainnetConfirmed)) {
      errors.push("Confirm that you want to create a wallet on Bitcoin mainnet (real funds).");
    }
    return {
      ok: errors.length === 0,
      errors: errors,
      network: network || null,
      name: nameCheck.ok ? nameCheck.name : null,
    };
  }

  function validateRecover(input) {
    var errors = [];
    var network = normalizeNetwork(input && input.network);
    var password = (input && input.password) || "";
    var mnemonic = String((input && input.mnemonic) || "")
      .trim()
      .replace(/\s+/g, " ");
    var wordCount = mnemonic ? mnemonic.split(" ").length : 0;
    var nameCheck = validateWalletName(
      input && input.name != null && String(input.name).trim() !== ""
        ? input.name
        : "default"
    );
    var exists = !!(input && input.walletExistsForName);
    if (!nameCheck.ok) {
      errors.push(nameCheck.error);
    }
    if (!network || !NETWORKS[network]) {
      errors.push("Choose the network this recovery phrase was created on.");
    }
    var pwProblem = passwordProblem(password);
    if (pwProblem) {
      errors.push(pwProblem);
    }
    if (wordCount !== 12 && wordCount !== 24) {
      errors.push("Enter a 12- or 24-word recovery phrase.");
    }
    if (isMainnet(network) && !(input && input.mainnetConfirmed)) {
      errors.push("Confirm that you want to recover a wallet on Bitcoin mainnet (real funds).");
    }
    if (exists && !(input && input.replaceConfirmed)) {
      errors.push("A wallet with that name already exists. Confirm replace, or choose a new name.");
    }
    var birthday = null;
    if (input && input.birthday) {
      birthday = validateBirthday({
        choice: input.birthday.choice,
        customDate: input.birthday.customDate,
        customHeight: input.birthday.customHeight,
        network: network,
        tipHeight: input.birthday.tipHeight,
        now: input.birthday.now,
      });
      birthday.errors.forEach(function (e) { errors.push(e); });
    }
    return {
      ok: errors.length === 0,
      errors: errors,
      network: network || null,
      name: nameCheck.ok ? nameCheck.name : null,
      overwrite: !!(exists && input && input.replaceConfirmed),
      birthday: birthday,
    };
  }

  function lockedHeadline(status) {
    var walletName = status && status.selected_wallet;
    var net = status && networkDisplayName(status.network);
    if (walletName && net) return "Unlock “" + walletName + "” (" + net + ")";
    if (walletName) return "Unlock “" + walletName + "”";
    if (net) return "Unlock your " + net + " wallet";
    return "Unlock your wallet";
  }

  function chooserHeadline(status) {
    var n = status && status.wallets ? status.wallets.length : 0;
    if (n === 1) return "Open your wallet";
    if (n > 1) return "Choose a wallet";
    return "Choose a wallet";
  }

  function displayWalletLabel(entry) {
    if (!entry || !entry.name) return "";
    var net = networkDisplayName(entry.network);
    if (net) return entry.name + " · " + net;
    return entry.name;
  }

  function tagline() {
    return "A private Bitcoin wallet. Connections go through Tor by default.";
  }

  var SetupView = {
    PASSWORD_MIN_LEN: PASSWORD_MIN_LEN,
    normalizeNetwork: normalizeNetwork,
    networkInfo: networkInfo,
    networkDisplayName: networkDisplayName,
    networkBadgeClass: networkBadgeClass,
    isMainnet: isMainnet,
    requiresMainnetConfirmation: requiresMainnetConfirmation,
    passwordRuleText: passwordRuleText,
    passwordMeetsRule: passwordMeetsRule,
    passwordProblem: passwordProblem,
    walletNameRuleText: walletNameRuleText,
    validateWalletName: validateWalletName,
    walletExistsInList: walletExistsInList,
    screenFor: screenFor,
    validateCreate: validateCreate,
    validateRecover: validateRecover,
    esc: esc,
    BIRTHDAY_CHOICES: BIRTHDAY_CHOICES,
    BIRTHDAY_DEFAULT: BIRTHDAY_DEFAULT,
    BIRTHDAY_HELPER: BIRTHDAY_HELPER,
    BLOCKS_PER_DAY: BLOCKS_PER_DAY,
    scanFloorForNetwork: scanFloorForNetwork,
    normalizeBirthdayChoice: normalizeBirthdayChoice,
    validateBirthday: validateBirthday,
    birthdayStartHeight: birthdayStartHeight,
    renderBirthdayPicker: renderBirthdayPicker,
    renderRescanPicker: renderRescanPicker,
    lockedHeadline: lockedHeadline,
    chooserHeadline: chooserHeadline,
    displayWalletLabel: displayWalletLabel,
    tagline: tagline,
  };

  if (typeof module !== "undefined" && module.exports) {
    module.exports = SetupView;
  }
  root.SetupView = SetupView;
})(typeof globalThis !== "undefined" ? globalThis : this);

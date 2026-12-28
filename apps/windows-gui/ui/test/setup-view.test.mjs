/**
 * Node tests for first-run / chooser / locked / unlocked setup helpers and markup.
 * Run: node --test apps/windows-gui/ui/test/setup-view.test.mjs
 * No Tauri, no WebKit, no DOM.
 */
import { createRequire } from "node:module";
import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { dirname, join } from "node:path";

const require = createRequire(import.meta.url);
const here = dirname(fileURLToPath(import.meta.url));
const SetupView = require(join(here, "..", "setup-view.js"));
const indexHtml = readFileSync(join(here, "..", "index.html"), "utf8");

test("screenFor maps session status to first-run, chooser, locked, or unlocked", () => {
  assert.equal(SetupView.screenFor({ wallet_exists: false, unlocked: false, wallets: [] }), "first-run");
  assert.equal(
    SetupView.screenFor({
      wallet_exists: true,
      unlocked: false,
      wallets: [{ name: "default", network: "regtest" }],
      selected_wallet: null,
    }),
    "chooser"
  );
  assert.equal(
    SetupView.screenFor({
      wallet_exists: true,
      unlocked: false,
      wallets: [{ name: "default", network: "regtest" }],
      selected_wallet: "default",
      network: "regtest",
    }),
    "locked"
  );
  assert.equal(
    SetupView.screenFor({
      wallet_exists: true,
      unlocked: true,
      wallets: [{ name: "default" }],
      selected_wallet: "default",
      network: "regtest",
    }),
    "unlocked"
  );
  assert.equal(SetupView.screenFor(null), "first-run");
  // Legacy boolean-only status still reaches chooser when wallet_exists.
  assert.equal(SetupView.screenFor({ wallet_exists: true, unlocked: false }), "chooser");
});

test("wallet name validation rejects traversal and odd characters", () => {
  assert.equal(SetupView.validateWalletName("default").ok, true);
  assert.equal(SetupView.validateWalletName("Travel_1").name, "Travel_1");
  assert.equal(SetupView.validateWalletName("../x").ok, false);
  assert.equal(SetupView.validateWalletName("has space").ok, false);
  assert.equal(SetupView.validateWalletName("a.b").ok, false);
  assert.match(SetupView.walletNameRuleText(), /1–32|hyphen/i);
});

test("network display uses the wallet network, not a silent Mainnet default", () => {
  assert.equal(SetupView.normalizeNetwork("regtest"), "regtest");
  assert.equal(SetupView.normalizeNetwork("mainnet"), "bitcoin");
  assert.equal(SetupView.networkDisplayName("regtest"), "Regtest");
  assert.equal(SetupView.networkDisplayName("bitcoin"), "Bitcoin mainnet");
  assert.equal(SetupView.networkDisplayName("signet"), "Signet");
  assert.match(SetupView.networkBadgeClass("regtest"), /practice/);
  assert.match(SetupView.networkBadgeClass("bitcoin"), /mainnet/);
  assert.equal(
    SetupView.lockedHeadline({ selected_wallet: "default", network: "regtest" }),
    "Unlock “default” (Regtest)"
  );
  assert.equal(SetupView.networkDisplayName(""), "");
});

test("create requires name, network, and a visible password rule", () => {
  assert.match(SetupView.passwordRuleText(), /at least 12 characters/i);
  assert.equal(SetupView.passwordMeetsRule("short"), false);
  assert.equal(SetupView.passwordMeetsRule("long-enough-passphrase"), true);

  const missing = SetupView.validateCreate({
    network: "",
    password: "long-enough-passphrase",
    words: 12,
    mainnetConfirmed: false,
  });
  assert.equal(missing.ok, false);
  assert.match(missing.errors.join(" "), /choose a network/i);

  const shortPw = SetupView.validateCreate({
    network: "signet",
    password: "short",
    words: 12,
    mainnetConfirmed: false,
  });
  assert.equal(shortPw.ok, false);
  assert.match(shortPw.errors[0], /12 characters/i);

  const clash = SetupView.validateCreate({
    name: "travel",
    network: "signet",
    password: "long-enough-passphrase",
    words: 12,
    walletExistsForName: true,
  });
  assert.equal(clash.ok, false);
  assert.match(clash.errors.join(" "), /already exists/i);

  const ok = SetupView.validateCreate({
    name: "travel",
    network: "signet",
    password: "long-enough-passphrase",
    words: 12,
    mainnetConfirmed: false,
  });
  assert.equal(ok.ok, true);
  assert.equal(ok.network, "signet");
  assert.equal(ok.name, "travel");
});

test("mainnet create and recover require a clear confirmation", () => {
  const unconfirmed = SetupView.validateCreate({
    network: "bitcoin",
    password: "long-enough-passphrase",
    words: 24,
    mainnetConfirmed: false,
  });
  assert.equal(unconfirmed.ok, false);
  assert.match(unconfirmed.errors.join(" "), /mainnet/i);
  assert.equal(SetupView.requiresMainnetConfirmation("bitcoin"), true);
  assert.equal(SetupView.requiresMainnetConfirmation("signet"), false);

  const confirmed = SetupView.validateCreate({
    network: "mainnet",
    password: "long-enough-passphrase",
    words: 12,
    mainnetConfirmed: true,
  });
  assert.equal(confirmed.ok, true);
  assert.equal(confirmed.network, "bitcoin");

  const recover = SetupView.validateRecover({
    network: "bitcoin",
    password: "long-enough-passphrase",
    mnemonic: "abandon ".repeat(11) + "about",
    mainnetConfirmed: false,
  });
  assert.equal(recover.ok, false);
  assert.match(recover.errors.join(" "), /mainnet/i);
});

test("recover into an existing name requires replace; new name does not", () => {
  const phrase = "abandon ".repeat(11) + "about";
  const blocked = SetupView.validateRecover({
    name: "default",
    network: "regtest",
    password: "long-enough-passphrase",
    mnemonic: phrase,
    mainnetConfirmed: false,
    walletExistsForName: true,
    replaceConfirmed: false,
  });
  assert.equal(blocked.ok, false);
  assert.equal(blocked.overwrite, false);
  assert.match(blocked.errors.join(" "), /already exists|replace/i);

  const okReplace = SetupView.validateRecover({
    name: "default",
    network: "regtest",
    password: "long-enough-passphrase",
    mnemonic: phrase,
    walletExistsForName: true,
    replaceConfirmed: true,
  });
  assert.equal(okReplace.ok, true);
  assert.equal(okReplace.overwrite, true);

  const fresh = SetupView.validateRecover({
    name: "imported",
    network: "regtest",
    password: "long-enough-passphrase",
    mnemonic: phrase,
    walletExistsForName: false,
    replaceConfirmed: false,
  });
  assert.equal(fresh.ok, true);
  assert.equal(fresh.overwrite, false);
  assert.equal(fresh.name, "imported");
});

test("first-run and chooser markup include create, recover, and wallet list", () => {
  assert.match(indexHtml, /Choose a network/);
  assert.match(indexHtml, /password-rule/);
  assert.match(indexHtml, /Create a new wallet/);
  assert.match(indexHtml, /Recover from a phrase/);
  assert.match(indexHtml, /I understand this uses real bitcoin on Bitcoin mainnet/);
  assert.doesNotMatch(indexHtml, /JoinMarket NG/);
  assert.match(indexHtml, /Connections go through Tor by default/);
  assert.match(indexHtml, /id="wallet-list"/);
  assert.match(indexHtml, /id="btn-chooser-create"/);
  assert.match(indexHtml, /id="wallet-name"/);
  assert.match(indexHtml, /id="recover-wallet-name"/);
  assert.match(indexHtml, /id="btn-mix"/);
  assert.match(indexHtml, /only-unlocked[\s\S]*id="btn-mix"|id="wallet-home"[\s\S]*id="btn-mix"/);
  assert.doesNotMatch(indexHtml, /id="setup"[\s\S]{0,200}id="btn-mix"/);
  const networkBlock = indexHtml.slice(
    indexHtml.indexOf('id="network"'),
    indexHtml.indexOf("</select>", indexHtml.indexOf('id="network"'))
  );
  assert.match(networkBlock, /disabled/);
  assert.match(networkBlock, /Choose a network/);
  assert.doesNotMatch(networkBlock, /option value="bitcoin"[^>]*selected/);
  assert.match(indexHtml, /id="wallet-home"/);
  assert.match(indexHtml, /id="setup"/);
  assert.match(indexHtml, /class="[^"]*only-unlocked/);
  assert.match(indexHtml, /only-chooser/);
});

test("tagline helper stays plain-language and Tor-by-default", () => {
  assert.equal(
    SetupView.tagline(),
    "A private Bitcoin wallet. Connections go through Tor by default."
  );
  assert.doesNotMatch(SetupView.tagline(), /JoinMarket|Neutrino/);
});

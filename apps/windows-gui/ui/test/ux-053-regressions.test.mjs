/**
 * Velum 0.5.3 regression tests:
 * - Send & Auto-Mix acknowledgement checkboxes never wipe password inputs
 * - Loading spinners & in-flight guards on slow buttons
 * - Mix Preview #mix-error placement adjacent to buttons + scrollIntoView
 * - Up-front inline 5-confirmation notice on Mix tab
 * - Maker tab full-width responsive layout (max-width: none)
 * - Receive 1-confirmation Neutrino note + Settings About & Disclaimer
 * - History self_transfer & bond types + item.label
 * - Whirlpool-style pocket labels + Unmixed change badge
 * - 90-second auto-sync guards for in-flight previews and Maker/Auto-Mix forms
 */
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { test } from "node:test";

const here = dirname(fileURLToPath(import.meta.url));
const uiDir = join(here, "..");
const require = createRequire(import.meta.url);
const DashboardView = require(join(uiDir, "dashboard-view.js"));
const CoinsView = require(join(uiDir, "coins-view.js"));
const HistoryView = require(join(uiDir, "history-view.js"));
const MakerView = require(join(uiDir, "maker-view.js"));

const appJs = readFileSync(join(uiDir, "app.js"), "utf8");
const stylesCss = readFileSync(join(uiDir, "styles.css"), "utf8");
const indexHtml = readFileSync(join(uiDir, "index.html"), "utf8");

test("0.5.3: #send-privacy-ack and #tumbler-ack update buttons in place without repainting/wiping passwords", () => {
  const sendAckBlock = appJs.slice(
    appJs.lastIndexOf('const ack = $("send-privacy-ack");'),
    appJs.lastIndexOf('const ack = $("send-privacy-ack");') + 260
  );
  assert.match(sendAckBlock, /updateSendConfirmButtonInPlace\(\)/);
  assert.doesNotMatch(sendAckBlock, /paintSendPanel\(/);

  const tumblerAckBlock = appJs.slice(
    appJs.indexOf('const ack = $("tumbler-ack");'),
    appJs.indexOf('const ack = $("tumbler-ack");') + 320
  );
  assert.doesNotMatch(tumblerAckBlock, /renderAutoMixRoot\(/);
  assert.match(tumblerAckBlock, /btn-tumbler-start/);
});

test("0.5.3: loading spinners wired on Confirm Send, Preview Send, Preview Mix, Confirm Mix, Auto-Mix, Maker", () => {
  assert.match(appJs, /setBtnLoading\(\$\("btn-send-preview"\), true, "Calculating fee…"\)/);
  assert.match(appJs, /setBtnLoading\(\$\("btn-send-confirm"\), true, "Broadcasting transaction…"\)/);
  assert.match(appJs, /setBtnLoading\(\$\("btn-mix-preview"\), true, "Fetching live makers over Tor…"\)/);
  assert.match(appJs, /setBtnLoading\(\$\("btn-mix-confirm"\), true, "Starting CoinJoin…"\)/);
  assert.match(appJs, /setBtnLoading\(startBtn, true, "Starting Auto-Mix…"\)/);
  assert.match(appJs, /setBtnLoading\(stopConfirm, true, "Stopping Auto-Mix…"\)/);
  assert.match(stylesCss, /\.btn-spinner\s*\{/);
});

test("0.5.3: #mix-error sits adjacent to Mix action buttons inside confirm section and scrolls into view", () => {
  const r = DashboardView.renderMixPanel(null, null, {
    open: true, mode: "easy",
    pockets: [{ mixdepth: 0, available_sats: 500000, total_sats: 500000 }],
  });
  const btnIdx = r.html.indexOf('id="btn-mix-preview"');
  const errIdx = r.html.indexOf('id="mix-error"');
  const learnIdx = r.html.indexOf("mix-learn-more");
  assert.ok(btnIdx > 0 && errIdx > btnIdx, "#mix-error must follow Mix buttons");
  assert.ok(errIdx < learnIdx, "#mix-error must appear before the collapsible How Mix works section");
  assert.match(appJs, /\$\("mix-error"\)\.scrollIntoView/);
});

test("0.5.3: Mix tab shows up-front inline 5-confirmation notice when selected pocket has < 5 conf coins", () => {
  const r = DashboardView.renderMixPanel(null, null, {
    open: true, mode: "easy",
    mixdepth: 0,
    pockets: [
      { mixdepth: 0, total_sats: 500000, coins: [{ value_sats: 500000, confirmations: 2, frozen: false }] },
    ],
  });
  assert.match(r.html, /id="mix-conf-notice"/);
  assert.match(r.html, /need 5 confirmations before mixing/);
  assert.match(r.html, /currently 2\/5 confirmations/);
});

test("0.5.3: Maker tab uses full available width (no narrow 920px left column)", () => {
  const mIdx = stylesCss.indexOf(".maker-tab-layout");
  assert.ok(mIdx >= 0);
  const block = stylesCss.slice(mIdx, mIdx + 220);
  assert.match(block, /max-width:\s*none/);
  assert.doesNotMatch(block, /max-width:\s*920px/);
});

test("0.5.3: Receive tab displays 1-confirmation Neutrino privacy note and Pocket role", () => {
  const r = CoinsView.renderReceiveAddress(
    { address: "tb1qexampleaddress0000000000000000000", mixdepth: 0, index: 0 },
    { mode: "easy" }
  );
  assert.match(r.html, /Privacy pocket 0 · Deposit \/ Unmixed/);
  assert.match(r.html, /1 confirmation/);
  assert.match(r.html, /third-party mempool servers/);
});

test("0.5.3: History renders self_transfer and bond rows with custom labels", () => {
  const r = HistoryView.renderHistory(
    {
      items: [
        {
          txid: "a".repeat(64),
          direction: "self_transfer",
          amount_sats: 120000,
          confirmed: false,
          confirmations: 0,
          height: 0,
          status: "Pending (0 confirmations)",
          label: "Internal transfer (Pocket 1 → Pocket 0)",
          mixdepths: [1, 0],
        },
        {
          txid: "b".repeat(64),
          direction: "bond",
          amount_sats: 500000,
          confirmed: false,
          confirmations: 0,
          height: 0,
          status: "Pending (0 confirmations)",
          label: "Fidelity bond (from Pocket 0)",
          mixdepths: [0],
        },
      ],
    },
    { mode: "easy" }
  );
  assert.match(r.html, /Internal transfer/);
  assert.match(r.html, /Pocket 1 → Pocket 0/);
  assert.match(r.html, /Fidelity bond/);
});

test("0.5.3: Settings About card carries current version and non-commercial as-is self-custody disclaimer", () => {
  assert.match(indexHtml, /id="about-velum-card"/);
  assert.match(indexHtml, /Velum Wallet 0\.5\.\d+/);
  assert.match(indexHtml, /provided "AS IS", without warranty/i);
  assert.match(indexHtml, /solely responsible for safeguarding their recovery seed phrase/i);
});

test("0.5.3: 90s auto-sync is blocked during in-flight previews and Maker/Auto-Mix form edits", () => {
  const block = appJs.slice(
    appJs.indexOf("function tipCatchupPollBlocked()"),
    appJs.indexOf("function startTipCatchupPoll()")
  );
  assert.match(block, /sendPreviewInFlight/);
  assert.match(block, /mixPreviewInFlight/);
  assert.match(block, /makerActionInFlight/);
  assert.match(block, /tumblerActionInFlight/);
  assert.match(block, /#view-maker/);
});

test("0.5.3: top-bar Lock button shows immediate loading spinner and restores in finally", () => {
  const lockBlock = appJs.slice(
    appJs.indexOf("let lockWalletInFlight = false;"),
    appJs.indexOf('$("btn-lock") && ($("btn-lock").onclick')
  );
  assert.match(lockBlock, /if \(lockWalletInFlight\) return;/);
  assert.match(lockBlock, /lockBtn\.disabled = true;/);
  assert.match(lockBlock, /lockBtn\.classList\.add\("is-loading"\)/);
  assert.match(lockBlock, /Locking…/);
  assert.match(lockBlock, /finally\s*\{[\s\S]*lockWalletInFlight = false;[\s\S]*lockBtn\.classList\.remove\("is-loading"\)/);
  assert.match(stylesCss, /#btn-lock\.is-loading\s*\{/);
});

test("0.5.3: Maker Generate Bond Address is gated on #fb-hardlock-confirm and toggles in place", () => {
  const locked = MakerView.renderMakerView({
    mode: "easy",
    makerMode: "bonded",
    hardlockConfirmed: false,
    selectedMonths: 3,
    pockets: [{ mixdepth: 0, available_sats: 500000, total_sats: 500000 }],
  });
  assert.match(locked, /id="btn-fb-create-addr"[^>]*disabled/);

  const unlocked = MakerView.renderMakerView({
    mode: "easy",
    makerMode: "bonded",
    hardlockConfirmed: true,
    selectedMonths: 3,
    pockets: [{ mixdepth: 0, available_sats: 500000, total_sats: 500000 }],
  });
  const m = unlocked.match(/<button[^>]*id="btn-fb-create-addr"[^>]*>/);
  assert.ok(m, "Generate Bond Address button must render");
  assert.doesNotMatch(m[0], /\bdisabled\b/);

  const hlBlock = appJs.slice(
    appJs.indexOf('const hlCheck = $("fb-hardlock-confirm");'),
    appJs.indexOf('const filteredAckBox = $("maker-filtered-ack");')
  );
  assert.match(hlBlock, /createBtn\.disabled = !makerHardlockConfirmed/);
  assert.doesNotMatch(hlBlock, /renderMakerTab\(/);
});

test("0.5.3: Settings custom maker count validates 2-20 inline without silent clamping", () => {
  assert.match(indexHtml, /id="settings-makers-error"/);
  const startIdx = appJs.indexOf("function setSettingsMakersError(");
  assert.ok(startIdx >= 0);
  const block = appJs.slice(
    startIdx,
    appJs.indexOf('document.querySelectorAll("[data-mode-choice]")', startIdx)
  );
  assert.match(block, /Enter a number between 2 and 20\./);
  assert.match(block, /n < 2 \|\| n > 20/);
  assert.match(block, /makersCustom\.oninput = handleSettingsMakersCustom/);
  assert.match(block, /makersCustom\.onchange = handleSettingsMakersCustom/);
});

test("0.5.3: Dark/Copper and Light/Copper banners declare explicit high-contrast text colors", () => {
  const pwIdx = stylesCss.indexOf(".privacy-warning {");
  assert.ok(pwIdx >= 0);
  assert.match(stylesCss.slice(pwIdx, pwIdx + 260), /color:\s*var\(--text\)/);
  const rcIdx = stylesCss.indexOf(".recv-conf-note {");
  assert.ok(rcIdx >= 0);
  assert.match(stylesCss.slice(rcIdx, rcIdx + 260), /color:\s*var\(--text\)/);
});

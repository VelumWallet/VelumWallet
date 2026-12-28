/**
 * UX v2 coordinator wiring tests: index.html structure and app.js
 * connections between the render modules and the backend commands.
 * Run: node --test apps/windows-gui/ui/test/ux-v2-wiring.test.mjs
 */
import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { test } from "node:test";

const uiDir = join(dirname(fileURLToPath(import.meta.url)), "..");
const appJs = readFileSync(join(uiDir, "app.js"), "utf8");
const indexHtml = readFileSync(join(uiDir, "index.html"), "utf8");
const styles = readFileSync(join(uiDir, "styles.css"), "utf8");

test("History nav, view, icon, and script order are wired", () => {
  assert.match(indexHtml, /data-nav="history"/);
  assert.doesNotMatch(indexHtml, /nav-item expert-only" data-nav="history"/);
  assert.match(indexHtml, /id="view-history"/);
  assert.match(indexHtml, /id="history-root"/);
  assert.ok(existsSync(join(uiDir, "art", "nav-history.svg")));
  const ctx = indexHtml.indexOf('src="context-menu.js"');
  const hist = indexHtml.indexOf('src="history-view.js"');
  const app = indexHtml.indexOf('src="app.js"');
  assert.ok(ctx > -1 && hist > ctx && app > hist);
  assert.match(appJs, /"dashboard", "mix", "mixdepths", "orderbook", "maker", "history", "settings"/);
  assert.match(appJs, /HistoryView\.renderHistory/);
  assert.match(appJs, /limit: 8/);
  assert.match(appJs, /showViewAll: true/);
  assert.match(appJs, /view-all-history/);
  for (const action of ["history-filter", "history-sort", "history-clear-filters"]) {
    assert.match(appJs, new RegExp(action));
  }
  assert.match(appJs, /history-search/);
});

test("Recover birthday picker sits after network, before password, and is passed through", () => {
  const panel = indexHtml.slice(indexHtml.indexOf('id="panel-recover"'));
  const network = panel.indexOf('id="recover-network"');
  const birthday = panel.indexOf('id="recover-birthday-root"');
  const password = panel.indexOf('id="recover-password"');
  assert.ok(network > -1 && birthday > network && password > birthday);
  assert.match(appJs, /renderBirthdayPicker/);
  assert.match(appJs, /kind: "last_7_days"/);
  assert.match(appJs, /kind: "last_30_days"/);
  assert.match(appJs, /kind: "last_6_months"/);
  assert.match(appJs, /kind: "full_history"/);
  assert.match(appJs, /kind: "custom_date"/);
  assert.match(appJs, /kind: "custom_height"/);
  assert.match(appJs, /birthday: birthdayPayload\(recoverBirthdayState\)/);
  // Settings rescan: picker, password, widen-only copy, scanned-from hint.
  assert.match(indexHtml, /id="rescan-birthday-root"/);
  assert.match(indexHtml, /id="rescan-password"/);
  assert.match(indexHtml, /only ever widens/);
  assert.match(appJs, /renderRescanPicker/);
  assert.match(appJs, /call\("rescan_older_history"/);
  assert.match(appJs, /birthday_height/);
  assert.match(appJs, /recovery_scan_pending/);
});

test("Sync progress polls, normalizes phases, and stops", () => {
  assert.match(appJs, /call\("sync_progress"\)/);
  assert.match(appJs, /setInterval\(tick, 1500\)/);
  assert.match(appJs, /downloading_filters/);
  assert.match(appJs, /scanning_history/);
  assert.match(appJs, /progress: loadingState\.progress/);
  assert.match(appJs, /renderSyncPillProgress/);
  assert.match(appJs, /stopSyncProgressPolling\(\)/);
});

test("Pocket options carry incoming balances for Mix and Auto-Mix", () => {
  assert.match(appJs, /incoming_sats: incomingSats/);
  assert.match(appJs, /incoming_count: incomingCount/);
  assert.match(appJs, /incoming_coin_count/);
});

test("Context menus attach to Coins, Activity, History and implement every action", () => {
  assert.match(appJs, /attachContextMenus/);
  for (const root of ["coins-list", "activity-preview", "history-root"]) {
    assert.match(appJs, new RegExp('"' + root + '"'));
  }
  for (const action of [
    "mix-from-pocket", "mix-pocket", "send-this-coin", "send-from-pocket",
    "send-pocket", "freeze-coin", "unfreeze-coin", "copy-address",
    "copy-txid", "copy-amount", "open-txid-explorer", "receive-pocket",
    "new-address", "view-coin-details", "view-activity-details",
  ]) {
    assert.match(appJs, new RegExp('case "' + action + '"'));
  }
  assert.match(appJs, /call\(freeze \? "freeze_coin" : "unfreeze_coin"/);
  assert.match(appJs, /closeAllContextMenus\(\)/);
});

test("Coins filter, sort, and collapse state re-render preserving selection", () => {
  assert.match(appJs, /coinsState = \{ filter: "all", sort: "recommended", collapsed: \{\}, search: "", expanded: \{\}, editingLabel: "" \}/);
  assert.match(appJs, /filter: coinsState\.filter/);
  assert.match(appJs, /sort: coinsState\.sort/);
  assert.match(appJs, /collapsed: coinsState\.collapsed/);
  assert.match(appJs, /keptSelection/);
  for (const action of ["coins-filter", "toggle-pocket-collapse"]) {
    assert.match(appJs, new RegExp(action));
  }
  assert.match(appJs, /"coins-sort"/);
});

test("Notifications toggle and hide-amounts mirror to Rust; mode descriptions render", () => {
  assert.match(indexHtml, /id="notifications-settings-root"/);
  assert.match(indexHtml, /id="mode-descriptions-root"/);
  assert.match(appJs, /renderNotificationsToggle/);
  assert.match(appJs, /renderModeDescriptions/);
  assert.match(appJs, /call\("set_notifications_enabled", \{ enabled:/);
  assert.match(appJs, /call\("set_hide_amounts", \{ hideAmounts:/);
  assert.match(appJs, /mirrorNotificationsEnabled\(\);\s*\n\s*mirrorHideAmounts\(\);/);
});

test("Send fee selector is bound into snapshot and preview/start payloads", () => {
  assert.match(appJs, /data-fee-choice/);
  assert.match(appJs, /send-fee-custom/);
  assert.match(appJs, /fee_choice: sendFeeState\.choice/);
  assert.match(appJs, /fee_custom_sat_vb: sendFeeState\.customSatVb/);
  assert.match(appJs, /kind: "custom", sat_per_vb:/);
  const feePayloads = appJs.match(/fee: (fee|sendFeePayload\(vals\))/g) || [];
  assert.ok(feePayloads.length >= 2, "preview_send and start_send both pass fee");
});

test("Mix polling never scrolls and updates in place", () => {
  assert.doesNotMatch(appJs, /mix-status-box"\)\.scrollIntoView/);
  assert.match(appJs, /renderMixPanelRoot\(\{ inPlace: true \}\)/);
  assert.match(appJs, /savedAnimation/);
  assert.match(appJs, /savedScroll/);
  // Explicit clicks may scroll once.
  assert.match(appJs, /scrollMixStatusIntoViewOnce\(\)/);
});

test("Auto-Mix pace, target, and advanced fields reach tumbler_create_plan", () => {
  assert.match(appJs, /data-pace-preset/);
  assert.match(appJs, /tumbler-target-mixdepth/);
  assert.match(appJs, /data-advanced/);
  assert.match(appJs, /schedule_preset/);
  assert.match(appJs, /maximum_privacy/);
  assert.match(appJs, /targetMixdepth:/);
  assert.match(appJs, /validateAdvancedSchedule/);
  assert.match(appJs, /paceParameters/);
});

test("Order Book refresh is delegated, guarded, timestamped, and keeps sort", () => {
  assert.match(appJs, /bindOrderbookControls/);
  assert.match(appJs, /data-action='refresh-orderbook'/);
  assert.match(appJs, /if \(orderbookState\.refreshing\) return;/);
  assert.match(appJs, /lastUpdatedAt: orderbookState\.lastUpdatedAt/);
  assert.match(appJs, /refreshError: orderbookState\.refreshError/);
  assert.match(appJs, /sort: orderbookState\.sort/);
});

test("Broadcast modal dismiss clears form, password, and selection chip", () => {
  assert.match(appJs, /dismiss-broadcast-modal/);
  assert.match(appJs, /function dismissBroadcastModal\(\)/);
  assert.match(appJs, /broadcastModalDismissed: broadcastModalDismissed/);
  assert.match(appJs, /clear-send-selection/);
  assert.match(appJs, /ev\.key !== "Escape"/);
});

test("UX v2 semantic classes are styled with reduced-motion and responsive rules", () => {
  for (const cls of [
    ".tx-type-incoming", ".tx-type-outgoing", ".tx-type-mix",
    ".status-pill", ".coin-status-pill", ".context-menu",
    ".fee-selector", ".pocket-summary-card", ".mix-section",
    ".mix-stage-active", ".automix-hero", ".pace-choice",
    ".history-table", ".send-section", ".broadcast-modal",
    ".birthday-picker", ".orderbook-updated", ".sync-pill-progress",
    ".coins-toolbar", ".activity-table", ".notifications-toggle",
  ]) {
    assert.ok(styles.includes(cls), cls + " styled");
  }
  assert.match(styles, /@media \(max-width: 1024px\)/);
  assert.match(styles, /prefers-reduced-motion: reduce/);
  assert.match(styles, /font-variant-numeric: tabular-nums/);
  assert.match(styles, /body\.mode-expert/);
  assert.match(styles, /body\.mode-easy/);
});

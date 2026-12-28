/**
 * Create / Recover / Unlock show the loading card on the setup screen.
 * Run: node --test apps/windows-gui/ui/test/setup-loading.test.mjs
 */
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { test } from "node:test";

const uiDir = join(dirname(fileURLToPath(import.meta.url)), "..");
const appJs = readFileSync(join(uiDir, "app.js"), "utf8");
const indexHtml = readFileSync(join(uiDir, "index.html"), "utf8");

test("setup card hosts its own loading root (unlocked shell root is hidden before unlock)", () => {
  const setupStart = indexHtml.indexOf('<section id="setup"');
  const setupEnd = indexHtml.indexOf("</section>", setupStart);
  const setup = indexHtml.slice(setupStart, setupEnd);
  assert.match(setup, /id="setup-loading-progress-root"/);
});

test("loading helpers paint and hide both roots", () => {
  assert.match(appJs, /"setup-loading-progress-root"/);
  assert.match(appJs, /function loadingRoots\(\)/);
});

for (const [btn, cmd] of [
  ["btn-create", "create_wallet"],
  ["btn-recover", "recover_wallet"],
  ["btn-unlock", "unlock_wallet"],
]) {
  test(`${btn} shows loading and disables buttons while ${cmd} runs`, () => {
    const start = appJs.indexOf(`$("${btn}") && ($("${btn}").onclick`);
    assert.ok(start >= 0, `${btn} handler present`);
    const end = appJs.indexOf("\n});", start);
    const body = appJs.slice(start, end);
    const begin = body.indexOf("beginSetupAction(");
    const call = body.indexOf(`call("${cmd}"`);
    const endOk = body.indexOf("endSetupAction(true");
    const endErr = body.indexOf("endSetupAction(false)");
    assert.ok(begin >= 0 && begin < call, "loading starts before the backend call");
    assert.ok(endOk > call, "loading cleared/handed off on success");
    assert.ok(endErr > call, "loading cleared on error");
  });
}

test("beginSetupAction disables Create / Recover / Unlock", () => {
  const start = appJs.indexOf("function beginSetupAction(");
  const body = appJs.slice(start, appJs.indexOf("\n}\n", start));
  assert.match(body, /b\.disabled = true/);
  assert.match(appJs, /SETUP_ACTION_BUTTONS = \["btn-create", "btn-recover", "btn-unlock"\]/);
});

test("lock handler uses lock_wallet result for applyScreen (not tip-poll stop)", () => {
  const start = appJs.indexOf("async function lockWalletFlow()");
  assert.ok(start >= 0, "lockWalletFlow present");
  assert.match(appJs, /\$\("btn-lock"\)[\s\S]{0,80}lockWalletFlow/);
  const end = appJs.indexOf('$("btn-lock")', start);
  const body = appJs.slice(start, end);
  assert.match(body, /resetWalletUiState\(\)/); // stops polls + clears state after backend lock
  assert.match(body, /const st = await call\("lock_wallet"\)/);
  assert.match(body, /applyScreen\(st\)/);
  assert.doesNotMatch(body, /const st = stopTipCatchupPoll\(\)/);
  assert.doesNotMatch(body, /const st = await call\("lock_wallet"\)[\s\S]*applyScreen\(undefined\)/);
});

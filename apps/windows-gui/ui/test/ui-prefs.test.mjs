/**
 * Theme + Easy/Expert preference helpers.
 * Run: node --test apps/windows-gui/ui/test/ui-prefs.test.mjs
 */
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { test } from "node:test";

const __dirname = dirname(fileURLToPath(import.meta.url));
const uiDir = join(__dirname, "..");
const require = createRequire(import.meta.url);
const UiPrefs = require(join(uiDir, "ui-prefs.js"));
const indexHtml = readFileSync(join(uiDir, "index.html"), "utf8");
const stylesCss = readFileSync(join(uiDir, "styles.css"), "utf8");

test("settings expose theme and mode controls", () => {
  assert.match(indexHtml, /id="btn-theme-dark"/);
  assert.match(indexHtml, /id="btn-theme-light"/);
  assert.match(indexHtml, /id="btn-mode-easy"/);
  assert.match(indexHtml, /id="btn-mode-expert"/);
  assert.match(indexHtml, /ui-prefs\.js/);
  assert.match(indexHtml, /data-theme="dark"/);
  assert.match(indexHtml, /data-mode="easy"/);
});

test("light/copper is the fresh default; dark is dark brown/copper", () => {
  assert.match(stylesCss, /--bg:\s*#1a140f/i);
  assert.match(stylesCss, /--accent:\s*#c9956c/i);
  assert.match(stylesCss, /\[data-theme="light"\]/);
  assert.match(stylesCss, /body\.theme-light/);
  assert.match(stylesCss, /--bg:\s*#f3ecdf/i);
  assert.match(stylesCss, /--ember:\s*#8a4f2a/i);
  assert.match(stylesCss, /--text:\s*#231a13/i);
  assert.doesNotMatch(stylesCss, /filter:\s*invert/);
});

test("normalizeTheme and normalizeMode fall back safely", () => {
  assert.equal(UiPrefs.normalizeTheme("light"), "light");
  assert.equal(UiPrefs.normalizeTheme("DARK"), "dark");
  assert.equal(UiPrefs.normalizeTheme("nope"), "dark");
  assert.equal(UiPrefs.normalizeTheme(""), "dark");
  assert.equal(UiPrefs.normalizeMode("expert"), "expert");
  assert.equal(UiPrefs.normalizeMode("EASY"), "easy");
  assert.equal(UiPrefs.normalizeMode(""), "easy");
});

test("prefs persist through set/get (memory fallback in Node)", () => {
  UiPrefs.resetForTests({ theme: "dark", mode: "easy" });
  assert.equal(UiPrefs.getTheme(), "dark");
  assert.equal(UiPrefs.getMode(), "easy");
  assert.equal(UiPrefs.setTheme("light"), "light");
  assert.equal(UiPrefs.getTheme(), "light");
  assert.equal(UiPrefs.setMode("expert"), "expert");
  assert.equal(UiPrefs.getMode(), "expert");
  assert.equal(UiPrefs.isExpert(), true);
  assert.equal(UiPrefs.isEasy(), false);
  UiPrefs.resetForTests({ theme: "dark", mode: "easy" });
  assert.equal(UiPrefs.isEasy(), true);
});

test("Mix makers setting defaults to 4 and stays between 2 and 20", () => {
  UiPrefs.resetForTests({ theme: "dark", mode: "easy", makers: 4 });
  assert.equal(UiPrefs.getMakers(), 4);
  assert.equal(UiPrefs.setMakers(2), 2);
  assert.equal(UiPrefs.getMakers(), 2);
  assert.equal(UiPrefs.setMakers(1), 2);
  assert.equal(UiPrefs.setMakers(99), 20);
  assert.equal(UiPrefs.normalizeMakers("nope"), 4);
  assert.match(indexHtml, /data-makers-choice="4"/);
  assert.match(indexHtml, /id="settings-makers-custom"/);
  UiPrefs.resetForTests({ theme: "dark", mode: "easy", makers: 4 });
  assert.equal(UiPrefs.getMakers(), 4);
});

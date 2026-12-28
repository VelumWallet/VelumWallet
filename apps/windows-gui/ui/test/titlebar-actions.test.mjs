/**
 * Themed native title bar request + home action row layout.
 * Run: node --test apps/windows-gui/ui/test/titlebar-actions.test.mjs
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
const titlebarRs = readFileSync(join(uiDir, "..", "src-tauri", "src", "titlebar.rs"), "utf8");

test("title bar colour request follows theme and design style changes", () => {
  const calls = [];
  const hadWindow = Object.prototype.hasOwnProperty.call(globalThis, "window");
  const prevWindow = globalThis.window;
  globalThis.window = {
    __TAURI__: {
      core: {
        invoke: (cmd, args) => {
          calls.push([cmd, args]);
          return Promise.resolve();
        },
      },
    },
  };
  try {
    UiPrefs.resetForTests({ theme: "dark", style: "copper" });
    UiPrefs.syncNativeTitleBar();
    UiPrefs.setTheme("light");
    UiPrefs.setStyle("teal");
    UiPrefs.setTheme("dark");
  } finally {
    if (hadWindow) globalThis.window = prevWindow;
    else delete globalThis.window;
    UiPrefs.resetForTests();
  }
  assert.ok(calls.length >= 4, "expected a title bar request per change");
  for (const [cmd] of calls) assert.equal(cmd, "set_title_bar_theme");
  const seen = calls.map(([, a]) => a.theme + "/" + a.style);
  for (const want of ["dark/copper", "light/copper", "light/teal", "dark/teal"]) {
    assert.ok(seen.includes(want), want + " missing in " + seen.join(","));
  }
});

test("native title bar uses Windows caption colour attributes", () => {
  assert.match(titlebarRs, /DwmSetWindowAttribute/);
  assert.match(titlebarRs, /DWMWA_CAPTION_COLOR: u32 = 35/);
  assert.match(titlebarRs, /DWMWA_TEXT_COLOR: u32 = 36/);
  // Sidebar colours from styles.css for each theme + style.
  for (const c of ["0x140f0b", "0xeae0cf", "0x0b0e0f", "0xebe7df"]) {
    assert.ok(titlebarRs.includes(c), c);
    assert.match(stylesCss, new RegExp("--sidebar:\\s*#" + c.slice(2), "i"));
  }
});

test("home actions are one equal row under a full-width balance", () => {
  const rows = stylesCss.match(/\.hero-row\s*\{[^}]*\}/g) || [];
  assert.ok(!rows.some((b) => /minmax\(300px, 360px\)|minmax\(320px, 380px\)|0\.72fr|0\.75fr/.test(b)),
    "balance must not share its row with the actions");
  const blocks = stylesCss.match(/\.hero-actions\s*\{[^}]*\}/g) || [];
  assert.ok(blocks.some((b) => /grid-auto-flow:\s*column/.test(b)));
  assert.ok(!blocks.some((b) => /flex-direction:\s*column/.test(b)));
  assert.ok(!blocks.some((b) => /grid-template-columns:\s*1fr\s+1fr/.test(b)));
  const mix = indexHtml.indexOf('id="btn-mix"');
  const recv = indexHtml.indexOf('id="btn-receive"');
  const send = indexHtml.indexOf('id="btn-send"');
  const offer = indexHtml.indexOf('id="btn-offer"');
  assert.ok(mix > 0 && mix < recv && recv < send && send < offer);
  const balance = indexHtml.indexOf('id="balance-card-root"');
  const actions = indexHtml.indexOf('class="hero-actions"');
  assert.ok(balance > 0 && balance < actions);
});

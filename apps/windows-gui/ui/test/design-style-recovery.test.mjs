/**
 * Settings: design style picker (Copper / Teal) and recovery phrase reveal.
 * Run: node --test test/design-style-recovery.test.mjs
 */
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { test } from "node:test";

const uiDir = join(dirname(fileURLToPath(import.meta.url)), "..");
const require = createRequire(import.meta.url);
const UiPrefs = require(join(uiDir, "ui-prefs.js"));
const indexHtml = readFileSync(join(uiDir, "index.html"), "utf8");
const appJs = readFileSync(join(uiDir, "app.js"), "utf8");

function fakeDoc() {
  const attrs = { html: {}, body: {} };
  const classes = { body: new Set(["theme-dark", "style-copper"]) };
  const mk = (which) => ({
    setAttribute: (k, v) => {
      attrs[which][k] = v;
    },
    getAttribute: (k) => attrs[which][k],
    style: {},
    classList: {
      remove: (...c) => c.forEach((x) => classes[which].delete(x)),
      add: (...c) => c.forEach((x) => classes[which].add(x)),
    },
  });
  return {
    doc: { documentElement: mk("html"), body: mk("body"), querySelectorAll: () => [] },
    attrs,
    classes,
  };
}

test("design style defaults to Copper and persists Teal on this device", () => {
  UiPrefs.resetForTests({ theme: "dark", mode: "easy", style: "copper" });
  assert.equal(UiPrefs.STYLE_KEY, "privacyWallet.style");
  assert.equal(UiPrefs.getStyle(), "copper");
  assert.equal(UiPrefs.setStyle("teal"), "teal");
  assert.equal(UiPrefs.getStyle(), "teal");
  assert.equal(UiPrefs.normalizeStyle("TEAL"), "teal");
  assert.equal(UiPrefs.normalizeStyle("nope"), "copper");
  assert.equal(UiPrefs.normalizeStyle(null), "copper");
  // Style is independent of Dark / Light.
  UiPrefs.setTheme("light");
  assert.equal(UiPrefs.getStyle(), "teal");
  UiPrefs.resetForTests({});
  assert.equal(UiPrefs.getStyle(), "copper");
  assert.equal(UiPrefs.getTheme(), "dark");
});

test("design style is applied as data-style on html and body", () => {
  const f = fakeDoc();
  UiPrefs.resetForTests({ style: "teal", theme: "light" });
  const r = UiPrefs.applyDocumentAttrs(f.doc);
  assert.equal(r.style, "teal");
  assert.equal(f.attrs.html["data-style"], "teal");
  assert.equal(f.attrs.body["data-style"], "teal");
  assert.ok(f.classes.body.has("style-teal"));
  assert.ok(!f.classes.body.has("style-copper"));
  UiPrefs.resetForTests({});
  UiPrefs.applyDocumentAttrs(f.doc);
  assert.equal(f.attrs.html["data-style"], "copper");
});

test("early bootstrap script restores the saved design style before paint", () => {
  // External file, not inline, so CSP script-src 'self' needs no hash injection.
  assert.match(indexHtml, /<script src="theme-bootstrap\.js"><\/script>/);
  assert.doesNotMatch(indexHtml, /<script>\s*try \{/);
  const bootstrap = readFileSync(join(uiDir, "theme-bootstrap.js"), "utf8");
  assert.match(bootstrap, /localStorage\.getItem\("privacyWallet\.style"\)/);
  assert.match(bootstrap, /setAttribute\("data-style", st\)/);
});

test("Settings has a Recovery phrase section, hidden by default, with password and Hide", () => {
  const start = indexHtml.indexOf('id="recovery-phrase-card"');
  assert.ok(start > 0);
  const card = indexHtml.slice(start, indexHtml.indexOf("</section>", start));
  assert.match(card, /<h2 class="section-title">Recovery phrase<\/h2>/);
  assert.match(card, /Anyone with these words can spend the wallet/);
  assert.match(card, /id="recovery-phrase-password" type="password"/);
  assert.match(card, /id="btn-recovery-show"/);
  assert.match(card, /id="btn-recovery-hide"[^>]*>Hide</);
  assert.match(card, /id="recovery-phrase-reveal" class="recovery-reveal hidden"/);
  assert.match(card, /<ol id="recovery-phrase-words"/);
  // Inside the Settings view.
  const settings = indexHtml.indexOf('id="view-settings"');
  assert.ok(settings > 0 && start > settings);
});

test("recovery phrase is only requested with the password and cleared on hide / leave / lock", () => {
  assert.match(appJs, /call\("reveal_recovery_phrase", \{ password \}\)/);
  const show = appJs.slice(appJs.indexOf("function showWalletView(name"));
  assert.match(show.slice(0, show.indexOf("\n}")), /if \(name !== "settings"\) hideRecoveryPhrase\(\);/);
  const hide = appJs.slice(appJs.indexOf("function hideRecoveryPhrase()"));
  const hideBody = hide.slice(0, hide.indexOf("\n}\n"));
  assert.match(hideBody, /removeChild/);
  assert.match(hideBody, /recovery-phrase-password/);
  // No persistence or logging of the phrase.
  const block = appJs.slice(
    appJs.indexOf("// ----- Settings > Recovery phrase"),
    appJs.indexOf("function bindPrefsControls()")
  );
  assert.doesNotMatch(block, /localStorage|sessionStorage|console\./);
});

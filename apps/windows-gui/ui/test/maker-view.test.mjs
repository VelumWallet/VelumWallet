/**
 * Node tests for opt-in Maker (Offer liquidity) panel.
 * Run: node --test apps/windows-gui/ui/test/maker-view.test.mjs
 */
import { createRequire } from "node:module";
import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { dirname, join } from "node:path";

const require = createRequire(import.meta.url);
const here = dirname(fileURLToPath(import.meta.url));
const BrandArt = require(join(here, "..", "brand-art.js"));
const DashboardView = require(join(here, "..", "dashboard-view.js"));
const indexHtml = readFileSync(join(here, "..", "index.html"), "utf8");
const stylesCss = readFileSync(join(here, "..", "styles.css"), "utf8");
const appJs = readFileSync(join(here, "..", "app.js"), "utf8");

test("Wallet chrome exposes Offer as secondary opt-in beside Mix", () => {
  assert.match(indexHtml, /id="btn-offer"/);
  assert.match(indexHtml, /id="maker-panel-root"/);
  assert.match(indexHtml, /Maker fees/);
  assert.doesNotMatch(appJs, /openMakerPanel/); // dead panel removed
  assert.match(appJs, /start_maker/);
  assert.match(appJs, /stop_maker/);
  assert.match(appJs, /maker_status/);
  assert.match(appJs, /never auto-starts|Not offering/i);
});

test("Easy Maker panel shows explainer and Offer/Stop without fee editors", () => {
  const r = DashboardView.renderMakerPanel(
    {
      phase: "idle",
      offering: false,
      message: "Not offering — opt-in only.",
      offer: null,
    },
    {
      open: true,
      mode: "easy",
      explainer: "Offer liquidity is optional. Coins stay under your control. Never starts on unlock.",
    }
  );
  assert.equal(r.open, true);
  assert.equal(r.mode, "easy");
  assert.match(r.html, /maker-panel/);
  assert.match(r.html, /Offer liquidity — Maker/);
  assert.match(r.html, /optional|under your control|Never starts on unlock/i);
  assert.match(r.html, /btn-maker-start/);
  assert.match(r.html, /Safe defaults/);
  assert.doesNotMatch(r.html, /id="maker-cjfee-r"/);
  assert.doesNotMatch(r.html, /purple|indigo|glassmorphism/i);
  assert.match(r.html, /maker-mark-svg/);
  assert.doesNotMatch(r.html, /◇/);
});

test("Expert Maker panel densifies fee fields and requires privacy ack copy", () => {
  const r = DashboardView.renderMakerPanel(
    {
      phase: "idle",
      offering: false,
      message: "Not offering",
      offer: {
        txfee: "0",
        cjfee_a: "500",
        cjfee_r: "0.00002",
        ordertype: "reloffer",
        minsize: "100000",
        summary: "Relative offer",
      },
    },
    { open: true, mode: "expert", explainer: "Optional maker." }
  );
  assert.equal(r.mode, "expert");
  assert.match(r.html, /maker-ordertype/);
  assert.match(r.html, /maker-cjfee-r/);
  assert.match(r.html, /maker-privacy-ack/);
  assert.match(r.html, /Zero-fee offers are refused/);
});

test("Offering status shows Stop and calm ok styling hooks", () => {
  const r = DashboardView.renderMakerPanel(
    {
      phase: "offering",
      offering: true,
      message: "Offering liquidity — coins stay under your control.",
      offer: { summary: "Relative offer: 0.00002" },
    },
    { open: true, mode: "easy", explainer: "Optional." }
  );
  assert.equal(r.offering, true);
  assert.match(r.html, /btn-maker-stop/);
  assert.match(r.html, /maker-status ok/);
  assert.doesNotMatch(r.html, /btn-maker-start/);
});

test("Maker CSS stays on brown/copper tokens without AI-template purple", () => {
  assert.match(stylesCss, /\.maker-panel\s*\{/);
  assert.match(stylesCss, /--accent/);
  assert.doesNotMatch(stylesCss, /#7c3aed|#6366f1|purple-500|indigo-500/i);
  assert.match(stylesCss, /\[data-theme="light"\] \.maker-panel/);
});

test("readMakerOverridesFromDom flags custom expert settings", () => {
  const fake = {
    getElementById(id) {
      const map = {
        "maker-ordertype": { value: "reloffer" },
        "maker-cjfee-a": { value: "500" },
        "maker-cjfee-r": { value: "0.00005" },
        "maker-minsize": { value: "100000" },
      };
      return map[id] || null;
    },
  };
  const r = DashboardView.readMakerOverridesFromDom(fake);
  assert.equal(r.custom, true);
  assert.equal(r.overrides.cjfee_r, "0.00005");
});

test("Maker Offer uses Velum SVG chrome (no emoji diamond)", () => {
  assert.match(indexHtml, /id="btn-offer"/);
  assert.match(indexHtml, /action-offer/);
  assert.match(indexHtml, /nav-ico-svg/);
  assert.doesNotMatch(indexHtml.split('id="btn-offer"')[1].slice(0, 500), /◇/);
  assert.match(stylesCss, /--ember/);
  assert.match(stylesCss, /\.maker-motif-wrap|maker-mark-svg/);
  assert.match(BrandArt.makerMark(), /maker-mark-svg/);
  assert.match(BrandArt.navIcon("offer"), /nav-ico-svg/);
});

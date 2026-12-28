/**
 * Velum Wallet visual identity — not generic AI/SaaS UI.
 * Run: node --test apps/windows-gui/ui/test/visual-identity.test.mjs
 */
import assert from "node:assert/strict";
import { readFileSync, readdirSync, existsSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { test } from "node:test";

const here = dirname(fileURLToPath(import.meta.url));
const uiDir = join(here, "..");
const artDir = join(uiDir, "art");
const require = createRequire(import.meta.url);
const BrandArt = require(join(uiDir, "brand-art.js"));
const CoinsView = require(join(uiDir, "coins-view.js"));
const OrderbookView = require(join(uiDir, "orderbook-view.js"));
const DashboardView = require(join(uiDir, "dashboard-view.js"));

const stylesCss = readFileSync(join(uiDir, "styles.css"), "utf8");
const indexHtml = readFileSync(join(uiDir, "index.html"), "utf8");

function themeBlock(css, selector) {
  const start = css.indexOf(selector);
  assert.ok(start >= 0, "missing theme block " + selector);
  const end = css.indexOf("\n}\n", start);
  return css.slice(start, end);
}

const darkTheme = themeBlock(stylesCss, ':root,\n[data-theme="dark"] {');
const lightTheme = themeBlock(stylesCss, '[data-theme="light"],\nbody.theme-light {');

test("dark theme is the website's dark brown + copper wallet look", () => {
  // Tokens from the website homepage illustration of the Windows app (--m-*).
  assert.match(darkTheme, /--bg:\s*#1a140f/i);
  assert.match(darkTheme, /--sidebar:\s*#140f0b/i);
  assert.match(darkTheme, /--card:\s*#221a14/i);
  assert.match(darkTheme, /--text:\s*#f2e9dc/i);
  assert.match(darkTheme, /--muted:\s*#a8987f/i);
  assert.match(darkTheme, /--accent:\s*#c9956c/i);
  assert.match(darkTheme, /--accent-strong:\s*#dcb08a/i);
  assert.match(darkTheme, /--border:\s*#3a2c21/i);
  assert.match(darkTheme, /--btn-on-accent:\s*#1a110b/i);
  assert.doesNotMatch(stylesCss, /#(7c3aed|8b5cf6|a855f7|6366f1|4f46e5)/i);
  assert.match(stylesCss, /\bInter\b/);
  assert.match(stylesCss, /fonts\/inter-latin\.woff2/);
  assert.match(stylesCss, /--font-display:/);
});

test("light theme is the website's warm cream paper with bronze", () => {
  assert.match(lightTheme, /--bg:\s*#f3ecdf/i);
  assert.match(lightTheme, /--text:\s*#231a13/i);
  assert.match(lightTheme, /--accent:\s*#8a4f2a/i);
  assert.match(lightTheme, /--accent-strong:\s*#6e3c1d/i);
  assert.match(lightTheme, /--border:\s*#d8cab4/i);
  assert.match(lightTheme, /\[data-theme="light"\]/);
});

const TEAL_STYLE_MARKER = "Design style: Teal (the earlier charcoal + teal";

/** CSS before the appended Teal design-style section (the copper defaults and shared rules). */
function cssBeforeTealStyle(css) {
  const i = css.indexOf(TEAL_STYLE_MARKER);
  assert.ok(i > 0, "teal design-style section present at the end of styles.css");
  return css.slice(0, i);
}

function cssTealStyleSection(css) {
  return css.slice(css.indexOf(TEAL_STYLE_MARKER));
}

test("copper stays the default; the earlier teal look lives only in the Teal design-style rules", () => {
  const teal = /#(2eb6a3|35c4b0|5ec8c0|1c9585|157a6e)\b/i;
  // Default (copper) palette and everything outside the teal-style rules: no teal.
  const withoutTealStyle = cssBeforeTealStyle(stylesCss);
  assert.doesNotMatch(withoutTealStyle, teal);
  assert.match(darkTheme, /--accent:\s*#c9956c/i);
  assert.match(lightTheme, /--accent:\s*#8a4f2a/i);
  assert.doesNotMatch(indexHtml, teal);
  const brandArt = readFileSync(join(uiDir, "brand-art.js"), "utf8");
  // Decorative illustrations follow the theme; the logo tile (appMark) is excluded on purpose.
  const decorative = brandArt.slice(brandArt.indexOf("function mixdepthMotif"));
  assert.doesNotMatch(decorative, teal);
  for (const name of ["mixdepth-motif.svg", "empty-coins.svg", "empty-orderbook.svg", "empty-activity.svg", "maker-offer.svg"]) {
    assert.doesNotMatch(readFileSync(join(artDir, name), "utf8"), teal, name + " still has teal");
  }
  assert.doesNotMatch(indexHtml, /charcoal\/teal/i);

  // Teal design style: dark = charcoal + teal, light = parchment + teal (from e6b2240).
  const section = cssTealStyleSection(stylesCss);
  const rules = [];
  const re = /([^{}]+)\{([^}]*)\}/g;
  let m;
  while ((m = re.exec(section))) rules.push({ selector: m[1].replace(/\/\*[\s\S]*?\*\//g, ""), body: m[2] });
  const dark = rules.find((r) => /\[data-theme="dark"\]/.test(r.selector));
  const light = rules.find((r) => /\[data-theme="light"\]/.test(r.selector) && /--bg:/.test(r.body));
  // Teal rules only apply when the Teal style is chosen.
  for (const r of rules) assert.match(r.selector, /data-style="teal"/);
});

test("Settings offers Copper and Teal design styles, separate from Dark / Light", () => {
  assert.match(indexHtml, /<h3>Design style<\/h3>/);
  assert.match(indexHtml, /data-style-choice="copper"/);
  assert.match(indexHtml, /data-style-choice="teal"/);
  assert.match(indexHtml, /id="btn-theme-dark"/);
  assert.match(indexHtml, /id="btn-theme-light"/);
  assert.match(indexHtml, /<html lang="en" data-theme="dark" data-mode="easy" data-style="copper">/);
});

test("hand-authored SVG art files exist under ui/art", () => {
  assert.ok(existsSync(artDir));
  const files = readdirSync(artDir).filter((f) => f.endsWith(".svg"));
  for (const name of [
    "mark.svg",
    "mixdepth-motif.svg",
    "empty-coins.svg",
    "empty-orderbook.svg",
    "empty-activity.svg",
    "nav-wallet.svg",
    "nav-mix.svg",
    "nav-coins.svg",
    "nav-orderbook.svg",
    "nav-settings.svg",
  ]) {
    assert.ok(files.includes(name), "missing " + name);
  }
});

test("brand-art helpers emit geometric SVG (no emoji-only marks)", () => {
  assert.match(BrandArt.appMark(), /brand-mark-svg/);
  assert.match(BrandArt.mixdepthMotif(), /mixdepth-motif-svg/);
  assert.match(BrandArt.emptyCoins(), /empty-coins-art/);
  assert.match(BrandArt.emptyOrderbook(), /empty-orderbook-art/);
  assert.match(BrandArt.emptyActivity(), /empty-activity-art/);
  assert.match(BrandArt.navIcon("wallet"), /nav-ico-svg/);
  assert.doesNotMatch(BrandArt.appMark(), /[◫◎▦⚙🛡🔒]/);
});

test("index wires brand-art, Velum mark, and SVG nav icons", () => {
  assert.match(indexHtml, /brand-art\.js/);
  assert.doesNotMatch(indexHtml, /Quiet Ledger/);
  assert.match(indexHtml, /brand-mark-svg/);
  assert.doesNotMatch(indexHtml, /mixdepth-motif-wrap|mixdepth-motif-svg/);
  assert.match(indexHtml, /nav-ico-svg/);
  assert.match(indexHtml, /id="btn-sidebar-brand"/);
  assert.match(indexHtml, /<button type="button" class="sidebar-brand"/);
  assert.doesNotMatch(indexHtml, />\s*[◫◎▦]\s*</);
});

test("empty states include brand illustrations when BrandArt is loaded", () => {
  const coinView = {
    synced: true,
    total_sats: 0,
    notes: [],
    mixdepths: [0, 1, 2, 3, 4].map((i) => ({
      mixdepth: i,
      label: "Mixdepth " + i,
      badge: "MD" + i,
      total_sats: 0,
      spendable_sats: 0,
      hygiene_note: "Keep separate.",
      warnings: [],
      coins: [],
    })),
  };
  const coins = CoinsView.renderCoinList(coinView);
  assert.match(coins.html, /empty-coins-art|No coins yet/);

  const ob = OrderbookView.renderOrderbook(null, { mode: "easy" });
  assert.match(ob.html, /empty-orderbook-art/);
  assert.match(ob.html, /Order book/);

  const act = DashboardView.renderActivityEmpty();
  assert.match(act.html, /empty-activity-art/);
  assert.match(act.html, /No activity yet/);
});

test("no grain overlay over text; no glassmorphism blur on topbar", () => {
  // The full-window noise layer softened text (worse over RDP); it is removed.
  assert.doesNotMatch(stylesCss, /feTurbulence|fractalNoise/);
  assert.doesNotMatch(stylesCss, /body::before/);
  // topbar should not rely on heavy backdrop blur (generic AI glass look)
  const topbarBlock = stylesCss.match(/\.shell-topbar\s*\{[^}]+\}/);
  assert.ok(topbarBlock);
  assert.doesNotMatch(topbarBlock[0], /backdrop-filter/);
});

test("Maker Offer panel chrome stays on Velum tokens and SVG", () => {
  assert.match(stylesCss, /\.maker-panel/);
  assert.match(stylesCss, /maker-mark-svg|\.maker-mark/);
  assert.match(stylesCss, /--ember/);
  assert.doesNotMatch(stylesCss, /#(7c3aed|8b5cf6|a855f7|6366f1)/i);
  assert.match(BrandArt.makerMark(), /maker-mark-svg/);
  assert.match(BrandArt.makerMotif(), /maker-motif-svg/);
  assert.ok(existsSync(join(artDir, "maker-offer.svg")));
});

test("user-facing product name is Velum Wallet (title, setup heading, sidebar)", () => {
  assert.match(indexHtml, /<title>Velum Wallet<\/title>/);
  assert.match(indexHtml, /<h1>Velum Wallet<\/h1>/);
  assert.match(indexHtml, /class="sidebar-title">Velum Wallet</);
  assert.doesNotMatch(indexHtml, /Privacy Wallet/);
  assert.doesNotMatch(indexHtml, /Quiet Ledger/);
  assert.doesNotMatch(indexHtml, /brand-kicker|sidebar-kicker/);
});

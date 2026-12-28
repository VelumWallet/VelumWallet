/**
 * Expert Mode Auto-Mix "Advanced schedule" highlight:
 * expanded by default in Expert Mode, explicit collapse respected,
 * live human-readable mean-wait preview, Easy Mode still hides it.
 * Run: node --test apps/windows-gui/ui/test/automix-advanced-schedule.test.mjs
 */
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { test } from "node:test";

const require = createRequire(import.meta.url);
const uiDir = join(dirname(fileURLToPath(import.meta.url)), "..");
const TumblerView = require(join(uiDir, "tumbler-view.js"));
const appJs = readFileSync(join(uiDir, "app.js"), "utf8");
const css = readFileSync(join(uiDir, "styles.css"), "utf8");

const pockets = [
  { mixdepth: 0, total_sats: 100000, spendable_sats: 100000 },
  { mixdepth: 1, total_sats: 0, spendable_sats: 0 },
];

function detailsTag(html) {
  const m = html.match(/<details class="automix-advanced" id="tumbler-advanced"[^>]*>/);
  return m ? m[0] : null;
}

test("Expert Mode renders #tumbler-advanced open by default when advancedOpen is not explicitly false", () => {
  for (const advancedOpen of [undefined, null, true]) {
    const opts = { mode: "expert", plan: null, pockets };
    if (advancedOpen !== undefined) opts.advancedOpen = advancedOpen;
    const html = TumblerView.renderAutoMix(opts).html;
    const tag = detailsTag(html);
    assert.ok(tag, "advanced details present in Expert Mode");
    assert.match(tag, /\sopen>$/, "open by default for advancedOpen=" + String(advancedOpen));
  }
  const card = TumblerView.renderScheduleCard({ mode: "expert", pockets }).html;
  assert.match(detailsTag(card), /\sopen>$/);
});

test("Expert Mode respects an explicit advancedOpen: false (user collapsed it)", () => {
  const html = TumblerView.renderAutoMix({ mode: "expert", plan: null, pockets, advancedOpen: false }).html;
  const tag = detailsTag(html);
  assert.ok(tag);
  assert.doesNotMatch(tag, /\sopen>/);
});

test("Easy Mode still hides #tumbler-advanced regardless of advancedOpen", () => {
  for (const advancedOpen of [undefined, null, true, false]) {
    const html = TumblerView.renderAutoMix({ mode: "easy", plan: null, pockets, advancedOpen }).html;
    assert.doesNotMatch(html, /tumbler-advanced/);
    assert.doesNotMatch(html, /automix-expert-badge/);
    assert.doesNotMatch(html, /tumbler-adv-time-lambda-preview/);
  }
});

test("Advanced schedule summary carries the EXPERT badge and the one-line hint", () => {
  const html = TumblerView.renderAutoMix({ mode: "expert", plan: null, pockets }).html;
  assert.match(html, /<summary><span class="automix-advanced-title">Advanced schedule<\/span> <span class="automix-expert-badge">EXPERT<\/span><\/summary>/);
  assert.match(html, /Customize makers per round and mean wait between hops, then click Create plan preview\./);
});

test("Live human-readable duration preview for time_lambda_seconds", () => {
  assert.equal(TumblerView.meanWaitPreview("21600", "standard"), "\u2248 6 hours");
  assert.equal(TumblerView.meanWaitPreview("2700", "standard"), "\u2248 45 minutes");
  assert.equal(TumblerView.meanWaitPreview("3600", "faster"), "\u2248 1 hour");
  assert.equal(TumblerView.meanWaitPreview("abc", "standard"), "");
  assert.equal(TumblerView.meanWaitPreview("0", "standard"), "");
  // Empty field: the selected pace preset decides the mean wait.
  assert.equal(TumblerView.meanWaitPreview("", "standard"), "\u2248 6 hours (pace default)");
  assert.equal(TumblerView.meanWaitPreview("", "faster"), "\u2248 45 minutes (pace default)");
  assert.equal(TumblerView.meanWaitPreview(null, "maximum-privacy"), "\u2248 12 hours (pace default)");

  const typed = TumblerView.renderAutoMix({
    mode: "expert", plan: null, pockets, pace: "standard",
    advanced: { time_lambda_seconds: "2700" },
  }).html;
  assert.match(typed, /id="tumbler-adv-time-lambda-preview"[^>]*>\u2248 45 minutes<\/output>/);
  assert.match(typed, /data-advanced="time_lambda_seconds" value="2700"/);

  const empty = TumblerView.renderAutoMix({ mode: "expert", plan: null, pockets, pace: "faster" }).html;
  assert.match(empty, /id="tumbler-adv-time-lambda-preview"[^>]*>\u2248 45 minutes \(pace default\)<\/output>/);
});

test("Coordinator keeps advancedOpen unset until toggled and updates the preview live", () => {
  assert.equal((appJs.match(/advanced: \{\}, advancedOpen: null \}/g) || []).length, 2);
  assert.doesNotMatch(appJs, /advanced: \{\}, advancedOpen: false \}/);
  assert.match(appJs, /data-advanced"\) === "time_lambda_seconds"\) updateMeanWaitPreview\(\)/);
  assert.match(appJs, /advDetails\.addEventListener\("toggle"/);
});

test("Advanced schedule panel is highlighted in Dark/Copper and Light themes", () => {
  const block = css.slice(css.indexOf(".automix-advanced {"), css.indexOf(".tumbler-pockets { margin"));
  assert.match(block, /border-left: 4px solid var\(--accent\)/);
  assert.match(block, /\.automix-expert-badge/);
  assert.match(block, /\[data-theme="light"\] \.automix-advanced/);
  assert.match(block, /body\.theme-light \.automix-advanced/);
});

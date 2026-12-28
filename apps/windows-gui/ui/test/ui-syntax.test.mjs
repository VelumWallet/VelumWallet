/**
 * Catch parse errors in GUI scripts (a typo here leaves the HTML first-run screen up).
 * Run: node --test apps/windows-gui/ui/test/ui-syntax.test.mjs
 */
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { readdirSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { test } from "node:test";

test("every UI script parses", () => {
  const uiDir = join(dirname(fileURLToPath(import.meta.url)), "..");
  const files = readdirSync(uiDir).filter((name) => name.endsWith(".js"));
  assert.ok(files.includes("app.js"), "app.js should be checked");
  for (const name of files) {
    const result = spawnSync(process.execPath, ["--check", join(uiDir, name)], {
      encoding: "utf8",
    });
    assert.equal(result.status, 0, `${name} failed to parse:\n${result.stderr}`);
  }
});

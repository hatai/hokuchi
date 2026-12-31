// Tests scripts/blood-mutant.sh with a `blood` that only prints what each test asks for.
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { delimiter, join } from "node:path";
import { after, test } from "node:test";
import { fileURLToPath } from "node:url";

const folder = mkdtempSync(join(tmpdir(), "blood-mutant-"));
after(() => rmSync(folder, { recursive: true }));
writeFileSync(join(folder, "blood"), '#!/bin/sh\nif [ "$1" = check ]; then echo "$CHECK"; else echo "tests: $*"; exit 3; fi\n', { mode: 0o755 });

const run = (check, ...args) => {
  const env = { ...process.env, PATH: `${folder}${delimiter}${process.env.PATH}`, CHECK: check };
  const script = fileURLToPath(new URL("blood-mutant.sh", import.meta.url));
  const { stdout, status } = spawnSync(script, args, { env, encoding: "utf8" });
  return { stdout, status };
};
const broken = JSON.stringify({ ok: false, diagnostics: ["no method", "another"] });

test("code that compiles goes to the tests, with the same arguments and exit code", () => {
  const check = JSON.stringify({ ok: true, diagnostics: [] });
  assert.deepEqual(run(check, "test", "--json", "a name"), { stdout: "tests: test --json a name\n", status: 3 });
});

test("code that does not compile is refused without the tests", () => {
  const { stdout, status } = run(broken, "test", "--json");
  assert.deepEqual(JSON.parse(stdout), { choices: [], refusals: [{ name: "", why: "no method" }] });
  assert.equal(status, 2);
});

test("a check without an answer says nothing about the code", () => {
  for (const check of ["out of memory", '{"ok":false}', '{"ok":false,"diagnostics":[]}']) {
    assert.equal(run(check, "test", "--json").stdout, "tests: test --json\n");
  }
});

test("a list of the tests needs no check", () => {
  assert.equal(run(broken, "test", "--json", "--list").stdout, "tests: test --json --list\n");
});

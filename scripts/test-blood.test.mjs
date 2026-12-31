import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { delimiter, join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const script = fileURLToPath(new URL("test-blood.mjs", import.meta.url));

/** Runs the script with a `blood` that reports one passed test, which took this many milliseconds. */
const runWith = (elapsed_ms) => {
  const folder = mkdtempSync(join(tmpdir(), "test-blood-"));
  try {
    const report = {
      choices: [{ name: "app.waits", path: "tests.blood", observation: { stop: "Complete" } }],
      slowest: [{ name: "app.waits", elapsed_ms }],
      refusals: [],
      passed: 1,
      failed: 0,
      refused: 0,
      cached: 0,
    };
    writeFileSync(join(folder, "tests.blood"), "");
    writeFileSync(join(folder, "report.json"), JSON.stringify(report));
    writeFileSync(join(folder, "blood"), "#!/bin/sh\ncat report.json\n", { mode: 0o755 });
    const env = { ...process.env, PATH: `${folder}${delimiter}${process.env.PATH}` };
    const { status } = spawnSync(process.execPath, [script, folder, join(folder, "junit.xml")], { env });
    return { status, xml: readFileSync(join(folder, "junit.xml"), "utf8") };
  } finally {
    rmSync(folder, { recursive: true });
  }
};

test("a test that takes too long is a failure", () => {
  const { status, xml } = runWith(8_001);
  assert.equal(status, 1);
  assert.match(xml, /failures="1"/);
  assert.match(xml, /<failure message="took 8001 ms/);
});

test("a test within the limit passes", () => {
  const { status, xml } = runWith(8_000);
  assert.equal(status, 0);
  assert.match(xml, /failures="0"/);
});

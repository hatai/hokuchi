// Tests scripts/release-publish.mjs with a program in place of Cargo and a server in place of crates.io.
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { createHash } from "node:crypto";
import { once } from "node:events";
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";

const RUNTIME = "hokuchi-runtime";
const WEB = "hokuchi";
const checksum = (text) => createHash("sha256").update(text).digest("hex");
const entry = (vers, cksum) => `${JSON.stringify({ vers, cksum })}\n`;

// It packs the files in packed/, and writes a published version to the index.
const CARGO = `#!/bin/sh
set -eu
echo "$*" >>cargo.log
case "$1 $2" in
"package --quiet") mkdir -p target/package && cp packed/* target/package/ ;;
"publish --package")
  sum=$(shasum -a 256 "target/package/$3-0.2.0.crate" | cut -d ' ' -f 1)
  printf '{"vers":"0.2.0","cksum":"%s"}\\n' "$sum" >>"index/$3"
  ;;
esac
`;

/** Runs the script. `index` has the text of the index for each crate, and `packed` the bytes that Cargo packs. */
async function run({ index = {}, packed = {}, args = [] } = {}) {
  const root = mkdtempSync(join(tmpdir(), "release-publish-"));
  const server = createServer((request, response) => {
    const name = [RUNTIME, WEB].find((name) => request.url === `/ho/ku/${name}` && existsSync(join(root, "index", name)));
    if (name) response.end(readFileSync(join(root, "index", name)));
    else response.writeHead(404).end();
  });
  try {
    for (const folder of ["bin", "index", "packed", "scripts", "target/release-files"]) mkdirSync(join(root, folder), { recursive: true });
    writeFileSync(join(root, "bin/cargo"), CARGO, { mode: 0o755 });
    for (const name of [RUNTIME, WEB]) {
      writeFileSync(join(root, `target/release-files/${name}-0.2.0.crate`), name);
      writeFileSync(join(root, `packed/${name}-0.2.0.crate`), packed[name] ?? name);
      if (index[name]) writeFileSync(join(root, "index", name), index[name]);
    }
    const script = join(root, "scripts/release-publish.mjs");
    copyFileSync(new URL("release-publish.mjs", import.meta.url), script);
    await once(server.listen(0, "127.0.0.1"), "listening");
    const env = { ...process.env, PATH: `${join(root, "bin")}:${process.env.PATH}`, CRATES_INDEX: `http://127.0.0.1:${server.address().port}` };
    const child = spawn(process.execPath, [script, ...args], { env, stdio: ["ignore", "ignore", "pipe"] });
    let stderr = "";
    child.stderr.on("data", (chunk) => (stderr += chunk));
    const [status] = await once(child, "close");
    const calls = readFileSync(join(root, "cargo.log"), "utf8").split("\n").filter((line) => line.startsWith("publish"));
    return { status, stderr, calls };
  } finally {
    server.close();
    rmSync(root, { recursive: true });
  }
}

const PUBLISH_RUNTIME = "publish --package hokuchi-runtime --locked --no-verify";
const PUBLISH_WEB = "publish --package hokuchi --locked --no-verify";

test("publishes the runtime before the crate that needs it", async () => {
  const old = { [RUNTIME]: entry("0.1.0", "old"), [WEB]: entry("0.1.0", "old") };
  assert.deepEqual(await run({ index: old }), { status: 0, stderr: "", calls: [PUBLISH_RUNTIME, PUBLISH_WEB] });
});

test("publishes only the crate that is missing", async () => {
  const { status, calls } = await run({ index: { [RUNTIME]: entry("0.2.0", checksum(RUNTIME)) } });
  assert.deepEqual({ status, calls }, { status: 0, calls: [PUBLISH_WEB] });
});

test("publishes nothing when crates.io has other bytes for a version", async () => {
  const { status, stderr, calls } = await run({ index: { [WEB]: entry("0.2.0", "other") } });
  assert.deepEqual({ status, calls }, { status: 1, calls: [] });
  assert.match(stderr, /already has other bytes for hokuchi 0\.2\.0/);
});

test("publishes nothing when Cargo packs other bytes than the files of the release", async () => {
  const { status, stderr, calls } = await run({ packed: { [WEB]: "other" } });
  assert.deepEqual({ status, calls }, { status: 1, calls: [] });
  assert.match(stderr, /packs other bytes than target\/release-files\/hokuchi-0\.2\.0\.crate/);
});

test("uploads nothing in a dry run", async () => {
  const { status, calls } = await run({ args: ["--dry-run"] });
  assert.deepEqual({ status, calls }, { status: 0, calls: ["publish --workspace --locked --dry-run"] });
});

// Tests scripts/check-links.mjs with a page in a temporary repository.
import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { copyFileSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";

// Git sets GIT_DIR for a hook in a worktree, and `git init` would then change the repository of the hook.
const env = Object.fromEntries(Object.entries(process.env).filter(([name]) => !name.startsWith("GIT_")));

/** Returns the errors for a page with one link. The repository also has GUIDE.md and docs/other.mdx, each with a heading. */
function check(link) {
  const root = mkdtempSync(join(tmpdir(), "check-links-"));
  try {
    execFileSync("git", ["init", "--quiet", root], { env });
    mkdirSync(join(root, "docs"));
    mkdirSync(join(root, "scripts"));
    writeFileSync(join(root, "GUIDE.md"), "# Keep the speed\n");
    writeFileSync(join(root, "docs/other.mdx"), "## 速度を保つ\n");
    writeFileSync(join(root, "docs/page.mdx"), `[A link](${link})\n`);
    const script = join(root, "scripts/check-links.mjs");
    copyFileSync(new URL("check-links.mjs", import.meta.url), script);
    return spawnSync(process.execPath, [script], { env, encoding: "utf8" }).stderr.trim();
  } finally {
    rmSync(root, { recursive: true });
  }
}

const GITHUB = "https://github.com/hatai/hokuchi";
const RIGHT = ["./other.mdx", "./other.mdx#速度を保つ", `${GITHUB}/blob/main/GUIDE.md#keep-the-speed`, `${GITHUB}/tree/main/docs`, `${GITHUB}/pull/12`, `${GITHUB}/issues/12#issuecomment-1`, `${GITHUB}/releases`, "https://example.com/missing.md"];
const WRONG = [
  ["./missing.mdx", 'no file "docs/missing.mdx"'],
  ["./other.mdx#speed", 'no heading "#speed" in docs/other.mdx'],
  [`${GITHUB}/blob/main/GUIDE.md#speed`, 'no heading "#speed" in GUIDE.md'],
  [`${GITHUB}/tree/main/examples`, 'no file "examples"'],
  [`${GITHUB}/pull/NUMBER`, `no number in "${GITHUB}/pull/NUMBER"`],
];

for (const link of RIGHT) test(`accepts ${link}`, () => assert.equal(check(link), ""));
for (const [link, message] of WRONG) test(`refuses ${link}`, () => assert.equal(check(link), `docs/page.mdx:1: ${message}`));

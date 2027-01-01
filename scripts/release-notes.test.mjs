// Tests scripts/release-notes.mjs with small files in a temporary folder.
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { test } from "node:test";

const READY = {
  "Cargo.toml": '[package]\nversion = "0.2.0"\n\n[dependencies]\nhokuchi-runtime = { path = "crates/hokuchi-runtime", version = "0.2.0" }\n',
  "crates/hokuchi-runtime/Cargo.toml": '[package]\nversion = "0.2.0"\n',
  "integrations/sqlx/Cargo.lock": '[[package]]\nname = "hokuchi"\nversion = "0.2.0"\n',
  "blood/package.blood": 'Package {\n    version: "0.2.0"\n}\n',
  "blood-signals/package.blood": 'Package {\n    version: "0.2.0"\n}\n',
  "blood-files/package.blood": 'Package {\n    version: "0.2.0"\n}\n',
  "blood-remote/package.blood": 'Package {\n    version: "0.2.0"\n}\n',
  "blood-unix/package.blood": 'Package {\n    version: "0.2.0"\n}\n',
  "CHANGELOG.md": "# Changelog\n\n## 0.2.0 (2027-01-31)\n\nNew.\n\n### Apps\n\n- One.\n\n## 0.1.0 (2027-01-01)\n\nOld.\n",
  "CHANGELOG.ja.md": "# 変更履歴\n\n## 0.2.0（2027-01-31）\n\n新版。\n\n### アプリ\n\n- 1 つ。\n\n## 0.1.0（2027-01-01）\n\n旧版。\n",
  "docs/content/getting-started.mdx": "blood pkg add hokuchi --tag=v0.2.0 --path=blood\n",
  "docs/content/ja/getting-started.mdx": "blood pkg add hokuchi --tag=v0.2.0 --path=blood\n",
};

/** Runs the script on the files of a release that is ready, after `edits` of the form [file, from, to]. */
function run(tag, ...edits) {
  const root = mkdtempSync(join(tmpdir(), "release-notes-"));
  try {
    const files = { ...READY };
    for (const [file, from, to] of edits) {
      assert.ok(files[file].includes(from), `${file} has no "${from}"`);
      files[file] = files[file].replace(from, to);
    }
    for (const [file, text] of Object.entries(files)) {
      mkdirSync(dirname(join(root, file)), { recursive: true });
      writeFileSync(join(root, file), text);
    }
    mkdirSync(join(root, "scripts"));
    const script = join(root, "scripts/release-notes.mjs");
    copyFileSync(new URL("release-notes.mjs", import.meta.url), script);
    const { status, stderr } = spawnSync(process.execPath, [script, ...(tag ? [tag] : [])], { encoding: "utf8" });
    const notes = join(root, "target/release-notes.md");
    return { status, stderr, notes: existsSync(notes) ? readFileSync(notes, "utf8") : undefined };
  } finally {
    rmSync(root, { recursive: true });
  }
}

const GUIDES_BEHIND = [
  ["docs/content/getting-started.mdx", "0.2.0", "0.1.0"],
  ["docs/content/ja/getting-started.mdx", "0.2.0", "0.1.0"],
];

const UNDATED = [
  ["CHANGELOG.md", "0.2.0 (2027-01-31)", "0.2.0 (not released yet)"],
  ["CHANGELOG.ja.md", "0.2.0（2027-01-31）", "0.2.0（未リリース）"],
  ...GUIDES_BEHIND,
];

test("writes the newest section in both languages, also before the tag exists", () => {
  const expected = "## 0.2.0\n\nNew.\n\n### Apps\n\n- One.\n\n### 日本語\n\n新版。\n\n#### アプリ\n\n- 1 つ。\n";
  for (const tag of ["v0.2.0", undefined]) assert.deepEqual(run(tag), { status: 0, stderr: "", notes: expected });
});

test("accepts an unfinished version only without a tag, and writes no notes", () => {
  assert.deepEqual(run(undefined, ...UNDATED), { status: 0, stderr: "", notes: undefined });
});

test("accepts an install command that is one version behind", () => {
  const { status, stderr } = run("v0.2.0", ...GUIDES_BEHIND);
  assert.deepEqual({ status, stderr }, { status: 0, stderr: "" });
});

// 0.2.0 is broken, so the guides went back to 0.1.0, and 0.2.1 has the fix.
const WITHDRAWN = [
  ["CHANGELOG.md", "0.2.0 (2027-01-31)", "0.2.0 (2027-01-31, withdrawn)"],
  ["CHANGELOG.ja.md", "0.2.0（2027-01-31）", "0.2.0（2027-01-31、取り下げ）"],
];

test("accepts the fix of a withdrawn version while the guides install the version before it", () => {
  const { status, stderr } = run(
    "v0.2.1",
    ...WITHDRAWN,
    ...GUIDES_BEHIND,
    ["CHANGELOG.md", "## 0.2.0", "## 0.2.1 (2027-02-01)\n\nFix.\n\n## 0.2.0"],
    ["CHANGELOG.ja.md", "## 0.2.0", "## 0.2.1（2027-02-01）\n\n修正。\n\n## 0.2.0"],
    ["Cargo.toml", '[package]\nversion = "0.2.0"', '[package]\nversion = "0.2.1"'],
    ["Cargo.toml", 'runtime", version = "0.2.0"', 'runtime", version = "0.2.1"'],
    ["crates/hokuchi-runtime/Cargo.toml", "0.2.0", "0.2.1"],
    ["integrations/sqlx/Cargo.lock", "0.2.0", "0.2.1"],
    ["blood/package.blood", "0.2.0", "0.2.1"],
    ["blood-signals/package.blood", "0.2.0", "0.2.1"],
    ["blood-files/package.blood", "0.2.0", "0.2.1"],
    ["blood-remote/package.blood", "0.2.0", "0.2.1"],
    ["blood-unix/package.blood", "0.2.0", "0.2.1"],
  );
  assert.deepEqual({ status, stderr }, { status: 0, stderr: "" });
});

for (const [name, message, tag, ...edits] of [
  ["a tag of another version", /the tag is v0\.3\.0/, "v0.3.0"],
  ["a tag without the v", /the tag is 0\.2\.0/, "0.2.0"],
  ["a tag of an undated version", /has no date/, "v0.2.0", ...UNDATED],
  ["a tag of a version without English text", /is empty/, "v0.2.0", ["CHANGELOG.md", "New.\n\n### Apps\n\n- One.\n", ""]],
  ["a tag of a version without Japanese text", /is empty/, "v0.2.0", ["CHANGELOG.ja.md", "新版。\n\n### アプリ\n\n- 1 つ。\n", ""]],
  ["a tag below a newer section", /not the first section/, "v0.2.0",
    ["CHANGELOG.md", "## 0.2.0", "## 0.3.0 (not released yet)\n\n## 0.2.0"],
    ["CHANGELOG.ja.md", "## 0.2.0", "## 0.3.0（未リリース）\n\n## 0.2.0"]],
  ["a date in one language", /but CHANGELOG\.ja\.md lists/, undefined, UNDATED[0]],
  ["a date on a version above that of the packages", /has a date for 0\.3\.0/, undefined,
    ["CHANGELOG.md", "## 0.2.0", "## 0.3.0 (2027-02-01)\n\n## 0.2.0"],
    ["CHANGELOG.ja.md", "## 0.2.0", "## 0.3.0（2027-02-01）\n\n## 0.2.0"]],
  ["a heading of another form", /needs a version and a date/, undefined, ["CHANGELOG.md", "(2027-01-31)", "- 2027-01-31"]],
  ["another version in a lock file", /sqlx\/Cargo\.lock has the version 0\.1\.0/, undefined, ["integrations/sqlx/Cargo.lock", "0.2.0", "0.1.0"]],
  ["another version in Blood", /blood\/package\.blood has the version 0\.2\.1/, undefined, ["blood/package.blood", "0.2.0", "0.2.1"]],
  ["another version in the runtime", /hokuchi-runtime\/Cargo\.toml has the version 0\.2\.1/, undefined,
    ["crates/hokuchi-runtime/Cargo.toml", "0.2.0", "0.2.1"]],
  ["another version in the dependency", /Cargo\.toml has the version 0\.2\.1/, undefined,
    ["Cargo.toml", 'runtime", version = "0.2.0"', 'runtime", version = "0.2.1"']],
  ["install commands two versions behind", /content\/getting-started\.mdx installs 0\.1\.0, but .* is 0\.2\.0/, undefined,
    ["CHANGELOG.md", "## 0.1.0", "## 0.1.1 (2027-01-02)\n\n## 0.1.0"], ...GUIDES_BEHIND],
  ["install commands of different versions", /install different versions/, undefined, GUIDES_BEHIND[1]],
  ["an install command without a tag", /content\/getting-started\.mdx installs no version/, undefined,
    ["docs/content/getting-started.mdx", "--tag=v0.2.0", "--branch=main"]],
  ["an install command of a pre-release", /content\/getting-started\.mdx installs 0\.2\.0-beta\.1, but .* is 0\.1\.0/, undefined,
    ["CHANGELOG.md", "## 0.2.0", "## 0.2.0-beta.1"], ["docs/content/getting-started.mdx", "0.2.0", "0.2.0-beta.1"]],
  ["an install command of a withdrawn version", /content\/getting-started\.mdx installs 0\.2\.0, but .* is 0\.1\.0/, undefined, ...WITHDRAWN],
  ["a version that is withdrawn in one language", /but CHANGELOG\.ja\.md lists/, undefined, WITHDRAWN[0], ...GUIDES_BEHIND],
  ["a version without a section", /no section for 0\.3\.0/, undefined,
    ["Cargo.toml", '[package]\nversion = "0.2.0"', '[package]\nversion = "0.3.0"']],
]) {
  test(`refuses ${name}`, () => {
    const { status, stderr, notes } = run(tag, ...edits);
    assert.equal(status, 1);
    assert.match(stderr, message);
    assert.equal(notes, undefined);
  });
}

test("refuses a new feature that no guide names", () => {
  const added = [
    ["CHANGELOG.md", "### Apps\n\n- One.", "### Added\n\n- `App::one` and `GET`."],
    ["CHANGELOG.ja.md", "### アプリ\n\n- 1 つ。", "### 追加\n\n- `App::one` と `GET`。"],
  ];
  const guide = (folder) => [`${folder}/getting-started.mdx`, "blood pkg", "Use `app.one` for `GET`.\nblood pkg"];
  assert.equal(run("v0.2.0", ...added, guide("docs/content"), guide("docs/content/ja")).status, 0);
  const prose = ["docs/content/ja/getting-started.mdx", "blood pkg", "Only one GET.\nblood pkg"];
  const { status, stderr } = run("v0.2.0", ...added, guide("docs/content"), prose);
  assert.equal(status, 1);
  assert.match(stderr, /^no guide in docs\/content\/ja names `App::one`/);
  assert.doesNotMatch(stderr, /content names/);
});

// Fails when the versions of the two editions, the changelogs and the install command of the documentation do not match,
// or when no guide names a feature that the newest version adds.
// If the newest version in the changelogs has a date, it also writes the text of its GitHub Release.
// With a tag, such as `v0.1.0`, it also checks that this version is ready.
import { globSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";

process.chdir(new URL("..", import.meta.url).pathname);

const VERSIONS = [
  ["Cargo.toml", /^version = "(.+)"$/m],
  ["Cargo.toml", /^hokuchi-runtime = .*\bversion = "([^"]+)"/m],
  ["crates/hokuchi-runtime/Cargo.toml", /^version = "(.+)"$/m],
  ["blood/package.blood", /^ *version: "(.+)"$/m],
  ["blood-signals/package.blood", /^ *version: "(.+)"$/m],
  ["blood-files/package.blood", /^ *version: "(.+)"$/m],
  ["blood-remote/package.blood", /^ *version: "(.+)"$/m],
  ["blood-unix/package.blood", /^ *version: "(.+)"$/m],
  ...globSync("integrations/*/Cargo.lock").map((file) => [file, /^name = "hokuchi"\nversion = "(.+)"$/m]),
];
const GUIDES = ["docs/content/getting-started.mdx", "docs/content/ja/getting-started.mdx"];
const UNRELEASED = ["not released yet", "未リリース"];

const errors = [];

/** Returns the sections of a changelog. The date is missing until the release. */
function sectionsOf(file) {
  const [, ...parts] = readFileSync(file, "utf8").split(/^## /m);
  return parts.map((part) => {
    const [heading, ...lines] = part.split("\n");
    const [, version, state] = heading.match(/^(\d+\.\d+\.\d+(?:-[\w.-]+)?) ?[(（](.+)[)）]$/) ?? [];
    const [, date, withdrawn] = state?.match(/^(\d{4}-\d{2}-\d{2})(, withdrawn|、取り下げ)?$/) ?? [];
    if (!date && !UNRELEASED.includes(state)) {
      errors.push(`${file}: "## ${heading}" needs a version and a date, such as "## 0.1.0 (2027-01-31)"`);
    }
    return { version, date, isWithdrawn: withdrawn !== undefined, text: lines.join("\n").trim() };
  });
}

const found = VERSIONS.map(([file, pattern]) => ({ file, version: readFileSync(file, "utf8").match(pattern)?.[1] }));
const version = found[0].version;
for (const other of found) {
  if (!other.version || other.version !== version) {
    errors.push(`${other.file} has the version ${other.version}, but the package in Cargo.toml has ${version}`);
  }
}

const english = sectionsOf("CHANGELOG.md");
const japanese = sectionsOf("CHANGELOG.ja.md");
const headings = (sections) =>
  sections.map((section) => `${section.version} (${section.date ?? UNRELEASED[0]}${section.isWithdrawn ? ", withdrawn" : ""})`).join(", ");
const readable = [...english, ...japanese].every((section) => section.version);
if (readable && headings(english) !== headings(japanese)) {
  errors.push(`CHANGELOG.md lists ${headings(english)}, but CHANGELOG.ja.md lists ${headings(japanese)}`);
}
if (readable && !english.some((section) => section.version === version)) {
  errors.push(`CHANGELOG.md has no section for ${version}, the version of the packages`);
}
// A date on the newest section means that this commit is ready for its tag.
if (english[0]?.date && english[0].version !== version) {
  errors.push(`CHANGELOG.md has a date for ${english[0].version}, but the packages have the version ${version}`);
}

// The guides install a version that is neither a pre-release nor withdrawn. They follow a release, so they can be one version behind.
const installable = english.filter((section) => section.date && !section.isWithdrawn && !section.version.includes("-")).slice(0, 2);
const installs = GUIDES.map((file) => readFileSync(file, "utf8").match(/--tag=v(\S+)/)?.[1] ?? "no version");
if (installs[0] !== installs[1]) errors.push(`${GUIDES.join(" and ")} install different versions`);
for (const [index, file] of GUIDES.entries()) {
  const installed = installs[index];
  if (!installable.some((section) => section.version === installed)) {
    errors.push(`${file} installs ${installed}, but the newest version in CHANGELOG.md for new users is ${installable[0].version}`);
  }
}

// Each name in the newest section, such as `App::stream_requests`, is also in the code of a guide of each language.
// A new feature without a guide would otherwise go unnoticed. Names under "Changed" can be old ones.
// Only the last part of a name counts, because a guide writes `app.stream_requests`.
for (const [sections, folder] of [[english, "docs/content"], [japanese, "docs/content/ja"]]) {
  const guides = globSync(`${folder}/*.mdx`).map((file) => readFileSync(file, "utf8"));
  const code = guides.flatMap((guide) => guide.match(/^```[^]*?^```$|`[^`\n]+`/gm) ?? []).join("\n");
  const added = sections[0]?.text.match(/^### (?:Added|追加)\n([^]*?)(?=^### |(?![^]))/m)?.[1] ?? "";
  for (const [, name] of added.matchAll(/`((?:\w+(?:::|\.))*\w+)`/g)) {
    const last = name.split(/::|\./).at(-1);
    if (!new RegExp(`\\b${last}\\b`).test(code)) errors.push(`no guide in ${folder} names \`${name}\`, which the changelog adds`);
  }
}

const tag = process.argv[2];
if (tag !== undefined) {
  if (tag !== `v${version}`) errors.push(`the tag is ${tag}, but the packages have the version ${version}`);
  if (english[0]?.version !== version) errors.push(`${version} is not the first section of CHANGELOG.md`);
  if (!english[0]?.date) errors.push("the first section of CHANGELOG.md has no date");
}
const isReady = Boolean(english[0]?.date);
if (isReady) {
  if (!english[0].text || !japanese[0]?.text) errors.push("the first section of a changelog is empty");
}

if (errors.length > 0) {
  console.error(errors.join("\n"));
  process.exit(1);
}

if (isReady) {
  // The headings of the Japanese text go one level down, below its own heading.
  const translation = japanese[0].text.replace(/^###/gm, "####");
  mkdirSync("target", { recursive: true });
  writeFileSync("target/release-notes.md", `## ${version}\n\n${english[0].text}\n\n### 日本語\n\n${translation}\n`);
}

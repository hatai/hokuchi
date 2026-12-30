// Fails when a Markdown file links to a file or a heading of this repository that does not exist, also with the
// address of GitHub. It does not open links to other sites. The pages of the site count too, because
// `mise run docs:build` only warns about a missing heading.
import { execFileSync } from "node:child_process";
import { existsSync, readFileSync } from "node:fs";
import { posix } from "node:path";

process.chdir(new URL("..", import.meta.url).pathname);

// The list of Git has the exact case of each name, which the file system of macOS ignores.
const files = execFileSync("git", ["ls-files", "-z", "--cached", "--others", "--exclude-standard"], { encoding: "utf8" })
  .split("\0")
  .filter((file) => file && existsSync(file));
const paths = new Set(["."]);
for (const file of files) {
  for (let path = file; path !== "."; path = posix.dirname(path)) paths.add(path);
}

/** Returns the lines of a file. The lines of code blocks are empty, so that the numbers stay right. */
function proseLines(file) {
  let fence;
  return readFileSync(file, "utf8")
    .split(/\r?\n/)
    .map((line) => {
      const [, mark, rest] = line.match(/^\s*(`{3,}(?!.*`)|~{3,})(.*)$/) ?? [];
      if (fence) {
        if (mark?.startsWith(fence) && !rest.trim()) fence = undefined;
        return "";
      }
      if (mark) fence = mark;
      return mark ? "" : line;
    });
}

/** Returns the anchors that GitHub gives to the headings of a file. */
function anchorsOf(file) {
  const anchors = new Set();
  for (const line of proseLines(file)) {
    for (const [, id] of line.matchAll(/<a\s+(?:id|name)="([^"]+)"/g)) anchors.add(id);
    const heading = line.match(/^ {0,3}#{1,6}\s+(.*?)(?:\s+#+)?\s*$/)?.[1];
    if (heading === undefined) continue;
    const slug = heading
      .replace(/!?\[([^\]]*)\]\([^)]*\)/g, "$1")
      .toLowerCase()
      .replace(/[^\p{L}\p{M}\p{N}\p{Pc}\- ]/gu, "")
      .replaceAll(" ", "-");
    let anchor = slug;
    for (let count = 1; anchors.has(anchor); count++) anchor = `${slug}-${count}`;
    anchors.add(anchor);
  }
  return anchors;
}

/** Decodes `%XX`. A text with an incomplete code stays as it is. */
function decode(text) {
  try {
    return decodeURIComponent(text);
  } catch {
    return text;
  }
}

/** Returns what is wrong with a link, or nothing. */
function problem(file, address) {
  const [, kind, rest] = address.match(/^https:\/\/github\.com\/hatai\/hokuchi\/(blob\/main|tree\/main|pull|issues)(\/.*)$/) ?? [];
  if (kind === "pull" || kind === "issues") return /^\/\d+(?!\w)/.test(rest) ? undefined : `no number in "${address}"`;
  const link = rest ?? address;
  if (/^([a-z][a-z\d+.-]*:|\/\/)/i.test(link)) return;
  const [, path, anchor] = link.match(/^([^?#]*)[^#]*#?(.*)$/s).map(decode);
  // GitHub reads a path that starts with a slash from the root of the repository.
  const joined = path.startsWith("/") ? `.${path}` : posix.join(posix.dirname(file), path);
  const target = path ? posix.normalize(joined).replace(/(.)\/$/, "$1") : file;
  if (!paths.has(target)) return `no file "${target}"`;
  if (anchor && /\.mdx?$/.test(target) && !anchorsOf(target).has(anchor)) return `no heading "#${anchor}" in ${target}`;
}

const errors = files
  .filter((file) => /\.mdx?$/.test(file) && !/^\.(agents|claude)\//.test(file))
  .flatMap((file) =>
    proseLines(file).flatMap((line, index) => {
      const text = line.replace(/(`+)(?!`).*?(?<!`)\1(?!`)/g, "");
      const links = [
        ...text.matchAll(/\]\(\s*(<[^>]+>|[^)\s]+)/g),
        ...text.matchAll(/^ {0,3}\[(?!\^)[^\]]+\]:\s*(<[^>]+>|\S+)/g),
      ];
      return links
        .map(([, link]) => problem(file, link.replace(/^<|>$/g, "")))
        .filter(Boolean)
        .map((message) => `${file}:${index + 1}: ${message}`);
    }),
  );

if (errors.length > 0) {
  console.error(errors.join("\n"));
  process.exit(1);
}

// Keeps the instruction counts of `main` over time in the file history.jsonl of the branch bench-history.
// The page "Benchmarks" of the documentation reads it there.
// node scripts/bench-history.mjs count   counts the newest commits that the file does not have, and writes all to target/
// node scripts/bench-history.mjs push    commits the file in target/ to the branch
// Each line of the file is one commit of main, from the oldest to the newest.
import { execFileSync } from "node:child_process";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

const root = fileURLToPath(new URL("..", import.meta.url));
const branch = "bench-history";
const file = "history.jsonl";
const local = `${root}target/${file}`;
// Merges can come faster than this counts them, and then one run counts several.
const newest = 5;
const kept = 500;

const git = (...args) => execFileSync("git", args, { cwd: root, encoding: "utf8", maxBuffer: 64 * 1024 * 1024, stdio: ["ignore", "pipe", "pipe"] });
const linesOf = (text) => text.split("\n").filter(Boolean);
const textOf = (lines) => lines.map((line) => `${line}\n`).join("");

/** Returns the newest commit of the branch and the lines of its file, or no commit if the branch does not exist yet. */
function read() {
  const [parent] = git("ls-remote", "origin", `refs/heads/${branch}`).split("\t");
  if (!parent) return { parent: undefined, lines: [] };
  git("fetch", "--quiet", "origin", parent);
  return { parent, lines: linesOf(git("show", `${parent}:${file}`)) };
}

/**
 * Returns the lines to keep, in the order of the commits. A commit that failed before can be counted after a
 * newer one. An older run that was started again does not know the newest commits, so they stay at the end.
 */
function newestOf(lines) {
  const order = linesOf(git("log", "--first-parent", "--reverse", "--format=%H"));
  const position = (line) => order.indexOf(JSON.parse(line).commit) + 1 || order.length + 1;
  return lines.toSorted((a, b) => position(a) - position(b)).slice(-kept);
}

/**
 * Counts the newest commits that have no line yet, and writes all lines in the order of the commits.
 * It starts with the newest commit and writes after each one, so that a timeout loses only the older ones.
 */
async function countMissing(lines) {
  const { count } = await import("./bench-instructions.mjs");
  const { checkOutBase } = await import("./bench-base.mjs");
  const known = new Set(lines.map((line) => JSON.parse(line).commit));
  const log = linesOf(git("log", "--first-parent", `--max-count=${newest}`, "--format=%H%x09%cs%x09%s"));
  const all = [...lines];
  const write = () => writeFileSync(local, textOf(newestOf(all)));
  mkdirSync(`${root}target`, { recursive: true });
  write();
  for (const [index, [commit, date, title]] of log.map((line) => line.split("\t")).entries()) {
    if (known.has(commit)) continue;
    try {
      const counts = Object.fromEntries([...(await count(checkOutBase(commit)))].map(([key, [value]]) => [key, value]));
      all.push(JSON.stringify({ commit, date, title, counts }));
      write();
    } catch (error) {
      // An older commit may not work with the newest tools, or has no benchmarks that can be counted.
      console.warn(`Skipped ${commit}: ${error.message}`);
      if (index === 0) process.exitCode = 1;
    }
  }
  console.log(`Counted ${all.length - lines.length} commits`);
}

/** Commits the lines through the GitHub API, which needs no clone that can push. */
function push(parent, lines, message) {
  const api = (method, path, body) => {
    const args = ["api", "--method", method, `repos/${process.env.GITHUB_REPOSITORY}/git/${path}`, "--input", "-"];
    return JSON.parse(execFileSync("gh", args, { input: JSON.stringify(body), encoding: "utf8", stdio: ["pipe", "pipe", "inherit"] }));
  };
  const tree = api("POST", "trees", { tree: [{ path: file, mode: "100644", type: "blob", content: textOf(lines) }] });
  const { sha } = api("POST", "commits", { message, tree: tree.sha, parents: parent ? [parent] : [] });
  if (parent) api("PATCH", `refs/heads/${branch}`, { sha });
  else api("POST", "refs", { ref: `refs/heads/${branch}`, sha });
}

const [action] = process.argv.slice(2);
if (action === "count") {
  await countMissing(read().lines);
} else if (action === "push") {
  const { parent, lines: before } = read();
  // The branch can have newer lines than the file, if an older run was started again.
  const known = new Set(before.map((line) => JSON.parse(line).commit));
  const added = linesOf(readFileSync(local, "utf8")).filter((line) => !known.has(JSON.parse(line).commit));
  const names = added.map((line) => JSON.parse(line).commit.slice(0, 7));
  if (added.length > 0) push(parent, newestOf([...before, ...added]), `bench: count ${names.join(", ")}`);
  console.log(`Pushed the counts of ${added.length} commits`);
} else {
  throw new Error("usage: node scripts/bench-history.mjs count|push");
}

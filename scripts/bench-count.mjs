// Counts the instructions of each benchmark in both editions: node scripts/bench-count.mjs [rounds] [part of a name]
// With BENCH_BASE=origin/main it also counts the newest commit of main that this branch has, and fails if a benchmark
// needs more instructions than bench-limit.mjs allows.
import { execFileSync } from "node:child_process";
import { fileURLToPath } from "node:url";
import { checkOutBase } from "./bench-base.mjs";
import { count, editions } from "./bench-instructions.mjs";
import { LIMITS, acceptedIn, compareTwice } from "./bench-limit.mjs";

const root = fileURLToPath(new URL("..", import.meta.url));
const rounds = Number(process.argv[2] ?? 1);
if (!Number.isInteger(rounds) || rounds < 1) throw new Error("rounds must be a positive integer");
const filter = process.argv[3] ?? "";

const show = (value) => value?.toLocaleString("en-US", { maximumFractionDigits: 1 }) ?? "";

function printCounts(counts) {
  const cell = (values) => values === undefined ? "missing" : [...new Set([Math.min(...values), Math.max(...values)])].map(show).join(" to ");
  console.log(`Instructions for one iteration, ${rounds} ${rounds === 1 ? "run" : "runs"}\n\n| Benchmark | Rust | Blood |\n| --- | --- | --- |`);
  for (const name of [...new Set([...counts.keys()].map((key) => key.split(" ")[1]))].sort()) {
    console.log(`| ${name} | ${Object.keys(editions).map((edition) => cell(counts.get(`${edition} ${name}`))).join(" | ")} |`);
  }
}

/** Prints the difference to the newest commit that this branch has from `base`, and returns whether it is within the limits. */
async function compareWith(base, counts) {
  const git = (...args) => execFileSync("git", args, { cwd: root, encoding: "utf8" }).trim();
  const start = git("merge-base", base, "HEAD");
  const accepted = acceptedIn(git("log", "--format=%B", `${start}..HEAD`));
  // The rounds of one program have the same count.
  const first = (counts) => new Map([...counts].map(([key, [value]]) => [key, value]));
  // A new version of a compiler can refuse the old code.
  const hasNewTools = git("diff", "--name-only", start, "--", "mise.lock") !== "";
  const folder = checkOutBase(start);
  const before = first(await count(folder, { rounds, filter, canSkip: hasNewTools }));
  const isSkipped = (edition) => hasNewTools && ![...before.keys()].some((key) => key.startsWith(`${edition} `));
  const now = new Map([...first(counts)].filter(([key]) => !isSkipped(key.split(" ")[0])));
  const rows = await compareTwice(before, now, accepted, async () => {
    console.log("\nA Blood benchmark was too slow, so this counts Blood again without the new benchmarks.");
    return first(await count(root, { rounds, filter, like: folder }));
  });
  console.log(`\nCompared with ${start.slice(0, 7)}\n\n| Benchmark | Base | Now | Change | Result |\n| --- | --- | --- | --- | --- |`);
  for (const { key, base, now, change, result } of rows) {
    console.log(`| ${key} | ${show(base)} | ${show(now)} | ${change === undefined ? "" : `${change.toFixed(1)}%`} | ${result} |`);
  }
  const slow = rows.filter(({ failed }) => failed).map(({ key }) => key);
  if (slow.length === 0) return true;
  console.error(`
Too slow: ${slow.join(", ")}. The limit is ${LIMITS.rust}% more instructions in Rust and ${LIMITS.blood}% in Blood.
Make the code faster, or accept a result with its line in the message of a commit:
${slow.map((key) => `Slower: ${key}: REASON`).join("\n")}`);
  return false;
}

const counts = await count(root, { rounds, filter });
if (counts.size === 0) throw new Error(`no benchmark has ${filter} in its name`);
printCounts(counts);
const base = process.env.BENCH_BASE;
if (base && !(await compareWith(base, counts))) process.exitCode = 1;

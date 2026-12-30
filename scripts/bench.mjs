// Compares the speed of the two editions: node scripts/bench.mjs [rounds] [part of a name]
// With BENCH_BASE=origin/main it compares each edition with that commit instead.
// All build for this CPU with overflow checks. The runs alternate, so noise reaches all.
import { execFileSync } from "node:child_process";
import { existsSync, rmSync } from "node:fs";
import { cpus } from "node:os";
import { fileURLToPath } from "node:url";

const root = fileURLToPath(new URL("..", import.meta.url));
const rounds = Number(process.argv[2] ?? 10);
if (!Number.isInteger(rounds) || rounds < 1) throw new Error("rounds must be a positive integer");

const filter = process.argv[3];

const run = (command, args, cwd, env) =>
  execFileSync(command, args, { cwd, env: { ...process.env, ...env }, encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] });

const editions = {
  rust(root) {
    const env = { RUSTFLAGS: "-C target-cpu=native", CARGO_PROFILE_BENCH_OVERFLOW_CHECKS: "true", CARGO_TARGET_DIR: "target/bench" };
    const lines = run("cargo", ["bench", "--quiet", "--locked", "--bench", "hokuchi", "--", ...(filter ? [filter] : [])], root, env).split("\n").filter(Boolean);
    return lines.map((line) => line.split("\t")).map(([name, median]) => [name, Number(median)]);
  },
  blood(root) {
    const args = ["bench", "--json", "--samples", "5", "--min-ms", "20", ...(filter ? ["-k", filter] : [])];
    let output;
    try {
      output = run("blood", args, `${root}/blood`, { BLOOD_CPU: "native" });
    } catch (error) {
      // Blood reports a compile error in the JSON, which is unreadable in the default message.
      const report = /^\{/.test(error.stdout ?? "") ? JSON.parse(error.stdout) : {};
      if (report.error === "no_benchmarks") return [];
      console.error(report.diagnostics?.join("\n\n") ?? error);
      process.exit(1);
    }
    const report = JSON.parse(output);
    return report.benchmarks.map(({ name, stats }) => [name.replace("hokuchi.bench_", ""), stats.median_ns_per_iter]);
  },
};

// Each side has a title, an edition, and the folder with its code.
let pairs = [[["Rust", "rust", root], ["Blood", "blood", root]]];
const base = process.env.BENCH_BASE;
if (base) {
  const folder = `${root}target/bench-base`;
  const commit = run("git", ["rev-parse", "--verify", `${base}^{commit}`], root).trim();
  if (existsSync(`${folder}/.git`)) {
    run("git", ["checkout", "--detach", commit], folder);
  } else {
    // Without its own .git, a command in the folder would change this checkout.
    rmSync(folder, { recursive: true, force: true });
    run("git", ["worktree", "add", "--force", "--detach", folder, commit], root);
  }
  pairs = ["rust", "blood"].map((edition) => [["Base", edition, folder], ["Now", edition, root]]);
}

const results = new Map(pairs.flat().map((side) => [side, {}]));
for (let round = 0; round < rounds; round++) {
  const sides = [...results.keys()];
  for (const side of round % 2 ? sides.reverse() : sides) {
    for (const [name, median] of editions[side[1]](side[2])) (results.get(side)[name] ??= []).push(median);
  }
}

const summarize = (values) => {
  const sorted = values.toSorted((a, b) => a - b);
  return { median: sorted[Math.floor(sorted.length / 2)], min: sorted[0], max: sorted.at(-1) };
};
const show = ({ median, min, max }) => `${median.toFixed(2)} (${min.toFixed(2)} to ${max.toFixed(2)})`;

console.log(`${cpus()[0].model}, ${rounds} runs of each side, median ns per iteration (range)`);
for (const [left, right] of pairs) {
  const [leftNames, rightNames] = [left, right].map((side) => Object.keys(results.get(side)).sort());
  if (!base && leftNames.join() !== rightNames.join()) {
    throw new Error(`the editions have different benchmarks: ${leftNames} and ${rightNames}`);
  }
  if (rightNames.length === 0) throw new Error(`no benchmark has ${filter ?? ""} in its name`);

  if (base) console.log(`\n${right[1]}, base ${base}`);
  console.log(`\n| Benchmark | ${left[0]} | ${right[0]} | Result |\n| --- | --- | --- | --- |`);
  for (const name of rightNames) {
    if (!leftNames.includes(name)) {
      console.log(`| ${name} | none | ${show(summarize(results.get(right)[name]))} | New |`);
      continue;
    }
    const [a, b] = [left, right].map((side) => summarize(results.get(side)[name]));
    const overlap = a.min <= b.max && b.min <= a.max;
    const ratio = Math.max(a.median, b.median) / Math.min(a.median, b.median);
    const faster = a.median < b.median ? left[0] : right[0];
    const result = overlap ? "No measurable difference" : `${faster} is ${ratio.toFixed(2)} times as fast`;
    console.log(`| ${name} | ${show(a)} | ${show(b)} | ${result} |`);
  }
}

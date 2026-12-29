// Compares the speed of the two editions: node scripts/bench.mjs [rounds] [part of a name]
// Both build for this CPU with overflow checks. The runs alternate, so noise reaches both.
import { execFileSync } from "node:child_process";
import { cpus } from "node:os";
import { fileURLToPath } from "node:url";

const root = fileURLToPath(new URL("..", import.meta.url));
const rounds = Number(process.argv[2] ?? 10);
if (!Number.isInteger(rounds) || rounds < 1) throw new Error("rounds must be a positive integer");

const filter = process.argv[3];

const run = (command, args, cwd, env) =>
  execFileSync(command, args, { cwd, env: { ...process.env, ...env }, encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] });

const editions = {
  rust() {
    const env = { RUSTFLAGS: "-C target-cpu=native", CARGO_PROFILE_BENCH_OVERFLOW_CHECKS: "true", CARGO_TARGET_DIR: "target/bench" };
    const lines = run("cargo", ["bench", "--quiet", "--locked", "--bench", "raden", "--", ...(filter ? [filter] : [])], root, env).split("\n").filter(Boolean);
    if (lines.length === 0) throw new Error(`no benchmark has ${filter} in its name`);
    return lines.map((line) => line.split("\t")).map(([name, median]) => [name, Number(median)]);
  },
  blood() {
    const args = ["bench", "--json", "--samples", "5", "--min-ms", "20", ...(filter ? ["-k", filter] : [])];
    let output;
    try {
      output = run("blood", args, `${root}/blood`, { BLOOD_CPU: "native" });
    } catch (error) {
      // Blood reports a compile error in the JSON, which is unreadable in the default message.
      const diagnostics = /^\{/.test(error.stdout ?? "") ? JSON.parse(error.stdout).diagnostics : undefined;
      console.error(diagnostics?.join("\n\n") ?? error);
      process.exit(1);
    }
    const report = JSON.parse(output);
    return report.benchmarks.map(({ name, stats }) => [name.replace("raden.bench_", ""), stats.median_ns_per_iter]);
  },
};

const results = { rust: {}, blood: {} };
for (let round = 0; round < rounds; round++) {
  for (const edition of round % 2 ? ["blood", "rust"] : ["rust", "blood"]) {
    for (const [name, median] of editions[edition]()) (results[edition][name] ??= []).push(median);
  }
}

const names = Object.keys(results.rust).sort();
if (names.join() !== Object.keys(results.blood).sort().join()) {
  throw new Error(`the editions have different benchmarks: ${names} and ${Object.keys(results.blood)}`);
}

const summarize = (values) => {
  const sorted = values.toSorted((a, b) => a - b);
  return { median: sorted[Math.floor(sorted.length / 2)], min: sorted[0], max: sorted.at(-1) };
};
const show = ({ median, min, max }) => `${median.toFixed(2)} (${min.toFixed(2)} to ${max.toFixed(2)})`;

console.log(`${cpus()[0].model}, ${rounds} runs of each edition, median ns per iteration (range)\n`);
console.log("| Benchmark | Rust | Blood | Result |\n| --- | --- | --- | --- |");
for (const name of names) {
  const rust = summarize(results.rust[name]);
  const blood = summarize(results.blood[name]);
  const overlap = rust.min <= blood.max && blood.min <= rust.max;
  const ratio = Math.max(rust.median, blood.median) / Math.min(rust.median, blood.median);
  const faster = rust.median < blood.median ? "Rust" : "Blood";
  const result = overlap ? "No measurable difference" : `${faster} is ${ratio.toFixed(2)} times as fast`;
  console.log(`| ${name} | ${show(rust)} | ${show(blood)} | ${result} |`);
}

// Counts the instructions of each benchmark in both editions: node scripts/bench-count.mjs [rounds] [part of a name]
// With BENCH_BASE=origin/main it also counts the newest commit of main that this branch has, and fails if a benchmark
// needs more instructions than bench-limit.mjs allows.
// The time of a benchmark changes from run to run, but the same program runs the same instructions each
// time. Valgrind counts them. It needs Linux, and it runs the program on a CPU of its own making, so the
// CPU of the machine does not matter.
import { execFile, execFileSync } from "node:child_process";
import { copyFileSync, mkdirSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { availableParallelism } from "node:os";
import { fileURLToPath } from "node:url";
import { promisify } from "node:util";
import { checkOutBase } from "./bench-base.mjs";
import { LIMITS, acceptedIn, compare } from "./bench-limit.mjs";

if (process.platform !== "linux") {
  console.log("Skipped, because this needs Valgrind on Linux.");
  process.exit();
}

const root = fileURLToPath(new URL("..", import.meta.url));
const run = promisify(execFile);
const rounds = Number(process.argv[2] ?? 1);
if (!Number.isInteger(rounds) || rounds < 1) throw new Error("rounds must be a positive integer");
const filter = process.argv[3] ?? "";

// The difference between two runs leaves out the start of the program and the preparation of the benchmark.
const FEW = 1000;
const MANY = 2000;

// The flags of the user would change the result. Both editions build with overflow checks.
const { RUSTFLAGS, BLOOD_CPU, ...environment } = process.env;

const namesIn = (file, pattern) => [...readFileSync(file, "utf8").matchAll(pattern)].map(([, name]) => name);

// For each edition, a function that builds the benchmarks in the checkout `root`. It returns their names, and
// a function that gives the command for one benchmark with a number of iterations.
const editions = {
  async rust(root) {
    const { stdout } = await run("cargo", ["bench", "--quiet", "--locked", "--bench", "hokuchi", "--no-run", "--message-format=json"], {
      cwd: root,
      env: { ...environment, CARGO_TARGET_DIR: `${root}/target/bench-count`, CARGO_PROFILE_BENCH_OVERFLOW_CHECKS: "true" },
      maxBuffer: 64 * 1024 * 1024,
    });
    const lines = stdout.trim().split("\n");
    const program = lines.map((line) => JSON.parse(line).executable).findLast(Boolean);
    return {
      names: namesIn(`${root}/benches/hokuchi.rs`, /^ {4}bench\("(\w+)"/gm),
      command: (name, iterations) => [program, [name], { BENCH_ITERATIONS: `${iterations}` }],
    };
  },
  // `blood bench` always measures the time, so this builds a program from the package and its benchmarks.
  async blood(root) {
    const names = namesIn(`${root}/blood/bench_tests.blood`, /^pub fn bench_(\w+)\(/gm);
    const folder = `${root}/target/bench-count/blood`;
    rmSync(folder, { recursive: true, force: true });
    mkdirSync(folder, { recursive: true });
    for (const file of readdirSync(`${root}/blood`)) {
      if (/(?<!_tests)\.blood$/.test(file)) copyFileSync(`${root}/blood/${file}`, `${folder}/${file}`);
    }
    // Blood leaves out files that end with _tests.
    copyFileSync(`${root}/blood/bench_tests.blood`, `${folder}/benchmarks.blood`);
    writeFileSync(`${folder}/package.blood`, 'Package {\n    name: "hokuchi"\n    version: "0.0.0"\n    entry: "hokuchi.main"\n}\n');
    writeFileSync(
      `${folder}/count_main.blood`,
      `namespace hokuchi

pub fn main() fails { std.Malformed, std.Overflow } {
    provide { std.sys.Host } {
        let args = std.os.args()
        let iterations = std.num.parse_u64(args[1])?
        let config = std.perf.BenchConfig { warmup_batches: 0, samples: 1, fixed_batch_iters: .Some(iterations) }
        let b = std.perf.Bencher.with_config("", config)
        let result = match args[0] {
${names.map((name) => `            "${name}" => bench_${name}(mut b)`).join("\n")}
            _ => std.u64.MAX
        }
        assert result.black_box() < std.u64.MAX
    }
}
`,
    );
    const program = `${folder}/count`;
    await run("blood", ["build", "--release", "-o", program], { cwd: folder, env: environment });
    return { names, command: (name, iterations) => [program, [name, `${iterations}`], {}] };
  },
};

async function instructionsOf([program, args, env]) {
  const options = { env: { ...process.env, ...env } };
  const { stderr } = await run(
    "valgrind",
    ["--tool=cachegrind", "--cache-sim=no", "--cachegrind-out-file=/dev/null", program, ...args],
    options,
  );
  const [, count] = stderr.match(/I +refs: +([\d,]+)/) ?? [];
  if (!count) throw new Error(`Valgrind counted nothing for ${program} ${args.join(" ")}:\n${stderr}`);
  return Number(count.replaceAll(",", ""));
}

/**
 * Returns a map from "edition name" to the instructions of one iteration in each round. If `canSkip`, it
 * leaves out an edition that does not build.
 */
async function count(root, canSkip = false) {
  const builds = Object.entries(editions).map(async ([edition, build]) => {
    const { names, command } = await build(root).catch((error) => {
      if (!canSkip) throw error;
      console.warn(`The base does not build in ${edition} with the new tools, so nothing is compared there:\n${error.message}`);
      return { names: undefined };
    });
    if (names === undefined) return [];
    if (names.length === 0) throw new Error(`found no benchmark for ${edition}`);
    return names
      .filter((name) => name.includes(filter))
      .flatMap((name) => Array.from({ length: rounds }, () => ({ key: `${edition} ${name}`, few: command(name, FEW), many: command(name, MANY) })));
  });
  const jobs = (await Promise.all(builds)).flat();
  const results = new Map(jobs.map(({ key }) => [key, []]));
  const work = async () => {
    for (let job; (job = jobs.shift()); ) {
      const [few, many] = [await instructionsOf(job.few), await instructionsOf(job.many)];
      if (many <= few) throw new Error(`${job.key} did not run its iterations`);
      results.get(job.key).push((many - few) / (MANY - FEW));
    }
  };
  await Promise.all(Array.from({ length: availableParallelism() }, work));
  return results;
}

const show = (value) => value?.toLocaleString("en-US", { maximumFractionDigits: 1 }) ?? "";

function printCounts(counts) {
  const cell = (values = []) => [...new Set([Math.min(...values), Math.max(...values)])].map(show).join(" to ");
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
  const rows = compare(first(await count(checkOutBase(start), hasNewTools)), first(counts), accepted);
  console.log(`\nCompared with ${start.slice(0, 7)}\n\n| Benchmark | Base | Now | Change | Result |\n| --- | --- | --- | --- | --- |`);
  for (const { key, base, now, change, result } of rows) {
    console.log(`| ${key} | ${show(base)} | ${show(now)} | ${change === undefined ? "" : `${change.toFixed(1)}%`} | ${result} |`);
  }
  const slow = rows.filter(({ failed }) => failed).map(({ key }) => key);
  if (slow.length === 0) return true;
  console.error(`
Too slow: ${slow.join(", ")}. The limit is ${LIMITS.rust}% more instructions in Rust and ${LIMITS.blood}% in Blood.
Make the code faster, or accept the result with a line like this in the message of a commit:
Slower: ${slow[0]}: REASON`);
  return false;
}

const counts = await count(root);
if (counts.size === 0) throw new Error(`no benchmark has ${filter} in its name`);
printCounts(counts);
const base = process.env.BENCH_BASE;
if (base && !(await compareWith(base, counts))) process.exitCode = 1;

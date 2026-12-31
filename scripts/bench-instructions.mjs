// Counts the instructions of the benchmarks of both editions with Valgrind. bench-count.mjs and
// bench-history.mjs use this. The time of a benchmark changes from run to run, but the same program runs
// the same instructions each time. Valgrind runs the program on a CPU of its own making, so the CPU of the
// machine does not matter.
import { execFile } from "node:child_process";
import { copyFileSync, mkdirSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { availableParallelism } from "node:os";
import { promisify } from "node:util";

if (process.platform !== "linux") {
  console.log("Skipped, because this needs Valgrind on Linux.");
  process.exit();
}

const run = promisify(execFile);

// The difference between two runs leaves out the start of the program and the preparation of the benchmark.
const FEW = 1000;
const MANY = 2000;

// The flags of the user would change the result. Both editions build with overflow checks.
const { RUSTFLAGS, BLOOD_CPU, ...environment } = process.env;

const namesIn = (file, pattern) => [...readFileSync(file, "utf8").matchAll(pattern)].map(([, name]) => name);

const bloodNames = (root) => namesIn(`${root}/blood/bench_tests.blood`, /^pub fn bench_(\w+)\(/gm);

// For each edition, a function that builds the benchmarks in the checkout `root`. It returns their names, and
// a function that gives the command for one benchmark with a number of iterations.
export const editions = {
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
  async blood(root, like = root) {
    // Blood leaves out the code that nothing calls, so the names alone decide what the program has.
    const known = bloodNames(like);
    const names = bloodNames(root).filter((name) => known.includes(name));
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

/** Waits for all promises before it throws, because the folder can be used again only when all work has ended. */
async function all(promises) {
  const results = await Promise.allSettled(promises);
  const failed = results.find(({ status }) => status === "rejected");
  if (failed) throw failed.reason;
  return results.map(({ value }) => value);
}

/**
 * Returns a map from "edition name" to the instructions of one iteration in each round, for the checkout
 * `root`. With `canSkip`, it leaves out an edition that does not build. With `like`, it counts only Blood,
 * in a program without the benchmarks that the checkout `like` does not have.
 */
export async function count(root, { rounds = 1, filter = "", canSkip = false, like } = {}) {
  const counted = like === undefined ? Object.entries(editions) : [["blood", editions.blood]];
  const builds = counted.map(async ([edition, build]) => {
    const { names, command } = await build(root, like).catch((error) => {
      if (!canSkip) throw error;
      console.warn(`${root} does not build in ${edition} with the new tools, so its counts are missing:\n${error.message}`);
      return { names: undefined };
    });
    if (names === undefined) return [];
    if (names.length === 0) throw new Error(`found no benchmark for ${edition}`);
    return names
      .filter((name) => name.includes(filter))
      .flatMap((name) => Array.from({ length: rounds }, () => ({ key: `${edition} ${name}`, few: command(name, FEW), many: command(name, MANY) })));
  });
  const jobs = (await all(builds)).flat();
  const results = new Map(jobs.map(({ key }) => [key, []]));
  const work = async () => {
    for (let job; (job = jobs.shift()); ) {
      const [few, many] = [await instructionsOf(job.few), await instructionsOf(job.many)];
      if (many <= few) throw new Error(`${job.key} did not run its iterations`);
      results.get(job.key).push((many - few) / (MANY - FEW));
    }
  };
  await all(Array.from({ length: availableParallelism() }, work));
  return results;
}

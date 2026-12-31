// Finds input that the two editions answer differently, or that stops one of them.
// Usage: node scripts/fuzz-editions.mjs [rounds]
// The Rust tests named write_random_* write random cases with their answers, and the Blood tests for the
// shared cases read them. FUZZ_SEED selects other random cases, and each further round adds 1 to it.
import { execFileSync, spawnSync } from "node:child_process";
import { dirname } from "node:path";
import { cpSync, globSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";

process.chdir(new URL("..", import.meta.url).pathname);

const rounds = Number(process.argv[2] ?? 1);
const firstSeed = Number(process.env.FUZZ_SEED ?? 1);
if (!Number.isSafeInteger(firstSeed + rounds) || firstSeed < 0 || !(rounds > 0)) {
  throw new Error("FUZZ_SEED and the number of rounds must be whole numbers");
}

// Work on a copy, so that the cases in the repository stay as they are.
const dir = `${process.cwd()}/target/fuzz`;
rmSync(dir, { recursive: true, force: true });
// The packages of the workspace, and the folder that the tests for files send.
const members = ["workspace.blood", "blood", "blood-*", "examples", "tests/files"];
const sources = execFileSync("git", ["ls-files", "-z", "--cached", "--others", "--exclude-standard", ...members], { encoding: "utf8" });
for (const file of sources.split("\0").filter(Boolean)) cpSync(file, `${dir}/${file}`);

// The package and the name of the Blood test that reads each file of shared cases.
const testOf = new Map();
for (const file of globSync("{blood,blood-*}/*_tests.blood")) {
  for (const [test, name] of readFileSync(file, "utf8").matchAll(/^test "([^"]+)" \{$.*?^\}$/gms)) {
    for (const [, cases] of test.matchAll(/cases\/(\w+\.tsv)"/g)) testOf.set(cases, { directory: dirname(file), name });
  }
}

const lines = (file) => readFileSync(file, "utf8").split("\n").slice(0, -1);
const runBlood = (directory, names) => {
  const filters = names.flatMap((name) => ["-k", name]);
  const args = ["--json", "test", "--engine", "native", "--timeout", "60", ...filters];
  const { stdout, stderr, error } = spawnSync("blood", args, { cwd: `${dir}/${directory}`, encoding: "utf8", maxBuffer: 1 << 28 });
  if (error) throw error;
  let report;
  try {
    report = JSON.parse(stdout);
  } catch {
    throw new Error(`blood test printed no JSON report:\n${stdout}${stderr}`);
  }
  if (report.refused > 0 || !(report.executed >= names.length)) throw new Error(`Blood did not run the tests:\n${stdout}`);
  const failures = report.choices.filter(({ observation }) => observation?.stop !== "Complete");
  return new Map(failures.map(({ name, observation }) => [name.slice(name.indexOf(".") + 1), observation.detail]));
};

// A test stops at its first failure, so the shortest list of cases that fails ends with that input.
const findInput = (file) => {
  const { directory, name } = testOf.get(file);
  // An input that never ends takes the whole time limit in most of the runs, so say what goes on.
  console.error(`Looking for the input in cases/${file} that Blood fails for`);
  const shared = lines(`cases/${file}`);
  const random = lines(`${dir}/cases/${file}`);
  const fail = (count) => {
    writeFileSync(`${dir}/cases/${file}`, [...shared, ...random.slice(0, count)].map((line) => `${line}\n`).join(""));
    return runBlood(directory, [name]).get(name);
  };
  const sharedDetail = fail(0);
  if (sharedDetail !== undefined) return `cases/${file}: Blood fails for the shared cases already:\n${sharedDetail}`;
  let detail = fail(random.length);
  if (detail === undefined) return `cases/${file}: Blood failed, but not when it ran again`;
  let [passes, fails] = [0, random.length];
  while (fails - passes > 1) {
    const middle = Math.floor((passes + fails) / 2);
    const found = fail(middle);
    if (found === undefined) passes = middle;
    else [fails, detail] = [middle, found];
  }
  return `cases/${file}: Blood fails for this line, which has the answer of Rust:\n${random[fails - 1]}\n${detail}`;
};

for (let seed = firstSeed; seed < firstSeed + rounds; seed += 1) {
  console.log(`Seed ${seed}`);
  const failed = () => {
    console.error(`To repeat this, run: FUZZ_SEED=${seed} mise run test:fuzz`);
    process.exit(1);
  };

  rmSync(`${dir}/cases`, { recursive: true, force: true });
  cpSync("cases", `${dir}/cases`, { recursive: true });
  // The tests print the input if Rust panics.
  const rust = spawnSync("cargo", ["test", "--quiet", "--locked", "--tests", "--", "--ignored", "write_random"], {
    env: { ...process.env, FUZZ_CASES: `${dir}/cases`, FUZZ_SEED: String(seed) },
    encoding: "utf8",
    maxBuffer: 1 << 28,
  });
  if (rust.status !== 0) {
    console.error(rust.stdout + rust.stderr);
    failed();
  }

  const files = readdirSync("cases").filter((file) => !readFileSync(`cases/${file}`).equals(readFileSync(`${dir}/cases/${file}`)));
  for (const file of files) if (!testOf.has(file)) throw new Error(`no Blood test reads cases/${file}`);
  if (files.length === 0) throw new Error("the Rust tests wrote no cases");
  const packages = Map.groupBy(files, (file) => testOf.get(file).directory);
  let hasFailed = false;
  for (const [directory, itsFiles] of packages) {
    const failures = runBlood(directory, [...new Set(itsFiles.map((file) => testOf.get(file).name))]);
    for (const file of itsFiles) if (failures.has(testOf.get(file).name)) console.error(findInput(file));
    hasFailed ||= failures.size > 0;
  }
  if (hasFailed) failed();
  console.log(`Both editions agree on ${files.length} files of random cases`);
}

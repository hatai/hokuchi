// Runs the Blood tests and writes target/blood/junit.xml, because `blood test` has no JUnit output.
// Usage: node scripts/test-blood.mjs [package directory] [report file]
import { spawnSync } from "node:child_process";
import { existsSync, mkdirSync, rmSync, writeFileSync } from "node:fs";
import { dirname, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = fileURLToPath(new URL("..", import.meta.url));
const dir = resolve(process.argv[2] ?? `${root}/blood`);
const reportFile = resolve(process.argv[3] ?? `${root}/target/blood/junit.xml`);

// A report from an earlier run must not be uploaded as the result of this one.
rmSync(reportFile, { force: true });

// Only --slowest prints the time of each test, so ask for more tests than there are.
const { stdout, status, error } = spawnSync("blood", ["--json", "test", "--engine", "native", "--slowest", "1000000", "--show-output"], {
  cwd: dir,
  encoding: "utf8",
  maxBuffer: 64 * 1024 * 1024,
  stdio: ["ignore", "pipe", "inherit"],
});
if (error) throw error;

let report;
try {
  report = JSON.parse(stdout);
} catch {
  console.error(stdout);
  console.error(`blood test printed no JSON report (exit ${status})`);
  process.exit(status || 1);
}
if (!Array.isArray(report.choices)) {
  console.error(stdout);
  process.exit(status || 1);
}

const escape = (text) =>
  text
    // XML 1.0 forbids these characters even when they are escaped.
    .replace(/[^\t\n\r\u0020-\uD7FF\uE000-\uFFFD\u{10000}-\u{10FFFF}]/gu, "\uFFFD")
    .replace(/[&<>"\n]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "\n": "&#10;" })[c]);

// The paths start at the directory of workspace.blood, or at the package if there is no workspace.
const sourceFile = (path) => {
  const file = [root, dir].map((base) => resolve(base, path)).find((candidate) => existsSync(candidate));
  if (!file) throw new Error(`blood test reported a file that does not exist: ${path}`);
  return relative(root, file);
};

// Nextest has the same limit for the Rust tests. A test that waits until a time is over, although it expects something
// earlier, still passes. Only its time shows the mistake.
const maxTime = 8_000;

const times = new Map(report.slowest?.map((test) => [test.name, test.elapsed_ms]));

const cases = report.choices.map(({ name, path, refusal, cached, observation }) => {
  const dot = name.indexOf(".");
  const output = [observation?.stdout, observation?.stderr].filter(Boolean).join("\n");
  let outcome = "passed";
  let detail = "";
  if (refusal) [outcome, detail] = ["error", refusal];
  else if (cached) outcome = "cached";
  else if (observation?.stop !== "Complete")
    [outcome, detail] = ["failure", observation?.detail || `stopped: ${observation?.stop ?? "no result"}`];
  else if (times.get(name) > maxTime) [outcome, detail] = ["failure", `took ${times.get(name)} ms, and ${maxTime} ms are the limit`];
  return {
    name: name.slice(dot + 1),
    classname: `blood::${name.slice(0, Math.max(dot, 0))}`,
    file: sourceFile(path),
    outcome,
    detail,
    output,
    rerun: observation?.rerun,
    ms: times.get(name),
  };
});

for (const { name, outcome, detail, output, rerun, ms } of cases) {
  console.log(`${outcome.padEnd(7)} ${name}${ms >= 1_000 ? ` (${ms} ms)` : ""}`);
  // A slow test can say what took so long.
  if (outcome === "passed" && ms >= 1_000 && output) console.log(output.trimEnd());
  if (outcome === "failure" || outcome === "error") {
    for (const text of [detail, output, rerun && `rerun: ${rerun}`]) if (text) console.log(text.trimEnd());
  }
}
// A refusal without a test, such as a syntax error, stops the whole run.
const tests = new Set(report.choices.map(({ name }) => name));
for (const { name, why } of report.refusals) if (!tests.has(name)) console.log(`error   ${name}\n${why.trimEnd()}`);
console.log(`${report.passed} passed, ${report.failed} failed, ${report.refused} refused, ${report.cached} cached`);

// A cached verdict is not a run, so it says nothing about flakiness.
const ran = cases.filter(({ outcome }) => outcome !== "cached");
if (ran.length > 0) {
  const count = (outcome) => ran.filter((test) => test.outcome === outcome).length;
  const totals = `tests="${ran.length}" failures="${count("failure")}" errors="${count("error")}"`;
  const timestamp = new Date().toISOString();
  const body = ran.map(({ name, classname, file, outcome, detail, ms }) => {
    const time = ms === undefined ? "" : ` time="${ms / 1000}"`;
    const open = `    <testcase name="${escape(name)}" classname="${escape(classname)}" file="${escape(file)}" timestamp="${timestamp}"${time}`;
    if (outcome === "passed") return `${open}/>`;
    const message = escape(detail.split("\n")[0]);
    return `${open}>\n      <${outcome} message="${message}">${escape(detail)}</${outcome}>\n    </testcase>`;
  });
  const xml = [
    '<?xml version="1.0" encoding="UTF-8"?>',
    `<testsuites name="blood" ${totals}>`,
    `  <testsuite name="blood" ${totals} timestamp="${timestamp}">`,
    ...body,
    "  </testsuite>",
    "</testsuites>",
    "",
  ].join("\n");
  mkdirSync(dirname(reportFile), { recursive: true });
  writeFileSync(reportFile, xml);
}

// `blood test --timeout` would hide how long a slow test takes, so `blood test` does not know the limit.
if (cases.some(({ outcome }) => outcome === "failure")) process.exit(status || 1);
process.exit(status ?? 1);

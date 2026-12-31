// Fails when a program in integrations/ does not build, or gives other answers than its cases.tsv says.
// These programs use hokuchi together with other libraries. Each one is a workspace of its own.
import { cpSync, existsSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { checkCases, report, run } from "./examples.mjs";

process.chdir(new URL("..", import.meta.url).pathname);

/**
 * Builds a Blood program and returns its path. A program must be in the same workspace as hokuchi. The one of
 * this repository has no other packages, so that its commands need no download. This makes another one.
 * `blood pkg lock` takes official packages from the tag of the installed toolchain, so their version is fixed.
 */
function buildBlood(folder) {
  const workspace = `target/blood-${folder.replace("/", "-")}`;
  rmSync(workspace, { recursive: true, force: true });
  cpSync("blood", `${workspace}/blood`, { recursive: true, filter: (path) => !path.endsWith("_tests.blood") });
  cpSync(folder, `${workspace}/app`, { recursive: true });
  writeFileSync(`${workspace}/workspace.blood`, 'Workspace {\n    members: ["app", "blood"]\n}\n');
  run("blood", ["pkg", "lock"], workspace);
  run("blood", ["check"], workspace);
  run("blood", ["build", "--dev", "-o", "../program"], `${workspace}/app`);
  return `${workspace}/program`;
}

// With names as arguments, it checks only these programs.
for (const name of process.argv.length > 2 ? process.argv.slice(2) : readdirSync("integrations")) {
  const folder = `integrations/${name}`;
  if (existsSync(`${folder}/package.blood`)) {
    await checkCases(folder, "blood", [buildBlood(folder), []]);
    continue;
  }
  run("cargo", ["fmt", "--check"], folder);
  run("cargo", ["clippy", "--quiet", "--locked", "--", "-D", "warnings"], folder);
  const messages = run("cargo", ["build", "--quiet", "--locked", "--message-format=json"], folder, "pipe");
  const lines = messages.trim().split("\n");
  const program = lines.map((line) => JSON.parse(line).executable).findLast(Boolean);
  await checkCases(folder, "rust", [program, []]);
}
report();

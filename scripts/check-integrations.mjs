// Fails when a program in integrations/ does not build, or gives other answers than its cases.tsv says.
// These programs use hokuchi together with other libraries. Each one is a Cargo workspace of its own.
import { readdirSync } from "node:fs";
import { checkCases, report, run } from "./examples.mjs";

process.chdir(new URL("..", import.meta.url).pathname);

for (const name of readdirSync("integrations")) {
  const folder = `integrations/${name}`;
  run("cargo", ["fmt", "--check"], folder);
  run("cargo", ["clippy", "--quiet", "--locked", "--", "-D", "warnings"], folder);
  const messages = run("cargo", ["build", "--quiet", "--locked", "--message-format=json"], folder, "pipe");
  const lines = messages.trim().split("\n");
  const program = lines.map((line) => JSON.parse(line).executable).findLast(Boolean);
  await checkCases(folder, "rust", [program, []]);
}
report();

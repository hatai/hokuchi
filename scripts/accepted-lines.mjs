// Prints the lines with accepted Blood mutants in the files that changed since a commit, as targets for
// scripts/pathogen.sh: `node scripts/accepted-lines.mjs COMMIT`. This includes the mutants that only the
// commit accepts, because Pathogen drops an entry when the code around its line changes.
import { execFileSync } from "node:child_process";
import { existsSync, readFileSync } from "node:fs";

process.chdir(`${import.meta.dirname}/..`);
const path = "pathogen-accepted.json";
const before = execFileSync("git", ["show", `${process.argv[2]}:${path}`], { encoding: "utf8" });
const accepted = [before, readFileSync(path, "utf8")].flatMap((text) => JSON.parse(text).accepted);
const diff = ["diff", "--name-only", process.argv[2], "--", "blood"];
const changed = execFileSync("git", diff, { encoding: "utf8" }).split("\n");

const targets = new Set();
for (const file of changed.filter((file) => file !== "" && existsSync(file))) {
  const texts = new Set(accepted.filter((entry) => entry.file === file).map((entry) => entry.before));
  for (const [index, line] of readFileSync(file, "utf8").split("\n").entries()) {
    if (texts.has(line.trim())) targets.add(`${file.replace("blood/", "")}:${index + 1}`);
  }
}
console.log([...targets].join("\n"));

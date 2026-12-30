// Fails if an entry of pathogen-accepted.json accepts no mutant. Pathogen forgets an entry when the function
// around its line changes, and says so only after it has tested all the other mutants.
import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";

const show = ({ file, before, reason }) => `${file}: ${before} (${reason})`;

// Returns the entries that no line in the output of `pathogen --list` belongs to.
export const staleIn = (list, accepted, lineOf) => {
  const found = new Map();
  for (const [, file, line, reason] of list.matchAll(/^(\S+?):(\d+):\d+ .*\(ignored: accepted: (.*)\)$/gm)) {
    const entry = show({ file, before: lineOf(file, Number(line)), reason });
    found.set(entry, (found.get(entry) ?? 0) + 1);
  }
  return accepted.map(show).filter((entry) => {
    const count = found.get(entry) ?? 0;
    found.set(entry, count - 1);
    return count < 1;
  });
};

if (import.meta.main) {
  process.chdir(`${import.meta.dirname}/..`);
  const list = execFileSync("sh", ["scripts/pathogen.sh", "--list"], { encoding: "utf8", maxBuffer: 1 << 28 });
  const { accepted } = JSON.parse(readFileSync("pathogen-accepted.json", "utf8"));
  const stale = staleIn(list, accepted, (file, line) => readFileSync(file, "utf8").split("\n")[line - 1].trim());
  if (stale.length > 0) {
    console.error(`The code around these mutants in pathogen-accepted.json has changed:\n${stale.join("\n")}`);
    console.error('Accept each one again with: sh scripts/pathogen.sh FILE:LINE --accept "REASON"');
    console.error("Accepting one deletes all the others here from the file, so note them first.");
    process.exit(1);
  }
  console.log(`All ${accepted.length} accepted mutants still exist`);
}

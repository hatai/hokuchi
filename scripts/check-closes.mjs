// Fails when a test of the Blood edition asserts the number of closes after a wait for the client. The wait opens a
// poller when the client has no data yet, and closing that poller counts as a close, so the number depends on when
// the data of the server arrives. CI makes it arrive late, as scripts/ci-sockets.sh shows.
import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";

// Reads what the client has, and waits when nothing is there yet.
const WAIT = /\b(take_until|take|pause)\(/;
const CLOSES = /\bcloses\.load\(/;
// Keeps the number of closes, to compare with it later.
const KEEPS = /\w+\s*=\s*(send_and_count\(|([\w.]+\.)?closes\.load\()/;

/** Returns the lines at which a test asserts the number of closes after a wait since it kept the number. */
export const closesAfterWaitIn = (source) => {
  const errors = [];
  // The wait since the count was kept, if any.
  let waited = "";
  source.split("\n").forEach((line, index) => {
    // A line at the margin starts another function, test or layer.
    if (/^\S/.test(line)) waited = "";
    const wait = line.match(WAIT);
    const closes = line.search(CLOSES);
    // The assert is wrong when a wait came before its read of the number, on this line or an earlier one.
    if (closes >= 0 && (waited || (wait && wait.index < closes)) && /\bassert\b/.test(line.slice(0, closes))) {
      errors.push({ line: index + 1, wait: wait && wait.index < closes ? wait[1] : waited });
    }
    if (KEEPS.test(line)) waited = "";
    else if (wait) waited = wait[1];
  });
  return errors;
};

if (import.meta.main) {
  process.chdir(`${import.meta.dirname}/..`);
  const files = execFileSync("git", ["ls-files", "-z", "--cached", "--others", "--exclude-standard"], { encoding: "utf8" })
    .split("\0")
    .filter((file) => /_tests\.blood$/.test(file) && !/^\.(agents|claude)\//.test(file));
  const errors = files.flatMap((file) =>
    closesAfterWaitIn(readFileSync(file, "utf8")).map(
      ({ line, wait }) =>
        `${file}:${line}: an assert on closes after ${wait}(, which can open and close a poller when the client has no data yet. Assert before it, or keep the count again after it`,
    ),
  );
  if (errors.length > 0) {
    console.error(errors.join("\n"));
    process.exit(1);
  }
  console.log(`No assert on closes after a wait in ${files.length} test files`);
}

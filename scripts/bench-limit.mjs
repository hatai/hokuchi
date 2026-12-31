// Decides whether a change makes a benchmark too slow. bench-count.mjs gives it the counts.

/**
 * How many percent more instructions a change may need. A change in other code also moves a count, because
 * the compiler then arranges the program in another way: over 12 commits, by up to 3% in Rust, and by up
 * to 7% in Blood except for one benchmark.
 */
export const LIMITS = { rust: 5, blood: 10 };

/** Finds the lines `Slower: EDITION BENCHMARK: REASON` in commit messages. Returns a map from "EDITION BENCHMARK" to the reason. */
export function acceptedIn(messages) {
  const accepted = new Map();
  for (const [line, rest] of messages.matchAll(/^Slower:(.*)$/gm)) {
    const [, edition, name, reason] = rest.match(/^ (\w+) (\w+): *(\S.*)$/) ?? [];
    if (!Object.hasOwn(LIMITS, edition ?? "")) throw new Error(`write "Slower: rust BENCHMARK: REASON" or "Slower: blood BENCHMARK: REASON" instead of "${line}"`);
    accepted.set(`${edition} ${name}`, reason);
  }
  return accepted;
}

/** Compares two maps from "EDITION BENCHMARK" to a count. Returns a row for each benchmark, by name. */
export function compare(before, after, accepted) {
  return [...new Set([...before.keys(), ...after.keys()])].sort().map((key) => {
    const [base, now] = [before.get(key), after.get(key)];
    if (base === undefined) return { key, base, now, result: "New" };
    if (now === undefined) return { key, base, now, result: "Removed" };
    const change = ((now - base) * 100) / base;
    const slower = change > LIMITS[key.split(" ")[0]];
    if (!slower) return { key, base, now, change, result: "" };
    const reason = accepted.get(key);
    return { key, base, now, change, result: reason ? `Accepted: ${reason}` : "Too slow", failed: !reason };
  });
}

/**
 * Compares like `compare`. In Blood, a new benchmark alone can raise the count of another one, because the
 * compiler then arranges the program in another way. So if a Blood benchmark is too slow, the counts of
 * `countOldBlood` replace those of Blood. It counts a program without the new benchmarks.
 */
export async function compareTwice(before, after, accepted, countOldBlood) {
  const rows = compare(before, after, accepted);
  if (!rows.some(({ key, failed }) => failed && key.startsWith("blood "))) return rows;
  return compare(before, new Map([...after, ...(await countOldBlood())]), accepted);
}

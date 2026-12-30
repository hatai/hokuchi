// The order and the number of the lines of history.jsonl, which bench-history.mjs writes.
const kept = 500;

/** Returns the commit of a line of history.jsonl. */
export const commitOf = (line) => JSON.parse(line).commit;

/**
 * Adds the lines of other commits to the lines of a history, and returns the newest ones to keep. `order` has the
 * commits of `main` from the oldest to the newest. A commit that failed before can be counted after a newer one.
 * An older run that was started again does not know the newest commits, so they stay at the end.
 */
export function merge(lines, others, order) {
  const known = new Set(lines.map(commitOf));
  const added = others.filter((line) => !known.has(commitOf(line)));
  const position = (line) => order.indexOf(commitOf(line)) + 1 || order.length + 1;
  return { added, lines: [...lines, ...added].toSorted((a, b) => position(a) - position(b)).slice(-kept) };
}

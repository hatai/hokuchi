// Tests how scripts/bench-history.mjs adds new counts to the history.
import assert from "node:assert/strict";
import { test } from "node:test";
import { commitOf, merge } from "./bench-lines.mjs";

const lines = (...commits) => commits.map((commit) => JSON.stringify({ commit }));
const merged = (...input) => merge(...input).lines.map(commitOf);

test("adds a commit that failed before in the order of main", () => {
  assert.deepEqual(merged(lines("a", "c"), lines("b"), ["a", "b", "c"]), ["a", "b", "c"]);
});

test("an older run that was started again keeps the newer lines at the end", () => {
  assert.deepEqual(merged(lines("a", "c", "d"), lines("a", "b"), ["a", "b"]), ["a", "b", "c", "d"]);
});

test("keeps the first line of a commit and reports only new lines", () => {
  const first = JSON.stringify({ commit: "a", counts: 1 });
  const again = JSON.stringify({ commit: "a", counts: 2 });
  assert.deepEqual(merge([first], [again, ...lines("b")], ["a", "b"]), { added: lines("b"), lines: [first, ...lines("b")] });
});

test("starts a history that does not exist yet", () => {
  assert.deepEqual(merged([], lines("b", "a"), ["a", "b"]), ["a", "b"]);
});

test("keeps the newest 500 commits", () => {
  const order = Array.from({ length: 501 }, (_, index) => `${index}`);
  assert.deepEqual(merged(lines(...order.slice(0, 500)), lines("500"), order), order.slice(1));
});

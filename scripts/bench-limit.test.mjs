// Tests scripts/bench-limit.mjs.
import assert from "node:assert/strict";
import { test } from "node:test";
import { acceptedIn, compare, compareTwice } from "./bench-limit.mjs";

const results = (before, after, messages = "") =>
  Object.fromEntries(
    compare(new Map(Object.entries(before)), new Map(Object.entries(after)), acceptedIn(messages)).map(({ key, result, failed }) => [
      key,
      failed ? `FAILED ${result}` : result,
    ]),
  );

test("a benchmark fails above the limit of its edition", () => {
  const before = { "rust a": 100, "rust b": 100, "blood a": 100, "blood b": 100 };
  assert.deepEqual(results(before, { "rust a": 105, "rust b": 106, "blood a": 110, "blood b": 111 }), {
    "blood a": "",
    "blood b": "FAILED Too slow",
    "rust a": "",
    "rust b": "FAILED Too slow",
  });
});

test("a faster, a new and a removed benchmark pass", () => {
  assert.deepEqual(results({ "rust a": 100, "rust b": 100 }, { "rust a": 10, "rust c": 100 }), { "rust a": "", "rust b": "Removed", "rust c": "New" });
});

test("a commit message accepts one benchmark of one edition", () => {
  const messages = "feat: x\n\nMore.\n\nSlower: rust a: checks each byte\nCo-Authored-By: B\n";
  assert.deepEqual(results({ "rust a": 100, "blood a": 100, "rust ab": 100 }, { "rust a": 200, "blood a": 200, "rust ab": 200 }, messages), {
    "blood a": "FAILED Too slow",
    "rust a": "Accepted: checks each byte",
    "rust ab": "FAILED Too slow",
  });
});

test("a line without an edition or a reason is an error", () => {
  for (const line of ["Slower: a: reason", "Slower: go a: reason", "Slower: constructor a: reason", "Slower: rust a", "Slower: rust a:", "Slower: rust a: "]) {
    assert.throws(() => acceptedIn(`fix: x\n\n${line}\n`), /instead of/, line);
  }
});

test("a slow Blood benchmark counts again without the new ones, and a slow Rust one does not", async () => {
  const before = new Map([["blood a", 100], ["rust a", 100]]);
  const failed = async (after, again) =>
    (await compareTwice(before, new Map(after), new Map(), async () => new Map([["blood a", again]]))).filter(({ failed }) => failed).map(({ key }) => key);
  assert.deepEqual(await failed([["blood a", 120], ["blood new", 5], ["rust a", 100]], 100), []);
  assert.deepEqual(await failed([["blood a", 120], ["blood new", 5], ["rust a", 100]], 120), ["blood a"]);
  assert.deepEqual(await failed([["blood a", 100], ["blood new", 5], ["rust a", 120]], 100), ["rust a"]);
});

test("a new benchmark keeps its count", async () => {
  const rows = await compareTwice(new Map([["blood a", 100]]), new Map([["blood a", 120], ["blood new", 5]]), new Map(), async () => new Map([["blood a", 100]]));
  assert.deepEqual(rows.map(({ key, now, result }) => [key, now, result]), [["blood a", 100, ""], ["blood new", 5, "New"]]);
});

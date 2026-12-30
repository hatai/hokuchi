// Tests scripts/check-accepted.mjs.
import assert from "node:assert/strict";
import { test } from "node:test";
import { staleIn } from "./check-accepted.mjs";

const code = ["total += 1", "total += 1", "size: 0,"];
const entry = (line, reason) => ({ file: "blood/a.blood", before: code[line - 1], reason });
const stale = (list, accepted) => staleIn(list, accepted, (_, line) => code[line - 1]);

test("an accepted mutant in the list still counts", () => {
  const list = `blood/a.blood:1:21 AssignmentOperator += -> -=
blood/a.blood:1:24 IntegerLiteral 1 -> 2 (ignored: accepted: Any step (also 2) is right.)
`;
  assert.deepEqual(stale(list, [entry(1, "Any step (also 2) is right.")]), []);
});

test("an entry without a mutant is stale", () => {
  const list = "blood/a.blood:3:7 IntegerLiteral 0 -> 1\n";
  assert.deepEqual(stale(list, [entry(3, "No effect.")]), ["blood/a.blood: size: 0, (No effect.)"]);
});

test("each of two equal entries needs its own mutant", () => {
  const list = "blood/a.blood:2:24 IntegerLiteral 1 -> 2 (ignored: accepted: No effect.)\n";
  assert.equal(stale(list, [entry(1, "No effect."), entry(2, "No effect.")]).length, 1);
});

// Tests scripts/check-closes.mjs.
import assert from "node:assert/strict";
import { test } from "node:test";
import { closesAfterWaitIn } from "./check-closes.mjs";

const check = (lines) => closesAfterWaitIn(lines.join("\n")).map(({ line, wait }) => [line, wait]);

const KEPT = "    let closes = probe.closes.load(.Acquire)";
const ASSERT = "    assert probe.closes.load(.Acquire) == closes + 1";

test("an assert on closes right after the count passes", () => {
  assert.deepEqual(check([KEPT, "    event_loop.turn(app, inbox)?", ASSERT]), []);
});

test("an assert on closes after a wait fails", () => {
  assert.deepEqual(check([KEPT, "    assert take_until(client, \"Hello\")?.ends_with(\"Hello\")", ASSERT]), [[3, "take_until"]]);
  assert.deepEqual(check([KEPT, "    take(client, mut answer)?", ASSERT]), [[3, "take"]]);
  assert.deepEqual(check([KEPT, "    pause(1_000_000)?", ASSERT]), [[3, "pause"]]);
});

test("a wait in the assert before the read of closes fails too", () => {
  assert.deepEqual(
    check([KEPT, "    assert take_until(client, \"Hello\")?.ends_with(\"Hello\") && probe.closes.load(.Acquire) == closes + 1"]),
    [[2, "take_until"]],
  );
});

test("a wait after the read of closes in the assert passes, but the next assert fails", () => {
  const both = "    assert probe.closes.load(.Acquire) == closes + 1 && take_until(client, \"Hello\")?.ends_with(\"Hello\")";
  assert.deepEqual(check([KEPT, both]), []);
  assert.deepEqual(check([KEPT, both, ASSERT]), [[3, "take_until"]]);
});

test("a count kept after the wait passes", () => {
  assert.deepEqual(check([KEPT, "    let answer = take_until(client, \"Hello\")?", "    closes = send_and_count(client, HELLO, probe)?", ASSERT]), []);
  assert.deepEqual(check(["    take(client, mut answer)?", KEPT, ASSERT]), []);
});

test("a new function starts without a wait", () => {
  assert.deepEqual(check([KEPT, "    take(client, mut answer)?", "}", "", "fn check_close(probe: Probe) {", ASSERT]), []);
});

test("a wait without an assert on closes after it passes", () => {
  assert.deepEqual(check([KEPT, "    let answer = take_until(client, \"Hello\")?", "    assert answer.ends_with(\"Hello\")"]), []);
});

test("an assert on closes without a count, after a wait, fails", () => {
  assert.deepEqual(check(["fn check_close(probe: Probe) {", "    take(client, mut answer)?", "    assert probe.closes.load(.Acquire) == 1"]), [[3, "take"]]);
});

test("only a wait for the client counts, and a read that is no assert passes", () => {
  assert.deepEqual(check([KEPT, "    event_loop.take_file(move answer, app)", "    let answer = receive_all(client)?", ASSERT]), []);
  assert.deepEqual(check(["    take(client, mut answer)?", "    probe.closes.load(.Acquire)"]), []);
});

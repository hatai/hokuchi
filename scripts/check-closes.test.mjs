// Tests scripts/check-closes.mjs.
import assert from "node:assert/strict";
import { test } from "node:test";
import { closesAfterWaitIn } from "./check-closes.mjs";

const check = (lines) => closesAfterWaitIn(lines.join("\n")).map(({ line, wait }) => [line, wait]);

const KEPT = "    let closes = probe.closes.load(.Acquire)";
const READ = "    assert probe.closes.load(.Acquire) == closes + 1";

test("a read of closes right after the count passes", () => {
  assert.deepEqual(check([KEPT, "    event_loop.turn(app, inbox)?", READ]), []);
});

test("a read of closes after a wait fails", () => {
  assert.deepEqual(check([KEPT, '    let answer = take_until(client, "Hello")?', READ]), [[3, "take_until"]]);
  assert.deepEqual(check([KEPT, "    take(client, mut answer)?", READ]), [[3, "take"]]);
  assert.deepEqual(check([KEPT, "    pause(1_000_000)?", READ]), [[3, "pause"]]);
});

test("a wait before the read on the same line fails too", () => {
  assert.deepEqual(
    check([KEPT, '    assert take_until(client, "Hello")?.ends_with("Hello") && probe.closes.load(.Acquire) == closes + 1']),
    [[2, "take_until"]],
  );
  assert.deepEqual(check([KEPT, '    assert take_until(client, "Hello")?.ends_with("Hello") &&', "        probe.closes.load(.Acquire) == closes + 1"]), [
    [3, "take_until"],
  ]);
});

test("a wait after the read on the same line passes, but the next read fails", () => {
  const both = '    assert probe.closes.load(.Acquire) == closes + 1 && take_until(client, "Hello")?.ends_with("Hello")';
  assert.deepEqual(check([KEPT, both]), []);
  assert.deepEqual(check([KEPT, both, READ]), [[3, "take_until"]]);
});

test("a count kept after the wait passes", () => {
  assert.deepEqual(check([KEPT, '    let answer = take_until(client, "Hello")?', "    closes = send_and_count(client, HELLO, probe)?", READ]), []);
  assert.deepEqual(check(["    take(client, mut answer)?", KEPT, READ]), []);
});

test("a new function starts without a wait", () => {
  assert.deepEqual(check([KEPT, "    take(client, mut answer)?", "}", "", "fn check_close(probe: Probe) {", READ]), []);
});

test("a wait without a read of closes after it passes", () => {
  assert.deepEqual(check([KEPT, '    let answer = take_until(client, "Hello")?', '    assert answer.ends_with("Hello")']), []);
});

test("a read of closes without a count, after a wait, fails", () => {
  assert.deepEqual(check(["fn check_close(probe: Probe) {", "    take(client, mut answer)?", "    assert probe.closes.load(.Acquire) == 1"]), [[3, "take"]]);
});

test("a comparison kept in a name is no count", () => {
  assert.deepEqual(check([KEPT, "    take(client, mut answer)?", "    let same = probe.closes.load(.Acquire) == closes + 1", "    assert same"]), [[3, "take"]]);
});

test("only a wait for the client counts", () => {
  assert.deepEqual(check([KEPT, "    event_loop.take_file(move answer, app)", "    let answer = receive_all(client)?", READ]), []);
});

test("a comment is not code", () => {
  assert.deepEqual(check([KEPT, "    // take( what the client has", READ]), []);
  assert.deepEqual(check(["    take(client, mut answer)?", "    closes = send_and_count(client, HELLO, probe)? // again", READ]), []);
});

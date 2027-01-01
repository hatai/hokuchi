// Fails when an app in examples/ does not build, or gives other answers than its cases.tsv says.
// Usage: node scripts/check-examples.mjs [rust | blood]
import { once } from "node:events";
import { readFileSync, readdirSync } from "node:fs";
import { connect } from "node:net";
import { text } from "node:stream/consumers";
import { setTimeout as sleep } from "node:timers/promises";
import { fileURLToPath } from "node:url";
import { checkCases, compare, editions, isWindows, port, report, sendSignal, withServer } from "./examples.mjs";

process.chdir(fileURLToPath(new URL("..", import.meta.url)));
const only = process.argv[2];

// In Blood, the server gets its threads from a pool. With this number, `Tasks.width()` reaches
// `Tasks.carrier_limit()`, so the pool has no place for the last thread. The server must answer anyway.
// The threads need more open files than some systems allow at first.
const manyThreads = 'ulimit -n 10240; BLOOD_THREADS=4096 exec "$0"';

// This example stops on signals in both editions.
const stopsOnSignals = "books";

/** The signals that a server gets, and what it does then. The second signal ends it at once. */
const signalCases = (edition) => {
  const answered = "HTTP/1.1 404 Not Found, status 0";
  if (!isWindows) {
    return [
      [["SIGTERM"], answered],
      [["SIGINT"], answered],
      [["SIGINT", "SIGTERM"], ", status 143"],
      [["SIGTERM", "SIGINT"], ", status 130"],
    ];
  }
  const isRust = edition === "rust";
  return [
    [["SIGBREAK"], answered],
    [["SIGINT"], answered],
    [["SIGINT", "SIGBREAK"], `, status ${isRust ? 0xc000013a : 131}`],
    [["SIGBREAK", "SIGINT"], `, status ${isRust ? 0xc000013a : 130}`],
  ];
};

/** A server that hangs must not stop this check too. */
const atMost10Seconds = (promise, otherwise) => Promise.race([promise, sleep(10_000, otherwise, { ref: false })]);

/** Returns what a server does on signals while it has received only the start of a request. */
const stop = async (server, ...signals) => {
  const exit = once(server, "exit");
  const client = connect(port, "127.0.0.1");
  client.on("error", () => {});
  client.write("GET /missing HTTP/1.1\r\nHost: a\r\n");
  // Nothing shows that the server has the start of the request.
  await sleep(300);
  for (const signal of signals) {
    sendSignal(server, signal);
    await sleep(300);
  }
  client.end("\r\n");
  const answer = await atMost10Seconds(text(client).catch(() => ""), "no answer after 10 seconds");
  const [code] = await atMost10Seconds(exit, ["none after 10 seconds"]);
  return `${answer.split("\r\n")[0]}, status ${code}`;
};

// The names of the tools for tests. An app does not call them, so the linker has to leave them out.
const testTools = ["TestClient", "CookieJar"];

/** Checks that a release build has no tools for tests. On Windows, the program does not have the names. */
const checkRelease = (edition, build) => {
  const program = readFileSync(build("hello", true), "latin1");
  const isIn = (name) => program.includes(name);
  if (!isIn("HttpDate")) throw new Error(`the release build in ${edition} has no names, so this check no longer works`);
  compare(`examples/hello in ${edition}: the tools for tests in a release build`, "", testTools.filter(isIn).join(", "));
};

for (const name of readdirSync("examples")) {
  for (const [edition, build] of Object.entries(editions)) {
    if (only && only !== edition) continue;
    // A run that somebody stops shows where it was.
    console.log(`examples/${name} in ${edition}`);
    const program = build(name);
    const commands = { [edition]: [program, []] };
    if (edition === "blood" && !isWindows) commands["blood with many threads"] = ["sh", ["-c", manyThreads, program]];
    for (const [title, command] of Object.entries(commands)) {
      await checkCases(`examples/${name}`, title, command);
      if (name !== stopsOnSignals) continue;
      for (const [signals, expected] of signalCases(edition)) {
        const result = await withServer(...command, (server) => stop(server, ...signals));
        compare(`examples/${name} in ${title}: ${signals.join(", ")}`, expected, result);
      }
    }
  }
}
if (!isWindows) {
  for (const [edition, build] of Object.entries(editions)) if (!only || only === edition) checkRelease(edition, build);
}
report();

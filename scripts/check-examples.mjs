// Fails when an app in examples/ does not build, or gives other answers than its cases.tsv says. Each
// line there has the arguments of curl and the expected output, like cases/curl.tsv.
import { spawnSync } from "node:child_process";
import { once } from "node:events";
import { readFileSync, readdirSync } from "node:fs";
import { connect } from "node:net";
import { text } from "node:stream/consumers";
import { setTimeout as sleep } from "node:timers/promises";
import { editions, port, withServer } from "./examples.mjs";

process.chdir(new URL("..", import.meta.url).pathname);

const unescape = (text) => text.replace(/\\([rnt])/g, (_, letter) => ({ r: "\r", n: "\n", t: "\t" })[letter]);

// In Blood, the server gets its threads from a pool. With this number, `Tasks.width()` reaches
// `Tasks.carrier_limit()`, so the pool has no place for the last thread. The server must answer anyway.
// The threads need more open files than some systems allow at first.
const manyThreads = 'ulimit -n 10240; BLOOD_THREADS=4096 exec "$0"';

// This example stops on signals in both editions.
const stopsOnSignals = "books";

/** Returns what a server does on signals while it has received only the start of a request. */
const stop = async (server, ...signals) => {
  const exit = once(server, "exit");
  const client = connect(port, "127.0.0.1");
  client.on("error", () => {});
  client.write("GET /missing HTTP/1.1\r\nHost: a\r\n");
  // Nothing shows that the server has the start of the request.
  await sleep(300);
  for (const signal of signals) {
    server.kill(signal);
    await sleep(300);
  }
  client.end("\r\n");
  const answer = await text(client).catch(() => "");
  const [code] = await exit;
  return `${answer.split("\r\n")[0]}, status ${code}`;
};

const errors = [];
let count = 0;
for (const name of readdirSync("examples")) {
  const cases = readFileSync(`examples/${name}/cases.tsv`, "utf8").split("\n").filter(Boolean);
  if (cases.length === 0) errors.push(`examples/${name}/cases.tsv is empty`);
  for (const [edition, build] of Object.entries(editions)) {
    const program = build(name);
    const commands = { [edition]: [program, []] };
    if (edition === "blood") commands["blood with many threads"] = ["sh", ["-c", manyThreads, program]];
    for (const [title, command] of Object.entries(commands)) {
      await withServer(...command, () => {
        for (const line of cases) {
          const [args, expected] = line.split("\t");
          const url = `http://127.0.0.1:${port}`;
          const { stdout } = spawnSync("curl", ["--silent", "--show-error", "--max-time", "5", ...args.replace("{url}", url).split(" ")], {
            encoding: "utf8",
          });
          if (stdout !== unescape(expected)) {
            errors.push(`${name} in ${title}: curl ${args}\n  expected ${expected}\n  received ${JSON.stringify(stdout)}`);
          }
          count += 1;
        }
      });
      if (name !== stopsOnSignals) continue;
      for (const [signals, expected] of [
        [["SIGTERM"], "HTTP/1.1 404 Not Found, status 0"],
        [["SIGINT"], "HTTP/1.1 404 Not Found, status 0"],
        [["SIGINT", "SIGTERM"], ", status 143"],
        [["SIGTERM", "SIGINT"], ", status 130"],
      ]) {
        const result = await withServer(...command, (server) => stop(server, ...signals));
        if (result !== expected) errors.push(`${name} in ${title}: ${signals.join(", ")}\n  expected ${expected}\n  received ${result}`);
        count += 1;
      }
    }
  }
}
if (count === 0) errors.push("found no example, so this check no longer works");

if (errors.length > 0) {
  console.error(errors.join("\n"));
  process.exit(1);
}
console.log(`The examples gave ${count} right answers`);

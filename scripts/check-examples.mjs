// Fails when an app in examples/ does not build, or gives other answers than its cases.tsv says. Each
// line there has the arguments of curl and the expected output, like cases/curl.tsv.
import { spawnSync } from "node:child_process";
import { readFileSync, readdirSync } from "node:fs";
import { editions, port, withServer } from "./examples.mjs";

process.chdir(new URL("..", import.meta.url).pathname);

const unescape = (text) => text.replace(/\\([rnt])/g, (_, letter) => ({ r: "\r", n: "\n", t: "\t" })[letter]);

// In Blood, the server gets its threads from a pool. With this number, `Tasks.width()` reaches
// `Tasks.carrier_limit()`, so the pool has no place for the last thread. The server must answer anyway.
// The threads need more open files than some systems allow at first.
const manyThreads = 'ulimit -n 10240; BLOOD_THREADS=4096 exec "$0"';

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
    }
  }
}
if (count === 0) errors.push("found no example, so this check no longer works");

if (errors.length > 0) {
  console.error(errors.join("\n"));
  process.exit(1);
}
console.log(`The examples gave ${count} right answers`);

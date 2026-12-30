// Fails when an app in examples/ does not build, or gives other answers than its cases.tsv says.
import { readdirSync } from "node:fs";
import { checkCases, editions, report } from "./examples.mjs";

process.chdir(new URL("..", import.meta.url).pathname);

// In Blood, the server gets its threads from a pool. With this number, `Tasks.width()` reaches
// `Tasks.carrier_limit()`, so the pool has no place for the last thread. The server must answer anyway.
// The threads need more open files than some systems allow at first.
const manyThreads = 'ulimit -n 10240; BLOOD_THREADS=4096 exec "$0"';

for (const name of readdirSync("examples")) {
  for (const [edition, build] of Object.entries(editions)) {
    const program = build(name);
    const commands = { [edition]: [program, []] };
    if (edition === "blood") commands["blood with many threads"] = ["sh", ["-c", manyThreads, program]];
    for (const [title, command] of Object.entries(commands)) {
      await checkCases(`examples/${name}`, title, command);
    }
  }
}
report();

// Puts the same load on the hello example of both editions: node scripts/bench-load.mjs [rounds] [seconds]
// A server that uses only the HTTP module of Node.js gives a value to compare with. The rounds go
// through the servers in turn, so noise reaches all of them. BENCH_BASE=v0.1.1 also measures the
// servers of another commit.
import { availableParallelism, cpus, platform, release } from "node:os";
import { pathToFileURL } from "node:url";
import { checkOutBase } from "./bench-base.mjs";
import { editions, port, run, withServer } from "./examples.mjs";

const connections = 64;
const rounds = Number(process.argv[2] ?? 5);
const seconds = Number(process.argv[3] ?? 2);
if (!Number.isInteger(rounds) || rounds < 1) throw new Error("rounds must be a positive integer");
if (!(seconds > 0)) throw new Error("seconds must be a positive number");

// On Linux, the server and the client get CPUs of their own, so that they do not slow each other down.
const total = availableParallelism();
const half = Math.floor(total / 2);
const canPin = platform() === "linux" && half > 0;
const pin = (from, to, command, args) => (canPin ? ["taskset", ["--cpu-list", `${from}-${to}`, command, ...args]] : [command, args]);
const cpuCounts = canPin ? [...new Set([1, half])] : [total];

const nodeServer = `require("node:http")
  .createServer((_, response) => response.setHeader("content-type", "text/plain; charset=UTF-8").end("Hello, world!"))
  .listen(${port}, "127.0.0.1")`;
const base = process.env.BENCH_BASE;
// The other commit builds its example with its own script, because the way to build it can change.
const baseEditions = base && (await import(pathToFileURL(`${checkOutBase(base)}/scripts/examples.mjs`))).editions;
const servers = {
  ...(base && {
    [`${base} (Rust)`]: [baseEditions.rust("hello", true), []],
    [`${base} (Blood)`]: [baseEditions.blood("hello", true), []],
  }),
  "hokuchi (Rust)": [editions.rust("hello", true), []],
  "hokuchi (Blood)": [editions.blood("hello", true), []],
  [`node:http (Node.js ${process.version})`]: [process.execPath, ["-e", nodeServer]],
};

const messages = run("cargo", ["build", "--quiet", "--release", "--locked", "--bench", "load", "--message-format=json"], "", "pipe");
const client = messages
  .trim()
  .split("\n")
  .map((line) => JSON.parse(line).executable)
  .findLast(Boolean);

const results = [];
for (let round = 0; round < rounds; round++) {
  for (const count of cpuCounts) {
    for (const [name, [command, args]] of Object.entries(servers)) {
      await withServer(...pin(0, count - 1, command, args), () => {
        const [answers, ...times] = run(...pin(total - half, total - 1, client, [`127.0.0.1:${port}`, connections, seconds]), "", "pipe")
          .trim()
          .split(" ")
          .map(Number);
        results.push({ count, name, values: [answers / seconds, ...times.map((time) => time / 1000)] });
      });
    }
  }
}

const show = (values) => {
  const sorted = values.toSorted((a, b) => a - b);
  const [median, min, max] = [sorted[Math.floor(sorted.length / 2)], sorted[0], sorted.at(-1)].map((value) =>
    Math.round(value).toLocaleString("en-US"),
  );
  return `${median} (${min} to ${max})`;
};

console.log(`${cpus()[0].model}, ${total} CPUs, ${platform()} ${release()}`);
console.log(`${connections} connections, ${rounds} runs of ${seconds} seconds for each row, median (range)`);
console.log(canPin ? `The client has ${half} CPUs of its own` : "The client and the server share the CPUs");
for (const count of cpuCounts) {
  console.log(`\nCPUs for the server: ${count}\n`);
  console.log("| Server | Requests per second | 50% within (µs) | 99% within (µs) | 99.9% within (µs) | Longest (µs) |");
  console.log("| --- | --- | --- | --- | --- | --- |");
  for (const name of Object.keys(servers)) {
    const rows = results.filter((result) => result.count === count && result.name === name);
    console.log(`| ${name} | ${rows[0].values.map((_, column) => show(rows.map(({ values }) => values[column]))).join(" | ")} |`);
  }
}

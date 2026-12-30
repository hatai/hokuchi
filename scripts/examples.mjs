// Builds, starts and checks the apps in examples/ and integrations/. The other scripts import this file.
import { spawn, spawnSync } from "node:child_process";
import { once } from "node:events";
import { mkdirSync, readFileSync } from "node:fs";
import { connect } from "node:net";
import { setTimeout as sleep } from "node:timers/promises";
import { fileURLToPath } from "node:url";

const root = fileURLToPath(new URL("..", import.meta.url));

/** Every example listens on this port. */
export const port = 3000;

/** Runs a command in a folder of the repository, and throws if the command fails. */
export const run = (command, args, cwd = "", stdout = "inherit") => {
  // The path of a Rust program must not depend on the variables of the user.
  const env = { ...process.env, CARGO_TARGET_DIR: `${root}target` };
  const result = spawnSync(command, args, { cwd: `${root}${cwd}`, env, encoding: "utf8", stdio: ["ignore", stdout, "inherit"] });
  if (result.error) throw result.error;
  // An error, unlike process.exit, lets withServer stop its server.
  if (result.status !== 0) throw new Error(`${command} ${args.join(" ")} failed`);
  return result.stdout;
};

/** For each edition, a function that builds an example and returns the path of the program. */
export const editions = {
  rust(name, isRelease = false) {
    run("cargo", ["build", "--quiet", "--locked", "--example", name, ...(isRelease ? ["--release"] : [])]);
    return `${root}target/${isRelease ? "release" : "debug"}/examples/${name}`;
  },
  blood(name, isRelease = false) {
    const folder = `${root}target/blood-examples/${isRelease ? "release" : "dev"}`;
    mkdirSync(folder, { recursive: true });
    run("blood", ["build", isRelease ? "--release" : "--dev", "-o", `${folder}/${name}`], `examples/${name}`);
    return `${folder}/${name}`;
  },
};

const isListening = async () => {
  const socket = connect(port, "127.0.0.1");
  try {
    await once(socket, "connect");
    return true;
  } catch {
    return false;
  } finally {
    socket.destroy();
  }
};

/** Starts a server, and calls `use` with its process while it runs. */
export const withServer = async (command, args, use) => {
  if (await isListening()) throw new Error(`another program uses port ${port}`);
  const server = spawn(command, args, { stdio: "inherit" });
  const exit = once(server, "exit");
  try {
    for (let tries = 0; !(await isListening()); tries++) {
      if (tries === 100 || server.exitCode !== null) throw new Error(`${command} ${args.join(" ")} does not listen on port ${port}`);
      await sleep(50);
    }
    return await use(server);
  } finally {
    // The first signal lets the server finish its requests. A second one can be lost before the server
    // gets the first.
    server.kill();
    const timer = setTimeout(() => server.kill("SIGKILL"), 5_000);
    await exit;
    clearTimeout(timer);
  }
};

const unescape = (text) => text.replace(/\\([rnt])/g, (_, letter) => ({ r: "\r", n: "\n", t: "\t" })[letter]);
const errors = [];
let count = 0;

/** Notes an error if a server did something else than expected. */
export const compare = (what, expected, received) => {
  if (received !== expected) errors.push(`${what}\n  expected ${JSON.stringify(expected)}\n  received ${JSON.stringify(received)}`);
  count += 1;
};

/**
 * Compares the answers of a server with the cases.tsv in the folder of its app. Each line there has the
 * arguments of curl and the expected output, like cases/curl.tsv.
 */
export const checkCases = async (folder, title, [command, args]) => {
  const cases = readFileSync(`${root}${folder}/cases.tsv`, "utf8").split("\n").filter(Boolean);
  if (cases.length === 0) errors.push(`${folder}/cases.tsv is empty`);
  await withServer(command, args, () => {
    for (const line of cases) {
      const [args, expected] = line.split("\t");
      const url = `http://127.0.0.1:${port}`;
      const { stdout } = spawnSync("curl", ["--silent", "--show-error", "--max-time", "5", ...args.replace("{url}", url).split(" ")], {
        encoding: "utf8",
      });
      compare(`${folder} in ${title}: curl ${args}`, unescape(expected), stdout);
    }
  });
};

/** Ends the program with an error if `compare` found a difference, or was never called. */
export const report = () => {
  if (count === 0) errors.push("found no app, so this check no longer works");
  if (errors.length > 0) {
    console.error(errors.join("\n"));
    process.exit(1);
  }
  console.log(`The apps gave ${count} right answers`);
};

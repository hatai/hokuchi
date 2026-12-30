// Builds and starts the apps in examples/. The other scripts import this file.
import { spawn, spawnSync } from "node:child_process";
import { once } from "node:events";
import { mkdirSync } from "node:fs";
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
